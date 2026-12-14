use std::env;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::settings::{cookie_browser, tr, CookieBrowser};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DEFAULT_TIMEOUT_SECS: u64 = 25;
const MAX_THUMB_BYTES: usize = 512 * 1024;
const MAX_SPOTIFY_HTML_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub meta: String,
    pub thumb: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchSource {
    YouTube,
    SoundCloud,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputKind {
    Single(String),
    Playlist(String),
    Search(String),
    SpotifyTrack(String),
    SpotifyCollection { kind: &'static str, id: String },
}

pub fn unescape_json_string(token: &str) -> Option<String> {
    let trimmed = token.trim();
    if trimmed.is_empty() || trimmed == "null" || trimmed == "NA" {
        return None;
    }

    let inner = match trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Some(s) => s,
        None => return Some(trimmed.to_string()),
    };

    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let esc = chars.next()?;
        match esc {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '/' => out.push('/'),
            'b' => out.push('\u{0008}'),
            'f' => out.push('\u{000C}'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'u' => {
                let hi = take_hex4(&mut chars)?;
                if (0xD800..=0xDBFF).contains(&hi) {
                    if chars.next() == Some('\\') && chars.next() == Some('u') {
                        if let Some(lo) = take_hex4(&mut chars) {
                            if let Some(Ok(cp)) = char::decode_utf16([hi, lo]).next() {
                                out.push(cp);
                                continue;
                            }
                        }
                    }
                    out.push('\u{FFFD}');
                } else if let Some(cp) = char::from_u32(hi as u32) {
                    out.push(cp);
                } else {
                    out.push('\u{FFFD}');
                }
            }
            other => out.push(other),
        }
    }
    Some(out)
}

fn take_hex4<I: Iterator<Item = char>>(chars: &mut I) -> Option<u16> {
    let mut val = 0u16;
    for _ in 0..4 {
        let digit = chars.next()?.to_digit(16)? as u16;
        val = (val << 4) | digit;
    }
    Some(val)
}

fn url_host(url: &str) -> Option<&str> {
    let after_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host_end = after_scheme
        .find(|c| c == '/' || c == '?' || c == '#')
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..host_end];
    let host = if authority.starts_with('[') {
        authority
    } else {
        authority.split(':').next().unwrap_or(authority)
    };
    (!host.is_empty()).then_some(host)
}

fn is_soundcloud_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("soundcloud.com")
        || host.to_ascii_lowercase().ends_with(".soundcloud.com")
}

fn is_youtube_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    matches!(
        h.as_str(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtu.be"
    )
}

/// Checks whether `raw` is a single-line, bounded, safe YouTube, SoundCloud, or Spotify media URL.
pub fn is_supported_media_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 || trimmed.contains(['\n', '\r']) {
        return false;
    }
    if !is_safe_url(trimmed, false) {
        return false;
    }
    if let Some(sp) = parse_spotify_url(trimmed) {
        return sp.is_ok();
    }
    url_host(trimmed)
        .map(|h| is_youtube_host(h) || is_soundcloud_host(h))
        .unwrap_or(false)
}

fn is_safe_url(url: &str, https_only: bool) -> bool {
    let valid_scheme = if https_only {
        url.starts_with("https://")
    } else {
        url.starts_with("https://") || url.starts_with("http://")
    };
    valid_scheme
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
        && url_host(url).is_some()
}

fn is_valid_spotify_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn parse_spotify_url(url: &str) -> Option<Result<InputKind, String>> {
    let host = url_host(url)?;
    if !host.eq_ignore_ascii_case("open.spotify.com") {
        return None;
    }
    let after_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let path_start = after_scheme.find('/').unwrap_or(after_scheme.len());
    let raw_path = &after_scheme[path_start..];
    let clean_path = raw_path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_matches('/');

    let mut segs: Vec<&str> = clean_path.split('/').filter(|s| !s.is_empty()).collect();
    if segs
        .first()
        .is_some_and(|s| s.len() >= 5 && s[..5].eq_ignore_ascii_case("intl-"))
    {
        segs.remove(0);
    }

    let res = match segs.as_slice() {
        [kind, id] if is_valid_spotify_id(id) && kind.eq_ignore_ascii_case("track") => {
            Ok(InputKind::SpotifyTrack((*id).to_string()))
        }
        [kind, id] if is_valid_spotify_id(id) && kind.eq_ignore_ascii_case("playlist") => {
            Ok(InputKind::SpotifyCollection {
                kind: "playlist",
                id: (*id).to_string(),
            })
        }
        [kind, id] if is_valid_spotify_id(id) && kind.eq_ignore_ascii_case("album") => {
            Ok(InputKind::SpotifyCollection {
                kind: "album",
                id: (*id).to_string(),
            })
        }
        _ => Err(tr(
            "Link Spotify chỉ hỗ trợ bài hát (track), playlist hoặc album.",
            "Spotify links only support tracks, playlists, or albums.",
        )
        .to_string()),
    };
    Some(res)
}

pub fn classify_input(
    query: &str,
    source: SearchSource,
    search_limit: usize,
) -> Result<InputKind, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(tr(
            "Vui lòng nhập link hoặc từ khóa.",
            "Please enter a link or search keywords.",
        )
        .to_string());
    }

    if is_safe_url(trimmed, false) {
        if let Some(sp) = parse_spotify_url(trimmed) {
            return sp;
        }
        if let Some(host) = url_host(trimmed) {
            let after_scheme = trimmed
                .strip_prefix("https://")
                .or_else(|| trimmed.strip_prefix("http://"))
                .unwrap_or("");
            let no_frag = after_scheme.split('#').next().unwrap_or("");
            if is_soundcloud_host(host) {
                let path = no_frag.split('?').next().unwrap_or("");
                if path.to_ascii_lowercase().contains("/sets/") {
                    return Ok(InputKind::Playlist(trimmed.to_string()));
                }
                return Ok(InputKind::Single(trimmed.to_string()));
            }
            if let Some((_, qs)) = no_frag.split_once('?') {
                let has_list = qs.split('&').any(|pair| {
                    pair.strip_prefix("list=")
                        .map(|v| !v.is_empty())
                        .unwrap_or(false)
                });
                if has_list {
                    return Ok(InputKind::Playlist(trimmed.to_string()));
                }
            }
            return Ok(InputKind::Single(trimmed.to_string()));
        }
    }

    if let Some(prefix) = trimmed.get(..3) {
        let engine = if prefix.eq_ignore_ascii_case("sc:") {
            Some("scsearch")
        } else if prefix.eq_ignore_ascii_case("yt:") {
            Some("ytsearch")
        } else {
            None
        };
        if let Some(eng) = engine {
            let rest = trimmed[3..].trim();
            if rest.is_empty() {
                return Err(tr(
                    "Vui lòng nhập từ khóa sau tiền tố.",
                    "Please enter keywords after the prefix.",
                )
                .to_string());
            }
            return Ok(InputKind::Search(format!("{eng}{search_limit}:{rest}")));
        }
    }

    let eng = match source {
        SearchSource::YouTube => "ytsearch",
        SearchSource::SoundCloud => "scsearch",
    };
    Ok(InputKind::Search(format!("{eng}{search_limit}:{trimmed}")))
}

