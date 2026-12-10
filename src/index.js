'use strict';

const fs = require('fs');
const os = require('os');
const path = require('path');
const readline = require('readline');
const { spawn } = require('child_process');
const { DiscordIPC } = require('./discord-ipc');
const { lookupTrackInfo, normalize } = require('./cover-art');
const { UtauHistoryReader } = require('./utau-history');
const { fetchMapInfo } = require('./utau-map');

const ROOT_DIR = path.resolve(__dirname, '..');
const BUNDLED_CONFIG_PATH = path.join(ROOT_DIR, 'config.json');

function resolveDataDir() {
  const argv = process.argv.slice(2);
  const idx = argv.indexOf('--data-dir');
  if (idx !== -1 && argv[idx + 1]) {
    return path.resolve(argv[idx + 1]);
  }
  if (process.env.UTAU_RPC_DATA_DIR) {
    return path.resolve(process.env.UTAU_RPC_DATA_DIR);
  }
  // If running from Program Files or LocalAppData\Programs (installed via MSI), store writable state in %APPDATA%\UtauDiscordRPC
  const lowerRoot = ROOT_DIR.toLowerCase();
  if (lowerRoot.includes('\\program files') || lowerRoot.includes('\\appdata\\local\\programs\\')) {
    return path.join(process.env.APPDATA || os.homedir(), 'UtauDiscordRPC');
  }
  return ROOT_DIR;
}

const DATA_DIR = resolveDataDir();
try {
  fs.mkdirSync(DATA_DIR, { recursive: true });
} catch {
  // Ignore
}

const CONFIG_PATH = path.join(DATA_DIR, 'config.json');
const PID_PATH = path.join(DATA_DIR, 'utau-rpc.pid');
const LOG_PATH = path.join(DATA_DIR, 'utau-rpc.log');
const MONITOR_SCRIPT = path.join(ROOT_DIR, 'scripts', 'utau-monitor.ps1');
const AGY_OVERRIDE_PATH = path.join(os.homedir(), '.gemini', 'agy-discord-rpc', 'priority-override.json');

const DEFAULT_CONFIG = {
  clientId: '',
  utauExePath: 'C:\\Program Files\\Utau\\pake-utau.exe',
  processName: 'pake-utau',
  activityType: 'listening',
  prioritizeOverAgy: true,
  singingPrefix: 'Singing ',
  pollIntervalMs: 1500,
  fetchCoverArt: true,
  idleLargeImage: 'https://utau.link/karaoke/icon.png',
  defaultLargeImage: 'https://utau.link/karaoke/icon.png',
  largeImageText: 'Utau • K-STAGE (utau.link)',
  idleDetails: 'กำลังเลือกเพลง',
  idleState: 'K-STAGE • utau.link',
  pausedPrefix: '⏸ Paused',
  showButtons: true,
  buttons: [
    {
      label: 'ร้องเพลงบน utau.link',
      url: 'https://utau.link/karaoke'
    }
  ]
};

const ACTIVITY_TYPE_MAP = {
  playing: 0,
  listening: 2,
  watching: 3,
  competing: 5
};

// Cache real song durations observed via SMTC (e.g. from song select previews)
const durationByMapId = new Map();
const durationByTitle = new Map();

let logInitialized = false;
function log(msg) {
  const time = new Date().toLocaleTimeString('en-GB', { hour12: false });
  const line = `[${time}] ${msg}`;
  console.log(line);
  try {
    if (!logInitialized) {
      logInitialized = true;
      fs.writeFileSync(LOG_PATH, line + '\n', 'utf8');
    } else {
      fs.appendFileSync(LOG_PATH, line + '\n', 'utf8');
    }
  } catch {
    // Ignore log write errors
  }
}

