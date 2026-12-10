use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

const CHROME_EPOCH_OFFSET_MS: i64 = 11_644_473_600_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageType {
    Play,
    Mapping,
    Studio,
    StudioEditor,
    MultiplayerLobby,
    MultiplayerRoom,
    Browse,
}

#[derive(Debug, Clone)]
pub struct HistoryState {
    pub page_title: String,
    pub visit_ms: i64,
    pub page_type: PageType,
    pub map_id: Option<String>,
    pub room_id: Option<String>,
    pub selected_map_id: Option<String>,
    pub tab: Option<String>,
}

pub struct HistoryReader {
    history_path: PathBuf,
    tmp_path: PathBuf,
    last_mtime_ms: u128,
    last_size: u64,
    last_read_ms: i64,
    last_state: Option<HistoryState>,
}

impl HistoryReader {
    pub fn new() -> Self {
        let history_path = std::env::var_os("APPDATA")
            .map(|p| {
                PathBuf::from(p)
                    .join("Utau")
                    .join("EBWebView")
                    .join("Default")
                    .join("History")
            })
            .unwrap_or_default();

        let tmp_path = std::env::temp_dir()
            .join(format!("utau-rpc-hist-{}.db", std::process::id()));

        Self {
            history_path,
            tmp_path,
            last_mtime_ms: 0,
            last_size: 0,
            last_read_ms: 0,
            last_state: None,
        }
    }

    pub fn read_latest(&mut self) -> Option<HistoryState> {
        if self.history_path.as_os_str().is_empty() || !self.history_path.exists() {
            return self.last_state.clone();
        }

        let Ok(meta) = fs::metadata(&self.history_path) else {
            return self.last_state.clone();
        };

        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let size = meta.len();
        let now = crate::config::now_ms();

        if self.last_state.is_some()
            && mtime_ms == self.last_mtime_ms
            && size == self.last_size
            && now - self.last_read_ms < 2000
        {
            return self.last_state.clone();
        }

        if fs::copy(&self.history_path, &self.tmp_path).is_err() {
            return self.last_state.clone();
        }

        for ext in ["-wal", "-shm"] {
            let mut src_os = self.history_path.as_os_str().to_os_string();
            src_os.push(ext);
            let src_sidecar = PathBuf::from(src_os);
            if src_sidecar.exists() {
                let mut dst_os = self.tmp_path.as_os_str().to_os_string();
                dst_os.push(ext);
                let _ = fs::copy(src_sidecar, PathBuf::from(dst_os));
            }
        }

        if let Ok(conn) = Connection::open_with_flags(
            &self.tmp_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            let _ = conn.execute_batch("PRAGMA cache_size = -64;");
            let sql = format!(
                "SELECT u.url, u.title, (v.visit_time / 1000) - {CHROME_EPOCH_OFFSET_MS} \
                 FROM visits v JOIN urls u ON v.url = u.id \
                 WHERE u.url LIKE 'https://utau.link/%' \
                   AND u.url NOT LIKE 'https://utau.link/api/%' \
                 ORDER BY v.visit_time DESC LIMIT 1"
            );
            if let Ok(mut stmt) = conn.prepare(&sql) {
                let row = stmt.query_row([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1).unwrap_or_default(),
                        r.get::<_, i64>(2).unwrap_or(now),
                    ))
                });
                if let Ok((url, title, visit_ms)) = row {
                    self.last_state = Some(parse_utau_url(&url, &title, visit_ms));
                }
            }
        }

        self.last_mtime_ms = mtime_ms;
        self.last_size = size;
        self.last_read_ms = now;
        self.last_state.clone()
    }

    pub fn cleanup(&self) {
        let _ = fs::remove_file(&self.tmp_path);
        for ext in ["-wal", "-shm"] {
            let mut dst_os = self.tmp_path.as_os_str().to_os_string();
            dst_os.push(ext);
            let _ = fs::remove_file(PathBuf::from(dst_os));
        }
    }
}

impl Drop for HistoryReader {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn get_query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        if k.eq_ignore_ascii_case(key) && !v.is_empty() {
            Some(v.to_string())
        } else {
            None
        }
    })
}

