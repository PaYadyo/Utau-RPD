#![windows_subsystem = "windows"]

mod config;
mod discord_ipc;
mod history;
mod http;
mod metadata;
mod monitor;
mod updater;

use config::{
    clear_agy_override, clear_pid, config_path, load_config, log_path, now_ms, set_agy_override,
    write_log, write_pid, AppConfig,
};
use discord_ipc::DiscordIpc;
use history::{HistoryReader, PageType};
use metadata::{clean_song_title, normalize_text, MetadataCache};
use monitor::{find_utau_process, trim_working_set, MediaInfo, SmtcMonitor};
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DispatchMessageW, GetCursorPos, GetMessageW, LoadImageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, TrackPopupMenu, TranslateMessage, HICON, IMAGE_ICON, LR_DEFAULTCOLOR,
    MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    WM_APP, WM_COMMAND, WM_DESTROY, WM_ENDSESSION, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WNDCLASSW,
};

const WM_TRAYICON: u32 = WM_APP + 1;
const ID_TRAY_TITLE: usize = 1000;
const ID_TRAY_OPEN_UTAU: usize = 1001;
const ID_TRAY_EDIT_CONFIG: usize = 1002;
const ID_TRAY_VIEW_LOG: usize = 1003;
const ID_TRAY_CHECK_UPDATE: usize = 1004;
const ID_TRAY_RESTART: usize = 1005;
const ID_TRAY_EXIT: usize = 1006;

static RESTART_FLAG: AtomicBool = AtomicBool::new(false);

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn main() {
    let mut stop_only = false;
    let mut launch_utau = false;
    for arg in std::env::args().skip(1) {
        if arg.eq_ignore_ascii_case("--stop") {
            stop_only = true;
        } else if arg.eq_ignore_ascii_case("--launch-utau") {
            launch_utau = true;
        }
    }

    if stop_only {
        stop_existing_instances();
        return;
    }

    if launch_utau {
        let cfg = load_config();
        try_launch_utau(&cfg.utau_exe_path);
    }

    // Single-instance Win32 mutex
    let mutex_name = to_wide("Local\\UtauDiscordRPC_Native_Mutex_v2");
    let mutex_handle = unsafe { CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) };
    if let Ok(h) = mutex_handle {
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(h);
            }
            return;
        }
    }

    write_pid();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop_flag);

    // Tiny 256 KB stack worker thread to minimize RAM footprint
    let worker = std::thread::Builder::new()
        .name("utau-rpc-worker".to_string())
        .stack_size(256 * 1024)
        .spawn(move || {
            run_rpc_loop(worker_stop);
        })
        .ok();

    run_tray_window();

    stop_flag.store(true, Ordering::SeqCst);
    if let Some(handle) = worker {
        let _ = handle.join();
    }
    clear_agy_override();
    clear_pid();
}

fn stop_existing_instances() {
    let self_pid = std::process::id();
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    if name.eq_ignore_ascii_case("UtauDiscordRPC.exe")
                        && entry.th32ProcessID != self_pid
                    {
                        if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, entry.th32ProcessID) {
                            let _ = TerminateProcess(h, 0);
                            let _ = CloseHandle(h);
                        }
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }
    clear_agy_override();
    let _ = std::fs::remove_file(config::pid_path());
}

fn try_launch_utau(exe_path: &str) {
    if find_utau_process("pake-utau").is_some() {
        return;
    }
    if std::path::Path::new(exe_path).exists() {
        shell_open(exe_path, None);
    }
}

