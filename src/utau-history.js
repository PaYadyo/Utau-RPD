'use strict';

const fs = require('fs');
const os = require('os');
const path = require('path');
const { DatabaseSync } = require('node:sqlite');

const CHROME_EPOCH_OFFSET_MS = 11644473600000;

class UtauHistoryReader {
  constructor(historyPath) {
    this.historyPath = historyPath || path.join(
      process.env.APPDATA || '',
      'Utau',
      'EBWebView',
      'Default',
      'History'
    );
    this.tmpDbPath = path.join(os.tmpdir(), `utau-rpc-history-${process.pid}.db`);
    this.lastMtimeMs = 0;
    this.lastSize = 0;
    this.lastReadAt = 0;
    this.lastResult = null;
  }

  readLatest() {
    if (!this.historyPath || !fs.existsSync(this.historyPath)) {
      return this.lastResult;
    }

    try {
      const stat = fs.statSync(this.historyPath);
      const now = Date.now();
      // Re-query if file changed OR at least every 2 seconds (handles Windows mtime caching)
      if (
        this.lastResult &&
        stat.mtimeMs === this.lastMtimeMs &&
        stat.size === this.lastSize &&
        now - this.lastReadAt < 2000
      ) {
        return this.lastResult;
      }

      fs.copyFileSync(this.historyPath, this.tmpDbPath);
      for (const ext of ['-wal', '-shm']) {
        const sidecar = this.historyPath + ext;
        if (fs.existsSync(sidecar)) {
          try {
            fs.copyFileSync(sidecar, this.tmpDbPath + ext);
          } catch {
            // Ignore transient sidecar copy error
          }
        }
      }

      const db = new DatabaseSync(this.tmpDbPath, { readOnly: true });
      let row = null;
      try {
        row = db.prepare(`
          SELECT u.url, u.title, (v.visit_time / 1000) - ${CHROME_EPOCH_OFFSET_MS} AS visit_ms
          FROM visits v
          JOIN urls u ON v.url = u.id
          WHERE u.url LIKE 'https://utau.link/%'
          ORDER BY v.visit_time DESC
          LIMIT 1
        `).get();
      } finally {
        db.close();
      }

      this.lastMtimeMs = stat.mtimeMs;
      this.lastSize = stat.size;
      this.lastReadAt = now;

      if (row && row.url) {
        this.lastResult = parseUtauUrl(row.url, row.title, Number(row.visit_ms) || now);
      }
    } catch {
      // Keep last known good state on transient SQLite lock/copy errors
    }

    return this.lastResult;
  }

  cleanup() {
    for (const ext of ['', '-wal', '-shm']) {
      try {
        if (fs.existsSync(this.tmpDbPath + ext)) {
          fs.unlinkSync(this.tmpDbPath + ext);
        }
      } catch {
        // Ignore
      }
    }
  }
}

function parseUtauUrl(rawUrl, pageTitle, visitMs) {
  let parsed;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return {
      url: rawUrl,
      pageTitle: pageTitle || '',
      visitMs,
      pageType: 'browse',
      mapId: null,
      selectedMapId: null,
      mods: ''
    };
  }

  const pathname = parsed.pathname || '';
  const playMatch = pathname.match(/\/(?:karaoke\/)?maps\/(\d+)\/play(?:\/|$)/i);
  if (playMatch) {
    return {
      url: rawUrl,
      pageTitle: pageTitle || '',
      visitMs,
      pageType: 'play',
      mapId: playMatch[1],
      selectedMapId: playMatch[1],
      mods: (parsed.searchParams.get('mods') || '').trim()
    };
  }

  const isRoom = /\/rooms?(?:\/|$)/i.test(pathname);
  const selectedMapId = (parsed.searchParams.get('map') || '').trim() || null;

  return {
    url: rawUrl,
    pageTitle: pageTitle || '',
    visitMs,
    pageType: isRoom ? 'room' : 'browse',
    mapId: null,
    selectedMapId,
    mods: ''
  };
}

module.exports = { UtauHistoryReader, parseUtauUrl };
