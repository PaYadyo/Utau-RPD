use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static LOG_INITIALIZED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ButtonConfig {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_client_id")]
    pub client_id: String,
    #[serde(default = "default_utau_exe")]
    pub utau_exe_path: String,
    #[serde(default = "default_process_name")]
    pub process_name: String,
    #[serde(default = "default_activity_type")]
    pub activity_type: String,
    #[serde(default = "default_true")]
    pub prioritize_over_agy: bool,
    #[serde(default = "default_singing_prefix")]
    pub singing_prefix: String,
    #[serde(default = "default_mapping_prefix")]
    pub mapping_prefix: String,
    #[serde(default = "default_mapping_idle_details")]
    pub mapping_idle_details: String,
    #[serde(default = "default_mapping_idle_state")]
    pub mapping_idle_state: String,
    #[serde(default = "default_studio_prefix")]
    pub studio_prefix: String,
    #[serde(default = "default_studio_idle_details")]
    pub studio_idle_details: String,
    #[serde(default = "default_studio_idle_state")]
    pub studio_idle_state: String,
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u64,
    #[serde(default = "default_true")]
    pub fetch_cover_art: bool,
    #[serde(default = "default_icon_url")]
    pub idle_large_image: String,
    #[serde(default = "default_icon_url")]
    pub default_large_image: String,
    #[serde(default = "default_large_text")]
    pub large_image_text: String,
    #[serde(default = "default_idle_details")]
    pub idle_details: String,
    #[serde(default = "default_idle_state")]
    pub idle_state: String,
    #[serde(default = "default_paused_prefix")]
    pub paused_prefix: String,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default = "default_update_repo")]
    pub update_repo: String,
    #[serde(default)]
    pub hide_join_button_for_password_rooms: bool,
    #[serde(default = "default_true")]
    pub show_buttons: bool,
    #[serde(default = "default_buttons")]
    pub buttons: Vec<ButtonConfig>,
}

fn default_client_id() -> String {
    "1580554439004004517".to_string()
}
fn default_utau_exe() -> String {
    r"C:\Program Files\Utau\pake-utau.exe".to_string()
}
fn default_process_name() -> String {
    "pake-utau".to_string()
}
fn default_activity_type() -> String {
    "playing".to_string()
}
fn default_true() -> bool {
    true
}
fn default_singing_prefix() -> String {
    "Singing ".to_string()
}
fn default_mapping_prefix() -> String {
    "Mapping ".to_string()
}
fn default_mapping_idle_details() -> String {
    "Mapping on Utau".to_string()
}
fn default_mapping_idle_state() -> String {
    "Map Editor • utau.link".to_string()
}
fn default_studio_prefix() -> String {
    "Studio: ".to_string()
}
fn default_studio_idle_details() -> String {
    "In Studio".to_string()
}
fn default_studio_idle_state() -> String {
    "K-STAGE Studio • utau.link".to_string()
}
fn default_poll_ms() -> u64 {
    1500
}
fn default_icon_url() -> String {
    "https://utau.link/karaoke/icon.png".to_string()
}
fn default_large_text() -> String {
    "Utau • K-STAGE (utau.link)".to_string()
}
fn default_idle_details() -> String {
    "กำลังเลือกเพลง".to_string()
}
fn default_idle_state() -> String {
    "K-STAGE • utau.link".to_string()
}
fn default_paused_prefix() -> String {
    "⏸ Paused".to_string()
}
fn default_update_repo() -> String {
    "PaYadyo/Utau-RPD".to_string()
}
fn default_buttons() -> Vec<ButtonConfig> {
    vec![ButtonConfig {
        label: "ร้องเพลงบน utau.link".to_string(),
        url: "https://utau.link/karaoke".to_string(),
    }]
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            client_id: default_client_id(),
            utau_exe_path: default_utau_exe(),
            process_name: default_process_name(),
            activity_type: default_activity_type(),
            prioritize_over_agy: true,
            singing_prefix: default_singing_prefix(),
            mapping_prefix: default_mapping_prefix(),
            mapping_idle_details: default_mapping_idle_details(),
            mapping_idle_state: default_mapping_idle_state(),
            studio_prefix: default_studio_prefix(),
            studio_idle_details: default_studio_idle_details(),
            studio_idle_state: default_studio_idle_state(),
            poll_interval_ms: default_poll_ms(),
            fetch_cover_art: true,
            idle_large_image: default_icon_url(),
            default_large_image: default_icon_url(),
            large_image_text: default_large_text(),
            idle_details: default_idle_details(),
            idle_state: default_idle_state(),
            paused_prefix: default_paused_prefix(),
            auto_check_updates: true,
            update_repo: default_update_repo(),
            hide_join_button_for_password_rooms: false,
            show_buttons: true,
            buttons: default_buttons(),
        }
    }
}

