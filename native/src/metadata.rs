use crate::http::{https_get, https_get_with_ua, https_head_ok, url_encode};
use serde_json::Value;
use std::collections::HashMap;

const MAX_CACHE_ENTRIES: usize = 32;
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct MultiplayerRoomInfo {
    pub name: String,
    pub has_password: bool,
    pub player_count: u32,
    pub max_slots: Option<u32>,
    pub status: String,
    pub map_title: Option<String>,
    pub map_artist: Option<String>,
    pub map_bg_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MapInfo {
    pub title: String,
    pub artist: String,
    pub duration_sec: u32,
    pub cover_url: Option<String>,
    pub og_image: Option<String>,
    pub map_url: String,
}

fn to_absolute_utau_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    if trimmed.starts_with('/') {
        return Some(format!("https://utau.link{trimmed}"));
    }
    None
}

#[derive(Debug, Clone, Default)]
pub struct TrackInfo {
    pub cover_url: Option<String>,
    pub duration_sec: u32,
}

pub struct MetadataCache {
    maps: HashMap<String, MapInfo>,
    tracks: HashMap<String, TrackInfo>,
    duration_by_map: HashMap<String, u32>,
    duration_by_title: HashMap<String, u32>,
    last_room_poll_ms: i64,
    cached_room_id: String,
    cached_room: Option<MultiplayerRoomInfo>,
}

impl MetadataCache {
    pub fn new() -> Self {
        Self {
            maps: HashMap::new(),
            tracks: HashMap::new(),
            duration_by_map: HashMap::new(),
            duration_by_title: HashMap::new(),
            last_room_poll_ms: 0,
            cached_room_id: String::new(),
            cached_room: None,
        }
    }

    pub fn fetch_multiplayer_room(&mut self, room_id: &str) -> Option<MultiplayerRoomInfo> {
        let now = crate::config::now_ms();
        if self.cached_room_id == room_id && now - self.last_room_poll_ms < 8000 {
            return self.cached_room.clone();
        }

        let body = https_get_with_ua(
            "utau.link",
            "/api/karaoke/multiplayer/rooms",
            256 * 1024,
            BROWSER_UA,
        );
        self.last_room_poll_ms = now;
        self.cached_room_id = room_id.to_string();

        let Some(body) = body else {
            return self.cached_room.clone();
        };
        let Ok(val) = serde_json::from_str::<Value>(&body) else {
            return self.cached_room.clone();
        };
        let Some(rooms) = val.get("rooms").and_then(|v| v.as_array()) else {
            return self.cached_room.clone();
        };

        let mut matched = None;
        for rm in rooms {
            let rid = rm.get("roomId").and_then(|v| v.as_str()).unwrap_or("");
            if rid.eq_ignore_ascii_case(room_id) {
                let name = rm
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Multiplayer Room")
                    .trim()
                    .to_string();
                let has_password = rm
                    .get("hasPassword")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let player_count = rm
                    .get("playerCount")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u32;
                let max_slots = rm
                    .get("maxSlots")
                    .and_then(|v| v.as_u64())
                    .filter(|&n| n > 0)
                    .map(|n| n as u32);
                let status = rm
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("open")
                    .to_string();
                let map_title = rm
                    .pointer("/currentMap/title")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let map_artist = rm
                    .pointer("/currentMap/artist")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let map_bg_url = rm
                    .pointer("/currentMap/bgUrl")
                    .or_else(|| rm.pointer("/currentMap/coverUrl"))
                    .and_then(|v| v.as_str())
                    .and_then(to_absolute_utau_url);

                matched = Some(MultiplayerRoomInfo {
                    name,
                    has_password,
                    player_count,
                    max_slots,
                    status,
                    map_title,
                    map_artist,
                    map_bg_url,
                });
                break;
            }
        }

        self.cached_room = matched.clone();
        crate::monitor::trim_working_set();
        matched
    }