function loadConfig() {
  if (!fs.existsSync(CONFIG_PATH)) {
    // Copy pre-configured bundled config.json on first run in installed mode
    if (BUNDLED_CONFIG_PATH !== CONFIG_PATH && fs.existsSync(BUNDLED_CONFIG_PATH)) {
      try {
        const bundled = JSON.parse(fs.readFileSync(BUNDLED_CONFIG_PATH, 'utf8'));
        const merged = { ...DEFAULT_CONFIG, ...bundled };
        fs.writeFileSync(CONFIG_PATH, JSON.stringify(merged, null, 2) + '\n', 'utf8');
        return merged;
      } catch {
        // Fall through to defaults
      }
    }
    fs.writeFileSync(CONFIG_PATH, JSON.stringify(DEFAULT_CONFIG, null, 2) + '\n', 'utf8');
    return { ...DEFAULT_CONFIG };
  }
  try {
    const raw = fs.readFileSync(CONFIG_PATH, 'utf8');
    return { ...DEFAULT_CONFIG, ...JSON.parse(raw) };
  } catch (err) {
    log(`Warning: Failed to read config.json (${err.message}), using defaults.`);
    return { ...DEFAULT_CONFIG };
  }
}

function saveConfig(cfg) {
  fs.writeFileSync(CONFIG_PATH, JSON.stringify(cfg, null, 2) + '\n', 'utf8');
}

function cleanSongTitle(raw) {
  return String(raw || '')
    .replace(/\s*[|\-–—]\s*(utau\.link|k-stage).*$/i, '')
    .trim();
}

function formatDiscordText(text, fallback = 'Utau') {
  let clean = String(text || '').replace(/\s+/g, ' ').trim();
  if (!clean) clean = fallback;
  if (clean.length === 1) {
    clean = `♪ ${clean}`;
  }
  if (clean.length > 128) {
    clean = clean.slice(0, 127) + '…';
  }
  return clean;
}

