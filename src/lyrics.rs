use crate::extractor::{fetch_url_bytes, unescape_json_string};
use crate::player::{find_json_key_value_start, json_f64_field, json_raw_str_token};

const LRCLIB_UA: &str = "SonaLite/3.1.1 (https://github.com/M4rcus-theIvel/sonalite)";
const LRCLIB_MAX_BYTES: usize = 512 * 1024;
const LRCLIB_TIMEOUT_SECS: u64 = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LyricsData {
    Synced(Vec<LyricLine>),
    Plain(Vec<String>),
    NotFound,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LyricsEntry {
    pub data: LyricsData,
    pub query_used: String,
}

pub fn parse_meta_info(meta: &str) -> (Option<String>, Option<u64>) {
    let trimmed = meta.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.is_empty() {
        return (None, None);
    }

    let mut artist: Option<String> = None;
    let mut duration: Option<u64> = None;
    for raw in trimmed.split(['·', '•']) {
        let tok = raw.trim();
        if tok.is_empty() || tok.eq_ignore_ascii_case("SC") || tok.eq_ignore_ascii_case("SP") {
            continue;
        }
        if duration.is_none() {
            if let Some(secs) = parse_mmss_duration(tok) {
                duration = Some(secs);
                continue;
            }
        }
        if artist.is_none() {
            let cleaned = strip_topic_suffix(tok);
            if !cleaned.is_empty() {
                artist = Some(cleaned);
            }
        }
    }
    (artist, duration)
}

fn parse_mmss_duration(tok: &str) -> Option<u64> {
    let mut parts = tok.split(':');
    let a: u64 = parts.next()?.parse().ok()?;
    let b: u64 = parts.next()?.parse().ok()?;
    match parts.next() {
        None => (b < 60).then_some(a * 60 + b),
        Some(c_str) if parts.next().is_none() => {
            let c: u64 = c_str.parse().ok()?;
            (b < 60 && c < 60).then_some(a * 3600 + b * 60 + c)
        }
        Some(_) => None,
    }
}

fn strip_topic_suffix(artist: &str) -> String {
    let lower = artist.to_lowercase();
    if let Some(pos) = lower.rfind(" - topic") {
        if pos + " - topic".len() == lower.len() {
            return artist[..pos].trim().to_string();
        }
    }
    artist.trim().to_string()
}

pub fn clean_lyrics_query(title: &str, meta: &str) -> (Option<String>, String) {
    let base = title
        .split_once('|')
        .map(|(left, _)| left.trim())
        .filter(|left| !left.is_empty())
        .unwrap_or_else(|| title.trim());

    let stripped = strip_noise_brackets(base);
    let collapsed = collapse_spaces(&stripped)
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—' | '|'))
        .trim()
        .to_string();
    let work = if collapsed.is_empty() {
        collapse_spaces(title.trim())
    } else {
        collapsed
    };

    for sep in [" - ", " – ", " — "] {
        if let Some((left, right)) = work.split_once(sep) {
            let artist = strip_topic_suffix(left);
            let track = strip_inline_feat(right).trim().to_string();
            if !artist.is_empty() && !track.is_empty() {
                return (Some(artist), track);
            }
        }
    }

    let (meta_artist, _) = parse_meta_info(meta);
    let track = strip_inline_feat(&work).trim().to_string();
    let final_track = if track.is_empty() { work } else { track };
    (meta_artist, final_track)
}

pub fn default_lyrics_query(title: &str, meta: &str) -> String {
    let (artist, track) = clean_lyrics_query(title, meta);
    match artist {
        Some(a) if !a.is_empty() && !track.is_empty() => format!("{a} - {track}"),
        _ => track,
    }
}

fn strip_noise_brackets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let open = chars[i];
        let close = match open {
            '(' => Some(')'),
            '[' => Some(']'),
            '【' => Some('】'),
            _ => None,
        };
        if let Some(c_end) = close {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == c_end) {
                let inner: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                if is_noise_tag(&inner) {
                    i += rel_end + 2;
                    continue;
                }
            }
        }
        out.push(open);
        i += 1;
    }
    out
}

