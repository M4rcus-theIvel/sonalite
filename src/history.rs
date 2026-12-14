use std::fs;
use std::path::{Path, PathBuf};

use crate::extractor::Track;
use crate::player::{find_json_key_value_start, json_u64_field};
use crate::playlist::{parse_tracks_json, serialize_tracks};
use crate::settings::{settings_path, tr};

pub const MAX_HISTORY: usize = 50;

pub fn history_path() -> PathBuf {
    settings_path().with_file_name("history.json")
}

pub fn session_path() -> PathBuf {
    settings_path().with_file_name("session.json")
}

pub fn record_history_track(items: &mut Vec<Track>, track: Track) {
    if track.id.trim().is_empty() || track.title.trim().is_empty() {
        return;
    }
    items.retain(|t| t.id != track.id);
    items.insert(0, track);
    if items.len() > MAX_HISTORY {
        items.truncate(MAX_HISTORY);
    }
}

pub fn load_history_from(path: &Path) -> Vec<Track> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut tracks = parse_tracks_json(&raw).unwrap_or_default();
    if tracks.len() > MAX_HISTORY {
        tracks.truncate(MAX_HISTORY);
    }
    tracks
}

pub fn save_history_to(path: &Path, items: &[Track]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "{}: {e}",
                    tr("Không tạo được thư mục lịch sử", "Failed to create history directory")
                )
            })?;
        }
    }
    let json = format!("{}\n", serialize_tracks(items));
    fs::write(path, json.as_bytes()).map_err(|e| {
        format!(
            "{}: {e}",
            tr("Không lưu được lịch sử", "Failed to save history")
        )
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub current_index: Option<usize>,
    pub pos_secs: u64,
    pub dur_secs: u64,
    pub tracks: Vec<Track>,
}

fn extract_json_array_slice(start: &str) -> Option<&str> {
    if !start.starts_with('[') {
        return None;
    }
    let bytes = start.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' => depth += 1,
            b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&start[..=i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub fn load_session_from(path: &Path) -> Option<SessionSnapshot> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim_start_matches('\u{FEFF}');
    let tracks_start = find_json_key_value_start(trimmed, "tracks")?;
    let arr_slice = extract_json_array_slice(tracks_start)?;
    let tracks = parse_tracks_json(arr_slice).ok()?;
    if tracks.is_empty() {
        return None;
    }
    let current_index = json_u64_field(trimmed, "current_index")
        .and_then(|v| usize::try_from(v).ok())
        .filter(|&idx| idx < tracks.len());
    let dur_secs = json_u64_field(trimmed, "dur_secs").unwrap_or(0);
    let mut pos_secs = json_u64_field(trimmed, "pos_secs").unwrap_or(0);
    if dur_secs > 0 {
        pos_secs = pos_secs.min(dur_secs);
    }
    Some(SessionSnapshot {
        current_index,
        pos_secs,
        dur_secs,
        tracks,
    })
}

pub fn save_session_to(path: &Path, snap: &SessionSnapshot) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "{}: {e}",
                    tr("Không tạo được thư mục phiên", "Failed to create session directory")
                )
            })?;
        }
    }
    let cur_str = snap
        .current_index
        .filter(|&i| i < snap.tracks.len())
        .map_or_else(|| "null".to_string(), |i| i.to_string());
    let tracks_json = serialize_tracks(&snap.tracks);
    let json = format!(
        "{{\n  \"current_index\": {cur_str},\n  \"pos_secs\": {},\n  \"dur_secs\": {},\n  \"tracks\": {tracks_json}\n}}\n",
        snap.pos_secs, snap.dur_secs
    );
    fs::write(path, json.as_bytes()).map_err(|e| {
        format!(
            "{}: {e}",
            tr("Không lưu được phiên phát", "Failed to save session")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    fn mk(id: &str) -> Track {
        Track {
            id: id.to_string(),
            title: format!("Title {id}"),
            meta: "3:00 • Artist".to_string(),
            thumb: None,
        }
    }

    #[test]
    fn test_record_history_dedup_and_cap() {
        let mut items = Vec::new();
        record_history_track(
            &mut items,
            Track {
                id: " ".into(),
                title: "Bad".into(),
                meta: String::new(),
                thumb: None,
            },
        );
        assert!(items.is_empty());

        for i in 0..55 {
            record_history_track(&mut items, mk(&format!("t{i}")));
        }
        assert_eq!(items.len(), MAX_HISTORY);
        assert_eq!(items[0].id, "t54");
        assert_eq!(items[49].id, "t5");

        // Re-playing an existing entry moves it to front without changing count
        record_history_track(&mut items, mk("t10"));
        assert_eq!(items.len(), MAX_HISTORY);
        assert_eq!(items[0].id, "t10");
        assert_eq!(items.iter().filter(|t| t.id == "t10").count(), 1);
    }

    #[test]
    fn test_history_and_session_roundtrip_and_fallbacks() {
        let dir = env::temp_dir().join(format!("sonalite_test_history_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let hist_path = dir.join("history.json");
        let sess_path = dir.join("session.json");

        assert!(load_history_from(&hist_path).is_empty());
        assert!(load_session_from(&sess_path).is_none());

        let tracks = vec![mk("a"), mk("b")];
        save_history_to(&hist_path, &tracks).unwrap();
        assert_eq!(load_history_from(&hist_path), tracks);

        let snap = SessionSnapshot {
            current_index: Some(1),
            pos_secs: 95,
            dur_secs: 200,
            tracks: tracks.clone(),
        };
        save_session_to(&sess_path, &snap).unwrap();
        assert_eq!(load_session_from(&sess_path), Some(snap));

        // Out-of-bounds index drops cleanly; pos_secs clamps to dur_secs
        fs::write(
            &sess_path,
            format!(
                "{{\"current_index\": 99, \"pos_secs\": 500, \"dur_secs\": 120, \"tracks\": {}}}",
                serialize_tracks(&tracks)
            ),
        )
        .unwrap();
        let clamped = load_session_from(&sess_path).unwrap();
        assert_eq!(clamped.current_index, None);
        assert_eq!(clamped.pos_secs, 120);
        assert_eq!(clamped.dur_secs, 120);

        fs::write(&hist_path, b"{bad json").unwrap();
        fs::write(&sess_path, b"{bad json").unwrap();
        assert!(load_history_from(&hist_path).is_empty());
        assert!(load_session_from(&sess_path).is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