pub fn find_ytdlp_in(
    exe_dir: Option<&Path>,
    path_env: Option<&str>,
    local_appdata: Option<&str>,
) -> Result<PathBuf, String> {
    if let Some(dir) = exe_dir {
        let local = dir.join("yt-dlp.exe");
        if local.is_file() {
            return Ok(local);
        }
    }

    if let Some(paths) = path_env {
        for dir in env::split_paths(paths) {
            for name in ["yt-dlp.exe", "yt-dlp"] {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Ok(cand);
                }
            }
        }
    }

    if let Some(local) = local_appdata {
        let winget = Path::new(local)
            .join("Microsoft")
            .join("WinGet")
            .join("Links")
            .join("yt-dlp.exe");
        if winget.is_file() {
            return Ok(winget);
        }
    }

    Err(tr(
        "Không tìm thấy yt-dlp.exe. Hãy cài đặt yt-dlp trước.",
        "yt-dlp.exe not found. Please install yt-dlp first.",
    )
    .to_string())
}

pub fn find_ytdlp() -> Result<PathBuf, String> {
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let path_env = env::var("PATH").ok();
    let local_appdata = env::var("LOCALAPPDATA").ok();
    find_ytdlp_in(exe_dir.as_deref(), path_env.as_deref(), local_appdata.as_deref())
}

pub fn cookies_args_for(dirs: &[PathBuf], browser: CookieBrowser) -> Vec<String> {
    if let Some(b) = browser.ytdlp_arg() {
        return vec!["--cookies-from-browser".to_string(), b.to_string()];
    }
    for dir in dirs {
        let cand = dir.join("cookies.txt");
        if cand.is_file() {
            return vec!["--cookies".to_string(), cand.to_string_lossy().into_owned()];
        }
    }
    Vec::new()
}

#[cfg(test)]
pub fn cookies_args(dirs: &[PathBuf]) -> Vec<String> {
    cookies_args_for(dirs, CookieBrowser::None)
}

pub fn format_ytdlp_error(stderr: &str, stdout: &str) -> String {
    let lower = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    if lower.contains("sign in to confirm") {
        return tr(
            "YouTube cần đăng nhập: mở Cài đặt → chọn cookies",
            "YouTube sign-in required: open Settings → cookies",
        )
        .to_string();
    }
    if lower.contains("dpapi") || lower.contains("cookie database") {
        return tr(
            "Trình duyệt đang khóa cookie: đóng trình duyệt hoặc dùng cookies.txt",
            "Browser locked cookies: close browser or import cookies.txt",
        )
        .to_string();
    }
    if lower.contains("could not find") && lower.contains("cookie") {
        return tr(
            "Không tìm thấy hồ sơ trình duyệt: chọn trình duyệt khác hoặc cookies.txt",
            "Browser profile not found: pick another browser or cookies.txt",
        )
        .to_string();
    }
    stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .last()
        .unwrap_or_else(|| tr("Lỗi yt-dlp không xác định", "Unknown yt-dlp error"))
        .to_string()
}

fn default_cookies_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    if let Ok(cwd) = env::current_dir() {
        if !dirs.contains(&cwd) {
            dirs.push(cwd);
        }
    }
    dirs
}

fn run_ytdlp(args: &[&str], timeout_secs: u64) -> Result<String, String> {
    run_ytdlp_with_cookies(args, timeout_secs, true)
}

fn run_ytdlp_with_cookies(
    args: &[&str],
    timeout_secs: u64,
    use_cookies: bool,
) -> Result<String, String> {
    let bin = find_ytdlp()?;
    let cookie_flags = if use_cookies {
        cookies_args_for(&default_cookies_dirs(), cookie_browser())
    } else {
        Vec::new()
    };

    let mut cmd = Command::new(bin);
    cmd.arg("--no-warnings")
        .args(&cookie_flags)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{}: {e}", tr("Không chạy được yt-dlp", "Failed to run yt-dlp")))?;

    let mut stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| tr("Thiếu stdout từ yt-dlp", "Missing stdout from yt-dlp").to_string())?;
    let mut stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| tr("Thiếu stderr từ yt-dlp", "Missing stderr from yt-dlp").to_string())?;

    let out_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        buf
    });
    let err_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(tr("yt-dlp quá thời gian chờ.", "yt-dlp timed out.").to_string());
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{}: {e}", tr("Lỗi theo dõi yt-dlp", "Failed to monitor yt-dlp")));
            }
        }
    };

    let out_bytes = out_handle.join().unwrap_or_default();
    let err_bytes = err_handle.join().unwrap_or_default();
    let stdout = String::from_utf8_lossy(&out_bytes).into_owned();
    let stderr = String::from_utf8_lossy(&err_bytes).into_owned();

    if !status.success() {
        return Err(format_ytdlp_error(&stderr, &stdout));
    }

    Ok(stdout)
}

fn format_meta(tag: Option<&str>, dur: Option<&str>, artist: Option<&str>) -> String {
    let mut parts = Vec::with_capacity(3);
    if let Some(t) = tag.filter(|s| !s.is_empty()) {
        parts.push(t);
    }
    if let Some(d) = dur.filter(|s| !s.is_empty() && *s != "NA") {
        parts.push(d);
    }
    if let Some(a) = artist.filter(|s| !s.is_empty() && *s != "NA") {
        parts.push(a);
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("[{}]", parts.join(" · "))
    }
}