fn is_noise_tag(inner: &str) -> bool {
    let lower = inner.trim().to_lowercase();
    const NOISE_KEYWORDS: &[&str] = &[
        "official",
        "lyric",
        "lyrics",
        "music video",
        "mv",
        "m/v",
        "4k",
        "hd",
        "hq",
        "full hd",
        "audio",
        "video",
        "visualizer",
        "remaster",
        "prod.",
        "ft.",
        "feat.",
        "featuring",
        "karaoke",
    ];
    NOISE_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

fn strip_inline_feat(s: &str) -> &str {
    let lower = s.to_lowercase();
    for marker in [" feat. ", " ft. ", " featuring "] {
        if let Some(pos) = lower.find(marker) {
            let head = s[..pos].trim();
            if !head.is_empty() {
                return head;
            }
        }
    }
    s.trim()
}

fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        let mut times = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_pos) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close_pos];
            if let Some(secs) = parse_lrc_timestamp(tag) {
                times.push(secs);
                rest = after_open[close_pos + 1..].trim_start();
            } else if times.is_empty() {
                // Metadata tag like [ti:...], [ar:...], [offset:...]
                rest = "";
                break;
            } else {
                break;
            }
        }
        let text = rest.trim();
        if times.is_empty() || text.is_empty() {
            continue;
        }
        for time_secs in times {
            out.push(LyricLine {
                time_secs,
                text: text.to_string(),
            });
        }
    }
    out.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    out
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (main, frac) = match tag.split_once('.') {
        Some((m, f)) => {
            if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let val: f64 = f.parse().ok()?;
            (m, val / 10_f64.powi(f.len().min(6) as i32))
        }
        None => (tag, 0.0),
    };
    let mut parts = main.split(':');
    let m_or_h: u64 = parts.next()?.parse().ok()?;
    let second_part: u64 = parts.next()?.parse().ok()?;
    let secs = match parts.next() {
        None => (m_or_h * 60 + second_part) as f64 + frac,
        Some(third) if parts.next().is_none() => {
            let s: u64 = third.parse().ok()?;
            (m_or_h * 3600 + second_part * 60 + s) as f64 + frac
        }
        Some(_) => return None,
    };
    Some(secs)
}

pub fn active_lyric_index(lines: &[LyricLine], pos_secs: f64) -> i32 {
    if lines.is_empty() || pos_secs + 0.15 < lines[0].time_secs {
        return -1;
    }
    let idx = lines.partition_point(|l| l.time_secs <= pos_secs + 0.15);
    if idx == 0 {
        -1
    } else {
        (idx - 1) as i32
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn json_string_field(obj: &str, key: &str) -> Option<String> {
    find_json_key_value_start(obj, key)
        .and_then(json_raw_str_token)
        .and_then(unescape_json_string)
}

fn parse_single_lrclib_object(obj: &str) -> LyricsData {
    if let Some(synced_raw) = json_string_field(obj, "syncedLyrics") {
        let lines = parse_lrc(&synced_raw);
        if !lines.is_empty() {
            return LyricsData::Synced(lines);
        }
    }
    if let Some(plain_raw) = json_string_field(obj, "plainLyrics") {
        let lines: Vec<String> = plain_raw
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .map(|l| l.to_string())
            .collect();
        if !lines.is_empty() {
            return LyricsData::Plain(lines);
        }
    }
    LyricsData::NotFound
}

pub fn parse_lrclib_get_json(json: &str) -> LyricsData {
    parse_single_lrclib_object(json.trim())
}

fn split_json_array_objects(json: &str) -> Vec<&str> {
    let trimmed = json.trim();
    let Some(inner) = trimmed.strip_prefix('[') else {
        return Vec::new();
    };
    let bytes = inner.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut in_str = false;
    let mut depth = 0usize;
    let mut obj_start: Option<usize> = None;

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
            b'{' => {
                if depth == 0 {
                    obj_start = Some(i);
                }
                depth += 1;
            }
            b'}' => {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        if let Some(start) = obj_start.take() {
                            out.push(&inner[start..=i]);
                        }
                    }
                }
            }
            b']' if depth == 0 => break,
            _ => {}
        }
        i += 1;
    }
    out
}