    pub fn record_duration(&mut self, map_id: Option<&str>, title: &str, duration_sec: u32) {
        if duration_sec < 10 {
            return;
        }
        if self.duration_by_title.len() >= MAX_CACHE_ENTRIES {
            self.duration_by_title.clear();
        }
        let norm = normalize_text(title);
        if !norm.is_empty() {
            self.duration_by_title.insert(norm, duration_sec);
        }
        if let Some(id) = map_id {
            if self.duration_by_map.len() >= MAX_CACHE_ENTRIES {
                self.duration_by_map.clear();
            }
            self.duration_by_map.insert(id.to_string(), duration_sec);
        }
    }

    pub fn get_cached_duration(&self, map_id: Option<&str>, title: &str) -> u32 {
        if let Some(id) = map_id {
            if let Some(&d) = self.duration_by_map.get(id) {
                return d;
            }
        }
        let norm = normalize_text(title);
        self.duration_by_title.get(&norm).copied().unwrap_or(0)
    }

    pub fn fetch_map_info(&mut self, map_id: &str) -> Option<MapInfo> {
        if let Some(cached) = self.maps.get(map_id) {
            return Some(cached.clone());
        }

        // Primary: fetch official utau.link map JSON (exact title, artist, durationMs, and direct song thumbnail!)
        let api_path = format!("/api/karaoke/maps/{}", url_encode(map_id));
        if let Some(body) = https_get_with_ua("utau.link", &api_path, 128 * 1024, BROWSER_UA) {
            if let Ok(val) = serde_json::from_str::<Value>(&body) {
                let title = val
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                if let Some(title) = title {
                    let artist = val
                        .get("artist")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Utau (utau.link)".to_string());
                    let duration_sec = val
                        .get("durationMs")
                        .and_then(|v| v.as_u64())
                        .map(|ms| (ms / 1000) as u32)
                        .unwrap_or(0);
                    let cover_url = val
                        .get("coverUrl")
                        .or_else(|| val.get("backgroundUrl"))
                        .and_then(|v| v.as_str())
                        .and_then(to_absolute_utau_url)
                        .or_else(|| {
                            let direct = format!("https://utau.link/api/karaoke/maps/{map_id}/assets/background.jpg");
                            if https_head_ok(&direct) { Some(direct) } else { None }
                        });
                    let slug = val
                        .get("slug")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(map_id);
                    let info = MapInfo {
                        title,
                        artist,
                        duration_sec,
                        cover_url,
                        og_image: Some(format!("https://utau.link/og/karaoke-map/{map_id}.png")),
                        map_url: format!("https://utau.link/maps/{slug}"),
                    };
                    if self.maps.len() >= MAX_CACHE_ENTRIES {
                        self.maps.clear();
                    }
                    self.maps.insert(map_id.to_string(), info.clone());
                    crate::monitor::trim_working_set();
                    return Some(info);
                }
            }
        }

        // Fallback: HTML page OG metadata
        let path = format!("/karaoke/maps/{}", url_encode(map_id));
        let html = https_get("utau.link", &path, 65536)?;

        let og_title = extract_meta_content(&html, "property", "og:title");
        let og_desc = extract_meta_content(&html, "property", "og:description");
        let og_image = extract_meta_content(&html, "property", "og:image")
            .filter(|u| u.starts_with("https://"));
        let og_url = extract_meta_content(&html, "property", "og:url")
            .filter(|u| u.starts_with("https://"))
            .unwrap_or_else(|| format!("https://utau.link/maps/{map_id}"));

        let full_title = extract_title_tag(&html).unwrap_or_default();
        let before_pipe = full_title.split('|').next().unwrap_or("").trim();

        let mut artist = String::new();
        if let Some(idx) = before_pipe.rfind(" - ") {
            artist = before_pipe[idx + 3..].trim().to_string();
        }
        if artist.is_empty() {
            if let Some(desc) = &og_desc {
                if let Some(by_pos) = desc.find(" by ") {
                    let after_by = &desc[by_pos + 4..];
                    if let Some(end_pos) = after_by.find(" karaoke online") {
                        let raw_artist = after_by[..end_pos].trim();
                        artist = strip_trailing_parens(raw_artist);
                    }
                }
            }
        }

        let title = og_title
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let t = before_pipe
                    .rfind(" - ")
                    .map(|i| before_pipe[..i].trim())
                    .unwrap_or(before_pipe);
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            })
            .unwrap_or_else(|| format!("Map #{map_id}"));

        let direct_bg = format!("https://utau.link/api/karaoke/maps/{map_id}/assets/background.jpg");
        let cover_url = if https_head_ok(&direct_bg) {
            Some(direct_bg)
        } else {
            None
        };

        let info = MapInfo {
            title,
            artist: if artist.is_empty() {
                "Utau (utau.link)".to_string()
            } else {
                artist
            },
            duration_sec: 0,
            cover_url,
            og_image,
            map_url: og_url,
        };

        if self.maps.len() >= MAX_CACHE_ENTRIES {
            self.maps.clear();
        }
        self.maps.insert(map_id.to_string(), info.clone());
        crate::monitor::trim_working_set();
        Some(info)
    }

    pub fn lookup_track_info(&mut self, title: &str, artist: &str) -> TrackInfo {
        let clean_title = title.trim();
        let clean_artist = artist.trim();
        if clean_title.is_empty() {
            return TrackInfo::default();
        }

        let key = format!(
            "{}|||{}",
            clean_title.to_lowercase(),
            clean_artist.to_lowercase()
        );
        if let Some(cached) = self.tracks.get(&key) {
            return cached.clone();
        }

        let mut found = search_itunes(clean_title, clean_artist)
            .or_else(|| search_deezer(clean_title, clean_artist))
            .or_else(|| search_vocadb(clean_title, clean_artist));

        if found.is_none() && !clean_artist.is_empty() && normalize_text(clean_title).len() >= 5 {
            found = search_itunes(clean_title, "").or_else(|| search_deezer(clean_title, ""));
        }

        let info = found.unwrap_or_default();
        if self.tracks.len() >= MAX_CACHE_ENTRIES {
            self.tracks.clear();
        }
        self.tracks.insert(key, info.clone());
        crate::monitor::trim_working_set();
        info
    }
}

