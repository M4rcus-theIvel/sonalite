use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::extractor::{unescape_json_string, Track};
use crate::player::json_escape;
use crate::settings::{is_en, tr};

const RESERVED_WIN_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

pub fn playlists_dir() -> PathBuf {
    let base = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("playlists")
}

pub fn sanitize_name(name: &str) -> Option<String> {
    let cleaned: String = name
        .chars()
        .filter(|&c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim().to_string();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    if RESERVED_WIN_NAMES.contains(&upper.as_str()) {
        return None;
    }
    Some(trimmed)
}

pub fn list_playlists(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.is_file() && path.extension().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case("json")).unwrap_or(false) {
                path.file_stem().and_then(|s| s.to_str()).map(ToString::to_string)
            } else {
                None
            }
        })
        .collect();
    names.sort_by_key(|a| a.to_ascii_lowercase());
    names
}

pub fn serialize_tracks(tracks: &[Track]) -> String {
    let mut out = String::from("[\n");
    for (i, t) in tracks.iter().enumerate() {
        let comma = if i + 1 < tracks.len() { "," } else { "" };
        if let Some(thumb) = t.thumb.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str(&format!(
                "  {{\"id\": {}, \"title\": {}, \"meta\": {}, \"thumb\": {}}}{comma}\n",
                json_escape(&t.id),
                json_escape(&t.title),
                json_escape(&t.meta),
                json_escape(thumb)
            ));
        } else {
            out.push_str(&format!(
                "  {{\"id\": {}, \"title\": {}, \"meta\": {}}}{comma}\n",
                json_escape(&t.id),
                json_escape(&t.title),
                json_escape(&t.meta)
            ));
        }
    }
    out.push(']');
    out
}

pub fn parse_tracks_json(content: &str) -> Result<Vec<Track>, String> {
    let stripped = content.trim_start_matches('\u{FEFF}');
    let mut parser = JsonScanner::new(stripped);
    parser.parse_track_array()
}

struct JsonScanner<'a> {
    bytes: &'a [u8],
    src: &'a str,
    pos: usize,
}