pub fn parse_lrclib_search_json(json: &str, duration_secs: Option<u64>) -> LyricsData {
    let objs = split_json_array_objects(json);
    if objs.is_empty() {
        return LyricsData::NotFound;
    }

    let target_dur = duration_secs.filter(|&d| d > 0).map(|d| d as f64);
    let mut best_synced: Option<(f64, LyricsData)> = None;
    let mut first_plain: Option<LyricsData> = None;

    for obj in objs {
        match parse_single_lrclib_object(obj) {
            LyricsData::Synced(lines) => {
                let data = LyricsData::Synced(lines);
                let score = match (target_dur, json_f64_field(obj, "duration")) {
                    (Some(target), Some(dur)) if dur.is_finite() => (dur - target).abs(),
                    (Some(_), None) => 1_000_000.0,
                    (None, _) => return data,
                    (Some(_), Some(_)) => 1_000_000.0,
                };
                let replace = match &best_synced {
                    None => true,
                    Some((best_score, _)) => score < *best_score,
                };
                if replace {
                    best_synced = Some((score, data));
                }
            }
            LyricsData::Plain(lines) => {
                if first_plain.is_none() {
                    first_plain = Some(LyricsData::Plain(lines));
                }
            }
            LyricsData::NotFound => {}
        }
    }

    best_synced
        .map(|(_, d)| d)
        .or(first_plain)
        .unwrap_or(LyricsData::NotFound)
}

fn fetch_lrclib_json(url: &str) -> Option<String> {
    let bytes = fetch_url_bytes(url, LRCLIB_MAX_BYTES, LRCLIB_TIMEOUT_SECS, Some(LRCLIB_UA)).ok()?;
    String::from_utf8(bytes).ok()
}