pub fn clean_song_title(raw: &str) -> String {
    let trimmed = raw.trim();
    for sep in [" | utau.link", " - utau.link", " | K-STAGE", " - K-STAGE"] {
        if let Some(pos) = trimmed.to_ascii_lowercase().find(&sep.to_ascii_lowercase()) {
            return trimmed[..pos].trim().to_string();
        }
    }
    trimmed.to_string()
}

pub fn normalize_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for ch in s.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

fn is_reasonable_match(q_title: &str, q_artist: &str, t_title: &str, t_artist: &str) -> bool {
    let qt = normalize_text(q_title);
    let qa = normalize_text(q_artist);
    let tt = normalize_text(t_title);
    let ta = normalize_text(t_artist);

    if qt.is_empty() || tt.is_empty() {
        return false;
    }

    let title_ok = tt == qt || (qt.chars().count() >= 3 && (tt.contains(&qt) || qt.contains(&tt)));
    if !title_ok {
        return false;
    }

    if qt.chars().count() < 3 {
        if qa.is_empty() || ta.is_empty() {
            return false;
        }
        return qa
            .split_whitespace()
            .filter(|w| w.chars().count() >= 2)
            .any(|tok| ta.contains(tok));
    }

    if qa.is_empty() || ta.is_empty() {
        return true;
    }
    let tokens: Vec<&str> = qa
        .split_whitespace()
        .filter(|w| w.chars().count() >= 2)
        .collect();
    if tokens.is_empty() {
        return true;
    }
    tokens.iter().any(|tok| ta.contains(tok)) || ta.contains(&qa) || qa.contains(&ta)
}

fn search_itunes(title: &str, artist: &str) -> Option<TrackInfo> {
    let term = if artist.is_empty() {
        title.to_string()
    } else {
        format!("{title} {artist}")
    };
    let path = format!(
        "/search?term={}&media=music&entity=song&limit=5",
        url_encode(&term)
    );
    let body = https_get("itunes.apple.com", &path, 128 * 1024)?;
    let val: Value = serde_json::from_str(&body).ok()?;
    let results = val.get("results")?.as_array()?;
    for item in results {
        let track = item.get("trackName").and_then(|v| v.as_str()).unwrap_or("");
        let art = item.get("artistName").and_then(|v| v.as_str()).unwrap_or("");
        let img = item.get("artworkUrl100").and_then(|v| v.as_str()).unwrap_or("");
        if !img.is_empty() && is_reasonable_match(title, artist, track, art) {
            let hi_res = img.replace("100x100bb", "512x512bb");
            let dur = item
                .get("trackTimeMillis")
                .and_then(|v| v.as_u64())
                .map(|ms| (ms / 1000) as u32)
                .unwrap_or(0);
            return Some(TrackInfo {
                cover_url: Some(hi_res),
                duration_sec: dur,
            });
        }
    }
    None
}