impl<'a> JsonScanner<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            src,
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn parse_string_token(&mut self) -> Result<&'a str, String> {
        self.skip_ws();
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(tr(
                "Dữ liệu JSON không hợp lệ (thiếu chuỗi).",
                "Invalid JSON data (expected string).",
            )
            .to_string());
        }
        let start = self.pos;
        self.pos += 1;
        let mut escaped = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                return Ok(&self.src[start..self.pos]);
            }
        }
        Err(tr("Chuỗi JSON chưa đóng.", "Unterminated JSON string.").to_string())
    }

    fn skip_value(&mut self) -> Result<(), String> {
        self.skip_ws();
        let &b = self
            .bytes
            .get(self.pos)
            .ok_or_else(|| tr("JSON kết thúc bất ngờ.", "Unexpected end of JSON.").to_string())?;
        match b {
            b'"' => {
                self.parse_string_token()?;
                Ok(())
            }
            b'{' => {
                self.pos += 1;
                self.skip_ws();
                if self.bytes.get(self.pos) == Some(&b'}') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.parse_string_token()?;
                    self.skip_ws();
                    if self.bytes.get(self.pos) != Some(&b':') {
                        return Err(tr("JSON thiếu dấu ':'.", "Missing ':' in JSON.").to_string());
                    }
                    self.pos += 1;
                    self.skip_value()?;
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(&b',') => self.pos += 1,
                        Some(&b'}') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err(tr("JSON object không hợp lệ.", "Invalid JSON object.").to_string()),
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                self.skip_ws();
                if self.bytes.get(self.pos) == Some(&b']') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value()?;
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(&b',') => self.pos += 1,
                        Some(&b']') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err(tr("JSON array không hợp lệ.", "Invalid JSON array.").to_string()),
                    }
                }
            }
            _ => {
                let start = self.pos;
                while self.pos < self.bytes.len()
                    && !matches!(self.bytes[self.pos], b',' | b'}' | b']')
                    && !self.bytes[self.pos].is_ascii_whitespace()
                {
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err(tr("Giá trị JSON không hợp lệ.", "Invalid JSON value.").to_string());
                }
                Ok(())
            }
        }
    }

    fn parse_track_array(&mut self) -> Result<Vec<Track>, String> {
        self.skip_ws();
        if self.bytes.get(self.pos) != Some(&b'[') {
            return Err(tr(
                "File playlist phải là mảng JSON [...].",
                "Playlist file must be a JSON array [...].",
            )
            .to_string());
        }
        self.pos += 1;
        self.skip_ws();
        let mut tracks = Vec::new();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(tracks);
        }

        loop {
            tracks.push(self.parse_track_object()?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(&b',') => self.pos += 1,
                Some(&b']') => {
                    self.pos += 1;
                    break;
                }
                _ => {
                    return Err(tr(
                        "Cú pháp mảng JSON không hợp lệ.",
                        "Invalid JSON array syntax.",
                    )
                    .to_string())
                }
            }
        }

        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(tr(
                "Dư ký tự sau mảng JSON.",
                "Trailing characters after JSON array.",
            )
            .to_string());
        }
        Ok(tracks)
    }

    fn parse_track_object(&mut self) -> Result<Track, String> {
        self.skip_ws();
        if self.bytes.get(self.pos) != Some(&b'{') {
            return Err(tr(
                "Mỗi bài hát phải là object JSON {...}.",
                "Each track must be a JSON object {...}.",
            )
            .to_string());
        }
        self.pos += 1;
        self.skip_ws();

        let mut id: Option<String> = None;
        let mut title: Option<String> = None;
        let mut meta = String::new();
        let mut thumb: Option<String> = None;

        if self.bytes.get(self.pos) != Some(&b'}') {
            loop {
                let key_tok = self.parse_string_token()?;
                let key = unescape_json_string(key_tok).unwrap_or_default();
                self.skip_ws();
                if self.bytes.get(self.pos) != Some(&b':') {
                    return Err(tr(
                        "Thiếu ':' trong object JSON.",
                        "Missing ':' in JSON object.",
                    )
                    .to_string());
                }
                self.pos += 1;
                self.skip_ws();
                match key.as_str() {
                    "id" => {
                        let v = self.parse_string_token()?;
                        id = unescape_json_string(v);
                    }
                    "title" => {
                        let v = self.parse_string_token()?;
                        title = unescape_json_string(v);
                    }
                    "meta" => {
                        if self.bytes.get(self.pos) == Some(&b'"') {
                            let v = self.parse_string_token()?;
                            meta = unescape_json_string(v).unwrap_or_default();
                        } else {
                            self.skip_value()?;
                        }
                    }
                    "thumb" => {
                        if self.bytes.get(self.pos) == Some(&b'"') {
                            let v = self.parse_string_token()?;
                            thumb = unescape_json_string(v)
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty());
                        } else {
                            self.skip_value()?;
                        }
                    }
                    _ => self.skip_value()?,
                }
                self.skip_ws();
                match self.bytes.get(self.pos) {
                    Some(&b',') => self.pos += 1,
                    Some(&b'}') => {
                        self.pos += 1;
                        break;
                    }
                    _ => {
                        return Err(tr("Object JSON không hợp lệ.", "Invalid JSON object.").to_string())
                    }
                }
            }
        } else {
            self.pos += 1;
        }

        let id = id
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| tr("Bài hát thiếu trường 'id'.", "Track missing 'id' field.").to_string())?;
        let title = title
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| tr("Bài hát thiếu trường 'title'.", "Track missing 'title' field.").to_string())?;
        Ok(Track { id, title, meta, thumb })
    }
}

pub fn save_playlist(dir: &Path, name: &str, tracks: &[Track]) -> Result<PathBuf, String> {
    let clean = sanitize_name(name)
        .ok_or_else(|| tr("Tên playlist không hợp lệ.", "Invalid playlist name.").to_string())?;
    fs::create_dir_all(dir)
        .map_err(|e| format!("{}: {e}", tr("Không tạo được thư mục playlists", "Failed to create playlists folder")))?;
    let path = dir.join(format!("{clean}.json"));
    let body = serialize_tracks(tracks);
    fs::write(&path, body.as_bytes())
        .map_err(|e| format!("{}: {e}", tr("Không lưu được playlist", "Failed to save playlist")))?;
    Ok(path)
}

pub fn load_playlist(path: &Path) -> Result<Vec<Track>, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("{}: {e}", tr("Không đọc được file playlist", "Failed to read playlist file")))?;
    let tracks = parse_tracks_json(&raw)?;
    if tracks.is_empty() {
        return Err(tr("Playlist trống.", "Playlist is empty.").to_string());
    }
    Ok(tracks)
}

pub fn delete_playlist(dir: &Path, name: &str) -> Result<(), String> {
    let clean = sanitize_name(name)
        .ok_or_else(|| tr("Tên playlist không hợp lệ.", "Invalid playlist name.").to_string())?;
    let path = dir.join(format!("{clean}.json"));
    if !path.is_file() {
        return Err(tr("Không tìm thấy playlist để xóa.", "Playlist not found to delete.").to_string());
    }
    fs::remove_file(path)
        .map_err(|e| format!("{}: {e}", tr("Không xóa được playlist", "Failed to delete playlist")))
}