fn shell_open(target: &str, args: Option<&str>) {
    let w_open = to_wide("open");
    let w_target = to_wide(target);
    let w_args = args.map(to_wide);
    unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(w_open.as_ptr()),
            PCWSTR(w_target.as_ptr()),
            w_args
                .as_ref()
                .map(|v| PCWSTR(v.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn run_tray_window() {
    unsafe {
        let h_inst = GetModuleHandleW(None).unwrap_or_default();
        let class_name = to_wide("UtauDiscordRPCTrayClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: h_inst.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(class_name.as_ptr()),
            Default::default(),
            0,
            0,
            0,
            0,
            HWND::default(),
            None,
            h_inst,
            None,
        )
        .unwrap_or_default();

        // Load embedded Utau icon (resource ID 1 from build.rs winresource)
        let icon_handle = LoadImageW(
            h_inst,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            16,
            16,
            LR_DEFAULTCOLOR,
        )
        .ok()
        .map(|h| HICON(h.0))
        .unwrap_or_default();

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: icon_handle,
            ..Default::default()
        };

        let tip: Vec<u16> = "Utau Discord Rich Presence".encode_utf16().collect();
        let copy_len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        // Trim initial Win32 startup working set
        trim_working_set();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        if !icon_handle.is_invalid() {
            let _ = DestroyIcon(icon_handle);
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP {
                show_tray_menu(hwnd);
            } else if event == WM_LBUTTONDBLCLK {
                let cfg = load_config();
                try_launch_utau(&cfg.utau_exe_path);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            match id {
                ID_TRAY_OPEN_UTAU => {
                    let cfg = load_config();
                    try_launch_utau(&cfg.utau_exe_path);
                }
                ID_TRAY_EDIT_CONFIG => {
                    let _ = load_config();
                    if let Some(p) = config_path().to_str() {
                        shell_open("notepad.exe", Some(&format!("\"{p}\"")));
                    }
                }
                ID_TRAY_VIEW_LOG => {
                    if let Some(p) = log_path().to_str() {
                        shell_open("notepad.exe", Some(&format!("\"{p}\"")));
                    }
                }
                ID_TRAY_CHECK_UPDATE => {
                    let cfg = load_config();
                    updater::check_for_updates_async(cfg, true);
                }
                ID_TRAY_RESTART => {
                    RESTART_FLAG.store(true, Ordering::SeqCst);
                }
                ID_TRAY_EXIT => {
                    PostQuitMessage(0);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_ENDSESSION | WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let add = |flags, id, text: &str| {
        let w = to_wide(text);
        let _ = AppendMenuW(menu, flags, id, PCWSTR(w.as_ptr()));
    };

    add(
        MF_STRING | MF_GRAYED,
        ID_TRAY_TITLE,
        &format!("Utau Discord RPC v{} (Native)", updater::CURRENT_VERSION),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    add(MF_STRING, ID_TRAY_OPEN_UTAU, "Open Utau");
    add(MF_STRING, ID_TRAY_EDIT_CONFIG, "Edit Config (config.json)");
    add(MF_STRING, ID_TRAY_VIEW_LOG, "View Log (utau-rpc.log)");
    add(MF_STRING, ID_TRAY_CHECK_UPDATE, "Check for Updates");
    add(MF_STRING, ID_TRAY_RESTART, "Restart RPC");
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    add(MF_STRING, ID_TRAY_EXIT, "Exit");

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, None);
    let _ = DestroyMenu(menu);
}

fn format_discord_text(text: &str, fallback: &str) -> String {
    let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s = if clean.is_empty() {
        fallback.to_string()
    } else {
        clean
    };
    if s.chars().count() == 1 {
        s = format!("♪ {s}");
    }
    if s.chars().count() > 128 {
        let truncated: String = s.chars().take(127).collect();
        s = format!("{truncated}…");
    }
    s
}

fn format_duration(sec: f64) -> String {
    if !sec.is_finite() || sec <= 0.0 {
        return "0:00".to_string();
    }
    let total = sec as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

fn is_smtc_browsing_placeholder(media: &MediaInfo) -> bool {
    let lower = media.title.trim().to_ascii_lowercase();
    if lower.is_empty()
        || lower.starts_with("k-stage")
        || lower.starts_with("utau.link")
        || lower == "utau"
    {
        return true;
    }
    if media.status == "Paused" && media.artist.is_empty() && media.duration_sec <= 0.0 {
        return true;
    }
    false
}

fn smtc_matches_title(media: &MediaInfo, song_title: &str) -> bool {
    let a = normalize_text(&clean_song_title(&media.title));
    let b = normalize_text(&clean_song_title(song_title));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || (a.chars().count() >= 4 && b.chars().count() >= 4 && (a.contains(&b) || b.contains(&a)))
}

fn build_buttons(cfg: &AppConfig, custom_url: Option<&str>, custom_label: &str) -> Option<Value> {
    if !cfg.show_buttons {
        return None;
    }
    if let Some(url) = custom_url {
        if url.starts_with("https://") || url.starts_with("http://") {
            let lbl: String = custom_label.chars().take(32).collect();
            return Some(json!([{ "label": lbl, "url": url }]));
        }
    }
    let list: Vec<Value> = cfg
        .buttons
        .iter()
        .filter(|b| !b.label.is_empty() && (b.url.starts_with("https://") || b.url.starts_with("http://")))
        .take(2)
        .map(|b| {
            let lbl: String = b.label.chars().take(32).collect();
            json!({ "label": lbl, "url": b.url })
        })
        .collect();
    if list.is_empty() {
        None
    } else {
        Some(Value::Array(list))
    }
}

struct BuiltActivity {
    payload: Value,
    signature: String,
    summary: String,
}

#[allow(clippy::too_many_arguments)]
fn build_song_activity(
    raw_title: &str,
    artist_raw: &str,
    is_playing: bool,
    position_sec: Option<f64>,
    duration_sec: f64,
    last_updated_ms: i64,
    play_start_ms: i64,
    primary_image: Option<&str>,
    fallback_image: Option<&str>,
    song_url: Option<&str>,
    cfg: &AppConfig,
    meta: &mut MetadataCache,
) -> BuiltActivity {
    let title = format_discord_text(&format!("{}{}", cfg.singing_prefix, raw_title), "Singing");
    let safe_artist = if artist_raw.trim().is_empty() {
        "Utau (utau.link)"
    } else {
        artist_raw.trim()
    };

    // Only call external cover-art APIs if we don't already have Utau's direct thumbnail or duration
    let need_external = cfg.fetch_cover_art && (primary_image.is_none() || duration_sec <= 0.0);
    let track_info = if need_external {
        meta.lookup_track_info(raw_title, artist_raw)
    } else {
        Default::default()
    };

    let effective_dur = if duration_sec > 0.0 {
        duration_sec
    } else {
        track_info.duration_sec as f64
    };

    let large_image = primary_image
        .or(track_info.cover_url.as_deref())
        .or(fallback_image)
        .unwrap_or_else(|| {
            if cfg.default_large_image.is_empty() {
                "https://utau.link/karaoke/icon.png"
            } else {
                &cfg.default_large_image
            }
        })
        .to_string();

    let small_icon = if !cfg.idle_large_image.is_empty() {
        cfg.idle_large_image.as_str()
    } else {
        "https://utau.link/karaoke/icon.png"
    };

    let time_suffix = if !is_playing && effective_dur > 0.0 && position_sec.unwrap_or(0.0) > 0.0 {
        format!(
            " ({} / {})",
            format_duration(position_sec.unwrap_or(0.0)),
            format_duration(effective_dur)
        )
    } else {
        String::new()
    };

    let state_text = if is_playing {
        format_discord_text(safe_artist, "Utau")
    } else {
        format_discord_text(
            &format!("{} • {}{}", cfg.paused_prefix, safe_artist, time_suffix),
            "Paused",
        )
    };

    let now = now_ms();
    let mut start_sec: Option<i64> = None;
    let mut end_sec: Option<i64> = None;

    if is_playing {
        if let Some(pos) = position_sec {
            if effective_dur > 0.0 {
                let updated = if last_updated_ms > 0 { last_updated_ms } else { now };
                let elapsed = ((now - updated) as f64 / 1000.0).max(0.0);
                let cur_pos = (pos + elapsed).clamp(0.0, effective_dur);
                let s = (now - (cur_pos * 1000.0) as i64) / 1000;
                start_sec = Some(s);
                end_sec = Some(s + effective_dur.round() as i64);
            } else {
                start_sec = Some((if play_start_ms > 0 { play_start_ms } else { now }) / 1000);
            }
        } else if play_start_ms > 0 && effective_dur > 0.0 {
            let s = play_start_ms / 1000;
            let e = s + effective_dur.round() as i64;
            start_sec = Some(s);
            if now / 1000 < e {
                end_sec = Some(e);
            }
        } else {
            start_sec = Some((if play_start_ms > 0 { play_start_ms } else { now }) / 1000);
        }
    }

    let song_profile_text = if !artist_raw.trim().is_empty() {
        format!("{raw_title} — {safe_artist}")
    } else {
        format!("{raw_title} • Utau (utau.link)")
    };

    let mut assets = json!({
        "large_image": large_image,
        "large_text": format_discord_text(&song_profile_text, "Utau")
    });
    if large_image != small_icon {
        assets["small_image"] = json!(small_icon);
        assets["small_text"] = json!(format_discord_text(&cfg.large_image_text, "Utau"));
    }

    let mut activity = json!({
        "type": cfg.activity_type_num(),
        "details": title,
        "state": state_text,
        "assets": assets,
        "instance": false
    });

    if let Some(s) = start_sec {
        if let Some(e) = end_sec {
            activity["timestamps"] = json!({ "start": s, "end": e });
        } else {
            activity["timestamps"] = json!({ "start": s });
        }
    }

    if let Some(btns) = build_buttons(cfg, song_url, "ร้องเพลงนี้บน utau.link") {
        activity["buttons"] = btns;
    }

    let start_bucket = start_sec.map(|s| s / 3);
    let end_bucket = end_sec.map(|e| e / 3);
    let signature = format!(
        "{}|{}|{}|{}|{:?}|{:?}|{:?}",
        if is_playing { "play" } else { "pause" },
        title,
        state_text,
        large_image,
        song_url,
        start_bucket,
        end_bucket
    );

    let disp_pos = position_sec.unwrap_or_else(|| {
        if play_start_ms > 0 {
            ((now - play_start_ms) as f64 / 1000.0).max(0.0)
        } else {
            0.0
        }
    });

    let summary = format!(
        "{} {} — {} ({} / {})",
        if is_playing { "▶" } else { "⏸" },
        title,
        safe_artist,
        format_duration(disp_pos),
        format_duration(effective_dur)
    );

    BuiltActivity {
        payload: activity,
        signature,
        summary,
    }
}

fn build_workspace_activity(
    details_raw: &str,
    state_raw: &str,
    start_ms: i64,
    large_image: &str,
    large_text: &str,
    song_url: Option<&str>,
    button_label: &str,
    cfg: &AppConfig,
    emoji: &str,
) -> BuiltActivity {
    let details = format_discord_text(details_raw, "Utau");
    let state = format_discord_text(state_raw, "utau.link");
    let start_sec = start_ms / 1000;
    let small_icon = if !cfg.idle_large_image.is_empty() {
        cfg.idle_large_image.as_str()
    } else {
        "https://utau.link/karaoke/icon.png"
    };

    let mut assets = json!({
        "large_image": large_image,
        "large_text": format_discord_text(large_text, "Utau")
    });
    if large_image != small_icon {
        assets["small_image"] = json!(small_icon);
        assets["small_text"] = json!(format_discord_text(&cfg.large_image_text, "Utau"));
    }

    let mut activity = json!({
        "type": cfg.activity_type_num(),
        "details": details,
        "state": state,
        "timestamps": { "start": start_sec },
        "assets": assets,
        "instance": false
    });

    if let Some(btns) = build_buttons(cfg, song_url, button_label) {
        activity["buttons"] = btns;
    }

    let signature = format!("ws|{}|{}|{}|{}|{:?}", details, state, large_image, start_sec, song_url);
    let summary = format!("{} {} | {}", emoji, details, state);

    BuiltActivity {
        payload: activity,
        signature,
        summary,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_multiplayer_room_activity(
    room_id: &str,
    room_info: Option<&metadata::MultiplayerRoomInfo>,
    media: Option<&MediaInfo>,
    visit_ms: i64,
    cfg: &AppConfig,
    meta: &mut MetadataCache,
) -> BuiltActivity {
    let icon = if !cfg.idle_large_image.is_empty() {
        cfg.idle_large_image.as_str()
    } else {
        "https://utau.link/karaoke/icon.png"
    };
    let room_url = format!("https://utau.link/karaoke/multiplayer/rooms/{room_id}");

    let (room_name, has_password, player_count, max_slots, status, map_title, map_artist, map_bg_url) =
        if let Some(rm) = room_info {
            (
                rm.name.clone(),
                rm.has_password,
                rm.player_count,
                rm.max_slots,
                rm.status.clone(),
                rm.map_title.clone(),
                rm.map_artist.clone(),
                rm.map_bg_url.clone(),
            )
        } else {
            (
                "Multiplayer Room".to_string(),
                false,
                1,
                None,
                "open".to_string(),
                None,
                None,
                None,
            )
        };

    let smtc_song = media
        .filter(|m| !is_smtc_browsing_placeholder(m) && (m.status == "Playing" || m.status == "Paused"));
    let is_singing = status.eq_ignore_ascii_case("playing")
        || smtc_song.is_some_and(|m| m.status == "Playing");

    let song_title = map_title.clone().or_else(|| {
        smtc_song.map(|m| {
            let t = clean_song_title(&m.title);
            if t.is_empty() { m.title.clone() } else { t }
        })
    });
    let song_artist = map_artist.clone().or_else(|| {
        smtc_song
            .map(|m| m.artist.clone())
            .filter(|a| !a.is_empty())
    });

    let players_label = match max_slots {
        Some(max) => format!("{player_count}/{max} players"),
        None => {
            if player_count == 1 {
                "1 player".to_string()
            } else {
                format!("{player_count} players")
            }
        }
    };

    let lock_prefix = if has_password { "🔒 Password • " } else { "" };

    let details_raw = if is_singing {
        if let Some(t) = &song_title {
            format!("{}{}", cfg.singing_prefix, t)
        } else {
            format!("Multiplayer: {room_name}")
        }
    } else {
        format!("Multiplayer: {room_name}")
    };

    let state_raw = if is_singing {
        if let Some(art) = &song_artist {
            format!("{lock_prefix}{players_label} • {art}")
        } else {
            format!("{lock_prefix}{players_label} • {room_name}")
        }
    } else if let Some(t) = &song_title {
        format!("{lock_prefix}{players_label} • {t}")
    } else {
        format!("{lock_prefix}Multiplayer • {players_label}")
    };

    let details = format_discord_text(&details_raw, "Multiplayer");
    let state = format_discord_text(&state_raw, "Multiplayer");

    let track_info = if map_bg_url.is_none() && cfg.fetch_cover_art {
        if let Some(t) = &song_title {
            meta.lookup_track_info(t, song_artist.as_deref().unwrap_or(""))
        } else {
            Default::default()
        }
    } else {
        Default::default()
    };

    let large_image = map_bg_url
        .as_deref()
        .or(track_info.cover_url.as_deref())
        .unwrap_or(icon);
    let large_text_raw = if let Some(t) = &song_title {
        if let Some(art) = &song_artist {
            format!("{room_name} | {t} — {art}")
        } else {
            format!("{room_name} | {t}")
        }
    } else {
        format!("{room_name} • Utau Multiplayer")
    };

    let mut assets = json!({
        "large_image": large_image,
        "large_text": format_discord_text(&large_text_raw, "Utau Multiplayer")
    });
    if large_image != icon {
        assets["small_image"] = json!(icon);
        assets["small_text"] = json!(format_discord_text(&cfg.large_image_text, "Utau"));
    }

    let now = now_ms();
    let mut start_sec = visit_ms / 1000;
    let mut end_sec: Option<i64> = None;
    if is_singing {
        if let Some(m) = smtc_song {
            if m.status == "Playing" && m.duration_sec > 0.0 {
                let updated = if m.last_updated_ms > 0 { m.last_updated_ms } else { now };
                let elapsed = ((now - updated) as f64 / 1000.0).max(0.0);
                let cur_pos = (m.position_sec + elapsed).clamp(0.0, m.duration_sec);
                start_sec = (now - (cur_pos * 1000.0) as i64) / 1000;
                end_sec = Some(start_sec + m.duration_sec.round() as i64);
            }
        }
    }

    let mut activity = json!({
        "type": cfg.activity_type_num(),
        "details": details,
        "state": state,
        "assets": assets,
        "instance": false
    });

    if let Some(e) = end_sec {
        activity["timestamps"] = json!({ "start": start_sec, "end": e });
    } else {
        activity["timestamps"] = json!({ "start": start_sec });
    }

    if let Some(max) = max_slots {
        activity["party"] = json!({
            "id": format!("utau-room-{room_id}"),
            "size": [player_count.max(1), max.max(player_count.max(1))]
        });
    }

    let show_join = cfg.show_buttons && !(has_password && cfg.hide_join_button_for_password_rooms);
    if show_join {
        let join_label = if has_password {
            "Join Room (🔒 Password)"
        } else {
            "Join Room"
        };
        activity["buttons"] = json!([{
            "label": join_label,
            "url": room_url
        }]);
    }

    let start_bucket = start_sec / 3;
    let end_bucket = end_sec.map(|e| e / 3);
    let signature = format!(
        "mp|{}|{}|{}|{}|{}|{}|{:?}|{}|{:?}",
        room_id, details, state, large_image, has_password, player_count, max_slots, start_bucket, end_bucket
    );
    let summary = format!(
        "👥 {} | {} ({})",
        details,
        state,
        if has_password { "Locked" } else { "Public" }
    );

    BuiltActivity {
        payload: activity,
        signature,
        summary,
    }
}

fn build_idle_activity(proc_start_ms: i64, cfg: &AppConfig) -> BuiltActivity {
    let details = format_discord_text(&cfg.idle_details, "กำลังเลือกเพลง");
    let state = format_discord_text(&cfg.idle_state, "K-STAGE • utau.link");
    let start_sec = proc_start_ms / 1000;
    let icon = if !cfg.idle_large_image.is_empty() {
        cfg.idle_large_image.as_str()
    } else {
        "https://utau.link/karaoke/icon.png"
    };

    let mut activity = json!({
        "type": cfg.activity_type_num(),
        "details": details,
        "state": state,
        "timestamps": { "start": start_sec },
        "assets": {
            "large_image": icon,
            "large_text": format_discord_text(&cfg.large_image_text, "Utau")
        },
        "instance": false
    });

    if let Some(btns) = build_buttons(cfg, None, "") {
        activity["buttons"] = btns;
    }

    let signature = format!("idle|{}|{}|{}|{}", details, state, icon, start_sec);
    let summary = format!("🎤 Idle: {} | {}", details, state);

    BuiltActivity {
        payload: activity,
        signature,
        summary,
    }
}

fn run_rpc_loop(stop_flag: Arc<AtomicBool>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut cfg = load_config();
    write_log(&format!(
        "เริ่มทำงาน Utau Discord Rich Presence v{} (Native Ultra-Low-RAM)...",
        updater::CURRENT_VERSION
    ));

    let mut ipc = DiscordIpc::new(cfg.client_id.clone());
    let mut smtc = SmtcMonitor::new();
    let mut history_reader = HistoryReader::new();
    let mut meta = MetadataCache::new();

    let mut last_signature = String::new();
    let mut last_connect_attempt = 0i64;
    let mut last_override_touch = 0i64;
    let startup_ms = now_ms();
    let mut last_update_check_ms = 0i64;
    let mut was_running = false;
    let mut tick_count = 0u64;

    while !stop_flag.load(Ordering::Relaxed) {
        let loop_now = now_ms();
        // Auto-check GitHub Releases 15s after startup, then every 6 hours
        if cfg.auto_check_updates
            && ((last_update_check_ms == 0 && loop_now - startup_ms >= 15_000)
                || (last_update_check_ms > 0 && loop_now - last_update_check_ms >= 6 * 3600 * 1000))
        {
            last_update_check_ms = loop_now;
            updater::check_for_updates_async(cfg.clone(), false);
        }
        if RESTART_FLAG.swap(false, Ordering::SeqCst) {
            write_log("รีโหลดการตั้งค่าและเชื่อมต่อ Discord ใหม่...");
            ipc.clear_activity();
            ipc.disconnect();
            cfg = load_config();
            ipc = DiscordIpc::new(cfg.client_id.clone());
            last_signature.clear();
            last_connect_attempt = 0;
        }

        let proc_info = find_utau_process(&cfg.process_name);

        let Some(proc_info) = proc_info else {
            if was_running || last_signature != "NOT_RUNNING" {
                was_running = false;
                last_signature = "NOT_RUNNING".to_string();
                set_agy_override(false, cfg.prioritize_over_agy);
                ipc.clear_activity();
                ipc.disconnect();
                smtc.release();
                write_log("Utau (pake-utau.exe) ไม่ได้เปิด — พักโหมดประหยัด RAM");
                trim_working_set();
            }
            sleep_interruptible(&stop_flag, 3000);
            continue;
        };

        was_running = true;
        let now = now_ms();

        // Keep Agy RPC priority override fresh every 5 seconds while Utau is open
        if cfg.prioritize_over_agy && now - last_override_touch >= 5000 {
            set_agy_override(true, true);
            last_override_touch = now;
        }

        // Connect to Discord IPC lazily (only when Utau is actually open!)
        if !ipc.is_connected() {
            if now - last_connect_attempt >= 5000 {
                last_connect_attempt = now;
                match ipc.connect() {
                    Ok(user) => {
                        write_log(&format!("เชื่อมต่อ Discord สำเร็จในชื่อ {user}"));
                        last_signature.clear();
                    }
                    Err(e) => {
                        write_log(&format!("รอเชื่อมต่อ Discord... ({e})"));
                    }
                }
            }
        }

        let media = smtc.read_utau_media();
        let hist = history_reader.read_latest();

        // Record duration from SMTC previews
        if let Some(m) = &media {
            if !is_smtc_browsing_placeholder(m) && m.duration_sec > 10.0 {
                meta.record_duration(
                    hist.as_ref().and_then(|h| h.selected_map_id.as_deref()),
                    &clean_song_title(&m.title),
                    m.duration_sec.round() as u32,
                );
            }
        }

        let hist_current = hist
            .as_ref()
            .is_some_and(|h| h.visit_ms >= proc_info.start_ms - 15_000);

        let built = if hist_current
            && hist.as_ref().is_some_and(|h| h.page_type == PageType::MultiplayerRoom && h.room_id.is_some())
        {
            let h = hist.as_ref().unwrap();
            let room_id = h.room_id.as_deref().unwrap();
            let room_info = meta.fetch_multiplayer_room(room_id);
            build_multiplayer_room_activity(
                room_id,
                room_info.as_ref(),
                media.as_ref(),
                h.visit_ms,
                &cfg,
                &mut meta,
            )
        } else if hist_current
            && hist.as_ref().is_some_and(|h| h.page_type == PageType::MultiplayerLobby)
        {
            let h = hist.as_ref().unwrap();
            let icon = if !cfg.idle_large_image.is_empty() {
                cfg.idle_large_image.as_str()
            } else {
                "https://utau.link/karaoke/icon.png"
            };
            let details = if h.tab.as_deref() == Some("create") {
                "Creating Multiplayer Room"
            } else {
                "Multiplayer Lounge"
            };
            build_workspace_activity(
                details,
                "Browsing rooms • utau.link",
                h.visit_ms,
                icon,
                &cfg.large_image_text,
                Some("https://utau.link/karaoke/multiplayer"),
                "Open Multiplayer",
                &cfg,
                "👥",
            )
        } else if hist_current
            && hist.as_ref().is_some_and(|h| h.page_type == PageType::Mapping)
        {
            let h = hist.as_ref().unwrap();
            let icon = if !cfg.idle_large_image.is_empty() {
                cfg.idle_large_image.as_str()
            } else {
                "https://utau.link/karaoke/icon.png"
            };
            if let Some(map_id) = h.map_id.as_deref() {
                let map_info = meta.fetch_map_info(map_id);
                let song_title = map_info
                    .as_ref()
                    .map(|mi| mi.title.clone())
                    .unwrap_or_else(|| format!("Map #{map_id}"));
                let artist = map_info
                    .as_ref()
                    .map(|mi| mi.artist.clone())
                    .unwrap_or_else(|| "Map Editor • utau.link".to_string());
                let utau_thumb = map_info.as_ref().and_then(|mi| mi.cover_url.as_deref());
                let track = if utau_thumb.is_none() && cfg.fetch_cover_art && map_info.is_some() {
                    meta.lookup_track_info(&song_title, &artist)
                } else {
                    Default::default()
                };
                let large_img = utau_thumb
                    .or(track.cover_url.as_deref())
                    .or_else(|| map_info.as_ref().and_then(|mi| mi.og_image.as_deref()))
                    .unwrap_or(icon);
                let map_url = map_info.as_ref().map(|mi| mi.map_url.as_str());
                let details = format!("{}{}", cfg.mapping_prefix, song_title);
                let state_str = format!("Map Editor • {artist}");
                let large_txt = format!("{song_title} — {artist}");
                build_workspace_activity(
                    &details,
                    &state_str,
                    h.visit_ms,
                    large_img,
                    &large_txt,
                    map_url,
                    "ดูแมพบน utau.link",
                    &cfg,
                    "🛠️",
                )
            } else {
                let state_str = match h.tab.as_deref() {
                    Some("shared") => "Shared Maps • utau.link".to_string(),
                    _ => cfg.mapping_idle_state.clone(),
                };
                build_workspace_activity(
                    &cfg.mapping_idle_details,
                    &state_str,
                    h.visit_ms,
                    icon,
                    &cfg.large_image_text,
                    None,
                    "",
                    &cfg,
                    "🛠️",
                )
            }
        } else if hist_current
            && hist.as_ref().is_some_and(|h| h.page_type == PageType::StudioEditor)
        {
            let h = hist.as_ref().unwrap();
            let icon = if !cfg.idle_large_image.is_empty() {
                cfg.idle_large_image.as_str()
            } else {
                "https://utau.link/karaoke/icon.png"
            };
            if let Some(map_id) = h.map_id.as_deref() {
                let map_info = meta.fetch_map_info(map_id);
                let song_title = map_info
                    .as_ref()
                    .map(|mi| mi.title.clone())
                    .unwrap_or_else(|| format!("Project #{map_id}"));
                let artist = map_info
                    .as_ref()
                    .map(|mi| mi.artist.clone())
                    .unwrap_or_else(|| "K-STAGE Studio".to_string());
                let utau_thumb = map_info.as_ref().and_then(|mi| mi.cover_url.as_deref());
                let track = if utau_thumb.is_none() && cfg.fetch_cover_art && map_info.is_some() {
                    meta.lookup_track_info(&song_title, &artist)
                } else {
                    Default::default()
                };
                let large_img = utau_thumb
                    .or(track.cover_url.as_deref())
                    .or_else(|| map_info.as_ref().and_then(|mi| mi.og_image.as_deref()))
                    .unwrap_or(icon);
                let map_url = map_info.as_ref().map(|mi| mi.map_url.as_str());
                let details = format!("{}{}", cfg.studio_prefix, song_title);
                let state_str = format!("Recording & Mixing • {artist}");
                let large_txt = format!("Studio: {song_title} — {artist}");
                build_workspace_activity(
                    &details,
                    &state_str,
                    h.visit_ms,
                    large_img,
                    &large_txt,
                    map_url,
                    "ดูเพลงบน utau.link",
                    &cfg,
                    "🎙️",
                )
            } else {
                build_workspace_activity(
                    &cfg.studio_idle_details,
                    &cfg.studio_idle_state,
                    h.visit_ms,
                    icon,
                    &cfg.large_image_text,
                    None,
                    "",
                    &cfg,
                    "🎙️",
                )
            }
        } else if hist_current
            && hist.as_ref().is_some_and(|h| h.page_type == PageType::Studio)
        {
            let h = hist.as_ref().unwrap();
            let icon = if !cfg.idle_large_image.is_empty() {
                cfg.idle_large_image.as_str()
            } else {
                "https://utau.link/karaoke/icon.png"
            };
            if let Some(song_id) = h.map_id.as_deref() {
                let map_info = meta.fetch_map_info(song_id);
                let song_title = map_info
                    .as_ref()
                    .map(|mi| mi.title.clone())
                    .unwrap_or_else(|| format!("Song #{song_id}"));
                let artist = map_info
                    .as_ref()
                    .map(|mi| mi.artist.clone())
                    .unwrap_or_else(|| "K-STAGE Studio".to_string());
                let utau_thumb = map_info.as_ref().and_then(|mi| mi.cover_url.as_deref());
                let track = if utau_thumb.is_none() && cfg.fetch_cover_art {
                    meta.lookup_track_info(&song_title, &artist)
                } else {
                    Default::default()
                };
                let large_img = utau_thumb
                    .or(track.cover_url.as_deref())
                    .or_else(|| map_info.as_ref().and_then(|mi| mi.og_image.as_deref()))
                    .unwrap_or(icon);
                let details = format!("{}{}", cfg.studio_prefix, song_title);
                let state_str = format!("Studio • {artist}");
                build_workspace_activity(
                    &details,
                    &state_str,
                    h.visit_ms,
                    large_img,
                    &format!("{song_title} — {artist}"),
                    map_info.as_ref().map(|mi| mi.map_url.as_str()),
                    "ดูเพลงบน utau.link",
                    &cfg,
                    "🎙️",
                )
            } else if let Some(m) = media
                .as_ref()
                .filter(|m| !is_smtc_browsing_placeholder(m) && m.status == "Playing")
            {
                let raw_title = clean_song_title(&m.title);
                let song_title = if raw_title.is_empty() {
                    m.title.as_str()
                } else {
                    raw_title.as_str()
                };
                let artist = if m.artist.is_empty() {
                    "K-STAGE Studio"
                } else {
                    m.artist.as_str()
                };
                let track = if cfg.fetch_cover_art {
                    meta.lookup_track_info(song_title, artist)
                } else {
                    Default::default()
                };
                let large_img = track.cover_url.as_deref().unwrap_or(icon);
                let details = format!("{}{}", cfg.studio_prefix, song_title);
                let state_str = format!("Studio • {artist}");
                build_workspace_activity(
                    &details,
                    &state_str,
                    h.visit_ms,
                    large_img,
                    &format!("{song_title} — {artist}"),
                    None,
                    "",
                    &cfg,
                    "🎙️",
                )
            } else {
                let state_str = match h.tab.as_deref() {
                    Some("covers") => "Covers • utau.link".to_string(),
                    Some(other) if !other.is_empty() => format!("{other} • utau.link"),
                    _ => cfg.studio_idle_state.clone(),
                };
                build_workspace_activity(
                    &cfg.studio_idle_details,
                    &state_str,
                    h.visit_ms,
                    icon,
                    &cfg.large_image_text,
                    None,
                    "",
                    &cfg,
                    "🎙️",
                )
            }
        } else if hist_current
            && hist.as_ref().is_some_and(|h| h.page_type == PageType::Play && h.map_id.is_some())
        {
            let h = hist.as_ref().unwrap();
            let map_id = h.map_id.as_deref().unwrap();
            let map_info = meta.fetch_map_info(map_id);

            let raw_title = map_info
                .as_ref()
                .map(|mi| mi.title.clone())
                .filter(|t| !t.is_empty())
                .or_else(|| {
                    let t = clean_song_title(&h.page_title);
                    if t.is_empty() { None } else { Some(t) }
                })
                .or_else(|| {
                    media
                        .as_ref()
                        .filter(|m| !is_smtc_browsing_placeholder(m))
                        .map(|m| clean_song_title(&m.title))
                })
                .unwrap_or_else(|| format!("Map #{map_id}"));

            let artist_raw = map_info
                .as_ref()
                .map(|mi| mi.artist.clone())
                .filter(|a| !a.is_empty() && a != "Utau (utau.link)")
                .or_else(|| {
                    media
                        .as_ref()
                        .filter(|m| !is_smtc_browsing_placeholder(m) && smtc_matches_title(m, &raw_title))
                        .map(|m| m.artist.clone())
                        .filter(|a| !a.is_empty())
                })
                .or_else(|| map_info.as_ref().map(|mi| mi.artist.clone()))
                .unwrap_or_else(|| "Utau (utau.link)".to_string());

            let smtc_matches = media.as_ref().filter(|m| {
                !is_smtc_browsing_placeholder(m)
                    && (m.status == "Playing" || m.status == "Paused")
                    && smtc_matches_title(m, &raw_title)
            });

            let primary_img = map_info.as_ref().and_then(|mi| mi.cover_url.as_deref());
            let fallback_img = map_info.as_ref().and_then(|mi| mi.og_image.as_deref());
            let song_url = map_info
                .as_ref()
                .map(|mi| mi.map_url.clone())
                .unwrap_or_else(|| format!("https://utau.link/maps/{map_id}"));
            let api_dur = map_info.as_ref().map(|mi| mi.duration_sec as f64).unwrap_or(0.0);

            if let Some(m) = smtc_matches.filter(|m| m.duration_sec > 0.0) {
                build_song_activity(
                    &raw_title,
                    &artist_raw,
                    m.status == "Playing",
                    Some(m.position_sec),
                    m.duration_sec,
                    m.last_updated_ms,
                    h.visit_ms,
                    primary_img,
                    fallback_img,
                    Some(&song_url),
                    &cfg,
                    &mut meta,
                )
            } else {
                let cached_dur = if api_dur > 0.0 {
                    api_dur
                } else {
                    meta.get_cached_duration(Some(map_id), &raw_title) as f64
                };
                build_song_activity(
                    &raw_title,
                    &artist_raw,
                    true,
                    None,
                    cached_dur,
                    0,
                    h.visit_ms,
                    primary_img,
                    fallback_img,
                    Some(&song_url),
                    &cfg,
                    &mut meta,
                )
            }
        } else if !(hist_current && hist.as_ref().is_some_and(|h| h.page_type == PageType::Browse))
            && media.as_ref().is_some_and(|m| {
                !is_smtc_browsing_placeholder(m) && (m.status == "Playing" || m.status == "Paused")
            })
        {
            let m = media.as_ref().unwrap();
            let raw_title = clean_song_title(&m.title);
            build_song_activity(
                if raw_title.is_empty() { &m.title } else { &raw_title },
                &m.artist,
                m.status == "Playing",
                Some(m.position_sec),
                m.duration_sec,
                m.last_updated_ms,
                proc_info.start_ms,
                None,
                None,
                None,
                &cfg,
                &mut meta,
            )
        } else {
            build_idle_activity(proc_info.start_ms, &cfg)
        };

        if built.signature != last_signature {
            if ipc.is_connected() {
                match ipc.set_activity(Some(built.payload)) {
                    Ok(()) => {
                        last_signature = built.signature;
                        write_log(&built.summary);
                    }
                    Err(e) => {
                        write_log(&format!("อัปเดตสถานะไม่สำเร็จ ({e}) — จะเชื่อมต่อใหม่"));
                        ipc.disconnect();
                        last_signature.clear();
                    }
                }
            }
        }

        // Periodically trim unused pages to keep RAM ultra-low (~3-6 MB)
        tick_count += 1;
        if tick_count % 20 == 0 {
            trim_working_set();
        }

        let poll_ms = cfg.poll_interval_ms.clamp(800, 5000);
        sleep_interruptible(&stop_flag, poll_ms);
    }

    ipc.clear_activity();
    ipc.disconnect();
    set_agy_override(false, cfg.prioritize_over_agy);
    history_reader.cleanup();

    unsafe {
        CoUninitialize();
    }
}

fn sleep_interruptible(stop: &AtomicBool, total_ms: u64) {
    let mut slept = 0u64;
    while slept < total_ms && !stop.load(Ordering::Relaxed) && !RESTART_FLAG.load(Ordering::Relaxed)
    {
        let step = (total_ms - slept).min(200);
        std::thread::sleep(Duration::from_millis(step));
        slept += step;
    }
}
