use crate::config::{write_log, AppConfig};
use crate::http::{https_download_to_file, https_get};
use crate::monitor::trim_working_set;
use serde_json::Value;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::Mutex;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND,
    MB_TOPMOST, MB_YESNO, SW_SHOWNORMAL,
};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

static DISMISSED_TAG: Mutex<Option<String>> = Mutex::new(None);
static CHECKING: Mutex<bool> = Mutex::new(false);

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
    pub msi_url: Option<String>,
    pub msi_name: Option<String>,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn parse_semver(raw: &str) -> (u32, u32, u32) {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let major = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    parse_semver(latest) > parse_semver(current)
}

pub fn fetch_latest_release(repo: &str) -> Option<ReleaseInfo> {
    let clean_repo = repo.trim().trim_matches('/');
    if !clean_repo.contains('/') {
        return None;
    }
    let path = format!("/repos/{clean_repo}/releases/latest");
    let body = https_get("api.github.com", &path, 256 * 1024)?;
    let val: Value = serde_json::from_str(&body).ok()?;

    let tag_name = val.get("tag_name")?.as_str()?.trim().to_string();
    let html_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://github.com/{clean_repo}/releases/latest"));

    let mut msi_url = None;
    let mut msi_name = None;
    if let Some(assets) = val.get("assets").and_then(|v| v.as_array()) {
        for asset in assets {
            let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let url = asset
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if name.to_ascii_lowercase().ends_with(".msi") && url.starts_with("https://") {
                msi_url = Some(url.to_string());
                msi_name = Some(name.to_string());
                break;
            }
        }
    }

    Some(ReleaseInfo {
        tag_name,
        html_url,
        msi_url,
        msi_name,
    })
}

fn show_msg(title: &str, body: &str, flags: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) -> windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_RESULT {
    let w_title = to_wide(title);
    let w_body = to_wide(body);
    unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(w_body.as_ptr()),
            PCWSTR(w_title.as_ptr()),
            flags | MB_SETFOREGROUND | MB_TOPMOST,
        )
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

pub fn check_for_updates_async(cfg: AppConfig, manual: bool) {
    if !manual && !cfg.auto_check_updates {
        return;
    }
    if cfg.update_repo.trim().is_empty() {
        return;
    }

    if let Ok(mut guard) = CHECKING.lock() {
        if *guard {
            return;
        }
        *guard = true;
    }

    let _ = std::thread::Builder::new()
        .name("utau-updater".to_string())
        .stack_size(256 * 1024)
        .spawn(move || {
            run_update_check(&cfg, manual);
            if let Ok(mut guard) = CHECKING.lock() {
                *guard = false;
            }
            trim_working_set();
        });
}

fn run_update_check(cfg: &AppConfig, manual: bool) {
    let repo = cfg.update_repo.trim();
    let Some(release) = fetch_latest_release(repo) else {
        if manual {
            show_msg(
                "Utau Discord RPC — Update",
                &format!(
                    "ยังไม่มี Release บน GitHub หรือไม่สามารถเชื่อมต่ออินเทอร์เน็ตได้\nRepo: https://github.com/{repo}\nเวอร์ชันปัจจุบัน: v{CURRENT_VERSION}"
                ),
                MB_OK | MB_ICONINFORMATION,
            );
        }
        return;
    };

    if !is_newer_version(&release.tag_name, CURRENT_VERSION) {
        if manual {
            show_msg(
                "Utau Discord RPC — Update",
                &format!(
                    "คุณใช้เวอร์ชันล่าสุดอยู่แล้ว (v{CURRENT_VERSION})\nล่าสุดบน GitHub: {}",
                    release.tag_name
                ),
                MB_OK | MB_ICONINFORMATION,
            );
        }
        return;
    }

    if !manual {
        if let Ok(dismissed) = DISMISSED_TAG.lock() {
            if dismissed.as_deref() == Some(release.tag_name.as_str()) {
                return;
            }
        }
    }

    write_log(&format!(
        "พบเวอร์ชันใหม่ {} (ปัจจุบัน v{}) — {}",
        release.tag_name, CURRENT_VERSION, release.html_url
    ));

    let prompt = format!(
        "พบเวอร์ชันใหม่ของ Utau Discord RPC!\n\nเวอร์ชันปัจจุบัน: v{CURRENT_VERSION}\nเวอร์ชันใหม่: {}\n\nต้องการดาวน์โหลดและอัปเดตทันทีหรือไม่?",
        release.tag_name
    );

    let answer = show_msg(
        "Utau Discord RPC — มีอัปเดตใหม่",
        &prompt,
        MB_YESNO | MB_ICONQUESTION,
    );

    if answer != IDYES {
        if let Ok(mut dismissed) = DISMISSED_TAG.lock() {
            *dismissed = Some(release.tag_name);
        }
        return;
    }

    if let Some(msi_url) = &release.msi_url {
        let filename = release
            .msi_name
            .as_deref()
            .unwrap_or("UtauDiscordRPC-update.msi");
        let dest = std::env::temp_dir().join(filename);
        write_log(&format!("กำลังดาวน์โหลดอัปเดต: {msi_url}"));

        match https_download_to_file(msi_url, &dest) {
            Ok(()) => {
                write_log(&format!("ดาวน์โหลดเสร็จแล้ว กำลังเปิด MSI อัปเดต: {}", dest.display()));
                if let Some(p) = dest.to_str() {
                    // /passive runs clean in-place upgrade, triggers StopRunningApp & LaunchAfterInstall automatically
                    shell_open("msiexec.exe", Some(&format!("/i \"{p}\" /passive")));
                }
            }
            Err(e) => {
                write_log(&format!("ดาวน์โหลดอัปเดตไม่สำเร็จ: {e}"));
                let retry = show_msg(
                    "Utau Discord RPC — อัปเดตไม่สำเร็จ",
                    &format!("ไม่สามารถดาวน์โหลดไฟล์อัปเดตอัตโนมัติได้ ({e})\nต้องการเปิดหน้าดาวน์โหลดบน GitHub แทนหรือไม่?"),
                    MB_YESNO | MB_ICONERROR,
                );
                if retry == IDYES {
                    shell_open(&release.html_url, None);
                }
            }
        }
    } else {
        shell_open(&release.html_url, None);
    }
}