pub fn append_to_playlist(
    dir: &Path,
    name: &str,
    incoming: &[Track],
) -> Result<(usize, usize), String> {
    let clean = sanitize_name(name)
        .ok_or_else(|| tr("Tên playlist không hợp lệ.", "Invalid playlist name.").to_string())?;
    let path = dir.join(format!("{clean}.json"));
    if !path.is_file() {
        return Err(if is_en() {
            format!("Playlist '{clean}' not found.")
        } else {
            format!("Không tìm thấy playlist '{clean}'.")
        });
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("{}: {e}", tr("Không đọc được playlist", "Failed to read playlist")))?;
    let mut merged = parse_tracks_json(&raw)?;
    let mut seen: HashSet<String> = merged.iter().map(|t| t.id.clone()).collect();

    let mut added = 0usize;
    let mut skipped = 0usize;
    for t in incoming {
        if seen.insert(t.id.clone()) {
            merged.push(t.clone());
            added += 1;
        } else {
            skipped += 1;
        }
    }

    if added > 0 {
        save_playlist(dir, &clean, &merged)?;
    }
    Ok((added, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_name_rules() {
        assert_eq!(sanitize_name("Nhạc Chill: 2026?"), Some("Nhạc Chill 2026".to_string()));
        assert_eq!(sanitize_name("  ...  "), None);
        assert_eq!(sanitize_name("CON"), None);
        assert_eq!(sanitize_name("nul"), None);
        assert_eq!(sanitize_name("com3"), None);
    }

    #[test]
    fn test_round_trip_and_bom_and_unknown_fields() {
        let tracks = vec![
            Track {
                id: "qNT6kF1v4xA".into(),
                title: "Nhạc \"Chill\" Nhẹ\\Nhàng".into(),
                meta: "[2:38:39 · Bụi Chill]".into(),
                thumb: None,
            },
            Track {
                id: "https://soundcloud.com/artist/track".into(),
                title: "Bài 2".into(),
                meta: "[SC · 3:10]".into(),
                thumb: Some("https://i1.sndcdn.com/artworks-123.jpg".into()),
            },
        ];
        let json = serialize_tracks(&tracks);
        assert!(!json.lines().next().unwrap_or("").contains("thumb"));
        assert_eq!(parse_tracks_json(&json).unwrap(), tracks);

        let with_extra = "\u{FEFF}[{\"id\":\"x1\",\"extra\":{\"nested\":[1,true,null]},\"title\":\"T\\u1ebft\",\"meta\":null,\"thumb\":null},{\"id\":\"x2\",\"title\":\"C\\u0169\",\"meta\":\"[2:00]\"}]";
        let parsed = parse_tracks_json(with_extra).unwrap();
        assert_eq!(
            parsed,
            vec![
                Track {
                    id: "x1".into(),
                    title: "Tết".into(),
                    meta: String::new(),
                    thumb: None,
                },
                Track {
                    id: "x2".into(),
                    title: "Cũ".into(),
                    meta: "[2:00]".into(),
                    thumb: None,
                },
            ]
        );

        assert!(parse_tracks_json("{\"id\":\"not_an_array\"}").is_err());
        assert!(parse_tracks_json("[{\"title\":\"missing id\"}]").is_err());
    }

    #[test]
    fn test_playlist_crud_temp_dir() {
        let dir = env::temp_dir().join(format!("sonalite_test_pl_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let tracks = vec![Track {
            id: "v1".into(),
            title: "Lạc Trôi".into(),
            meta: "[4:32]".into(),
            thumb: None,
        }];
        let path = save_playlist(&dir, "Chill Mix", &tracks).unwrap();
        assert_eq!(list_playlists(&dir), vec!["Chill Mix".to_string()]);
        assert_eq!(load_playlist(&path).unwrap(), tracks);
        delete_playlist(&dir, "Chill Mix").unwrap();
        assert!(list_playlists(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_append_to_playlist_deduplicates() {
        let dir = env::temp_dir().join(format!("sonalite_test_pl_append_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let initial = vec![Track {
            id: "v1".into(),
            title: "Bài 1".into(),
            meta: String::new(),
            thumb: None,
        }];
        let path = save_playlist(&dir, "MyList", &initial).unwrap();

        let incoming = vec![
            Track {
                id: "v1".into(),
                title: "Bài 1 dup".into(),
                meta: String::new(),
                thumb: None,
            },
            Track {
                id: "v2".into(),
                title: "Bài 2".into(),
                meta: String::new(),
                thumb: None,
            },
            Track {
                id: "v2".into(),
                title: "Bài 2 dup".into(),
                meta: String::new(),
                thumb: None,
            },
        ];
        let (added, skipped) = append_to_playlist(&dir, "MyList", &incoming).unwrap();
        assert_eq!((added, skipped), (1, 2));

        let loaded = load_playlist(&path).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].id, "v1");
        assert_eq!(loaded[1].id, "v2");

        assert!(append_to_playlist(&dir, "Missing", &incoming).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