fn normalize_text(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c == '\u{00A0}' || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_ms(ms: u64) -> String {
    let total = ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

enum JsonVal {
    Null,
    Bool,
    Num(u64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

impl JsonVal {
    fn get(&self, key: &str) -> Option<&JsonVal> {
        match self {
            JsonVal::Obj(entries) => entries.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn path(&self, keys: &[&str]) -> Option<&JsonVal> {
        let mut cur = self;
        for k in keys {
            cur = cur.get(k)?;
        }
        Some(cur)
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            JsonVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            JsonVal::Num(n) => Some(*n),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonVal]> {
        match self {
            JsonVal::Arr(v) => Some(v.as_slice()),
            _ => None,
        }
    }
}

struct MiniJson<'a> {
    bytes: &'a [u8],
    src: &'a str,
    pos: usize,
}

impl<'a> MiniJson<'a> {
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

    fn parse_str_token(&mut self) -> Result<String, String> {
        self.skip_ws();
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(tr("JSON không hợp lệ.", "Invalid JSON.").to_string());
        }
        let start = self.pos;
        self.pos += 1;
        let mut esc = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                return unescape_json_string(&self.src[start..self.pos])
                    .ok_or_else(|| tr("Chuỗi JSON không hợp lệ.", "Invalid JSON string.").to_string());
            }
        }
        Err(tr("Chuỗi JSON chưa đóng.", "Unterminated JSON string.").to_string())
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonVal, String> {
        if depth > 64 {
            return Err(tr("JSON quá sâu.", "JSON nesting too deep.").to_string());
        }
        self.skip_ws();
        let &b = self
            .bytes
            .get(self.pos)
            .ok_or_else(|| tr("JSON kết thúc bất ngờ.", "Unexpected end of JSON.").to_string())?;
        match b {
            b'"' => Ok(JsonVal::Str(self.parse_str_token()?)),
            b'{' => {
                self.pos += 1;
                self.skip_ws();
                let mut entries = Vec::new();
                if self.bytes.get(self.pos) == Some(&b'}') {
                    self.pos += 1;
                    return Ok(JsonVal::Obj(entries));
                }
                loop {
                    let key = self.parse_str_token()?;
                    self.skip_ws();
                    if self.bytes.get(self.pos) != Some(&b':') {
                        return Err(tr("JSON thiếu ':'.", "Missing ':' in JSON.").to_string());
                    }
                    self.pos += 1;
                    let val = self.parse_value(depth + 1)?;
                    entries.push((key, val));
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(&b',') => self.pos += 1,
                        Some(&b'}') => {
                            self.pos += 1;
                            return Ok(JsonVal::Obj(entries));
                        }
                        _ => return Err(tr("JSON object không hợp lệ.", "Invalid JSON object.").to_string()),
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                self.skip_ws();
                let mut items = Vec::new();
                if self.bytes.get(self.pos) == Some(&b']') {
                    self.pos += 1;
                    return Ok(JsonVal::Arr(items));
                }
                loop {
                    items.push(self.parse_value(depth + 1)?);
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(&b',') => self.pos += 1,
                        Some(&b']') => {
                            self.pos += 1;
                            return Ok(JsonVal::Arr(items));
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
                let tok = &self.src[start..self.pos];
                match tok {
                    "null" => Ok(JsonVal::Null),
                    "true" | "false" => Ok(JsonVal::Bool),
                    _ => {
                        let int_part = tok.split(['.', 'e', 'E']).next().unwrap_or("");
                        Ok(JsonVal::Num(int_part.parse::<u64>().unwrap_or(0)))
                    }
                }
            }
        }
    }
}

fn pick_spotify_cover(entity: &JsonVal) -> Option<String> {
    let sources = entity
        .path(&["visualIdentity", "image"])
        .or_else(|| entity.path(&["coverArt", "sources"]))
        .and_then(JsonVal::as_array)?;

    let mut best_under_640: Option<(u64, String)> = None;
    let mut best_any: Option<(u64, String)> = None;
    for item in sources {
        let Some(url) = item.get("url").and_then(JsonVal::as_str) else {
            continue;
        };
        if !is_safe_url(url, true) {
            continue;
        }
        let w = item
            .get("maxWidth")
            .or_else(|| item.get("width"))
            .and_then(JsonVal::as_u64)
            .unwrap_or(0);
        if w <= 640 && best_under_640.as_ref().is_none_or(|(bw, _)| w >= *bw) {
            best_under_640 = Some((w, url.to_string()));
        }
        if best_any.as_ref().is_none_or(|(bw, _)| w >= *bw) {
            best_any = Some((w, url.to_string()));
        }
    }
    best_under_640.or(best_any).map(|(_, u)| u)
}

// shortcut: relies on Spotify public /embed/ __NEXT_DATA__ (capped at 100 tracks); upgrade to official API if Spotify changes embed markup
pub fn parse_spotify_embed_html(html: &str) -> Result<(Option<String>, Vec<Track>), String> {
    let marker_pos = html
        .find(r#"id="__NEXT_DATA__""#)
        .ok_or_else(|| {
            tr(
                "Không tìm thấy dữ liệu Spotify (__NEXT_DATA__).",
                "Spotify data (__NEXT_DATA__) not found.",
            )
            .to_string()
        })?;
    let after_marker = &html[marker_pos..];
    let gt_rel = after_marker
        .find('>')
        .ok_or_else(|| tr("HTML Spotify không hợp lệ.", "Invalid Spotify HTML.").to_string())?;
    let json_start = &after_marker[gt_rel + 1..];
    let end_rel = json_start.find("</script>").ok_or_else(|| {
        tr(
            "Thiếu thẻ đóng </script> trong trang Spotify.",
            "Missing </script> closing tag in Spotify page.",
        )
        .to_string()
    })?;
    let json_str = json_start[..end_rel].trim();

    let root = MiniJson::new(json_str).parse_value(0)?;
    let entity = root
        .path(&["props", "pageProps", "state", "data", "entity"])
        .ok_or_else(|| {
            tr(
                "Không đọc được thông tin bài hát/playlist từ Spotify.",
                "Failed to read track/playlist info from Spotify.",
            )
            .to_string()
        })?;

    let entity_name = entity
        .get("name")
        .or_else(|| entity.get("title"))
        .and_then(JsonVal::as_str)
        .map(normalize_text)
        .unwrap_or_default();
    let cover = pick_spotify_cover(entity);

    if let Some(list) = entity.get("trackList").and_then(JsonVal::as_array) {
        let mut tracks = Vec::with_capacity(list.len());
        for item in list {
            let title = item
                .get("title")
                .and_then(JsonVal::as_str)
                .map(normalize_text)
                .unwrap_or_default();
            if title.is_empty() {
                continue;
            }
            let artist = item
                .get("subtitle")
                .and_then(JsonVal::as_str)
                .map(normalize_text)
                .unwrap_or_default();
            let dur = item
                .get("duration")
                .and_then(JsonVal::as_u64)
                .filter(|&ms| ms > 0)
                .map(format_ms);
            let query = if artist.is_empty() {
                title.clone()
            } else {
                format!("{artist} - {title}")
            };
            let meta = format_meta(
                Some("SP"),
                dur.as_deref(),
                (!artist.is_empty()).then_some(artist.as_str()),
            );
            tracks.push(Track {
                id: format!("sp:{query}"),
                title,
                meta,
                thumb: cover.clone(),
            });
        }
        if tracks.is_empty() {
            return Err(tr(
                "Không tìm thấy bài hát nào trong link Spotify này.",
                "No tracks found in this Spotify link.",
            )
            .to_string());
        }
        let pl_title = (!entity_name.is_empty()).then_some(entity_name);
        return Ok((pl_title, tracks));
    }

    if entity_name.is_empty() {
        return Err(tr(
            "Không đọc được tên bài hát Spotify.",
            "Could not read Spotify track name.",
        )
        .to_string());
    }
    let artists_joined = entity
        .get("artists")
        .and_then(JsonVal::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("name").and_then(JsonVal::as_str))
                .map(normalize_text)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let artist = if !artists_joined.is_empty() {
        artists_joined
    } else {
        entity
            .get("subtitle")
            .and_then(JsonVal::as_str)
            .map(normalize_text)
            .unwrap_or_default()
    };
    let dur = entity
        .get("duration")
        .and_then(JsonVal::as_u64)
        .filter(|&ms| ms > 0)
        .map(format_ms);
    let query = if artist.is_empty() {
        entity_name.clone()
    } else {
        format!("{artist} - {entity_name}")
    };
    let meta = format_meta(
        Some("SP"),
        dur.as_deref(),
        (!artist.is_empty()).then_some(artist.as_str()),
    );
    Ok((
        None,
        vec![Track {
            id: format!("sp:{query}"),
            title: entity_name,
            meta,
            thumb: cover,
        }],
    ))
}

pub(crate) fn fetch_url_bytes(
    url: &str,
    max_bytes: usize,
    timeout_secs: u64,
    user_agent: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("curl.exe");
    let timeout_str = timeout_secs.to_string();
    cmd.args(["-fsSL", "--max-time", &timeout_str]);
    if let Some(ua) = user_agent {
        cmd.args(["-A", ua]);
    }
    cmd.args(["--", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{}: {e}", tr("Không chạy được curl.exe", "Failed to run curl.exe")))?;

    let mut stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| tr("Thiếu stdout từ curl.exe", "Missing stdout from curl.exe").to_string())?;
    let reader_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe
            .by_ref()
            .take((max_bytes + 1) as u64)
            .read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(timeout_secs + 3);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader_handle.join();
                    return Err(tr("Tải dữ liệu quá thời gian chờ.", "Data download timed out.").to_string());
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{}: {e}", tr("Lỗi tải dữ liệu", "Data download error")));
            }
        }
    };

    let bytes = reader_handle.join().unwrap_or_default();
    if !status.success() || bytes.is_empty() {
        return Err(tr("Không tải được dữ liệu hợp lệ.", "Failed to download valid data.").to_string());
    }
    if bytes.len() > max_bytes {
        return Err(tr(
            "Dữ liệu tải về vượt quá giới hạn kích thước.",
            "Downloaded data exceeds size limit.",
        )
        .to_string());
    }
    Ok(bytes)
}

fn extract_spotify(kind: &str, id: &str) -> Result<(Option<String>, Vec<Track>), String> {
    let url = format!("https://open.spotify.com/embed/{kind}/{id}");
    let bytes = fetch_url_bytes(&url, MAX_SPOTIFY_HTML_BYTES, 12, Some("Mozilla/5.0"))?;
    let html = String::from_utf8_lossy(&bytes);
    parse_spotify_embed_html(&html)
}

pub fn parse_tracks_and_playlist_title(stdout: &str) -> (Option<String>, Vec<Track>) {
    let mut playlist_title: Option<String> = None;
    let mut tracks = Vec::new();
    for raw in stdout.lines() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let mut parts = line.splitn(7, '\t');
        let raw_id = parts
            .next()
            .and_then(unescape_json_string)
            .unwrap_or_default()
            .trim()
            .to_string();
        let title = parts
            .next()
            .and_then(unescape_json_string)
            .unwrap_or_default()
            .trim()
            .to_string();
        let dur = parts
            .next()
            .and_then(unescape_json_string)
            .unwrap_or_default()
            .trim()
            .to_string();
        let channel = parts
            .next()
            .and_then(unescape_json_string)
            .unwrap_or_default()
            .trim()
            .to_string();
        let pl_title = parts
            .next()
            .and_then(unescape_json_string)
            .unwrap_or_default()
            .trim()
            .to_string();
        let webpage_url = parts
            .next()
            .and_then(unescape_json_string)
            .unwrap_or_default()
            .trim()
            .to_string();
        let thumbnail = parts
            .next()
            .and_then(unescape_json_string)
            .unwrap_or_default()
            .trim()
            .to_string();

        if playlist_title.is_none() && !pl_title.is_empty() && pl_title != "NA" {
            playlist_title = Some(pl_title);
        }

        let is_sc = url_host(&webpage_url)
            .map(is_soundcloud_host)
            .unwrap_or(false);
        let effective_id = if is_sc && is_safe_url(&webpage_url, false) {
            webpage_url
        } else {
            raw_id
        };

        if effective_id.is_empty() || effective_id == "NA" {
            continue;
        }
        if title == "[Deleted video]" || title == "[Private video]" {
            continue;
        }

        let thumb = if is_sc && is_safe_url(&thumbnail, true) {
            Some(thumbnail)
        } else {
            None
        };
        let meta = format_meta(
            is_sc.then_some("SC"),
            Some(dur.as_str()),
            Some(channel.as_str()),
        );

        tracks.push(Track {
            title: if title.is_empty() || title == "NA" {
                effective_id.clone()
            } else {
                title
            },
            id: effective_id,
            meta,
            thumb,
        });
    }
    (playlist_title, tracks)
}

#[allow(dead_code)]
pub fn parse_tracks_output(stdout: &str) -> Vec<Track> {
    parse_tracks_and_playlist_title(stdout).1
}

pub fn extract_tracks(
    query: &str,
    source: SearchSource,
    search_limit: usize,
) -> Result<(InputKind, Option<String>, Vec<Track>), String> {
    let kind = classify_input(query, source, search_limit)?;
    if let InputKind::SpotifyTrack(ref id) = kind {
        let (pl_title, tracks) = extract_spotify("track", id)?;
        return Ok((kind, pl_title, tracks));
    }
    if let InputKind::SpotifyCollection { kind: k, ref id } = kind {
        let (pl_title, tracks) = extract_spotify(k, id)?;
        return Ok((kind, pl_title, tracks));
    }

    // Use %(...)j so yt-dlp emits pure ASCII JSON-escaped strings immune to Windows cp1252.
    let fmt = "%(id)j\t%(title)j\t%(duration_string)j\t%(channel,uploader)j\t%(playlist_title)j\t%(webpage_url,url)j\t%(thumbnail)j";
    let stdout = match &kind {
        InputKind::Playlist(target) => run_ytdlp(
            &["--flat-playlist", "--playlist-end", "50", "--print", fmt, "--", target],
            DEFAULT_TIMEOUT_SECS,
        )?,
        InputKind::Single(target) => {
            if url_host(target).map(is_soundcloud_host).unwrap_or(false) {
                run_ytdlp(
                    &["--no-playlist", "--print", fmt, "--", target],
                    DEFAULT_TIMEOUT_SECS,
                )?
            } else {
                run_ytdlp(
                    &["--no-playlist", "--flat-playlist", "--print", fmt, "--", target],
                    DEFAULT_TIMEOUT_SECS,
                )?
            }
        }
        InputKind::Search(target) => run_ytdlp(
            &["--flat-playlist", "--print", fmt, "--", target],
            DEFAULT_TIMEOUT_SECS,
        )?,
        InputKind::SpotifyTrack(_) | InputKind::SpotifyCollection { .. } => unreachable!(),
    };

    let (playlist_title, tracks) = parse_tracks_and_playlist_title(&stdout);
    if tracks.is_empty() {
        return Err(tr("Không tìm thấy bài hát nào.", "No tracks found.").to_string());
    }
    Ok((kind, playlist_title, tracks))
}

pub fn parse_audio_and_thumb_output(stdout: &str) -> Result<(String, Option<String>), String> {
    let mut lines = stdout.lines().map(str::trim).filter(|l| !l.is_empty());
    let thumb_tok = lines.next().ok_or_else(|| {
        tr(
            "Không lấy được URL luồng âm thanh.",
            "Could not get audio stream URL.",
        )
        .to_string()
    })?;
    let thumb = unescape_json_string(thumb_tok)
        .map(|s| s.trim().to_string())
        .filter(|u| is_safe_url(u, true));
    let url = lines
        .next()
        .filter(|l| !l.is_empty() && *l != "NA")
        .ok_or_else(|| {
            tr(
                "Không lấy được URL luồng âm thanh.",
                "Could not get audio stream URL.",
            )
            .to_string()
        })?;
    Ok((url.to_string(), thumb))
}

const AUDIO_FORMAT_SELECTOR: &str =
    "bestaudio[protocol^=https][protocol!=m3u8_native][protocol!=m3u8]/bestaudio[protocol!=m3u8_native][protocol!=m3u8]/bestaudio/best";

fn run_ytdlp_audio_url_with(
    target: &str,
    extra_args: &[&str],
    use_cookies: bool,
) -> Result<(String, Option<String>), String> {
    let mut args = Vec::with_capacity(extra_args.len() + 9);
    args.push("--no-playlist");
    args.extend_from_slice(extra_args);
    args.extend_from_slice(&[
        "-f",
        AUDIO_FORMAT_SELECTOR,
        "--print",
        "%(thumbnail)j",
        "--print",
        "urls",
        "--",
        target,
    ]);
    let stdout = run_ytdlp_with_cookies(&args, DEFAULT_TIMEOUT_SECS, use_cookies)?;
    parse_audio_and_thumb_output(&stdout)
}

fn run_ytdlp_audio_url(target: &str) -> Result<(String, Option<String>), String> {
    run_ytdlp_audio_url_with(target, &[], true)
}

pub fn is_youtube_track_id(track_id: &str) -> bool {
    if track_id.starts_with("sp:") {
        return false;
    }
    if track_id.starts_with("https://") || track_id.starts_with("http://") {
        return is_safe_url(track_id, false) && url_host(track_id).is_some_and(is_youtube_host);
    }
    is_valid_video_id(track_id)
}

pub fn extract_audio_url(track_id: &str) -> Result<(String, Option<String>), String> {
    if let Some(raw_q) = track_id.strip_prefix("sp:") {
        let q = normalize_text(raw_q);
        if q.is_empty() {
            return Err(tr("Thiếu thông tin bài hát Spotify.", "Missing Spotify track info.").to_string());
        }
        let yt_query = format!("ytsearch1:{q} audio");
        if let Ok(res) = run_ytdlp_audio_url(&yt_query) {
            return Ok(res);
        }
        let sc_query = format!("scsearch1:{q}");
        return run_ytdlp_audio_url(&sc_query);
    }

    if track_id.starts_with("https://") || track_id.starts_with("http://") {
        if !is_safe_url(track_id, false) {
            return Err(tr("URL âm thanh không hợp lệ.", "Invalid audio URL.").to_string());
        }
        return run_ytdlp_audio_url(track_id);
    }

    let watch_url = format!("https://www.youtube.com/watch?v={track_id}");
    run_ytdlp_audio_url(&watch_url)
}

pub fn extract_audio_url_youtube_fallback(track_id: &str) -> Result<(String, Option<String>), String> {
    let extra = ["--extractor-args", "youtube:player_client=tv_simply"];
    if track_id.starts_with("https://") || track_id.starts_with("http://") {
        if !is_safe_url(track_id, false) {
            return Err(tr("URL âm thanh không hợp lệ.", "Invalid audio URL.").to_string());
        }
        return run_ytdlp_audio_url_with(track_id, &extra, false);
    }

    let watch_url = format!("https://www.youtube.com/watch?v={track_id}");
    run_ytdlp_audio_url_with(&watch_url, &extra, false)
}

pub fn is_valid_video_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn fetch_thumbnail_rgba(
    video_id: &str,
    thumb_url: Option<&str>,
) -> Result<(u32, u32, Vec<u8>), String> {
    let url = if let Some(u) = thumb_url {
        if !is_safe_url(u, true) {
            return Err(tr("URL thumbnail không hợp lệ.", "Invalid thumbnail URL.").to_string());
        }
        u.to_string()
    } else if is_valid_video_id(video_id) {
        format!("https://i.ytimg.com/vi/{video_id}/mqdefault.jpg")
    } else {
        return Err(tr("ID video không hợp lệ.", "Invalid video ID.").to_string());
    };

    let bytes = fetch_url_bytes(&url, MAX_THUMB_BYTES, 8, None)?;
    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("{}: {e}", tr("Lỗi giải mã thumbnail", "Thumbnail decode error")))?;
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 || w > 2048 || h > 2048 {
        return Err(tr(
            "Kích thước thumbnail không hợp lệ.",
            "Invalid thumbnail dimensions.",
        )
        .to_string());
    }
    let rgba = img.into_rgba8();
    Ok((w, h, rgba.into_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_classify_input_cases() {
        let yt = SearchSource::YouTube;
        let sc = SearchSource::SoundCloud;

        assert_eq!(
            classify_input("https://www.youtube.com/watch?v=abc", yt, 10).unwrap(),
            InputKind::Single("https://www.youtube.com/watch?v=abc".to_string())
        );
        assert_eq!(
            classify_input("https://music.youtube.com/watch?v=abc", yt, 10).unwrap(),
            InputKind::Single("https://music.youtube.com/watch?v=abc".to_string())
        );
        assert_eq!(
            classify_input("https://youtu.be/abc", yt, 10).unwrap(),
            InputKind::Single("https://youtu.be/abc".to_string())
        );
        assert_eq!(
            classify_input("https://www.youtube.com/playlist?list=PL123", yt, 10).unwrap(),
            InputKind::Playlist("https://www.youtube.com/playlist?list=PL123".to_string())
        );
        assert_eq!(
            classify_input("https://youtu.be/abc?list=RD123", yt, 10).unwrap(),
            InputKind::Playlist("https://youtu.be/abc?list=RD123".to_string())
        );
        assert_eq!(
            classify_input("https://www.youtube.com/watch?v=abc#list=PL123", yt, 10).unwrap(),
            InputKind::Single("https://www.youtube.com/watch?v=abc#list=PL123".to_string())
        );
        assert_eq!(
            classify_input("https://www.youtube.com/watch?playlist=PL123", yt, 10).unwrap(),
            InputKind::Single("https://www.youtube.com/watch?playlist=PL123".to_string())
        );

        // SoundCloud URLs
        assert_eq!(
            classify_input("https://soundcloud.com/artist/track-name", yt, 10).unwrap(),
            InputKind::Single("https://soundcloud.com/artist/track-name".to_string())
        );
        assert_eq!(
            classify_input("https://m.soundcloud.com/artist/sets/chill-mix?utm=1", yt, 10).unwrap(),
            InputKind::Playlist("https://m.soundcloud.com/artist/sets/chill-mix?utm=1".to_string())
        );
        assert_eq!(
            classify_input("https://on.soundcloud.com/abcd1234", yt, 10).unwrap(),
            InputKind::Single("https://on.soundcloud.com/abcd1234".to_string())
        );

        // Spotify URLs (including /intl-xx/ and trailing /)
        assert_eq!(
            classify_input("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC?si=xyz", sc, 10)
                .unwrap(),
            InputKind::SpotifyTrack("4uLU6hMCjMI75M1A2tKUQC".to_string())
        );
        assert_eq!(
            classify_input("https://open.spotify.com/intl-vi/playlist/37i9dQZF1DXcBWIGoYBM5M/", yt, 10)
                .unwrap(),
            InputKind::SpotifyCollection {
                kind: "playlist",
                id: "37i9dQZF1DXcBWIGoYBM5M".to_string(),
            }
        );
        assert_eq!(
            classify_input("https://open.spotify.com/album/1ATL5GLyefJaxhQzSPVrLX", yt, 10)
                .unwrap(),
            InputKind::SpotifyCollection {
                kind: "album",
                id: "1ATL5GLyefJaxhQzSPVrLX".to_string(),
            }
        );
        assert!(classify_input("https://open.spotify.com/artist/4Z8W4fKeB5YxbusRsdQVPb", yt, 10).is_err());

        // Keyword searches & source prefixes
        assert_eq!(
            classify_input("Sơn Tùng M-TP", yt, 10).unwrap(),
            InputKind::Search("ytsearch10:Sơn Tùng M-TP".to_string())
        );
        assert_eq!(
            classify_input("Lofi Chill", sc, 10).unwrap(),
            InputKind::Search("scsearch10:Lofi Chill".to_string())
        );
        assert_eq!(
            classify_input("sc: Đen Vâu", yt, 10).unwrap(),
            InputKind::Search("scsearch10:Đen Vâu".to_string())
        );
        assert_eq!(
            classify_input("YT: Hà Anh Tuấn", sc, 10).unwrap(),
            InputKind::Search("ytsearch10:Hà Anh Tuấn".to_string())
        );
        assert!(classify_input("sc:", yt, 10).is_err());
        assert!(classify_input("   ", yt, 10).is_err());
    }

    #[test]
    fn test_unescape_json_string_vietnamese_emoji_and_null() {
        assert_eq!(
            unescape_json_string(r#""Nh\u1ea1c Chill Nh\u1eb9 Nh\u00e0ng \uD83C\uDFB5""#).as_deref(),
            Some("Nhạc Chill Nhẹ Nhàng 🎵")
        );
        assert_eq!(unescape_json_string("null"), None);
        assert_eq!(unescape_json_string("NA"), None);
        assert_eq!(unescape_json_string(r#""null""#).as_deref(), Some("null"));
        assert_eq!(
            unescape_json_string(r#""A\/B\t\"C\"\\D""#).as_deref(),
            Some("A/B\t\"C\"\\D")
        );
    }

    #[test]
    fn test_parse_tracks_output_utf8_and_filters() {
        let raw = "\"id1\"\t\"L\\u1ea1c Tr\\u00f4i\"\t\"4:32\"\t\"S\\u01a1n T\\u00f9ng M-TP\"\n\
                   NA\t\"[Private video]\"\tnull\tnull\n\
                   \"id2\"\t\"[Deleted video]\"\t\"1:00\"\t\"Ch\"\n\
                   \"id3\"\t\"N\\u01a1i N\\u00e0y C\\u00f3 Anh\"\tnull\t\"M-TP\"\n\
                   \"id4\"\t\"Solo Track\"\tnull\tnull\n";
        let tracks = parse_tracks_output(raw);
        assert_eq!(
            tracks,
            vec![
                Track {
                    id: "id1".into(),
                    title: "Lạc Trôi".into(),
                    meta: "[4:32 · Sơn Tùng M-TP]".into(),
                    thumb: None,
                },
                Track {
                    id: "id3".into(),
                    title: "Nơi Này Có Anh".into(),
                    meta: "[M-TP]".into(),
                    thumb: None,
                },
                Track {
                    id: "id4".into(),
                    title: "Solo Track".into(),
                    meta: String::new(),
                    thumb: None,
                },
            ]
        );
    }

    #[test]
    fn test_parse_soundcloud_7col_and_stub_fallback() {
        let raw = "\"12345\"\t\"Đen - Lối Nhỏ\"\t\"4:12\"\t\"Đen Vâu\"\t\"Mix 2026\"\t\"https://soundcloud.com/den/loi-nho\"\t\"https://i1.sndcdn.com/artworks-abc-t500x500.jpg\"\n\
                   NA\tNA\tnull\tnull\t\"Mix 2026\"\t\"https://api.soundcloud.com/tracks/999\"\tnull\n";
        let (pl_title, tracks) = parse_tracks_and_playlist_title(raw);
        assert_eq!(pl_title.as_deref(), Some("Mix 2026"));
        assert_eq!(
            tracks,
            vec![
                Track {
                    id: "https://soundcloud.com/den/loi-nho".into(),
                    title: "Đen - Lối Nhỏ".into(),
                    meta: "[SC · 4:12 · Đen Vâu]".into(),
                    thumb: Some("https://i1.sndcdn.com/artworks-abc-t500x500.jpg".into()),
                },
                Track {
                    id: "https://api.soundcloud.com/tracks/999".into(),
                    title: "https://api.soundcloud.com/tracks/999".into(),
                    meta: "[SC]".into(),
                    thumb: None,
                },
            ]
        );
    }

    #[test]
    fn test_parse_spotify_embed_html_track_and_playlist() {
        let single_html = r#"<html><body><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"type":"track","name":"N\u00e0ng Th\u01a1","duration":254000,"artists":[{"name":"Ho\u00e0ng D\u0169ng"}],"visualIdentity":{"image":[{"url":"https://i.scdn.co/image/64","maxWidth":64},{"url":"https://i.scdn.co/image/640","maxWidth":640}]}}}}}}}</script></body></html>"#;
        let (pl, tracks) = parse_spotify_embed_html(single_html).unwrap();
        assert_eq!(pl, None);
        assert_eq!(
            tracks,
            vec![Track {
                id: "sp:Hoàng Dũng - Nàng Thơ".into(),
                title: "Nàng Thơ".into(),
                meta: "[SP · 4:14 · Hoàng Dũng]".into(),
                thumb: Some("https://i.scdn.co/image/640".into()),
            }]
        );

        let playlist_html = r#"<script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"type":"playlist","name":"Nh\u1ea1c Chill Vi\u1ec7t","coverArt":{"sources":[{"url":"https://i.scdn.co/cover300","width":300}]},"trackList":[{"title":"B\u00e0i 1\n","subtitle":"S\u01a1n T\u00f9ng,\u00a0Onionn","duration":185000},{"title":"","subtitle":"Skip","duration":1000}]}}}}}}</script>"#;
        let (pl2, tracks2) = parse_spotify_embed_html(playlist_html).unwrap();
        assert_eq!(pl2.as_deref(), Some("Nhạc Chill Việt"));
        assert_eq!(
            tracks2,
            vec![Track {
                id: "sp:Sơn Tùng, Onionn - Bài 1".into(),
                title: "Bài 1".into(),
                meta: "[SP · 3:05 · Sơn Tùng, Onionn]".into(),
                thumb: Some("https://i.scdn.co/cover300".into()),
            }]
        );

        let empty_html = r#"<script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"type":"playlist","name":"Empty","trackList":[]}}}}}}</script>"#;
        assert!(parse_spotify_embed_html(empty_html).is_err());
    }

    #[test]
    fn test_fetch_thumbnail_rejects_unsafe_url() {
        assert!(fetch_thumbnail_rgba("rFZHOHl-L8A", Some("http://insecure.example/a.jpg")).is_err());
        assert!(fetch_thumbnail_rgba("rFZHOHl-L8A", Some("https://bad url/a.jpg")).is_err());
    }

    #[test]
    fn test_parse_audio_and_thumb_output() {
        let ok = "\"https://i1.sndcdn.com/artworks-abc-t500x500.jpg\"\nhttps://cf-hls-media.sndcdn.com/stream.m3u8\nhttps://extra.ignored\n";
        assert_eq!(
            parse_audio_and_thumb_output(ok).unwrap(),
            (
                "https://cf-hls-media.sndcdn.com/stream.m3u8".to_string(),
                Some("https://i1.sndcdn.com/artworks-abc-t500x500.jpg".to_string()),
            )
        );

        let no_thumb = "null\nhttps://example.com/audio.opus\n";
        assert_eq!(
            parse_audio_and_thumb_output(no_thumb).unwrap(),
            ("https://example.com/audio.opus".to_string(), None)
        );

        let unsafe_thumb = "\"http://insecure.example/a.jpg\"\nhttps://example.com/audio.opus\n";
        assert_eq!(
            parse_audio_and_thumb_output(unsafe_thumb).unwrap(),
            ("https://example.com/audio.opus".to_string(), None)
        );

        assert!(parse_audio_and_thumb_output("   \n").is_err());
        assert!(parse_audio_and_thumb_output("\"https://i1.sndcdn.com/a.jpg\"\n").is_err());
        assert!(parse_audio_and_thumb_output("NA\nNA\n").is_err());
    }

    #[test]
    fn test_cookies_args_and_find_ytdlp() {
        let base = env::temp_dir().join(format!("sonalite_test_ext_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        assert!(cookies_args(&[base.clone()]).is_empty());
        let cookie_file = base.join("cookies.txt");
        fs::write(&cookie_file, "# cookies\n").unwrap();
        assert_eq!(
            cookies_args(&[base.clone()]),
            vec!["--cookies".to_string(), cookie_file.to_string_lossy().into_owned()]
        );

        let fake_bin = base.join("yt-dlp.exe");
        fs::write(&fake_bin, b"").unwrap();
        assert_eq!(find_ytdlp_in(Some(&base), None, None).unwrap(), fake_bin);

        // Explicit browser overrides cookies.txt; None uses cookies.txt
        assert_eq!(
            cookies_args_for(&[base.clone()], CookieBrowser::Firefox),
            vec!["--cookies-from-browser".to_string(), "firefox".to_string()]
        );
        assert_eq!(
            cookies_args_for(&[base.clone()], CookieBrowser::None),
            vec!["--cookies".to_string(), cookie_file.to_string_lossy().into_owned()]
        );
        let empty_dir = base.join("empty");
        fs::create_dir_all(&empty_dir).unwrap();
        assert!(cookies_args_for(&[empty_dir], CookieBrowser::None).is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_format_ytdlp_error_hints() {
        let bot = format_ytdlp_error(
            "ERROR: [youtube] BI9HQCzpDgQ: Sign in to confirm you're not a bot.\nextra detail line",
            "",
        );
        assert!(bot.contains("Cài đặt") || bot.contains("Settings"));

        let dpapi = format_ytdlp_error("ERROR: Could not copy Chrome cookie database.", "");
        assert!(dpapi.contains("cookies.txt"));

        let edge = format_ytdlp_error("ERROR: Failed to decrypt with DPAPI", "");
        assert!(edge.contains("cookies.txt"));

        let missing = format_ytdlp_error("ERROR: could not find firefox cookies database in ...", "");
        assert!(missing.contains("cookies.txt"));

        assert_eq!(
            format_ytdlp_error("line 1\nERROR: Video unavailable", ""),
            "ERROR: Video unavailable"
        );
    }

    #[test]
    fn test_parse_playlist_title_utf8() {
        let raw = "\"id1\"\t\"B\\u00e0i 1\"\t\"3:00\"\t\"Artist\"\t\"\"\n\
                   \"id2\"\t\"B\\u00e0i 2\"\t\"4:00\"\t\"Artist\"\t\"Nh\\u1ea1c Chill 2026\"\n";
        let (pl_title, tracks) = parse_tracks_and_playlist_title(raw);
        assert_eq!(pl_title.as_deref(), Some("Nhạc Chill 2026"));
        assert_eq!(tracks.len(), 2);

        let raw_null = "\"id1\"\t\"B\\u00e0i 1\"\tnull\tnull\tnull\n";
        let (none_pl, _) = parse_tracks_and_playlist_title(raw_null);
        assert_eq!(none_pl, None);
    }

    #[test]
    fn test_is_valid_video_id() {
        assert!(is_valid_video_id("rFZHOHl-L8A"));
        assert!(is_valid_video_id("abc_123-XYZ"));
        assert!(!is_valid_video_id(""));
        assert!(!is_valid_video_id("nhạc"));
        assert!(!is_valid_video_id("abc/def"));
        assert!(!is_valid_video_id(&"a".repeat(65)));
    }

    #[test]
    fn test_is_supported_media_url() {
        assert!(is_supported_media_url("https://www.youtube.com/watch?v=rFZHOHl-L8A"));
        assert!(is_supported_media_url("  https://youtu.be/rFZHOHl-L8A  "));
        assert!(is_supported_media_url("https://music.youtube.com/watch?v=abc123"));
        assert!(is_supported_media_url("https://soundcloud.com/artist/track"));
        assert!(is_supported_media_url("https://on.soundcloud.com/abcde"));
        assert!(is_supported_media_url("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC"));
        assert!(is_supported_media_url("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M"));
        assert!(is_supported_media_url("https://open.spotify.com/album/1DFixLWuPkv3KT3TnV35m3"));

        assert!(!is_supported_media_url(""));
        assert!(!is_supported_media_url("   "));
        assert!(!is_supported_media_url("lofi hip hop"));
        assert!(!is_supported_media_url("https://github.com/motly-suana/MotlySCL"));
        assert!(!is_supported_media_url("https://open.spotify.com/artist/12345"));
        assert!(!is_supported_media_url("file:///C:/music/song.mp3"));
        assert!(!is_supported_media_url("javascript:alert(1)"));
        assert!(!is_supported_media_url("https://youtu.be/abc\nhttps://youtu.be/def"));
    }

    #[test]
    fn test_is_youtube_track_id() {
        assert!(is_youtube_track_id("rYWLIJB214Q"));
        assert!(is_youtube_track_id("https://www.youtube.com/watch?v=rYWLIJB214Q"));
        assert!(is_youtube_track_id("https://youtu.be/rYWLIJB214Q"));
        assert!(!is_youtube_track_id("https://soundcloud.com/foo/bar"));
        assert!(!is_youtube_track_id("sp:Sơn Tùng"));
        assert!(!is_youtube_track_id("https://www.youtube.com/watch?v=abc def"));
    }

    #[test]
    #[ignore]
    fn test_live_fetch_thumbnail_rgba() {
        let (w, h, rgba) = fetch_thumbnail_rgba("rFZHOHl-L8A", None).unwrap();
        assert_eq!(w, 320);
        assert_eq!(h, 180);
        assert_eq!(rgba.len(), 320 * 180 * 4);
    }
}