fn parse_utau_url(raw_url: &str, page_title: &str, visit_ms: i64) -> HistoryState {
    let without_scheme = raw_url
        .strip_prefix("https://")
        .or_else(|| raw_url.strip_prefix("http://"))
        .unwrap_or(raw_url);
    let path_and_query = without_scheme
        .find('/')
        .map(|i| &without_scheme[i..])
        .unwrap_or("/");
    let (pathname, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, q),
        None => (path_and_query, ""),
    };

    let lower_path = pathname.to_ascii_lowercase();
    let tab = get_query_param(query, "tab");
    let has_project = get_query_param(query, "project").is_some();

    // 1) Gameplay: /karaoke/maps/<id>/play or /maps/<id>/play
    if let Some(after_maps) = lower_path
        .strip_prefix("/karaoke/maps/")
        .or_else(|| lower_path.strip_prefix("/maps/"))
    {
        if let Some((id_part, rest)) = after_maps.split_once('/') {
            if !id_part.is_empty()
                && id_part.chars().all(|c| c.is_ascii_digit())
                && (rest == "play" || rest.starts_with("play/"))
            {
                return HistoryState {
                    page_title: page_title.to_string(),
                    visit_ms,
                    page_type: PageType::Play,
                    map_id: Some(id_part.to_string()),
                    room_id: None,
                    selected_map_id: Some(id_part.to_string()),
                    tab,
                };
            }
        }
    }

    // 2) Multiplayer Room: /karaoke/multiplayer/rooms/<uuid>
    if let Some(after_mp_room) = lower_path
        .strip_prefix("/karaoke/multiplayer/rooms/")
        .or_else(|| lower_path.strip_prefix("/multiplayer/rooms/"))
    {
        let room_part = after_mp_room.split('/').next().unwrap_or("");
        if !room_part.is_empty() {
            // Preserve original casing from pathname
            let orig_room = pathname
                .rsplit('/')
                .find(|seg| !seg.is_empty())
                .unwrap_or(room_part)
                .to_string();
            return HistoryState {
                page_title: page_title.to_string(),
                visit_ms,
                page_type: PageType::MultiplayerRoom,
                map_id: None,
                room_id: Some(orig_room),
                selected_map_id: get_query_param(query, "map"),
                tab,
            };
        }
    }

    // 3) Multiplayer Lounge / Create Room: /karaoke/multiplayer or /karaoke/multiplayer/create
    if lower_path == "/karaoke/multiplayer"
        || lower_path.starts_with("/karaoke/multiplayer/")
        || lower_path == "/multiplayer"
        || lower_path.starts_with("/multiplayer/")
    {
        let is_create = lower_path.contains("/create");
        return HistoryState {
            page_title: page_title.to_string(),
            visit_ms,
            page_type: PageType::MultiplayerLobby,
            map_id: None,
            room_id: None,
            selected_map_id: None,
            tab: if is_create { Some("create".to_string()) } else { tab },
        };
    }

    // 4) Editor: /karaoke/editor/<id> (with ?project= -> StudioEditor, without -> Mapping)
    if let Some(after_editor) = lower_path
        .strip_prefix("/karaoke/editor/")
        .or_else(|| lower_path.strip_prefix("/editor/"))
    {
        let id_part = after_editor.split('/').next().unwrap_or("");
        let map_id = if !id_part.is_empty() && id_part.chars().all(|c| c.is_ascii_digit()) {
            Some(id_part.to_string())
        } else {
            None
        };
        return HistoryState {
            page_title: page_title.to_string(),
            visit_ms,
            page_type: if has_project {
                PageType::StudioEditor
            } else {
                PageType::Mapping
            },
            map_id: map_id.clone(),
            room_id: None,
            selected_map_id: map_id,
            tab,
        };
    }

    // 5) Studio: ?studio=1 or /studio or /karaoke/studio
    if get_query_param(query, "studio").is_some()
        || lower_path == "/studio"
        || lower_path.starts_with("/studio/")
        || lower_path == "/karaoke/studio"
        || lower_path.starts_with("/karaoke/studio/")
    {
        let song_id = get_query_param(query, "song")
            .or_else(|| get_query_param(query, "map"))
            .filter(|v| v.chars().all(|c| c.is_ascii_digit()));
        return HistoryState {
            page_title: page_title.to_string(),
            visit_ms,
            page_type: PageType::Studio,
            map_id: song_id.clone(),
            room_id: None,
            selected_map_id: song_id,
            tab,
        };
    }

    // 6) Create / Map management: ?create=1 or /karaoke/editor or /karaoke/create
    if get_query_param(query, "create").is_some()
        || lower_path == "/karaoke/editor"
        || lower_path == "/karaoke/create"
        || lower_path.starts_with("/karaoke/create/")
    {
        return HistoryState {
            page_title: page_title.to_string(),
            visit_ms,
            page_type: PageType::Mapping,
            map_id: None,
            room_id: None,
            selected_map_id: get_query_param(query, "map"),
            tab: get_query_param(query, "maps").or(tab),
        };
    }

    let selected_map_id = get_query_param(query, "map")
        .filter(|v| v.chars().all(|c| c.is_ascii_digit()));

    HistoryState {
        page_title: page_title.to_string(),
        visit_ms,
        page_type: PageType::Browse,
        map_id: None,
        room_id: None,
        selected_map_id,
        tab,
    }
}