function formatDuration(sec) {
  if (!Number.isFinite(sec) || sec <= 0) return '0:00';
  const total = Math.floor(sec);
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${m}:${String(s).padStart(2, '0')}`;
}

function isProcessAlive(pid) {
  if (!pid || !Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

function acquireSingleInstanceLock() {
  if (fs.existsSync(PID_PATH)) {
    try {
      const existingPid = parseInt(fs.readFileSync(PID_PATH, 'utf8').trim(), 10);
      if (existingPid !== process.pid && isProcessAlive(existingPid)) {
        log(`utau-discord-rpc กำลังทำงานอยู่แล้ว (PID ${existingPid}) — ปิดอินสแตนซ์ซ้ำอัตโนมัติ`);
        process.exit(0);
      }
    } catch {
      // Stale pid file
    }
  }
  fs.writeFileSync(PID_PATH, String(process.pid), 'utf8');
}

function releaseSingleInstanceLock() {
  try {
    if (fs.existsSync(PID_PATH)) {
      const current = parseInt(fs.readFileSync(PID_PATH, 'utf8').trim(), 10);
      if (current === process.pid) {
        fs.unlinkSync(PID_PATH);
      }
    }
  } catch {
    // Ignore
  }
}

function setAgyPriorityOverride(active, enabled) {
  if (!enabled) {
    clearAgyPriorityOverride();
    return;
  }
  try {
    if (active) {
      fs.mkdirSync(path.dirname(AGY_OVERRIDE_PATH), { recursive: true });
      fs.writeFileSync(
        AGY_OVERRIDE_PATH,
        JSON.stringify({
          source: 'utau-discord-rpc',
          pid: process.pid,
          active: true,
          updatedAt: Date.now()
        }) + '\n',
        'utf8'
      );
    } else {
      clearAgyPriorityOverride();
    }
  } catch {
    // Ignore if AGY RPC dir is inaccessible
  }
}

function clearAgyPriorityOverride() {
  try {
    if (fs.existsSync(AGY_OVERRIDE_PATH)) {
      const data = JSON.parse(fs.readFileSync(AGY_OVERRIDE_PATH, 'utf8'));
      if (!data || !data.pid || data.pid === process.pid || !isProcessAlive(data.pid)) {
        fs.unlinkSync(AGY_OVERRIDE_PATH);
      }
    }
  } catch {
    try {
      fs.unlinkSync(AGY_OVERRIDE_PATH);
    } catch {
      // Ignore
    }
  }
}

function launchUtauApp(exePath) {
  if (!exePath || !fs.existsSync(exePath)) {
    log(`ไม่พบไฟล์ Utau ที่: ${exePath}`);
    return;
  }
  try {
    const child = spawn(exePath, [], {
      detached: true,
      stdio: 'ignore',
      windowsHide: false
    });
    child.unref();
    log(`เปิดแอป Utau แล้ว: ${exePath}`);
  } catch (err) {
    log(`ไม่สามารถเปิด Utau ได้: ${err.message}`);
  }
}

async function runSetupWizard(config) {
  console.log('\n======================================================');
  console.log('  Utau (utau.link) Discord Rich Presence — Setup');
  console.log('======================================================');
  console.log('วิธีสร้าง Discord Application (ใช้เวลาไม่ถึง 1 นาที):');
  console.log('  1. เปิด https://discord.com/developers/applications');
  console.log('  2. กด "New Application" ตั้งชื่อว่า Utau (หรือ K-STAGE)');
  console.log('  3. อัปโหลดไอคอนจากไฟล์ assets\\utau-icon.png (ถ้าต้องการ)');
  console.log('  4. คัดลอก "Application ID" จากหน้า General Information\n');

  const rl = readline.createInterface({ input: process.stdin, output: process.stdout });
  const ask = (q) => new Promise((resolve) => rl.question(q, resolve));

  try {
    const currentId = config.clientId ? ` [ปัจจุบัน: ${config.clientId}]` : '';
    const inputId = (await ask(`กรอก Discord Application ID${currentId}: `)).trim();
    if (inputId) {
      if (!/^\d{17,20}$/.test(inputId)) {
        console.log('\n[!] Application ID ต้องเป็นตัวเลข 17-20 หลัก กรุณาลองใหม่');
        process.exit(1);
      }
      config.clientId = inputId;
    } else if (!config.clientId) {
      console.log('\n[!] ยังไม่ได้กรอก Application ID');
      process.exit(1);
    }

    console.log('\nเลือกโหมดแสดงสถานะบน Discord:');
    console.log('  1) Listening to Utau (แนะนำ — มีแถบเวลาเพลง Progress Bar)');
    console.log('  2) Playing Utau');
    console.log('  3) Competing in Utau');
    const modeInput = (await ask(`เลือก [1/2/3] (Enter = ${config.activityType}): `)).trim();
    if (modeInput === '1') config.activityType = 'listening';
    else if (modeInput === '2') config.activityType = 'playing';
    else if (modeInput === '3') config.activityType = 'competing';

    saveConfig(config);
    console.log(`\nบันทึกการตั้งค่าเรียบร้อยที่: ${CONFIG_PATH}\n`);
  } finally {
    rl.close();
  }

  return config;
}

function startMonitor(config, onState) {
  const args = [
    '-NoProfile',
    '-ExecutionPolicy', 'Bypass',
    '-File', MONITOR_SCRIPT,
    '-ProcessName', config.processName || 'pake-utau',
    '-IntervalMs', String(Math.max(500, Number(config.pollIntervalMs) || 1500))
  ];

  const ps = spawn('powershell.exe', args, {
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true
  });

  const rl = readline.createInterface({ input: ps.stdout, crlfDelay: Infinity });
  rl.on('line', (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    try {
      const state = JSON.parse(trimmed);
      onState(state);
    } catch {
      // Ignore non-JSON lines
    }
  });

  ps.stderr.on('data', (chunk) => {
    const text = chunk.toString('utf8').trim();
    if (text) {
      log(`[Monitor stderr] ${text}`);
    }
  });

  return ps;
}

function buildButtons(config, customUrl, customLabel) {
  if (!config.showButtons) return undefined;
  if (customUrl && /^https?:\/\//i.test(customUrl)) {
    return [{
      label: String(customLabel || 'ร้องเพลงนี้บน utau.link').slice(0, 32),
      url: String(customUrl).slice(0, 512)
    }];
  }
  if (!Array.isArray(config.buttons)) return undefined;
  const list = config.buttons
    .filter((b) => b && b.label && b.url && /^https?:\/\//i.test(b.url))
    .slice(0, 2)
    .map((b) => ({
      label: String(b.label).slice(0, 32),
      url: String(b.url).slice(0, 512)
    }));
  return list.length > 0 ? list : undefined;
}

function isSmtcBrowsingPlaceholder(media) {
  if (!media || !media.title) return true;
  if (/^(k-stage|utau\.link|utau)\b/i.test(String(media.title).trim())) return true;
  if (media.status === 'Paused' && !media.artist && (!media.durationSec || media.durationSec <= 0)) {
    return true;
  }
  return false;
}

function smtcMatchesTitle(media, songTitle) {
  if (!media || !media.title || !songTitle) return false;
  const a = normalize(cleanSongTitle(media.title));
  const b = normalize(cleanSongTitle(songTitle));
  if (!a || !b) return false;
  return a === b || (a.length >= 4 && b.length >= 4 && (a.includes(b) || b.includes(a)));
}

async function buildSongActivity({
  rawTitle,
  artistRaw,
  isPlaying,
  positionSec,
  durationSec,
  lastUpdatedMs,
  playStartMs,
  fallbackImage,
  songUrl,
  config,
  activityType
}) {
  const prefix = typeof config.singingPrefix === 'string' ? config.singingPrefix : 'Singing ';
  const title = formatDiscordText(`${prefix}${rawTitle}`, 'Singing');
  const safeArtist = artistRaw || 'Utau (utau.link)';

  let trackInfo = { coverUrl: null, durationSec: 0 };
  if (config.fetchCoverArt) {
    trackInfo = await lookupTrackInfo(rawTitle, artistRaw);
  }

  const effectiveDuration = durationSec > 0 ? durationSec : (trackInfo.durationSec || 0);
  const largeImage =
    trackInfo.coverUrl ||
    fallbackImage ||
    config.defaultLargeImage ||
    'https://utau.link/karaoke/icon.png';

  const timeSuffix = (!isPlaying && effectiveDuration > 0 && positionSec > 0)
    ? ` (${formatDuration(positionSec)} / ${formatDuration(effectiveDuration)})`
    : '';

  const stateText = isPlaying
    ? formatDiscordText(safeArtist, 'Utau')
    : formatDiscordText(`${config.pausedPrefix || '⏸ Paused'} • ${safeArtist}${timeSuffix}`, 'Paused');

  let timestamps;
  const nowMs = Date.now();
  if (isPlaying && positionSec != null && effectiveDuration > 0) {
    // Live SMTC position available
    const updatedMs = lastUpdatedMs > 0 ? lastUpdatedMs : nowMs;
    const elapsedSinceUpdateSec = Math.max(0, (nowMs - updatedMs) / 1000);
    const currentPosSec = Math.min(effectiveDuration, Math.max(0, positionSec + elapsedSinceUpdateSec));
    const startSec = Math.floor((nowMs - currentPosSec * 1000) / 1000);
    const endSec = Math.floor(startSec + effectiveDuration);
    timestamps = { start: startSec, end: endSec };
  } else if (isPlaying && playStartMs > 0 && effectiveDuration > 0) {
    // Web Audio gameplay (/play with mods like KS-12) — compute live bar from /play start + duration
    const startSec = Math.floor(playStartMs / 1000);
    const endSec = Math.floor(startSec + effectiveDuration);
    if (Math.floor(nowMs / 1000) < endSec) {
      timestamps = { start: startSec, end: endSec };
    } else {
      timestamps = { start: startSec };
    }
  } else if (isPlaying) {
    const startMs = playStartMs > 0 ? playStartMs : nowMs;
    timestamps = { start: Math.floor(startMs / 1000) };
  }

  const songProfileText = artistRaw
    ? `${rawTitle} — ${artistRaw}`
    : `${rawTitle} • Utau (utau.link)`;

  const buttons = buildButtons(config, songUrl, 'ร้องเพลงนี้บน utau.link');

  const smallIcon = config.idleLargeImage || config.defaultLargeImage || 'https://utau.link/karaoke/icon.png';
  const assets = {
    large_image: largeImage,
    large_text: formatDiscordText(songProfileText || config.largeImageText, 'Utau')
  };
  if (largeImage !== smallIcon) {
    assets.small_image = smallIcon;
    assets.small_text = formatDiscordText(config.largeImageText || 'Utau • utau.link', 'Utau');
  }

  const activity = {
    type: activityType,
    details: title,
    state: stateText,
    assets,
    instance: false
  };

  if (timestamps) activity.timestamps = timestamps;
  if (buttons && buttons.length > 0) activity.buttons = buttons;

  const displayPos = positionSec != null
    ? positionSec
    : (playStartMs > 0 ? Math.max(0, (nowMs - playStartMs) / 1000) : 0);

  return {
    activity,
    signature: JSON.stringify({
      mode: isPlaying ? 'playing' : 'paused',
      title,
      stateText,
      largeImage,
      songUrl: songUrl || null,
      startBucket: timestamps && timestamps.start ? Math.round(timestamps.start / 3) : null,
      endBucket: timestamps && timestamps.end ? Math.round(timestamps.end / 3) : null
    }),
    summary: `${isPlaying ? '▶' : '⏸'} ${title} — ${safeArtist} (${formatDuration(displayPos)} / ${formatDuration(effectiveDuration)})`
  };
}

async function buildActivity(state, config, historyReader) {
  if (!state.running) return null;

  const activityType = ACTIVITY_TYPE_MAP[String(config.activityType || 'listening').toLowerCase()] ?? 2;
  const media = state.media;
  const history = historyReader.readLatest();

  // Record any real song duration we observe in SMTC (e.g. from song-select preview)
  if (media && !isSmtcBrowsingPlaceholder(media) && media.durationSec > 10) {
    const normTitle = normalize(cleanSongTitle(media.title));
    if (normTitle) durationByTitle.set(normTitle, media.durationSec);
    if (history && history.selectedMapId) {
      durationByMapId.set(history.selectedMapId, media.durationSec);
    }
  }

  const historyIsCurrentSession = Boolean(
    history && (!state.processStartMs || history.visitMs >= state.processStartMs - 15000)
  );

  // 1) Active gameplay page: https://utau.link/karaoke/maps/<mapId>/play
  // Works reliably even when Key Shift (mods=KS-12) switches audio to Web Audio API (no SMTC!)
  if (historyIsCurrentSession && history.pageType === 'play' && history.mapId) {
    const mapInfo = await fetchMapInfo(history.mapId);
    const rawTitle =
      (mapInfo && mapInfo.title) ||
      cleanSongTitle(history.pageTitle) ||
      (media && !isSmtcBrowsingPlaceholder(media) ? cleanSongTitle(media.title) : '') ||
      `Map #${history.mapId}`;
    const artistRaw =
      (mapInfo && mapInfo.artist && mapInfo.artist !== 'Utau (utau.link)' ? mapInfo.artist : '') ||
      (media && !isSmtcBrowsingPlaceholder(media) && smtcMatchesTitle(media, rawTitle) ? media.artist : '') ||
      (mapInfo && mapInfo.artist) ||
      'Utau (utau.link)';

    const smtcMatches = Boolean(
      media &&
      !isSmtcBrowsingPlaceholder(media) &&
      (media.status === 'Playing' || media.status === 'Paused') &&
      smtcMatchesTitle(media, rawTitle)
    );

    const cachedDuration =
      (smtcMatches && media.durationSec > 0 ? media.durationSec : 0) ||
      durationByMapId.get(history.mapId) ||
      durationByTitle.get(normalize(rawTitle)) ||
      0;

    // If SMTC is actively tracking this exact song, respect its Playing/Paused state & exact position
    if (smtcMatches && media.durationSec > 0) {
      return buildSongActivity({
        rawTitle,
        artistRaw,
        isPlaying: media.status === 'Playing',
        positionSec: media.positionSec,
        durationSec: media.durationSec,
        lastUpdatedMs: media.lastUpdatedMs,
        playStartMs: history.visitMs,
        fallbackImage: mapInfo && mapInfo.ogImage,
        songUrl: mapInfo ? mapInfo.mapUrl : `https://utau.link/maps/${history.mapId}`,
        config,
        activityType
      });
    }

    // Otherwise (Web Audio API gameplay where SMTC is absent), use /play start timestamp + cached/lookup duration
    return buildSongActivity({
      rawTitle,
      artistRaw,
      isPlaying: true,
      positionSec: null,
      durationSec: cachedDuration,
      lastUpdatedMs: 0,
      playStartMs: history.visitMs,
      fallbackImage: mapInfo && mapInfo.ogImage,
      songUrl: mapInfo ? mapInfo.mapUrl : `https://utau.link/maps/${history.mapId}`,
      config,
      activityType
    });
  }

  // 2) Multiplayer room or unknown page where SMTC is actively Playing a real song
  const isSongSelectPage = Boolean(historyIsCurrentSession && history.pageType === 'browse');
  if (
    !isSongSelectPage &&
    media &&
    !isSmtcBrowsingPlaceholder(media) &&
    (media.status === 'Playing' || media.status === 'Paused')
  ) {
    const rawTitle = cleanSongTitle(media.title) || String(media.title).trim();
    return buildSongActivity({
      rawTitle,
      artistRaw: media.artist || 'Utau (utau.link)',
      isPlaying: media.status === 'Playing',
      positionSec: media.positionSec,
      durationSec: media.durationSec,
      lastUpdatedMs: media.lastUpdatedMs,
      playStartMs: state.processStartMs || Date.now(),
      fallbackImage: null,
      songUrl: null,
      config,
      activityType
    });
  }

  // 3) Song Select / Browsing Utau app -> show website icon!
  const idleDetails = formatDiscordText(config.idleDetails || 'กำลังเลือกเพลง', 'กำลังเลือกเพลง');
  const idleState = formatDiscordText(config.idleState || 'K-STAGE • utau.link', 'utau.link');
  const startSec = Math.floor((state.processStartMs || Date.now()) / 1000);
  const buttons = buildButtons(config);

  const activity = {
    type: activityType,
    details: idleDetails,
    state: idleState,
    timestamps: { start: startSec },
    assets: {
      large_image: config.idleLargeImage || config.defaultLargeImage || 'https://utau.link/karaoke/icon.png',
      large_text: formatDiscordText(config.largeImageText || 'Utau • K-STAGE (utau.link)', 'Utau')
    },
    instance: false
  };

  if (buttons && buttons.length > 0) activity.buttons = buttons;

  return {
    activity,
    signature: JSON.stringify({ mode: 'idle', idleDetails, idleState, startSec }),
    summary: `🎤 Idle: ${idleDetails} | ${idleState}`
  };
}