pub fn fetch_lyrics(
    title: &str,
    meta: &str,
    duration_secs: Option<u64>,
    custom_query: Option<&str>,
) -> LyricsEntry {
    let eff_dur = duration_secs
        .filter(|&d| d > 0)
        .or_else(|| parse_meta_info(meta).1);

    if let Some(raw_q) = custom_query {
        let q = raw_q.trim();
        if q.is_empty() {
            return LyricsEntry {
                data: LyricsData::NotFound,
                query_used: String::new(),
            };
        }
        let url = format!("https://lrclib.net/api/search?q={}", url_encode(q));
        let data = fetch_lrclib_json(&url)
            .map(|j| parse_lrclib_search_json(&j, eff_dur))
            .unwrap_or(LyricsData::NotFound);
        return LyricsEntry {
            data,
            query_used: q.to_string(),
        };
    }

    let (artist, track) = clean_lyrics_query(title, meta);
    let query_used = match &artist {
        Some(a) if !a.is_empty() && !track.is_empty() => format!("{a} - {track}"),
        _ => track.clone(),
    };
    if track.is_empty() {
        return LyricsEntry {
            data: LyricsData::NotFound,
            query_used,
        };
    }

    if let Some(ref a) = artist {
        let mut get_url = format!(
            "https://lrclib.net/api/get?track_name={}&artist_name={}",
            url_encode(&track),
            url_encode(a)
        );
        if let Some(d) = eff_dur {
            get_url.push_str(&format!("&duration={d}"));
        }
        if let Some(json) = fetch_lrclib_json(&get_url) {
            let data = parse_lrclib_get_json(&json);
            if data != LyricsData::NotFound {
                return LyricsEntry { data, query_used };
            }
        }
    }

    let search_q = match &artist {
        Some(a) if !a.is_empty() => format!("{a} {track}"),
        _ => track.clone(),
    };
    let search_url = format!("https://lrclib.net/api/search?q={}", url_encode(&search_q));
    if let Some(json) = fetch_lrclib_json(&search_url) {
        let data = parse_lrclib_search_json(&json, eff_dur);
        if data != LyricsData::NotFound {
            return LyricsEntry { data, query_used };
        }
    }

    if artist.is_some() {
        let fallback_url = format!("https://lrclib.net/api/search?q={}", url_encode(&track));
        if let Some(json) = fetch_lrclib_json(&fallback_url) {
            let data = parse_lrclib_search_json(&json, eff_dur);
            if data != LyricsData::NotFound {
                return LyricsEntry { data, query_used };
            }
        }
    }

    LyricsEntry {
        data: LyricsData::NotFound,
        query_used,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_meta_info_extracts_artist_and_duration() {
        assert_eq!(
            parse_meta_info("[4:32 · Sơn Tùng M-TP]"),
            (Some("Sơn Tùng M-TP".to_string()), Some(272))
        );
        assert_eq!(
            parse_meta_info("[SC · 4:12 · Đen Vâu]"),
            (Some("Đen Vâu".to_string()), Some(252))
        );
        assert_eq!(
            parse_meta_info("[SP · 4:14 · Hoàng Dũng]"),
            (Some("Hoàng Dũng".to_string()), Some(254))
        );
        assert_eq!(
            parse_meta_info("[Hoàng Dũng - Topic]"),
            (Some("Hoàng Dũng".to_string()), None)
        );
        assert_eq!(parse_meta_info(""), (None, None));
    }

    #[test]
    fn clean_lyrics_query_strips_noise_and_splits_artist() {
        assert_eq!(
            clean_lyrics_query(
                "Sơn Tùng M-TP - Nơi Này Có Anh (Official Music Video) [4K] | M-TP Entertainment",
                ""
            ),
            (Some("Sơn Tùng M-TP".to_string()), "Nơi Này Có Anh".to_string())
        );
        assert_eq!(
            clean_lyrics_query(
                "Chúng Ta Của Hiện Tại (Official Audio) [Lyrics]",
                "[5:01 · Sơn Tùng M-TP]"
            ),
            (
                Some("Sơn Tùng M-TP".to_string()),
                "Chúng Ta Của Hiện Tại".to_string()
            )
        );
        assert_eq!(
            clean_lyrics_query("Daft Punk – Instant Crush ft. Julian Casablancas", ""),
            (Some("Daft Punk".to_string()), "Instant Crush".to_string())
        );
    }

    #[test]
    fn parse_lrc_handles_multi_timestamps_metadata_and_precision() {
        let lrc = "\
[ti:Test Song]\n\
[ar:Tester]\n\
[00:20.00]Second line\n\
[00:10.50][01:05.125]Chorus\n\
[00:15.00]   \n";
        let lines = parse_lrc(lrc);
        assert_eq!(lines.len(), 3);
        assert!((lines[0].time_secs - 10.50).abs() < 1e-6);
        assert_eq!(lines[0].text, "Chorus");
        assert!((lines[1].time_secs - 20.0).abs() < 1e-6);
        assert_eq!(lines[1].text, "Second line");
        assert!((lines[2].time_secs - 65.125).abs() < 1e-6);
        assert_eq!(lines[2].text, "Chorus");
    }

    #[test]
    fn active_lyric_index_tracks_playback_with_lead_tolerance() {
        let lines = vec![
            LyricLine {
                time_secs: 10.0,
                text: "A".into(),
            },
            LyricLine {
                time_secs: 20.8,
                text: "B".into(),
            },
        ];
        assert_eq!(active_lyric_index(&[], 5.0), -1);
        assert_eq!(active_lyric_index(&lines, 9.0), -1);
        assert_eq!(active_lyric_index(&lines, 9.90), 0);
        assert_eq!(active_lyric_index(&lines, 15.0), 0);
        assert_eq!(active_lyric_index(&lines, 20.80), 1);
        assert_eq!(active_lyric_index(&lines, 99.0), 1);
    }

    #[test]
    fn parse_lrclib_get_and_search_prefer_synced_and_closest_duration() {
        let get_plain =
            r#"{"id":1,"plainLyrics":"D\u00f2ng 1\nD\u00f2ng 2","syncedLyrics":null}"#;
        assert_eq!(
            parse_lrclib_get_json(get_plain),
            LyricsData::Plain(vec!["Dòng 1".into(), "Dòng 2".into()])
        );

        let search_json = r#"[
            {"id":1,"duration":180.0,"plainLyrics":"Only plain","syncedLyrics":null},
            {"id":2,"duration":320.0,"syncedLyrics":"[00:10.00]Far"},
            {"id":3,"duration":248.0,"syncedLyrics":"[00:12.00]Close"}
        ]"#;
        match parse_lrclib_search_json(search_json, Some(250)) {
            LyricsData::Synced(lines) => {
                assert_eq!(lines.len(), 1);
                assert_eq!(lines[0].text, "Close");
            }
            other => panic!("expected Synced, got {other:?}"),
        }
        assert_eq!(parse_lrclib_search_json("[]", None), LyricsData::NotFound);
    }
}
