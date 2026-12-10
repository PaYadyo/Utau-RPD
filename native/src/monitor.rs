use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
    TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

const FILETIME_UNIX_EPOCH_DIFF_100NS: i64 = 116_444_736_000_000_000;

#[derive(Debug, Clone)]
pub struct ProcessInfo {
    pub start_ms: i64,
}

#[derive(Debug, Clone)]
pub struct MediaInfo {
    pub status: String,
    pub title: String,
    pub artist: String,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub last_updated_ms: i64,
}

pub fn trim_working_set() {
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

pub fn find_utau_process(process_name: &str) -> Option<ProcessInfo> {
    let target = if process_name.to_ascii_lowercase().ends_with(".exe") {
        process_name.to_ascii_lowercase()
    } else {
        format!("{}.exe", process_name.to_ascii_lowercase())
    };

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        let mut best: Option<ProcessInfo> = None;

        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
                if name == target {
                    let start_ms = get_process_start_ms(entry.th32ProcessID)
                        .unwrap_or_else(crate::config::now_ms);
                    match &best {
                        None => {
                            best = Some(ProcessInfo { start_ms });
                        }
                        Some(prev) if start_ms < prev.start_ms => {
                            best = Some(ProcessInfo { start_ms });
                        }
                        _ => {}
                    }
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }

        let _ = CloseHandle(snap);
        best
    }
}

fn get_process_start_ms(pid: u32) -> Option<i64> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user).is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return None;
        }
        let ticks = ((creation.dwHighDateTime as i64) << 32) | (creation.dwLowDateTime as i64);
        Some((ticks - FILETIME_UNIX_EPOCH_DIFF_100NS) / 10_000)
    }
}

pub struct SmtcMonitor {
    manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
}

impl SmtcMonitor {
    pub fn new() -> Self {
        Self { manager: None }
    }

    pub fn release(&mut self) {
        self.manager = None;
    }

    fn ensure_manager(&mut self) -> Option<&GlobalSystemMediaTransportControlsSessionManager> {
        if self.manager.is_none() {
            if let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
                if let Ok(mgr) = op.get() {
                    self.manager = Some(mgr);
                }
            }
        }
        self.manager.as_ref()
    }

    pub fn read_utau_media(&mut self) -> Option<MediaInfo> {
        let mgr = self.ensure_manager()?;
        let sessions = match mgr.GetSessions() {
            Ok(s) => s,
            Err(_) => {
                self.manager = None;
                return None;
            }
        };

        let current_app = mgr
            .GetCurrentSession()
            .ok()
            .and_then(|s| s.SourceAppUserModelId().ok())
            .map(|h| h.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();

        let count = sessions.Size().unwrap_or(0);
        let mut best_score = -1i32;
        let mut best_media: Option<MediaInfo> = None;

        for i in 0..count {
            let Ok(session) = sessions.GetAt(i) else {
                continue;
            };
            let app_id = session
                .SourceAppUserModelId()
                .map(|h| h.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();

            if !app_id.contains("msedgewebview2")
                && !app_id.contains("pake-utau")
                && !app_id.contains("utau")
            {
                continue;
            }

            let Ok(pb) = session.GetPlaybackInfo() else {
                continue;
            };
            let Ok(status_enum) = pb.PlaybackStatus() else {
                continue;
            };
            let status_str = match status_enum {
                GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing => "Playing",
                GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused => "Paused",
                GlobalSystemMediaTransportControlsSessionPlaybackStatus::Stopped => "Stopped",
                _ => continue,
            };

            let Ok(props_op) = session.TryGetMediaPropertiesAsync() else {
                continue;
            };
            let Ok(props) = props_op.get() else {
                continue;
            };

            let title = props
                .Title()
                .map(|h| h.to_string_lossy().trim().to_string())
                .unwrap_or_default();
            if title.is_empty() {
                continue;
            }

            let artist = props
                .Artist()
                .map(|h| h.to_string_lossy().trim().to_string())
                .unwrap_or_default();

            let (position_sec, duration_sec, last_updated_ms) =
                if let Ok(tl) = session.GetTimelineProperties() {
                    let pos = tl.Position().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
                    let end = tl.EndTime().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
                    let updated = tl
                        .LastUpdatedTime()
                        .map(|dt| (dt.UniversalTime - FILETIME_UNIX_EPOCH_DIFF_100NS) / 10_000)
                        .unwrap_or_else(|_| crate::config::now_ms());
                    (pos.max(0.0), end.max(0.0), updated)
                } else {
                    (0.0, 0.0, crate::config::now_ms())
                };

            let mut score = 0;
            if status_str == "Playing" {
                score += 100;
            } else if status_str == "Paused" {
                score += 50;
            }
            if app_id.contains("utau") {
                score += 30;
            }
            if app_id == current_app {
                score += 10;
            }

            if score > best_score {
                best_score = score;
                best_media = Some(MediaInfo {
                    status: status_str.to_string(),
                    title,
                    artist,
                    position_sec,
                    duration_sec,
                    last_updated_ms,
                });
            }
        }

        best_media
    }
}