async function main() {
  const args = new Set(process.argv.slice(2));
  const isTestMode = args.has('--test');
  const isSetup = args.has('--setup');
  const shouldLaunchUtau = args.has('--launch-utau');

  let config = loadConfig();

  if (isSetup || (!isTestMode && !config.clientId)) {
    if (!process.stdin.isTTY && !isSetup) {
      log('ยังไม่ได้ตั้งค่า clientId ใน config.json — กรุณารัน start.bat หรือ npm run setup ก่อน');
      process.exit(1);
    }
    config = await runSetupWizard(config);
    if (isSetup) {
      return;
    }
  }

  if (!isTestMode) {
    acquireSingleInstanceLock();
  }

  if (shouldLaunchUtau) {
    launchUtauApp(config.utauExePath);
  }

  const historyReader = new UtauHistoryReader();

  let ipc = null;
  let reconnectTimer = null;
  let lastSignature = null;
  let lastState = null;
  let monitorProc = null;
  let shuttingDown = false;
  let busy = false;

  const connectDiscord = async () => {
    if (isTestMode || shuttingDown) return;
    if (ipc) {
      ipc.destroy();
      ipc = null;
    }

    const client = new DiscordIPC(config.clientId);
    client.on('disconnected', () => {
      if (shuttingDown) return;
      log('การเชื่อมต่อ Discord หลุด — กำลังเชื่อมต่อใหม่ใน 5 วินาที...');
      lastSignature = null;
      scheduleReconnect(5000);
    });
    client.on('error', (err) => {
      log(`Discord IPC Error: ${err.message}`);
    });

    try {
      const user = await client.connect();
      ipc = client;
      const username = user ? `${user.username}${user.global_name ? ` (${user.global_name})` : ''}` : 'Discord';
      log(`เชื่อมต่อ Discord สำเร็จในชื่อ ${username}`);
      lastSignature = null;
      if (lastState) {
        await handleState(lastState);
      }
    } catch (err) {
      if (err && err.fatal) {
        log(`[ERROR] Discord ปฏิเสธ Client ID (${config.clientId}): ${err.message}`);
        log('กรุณาตรวจสอบ clientId ใน config.json หรือรัน npm run setup ใหม่');
        cleanupAndExit(1);
        return;
      }
      log(`รอเชื่อมต่อ Discord... (${err.message})`);
      scheduleReconnect(5000);
    }
  };

  const scheduleReconnect = (delayMs) => {
    if (reconnectTimer || shuttingDown) return;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      connectDiscord();
    }, delayMs);
  };

  const handleState = async (state) => {
    lastState = state;
    if (busy || shuttingDown) return;
    busy = true;

    try {
      const built = await buildActivity(state, config, historyReader);

      if (!built) {
        if (!isTestMode) {
          setAgyPriorityOverride(false, Boolean(config.prioritizeOverAgy));
        }
        if (lastSignature !== 'NOT_RUNNING') {
          lastSignature = 'NOT_RUNNING';
          log('Utau (pake-utau.exe) ยังไม่ได้เปิด — ล้างสถานะ Discord RPC');
          if (!isTestMode && ipc && ipc.ready) {
            await ipc.clearActivity();
          }
        }
        return;
      }

      if (!isTestMode) {
        setAgyPriorityOverride(true, Boolean(config.prioritizeOverAgy));
      }

      if (built.signature !== lastSignature) {
        lastSignature = built.signature;
        log(built.summary);
        if (isTestMode) {
          console.log('  [DRY-RUN PAYLOAD]', JSON.stringify(built.activity));
        } else if (ipc && ipc.ready) {
          await ipc.setActivity(built.activity);
        }
      }
    } catch (err) {
      log(`อัปเดตสถานะไม่สำเร็จ: ${err.message}`);
    } finally {
      busy = false;
    }
  };

  const cleanupAndExit = async (code = 0) => {
    if (shuttingDown) return;
    shuttingDown = true;
    if (reconnectTimer) clearTimeout(reconnectTimer);
    if (monitorProc && !monitorProc.killed) {
      try {
        monitorProc.kill();
      } catch {
        // Ignore
      }
    }
    historyReader.cleanup();
    if (!isTestMode) {
      clearAgyPriorityOverride();
    }
    if (ipc && ipc.ready) {
      await ipc.clearActivity();
      ipc.destroy();
    }
    if (!isTestMode) {
      releaseSingleInstanceLock();
    }
    process.exit(code);
  };

  process.on('SIGINT', () => cleanupAndExit(0));
  process.on('SIGTERM', () => cleanupAndExit(0));

  log(isTestMode
    ? 'เริ่มโหมดทดสอบ (--test) ตรวจจับ Utau โดยยังไม่ส่งขึ้น Discord...'
    : 'เริ่มทำงาน Utau Discord Rich Presence...');

  const spawnAndWatchMonitor = () => {
    if (shuttingDown) return;
    monitorProc = startMonitor(config, (state) => {
      handleState(state);
    });
    monitorProc.on('exit', (code) => {
      if (!shuttingDown) {
        log(`Monitor หยุดทำงาน (code ${code}) — กำลังเริ่มใหม่ใน 3 วินาที...`);
        setTimeout(spawnAndWatchMonitor, 3000);
      }
    });
  };

  spawnAndWatchMonitor();

  if (!isTestMode) {
    connectDiscord();
  }
}

main().catch((err) => {
  log(`Fatal error: ${err.message}`);
  releaseSingleInstanceLock();
  process.exit(1);
});