impl AppConfig {
    pub fn activity_type_num(&self) -> u8 {
        match self.activity_type.to_ascii_lowercase().as_str() {
            "playing" => 0,
            "listening" => 2,
            "watching" => 3,
            "competing" => 5,
            _ => 0,
        }
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    let dir = std::env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("UtauDiscordRPC"))
        .unwrap_or_else(app_dir);
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn log_path() -> PathBuf {
    data_dir().join("utau-rpc.log")
}

pub fn pid_path() -> PathBuf {
    data_dir().join("utau-rpc.pid")
}

pub fn agy_override_path() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|home| {
        PathBuf::from(home)
            .join(".gemini")
            .join("agy-discord-rpc")
            .join("priority-override.json")
    })
}

pub fn load_config() -> AppConfig {
    let cfg_path = config_path();
    if !cfg_path.exists() {
        let bundled = app_dir().join("config.json");
        if bundled.exists() && bundled != cfg_path {
            let _ = fs::copy(&bundled, &cfg_path);
        }
    }

    if let Ok(raw) = fs::read_to_string(&cfg_path) {
        if let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw) {
            return cfg;
        }
    }

    let def = AppConfig::default();
    if let Ok(text) = serde_json::to_string_pretty(&def) {
        let _ = fs::write(&cfg_path, format!("{text}\n"));
    }
    def
}

pub fn write_log(msg: &str) {
    let secs = (now_ms() / 1000).rem_euclid(86400);
    // Approximate local display with UTC+7 fallback or raw HH:MM:SS from Win32? Keep compact timestamp
    let h = (secs / 3600) % 24;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    let line = format!("[{h:02}:{m:02}:{s:02} UTC] {msg}\n");

    let path = log_path();
    if !LOG_INITIALIZED.swap(true, Ordering::SeqCst) {
        let _ = fs::write(&path, line.as_bytes());
    } else if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        if let Ok(meta) = f.metadata() {
            if meta.len() > 256 * 1024 {
                let _ = fs::write(&path, line.as_bytes());
                return;
            }
        }
        let _ = f.write_all(line.as_bytes());
    }
}

pub fn write_pid() {
    let _ = fs::write(pid_path(), std::process::id().to_string());
}

pub fn clear_pid() {
    let p = pid_path();
    if let Ok(content) = fs::read_to_string(&p) {
        if content.trim() == std::process::id().to_string() {
            let _ = fs::remove_file(p);
        }
    }
}

pub fn set_agy_override(active: bool, enabled: bool) {
    let Some(path) = agy_override_path() else {
        return;
    };
    if !enabled || !active {
        clear_agy_override_at(&path);
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let payload = serde_json::json!({
        "source": "utau-discord-rpc",
        "pid": std::process::id(),
        "active": true,
        "updatedAt": now_ms(),
    });
    let _ = fs::write(&path, format!("{payload}\n"));
}

pub fn clear_agy_override() {
    if let Some(path) = agy_override_path() {
        clear_agy_override_at(&path);
    }
}

fn clear_agy_override_at(path: &Path) {
    if !path.exists() {
        return;
    }
    let _ = fs::remove_file(path);
}