fn search_deezer(title: &str, artist: &str) -> Option<TrackInfo> {
    let term = if artist.is_empty() {
        title.to_string()
    } else {
        format!("{title} {artist}")
    };
    let path = format!("/search?q={}&limit=5", url_encode(&term));
    let body = https_get("api.deezer.com", &path, 128 * 1024)?;
    let val: Value = serde_json::from_str(&body).ok()?;
    let results = val.get("data")?.as_array()?;
    for item in results {
        let track = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let art = item
            .pointer("/artist/name")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let img = item
            .pointer("/album/cover_big")
            .or_else(|| item.pointer("/album/cover_medium"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !img.is_empty() && is_reasonable_match(title, artist, track, art) {
            let dur = item.get("duration").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            return Some(TrackInfo {
                cover_url: Some(img.to_string()),
                duration_sec: dur,
            });
        }
    }
    None
}

fn search_vocadb(title: &str, artist: &str) -> Option<TrackInfo> {
    let path = format!(
        "/api/songs?query={}&fields=MainPicture&maxResults=8",
        url_encode(title)
    );
    let body = https_get("vocadb.net", &path, 128 * 1024)?;
    let val: Value = serde_json::from_str(&body).ok()?;
    let items = val.get("items")?.as_array()?;

    for item in items {
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let art = item.get("artistString").and_then(|v| v.as_str()).unwrap_or("");
        let pic = item
            .pointer("/mainPicture/urlOriginal")
            .or_else(|| item.pointer("/mainPicture/urlThumb"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if pic.starts_with("https://")
            && is_reasonable_match(title, artist, name, art)
            && https_head_ok(pic)
        {
            let dur = item
                .get("lengthSeconds")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            return Some(TrackInfo {
                cover_url: Some(pic.to_string()),
                duration_sec: dur,
            });
        }
    }

    let qt = normalize_text(title);
    if qt.chars().count() >= 4 {
        for item in items {
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let pic = item
                .pointer("/mainPicture/urlOriginal")
                .or_else(|| item.pointer("/mainPicture/urlThumb"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if pic.starts_with("https://") && normalize_text(name) == qt && https_head_ok(pic) {
                let dur = item
                    .get("lengthSeconds")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32;
                return Some(TrackInfo {
                    cover_url: Some(pic.to_string()),
                    duration_sec: dur,
                });
            }
        }
    }

    None
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
}

fn extract_title_tag(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title>")? + 7;
    let end = lower[start..].find("</title>")? + start;
    Some(decode_html_entities(html[start..end].trim()))
}

fn extract_meta_content(html: &str, attr_name: &str, attr_value: &str) -> Option<String> {
    let needle = format!("{attr_name}=\"{attr_value}\"");
    let mut search_from = 0usize;
    while let Some(pos) = html[search_from..].find("<meta") {
        let tag_start = search_from + pos;
        let tag_end = match html[tag_start..].find('>') {
            Some(e) => tag_start + e + 1,
            None => break,
        };
        let tag = &html[tag_start..tag_end];
        if tag.contains(&needle) {
            if let Some(c_pos) = tag.find("content=\"") {
                let val_start = c_pos + 9;
                if let Some(val_end) = tag[val_start..].find('"') {
                    return Some(decode_html_entities(&tag[val_start..val_start + val_end]));
                }
            }
        }
        search_from = tag_end;
    }
    None
}

fn strip_trailing_parens(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.ends_with(')') {
        if let Some(idx) = trimmed.rfind('(') {
            let before = trimmed[..idx].trim();
            if !before.is_empty() {
                return before.to_string();
            }
        }
    }
    trimmed.to_string()
}
