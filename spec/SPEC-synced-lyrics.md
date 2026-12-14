# Spec: Synced Lyrics (`synced-lyrics`) — V1

## Objective
Add lazy-fetched synchronized lyrics powered by LRCLib (`https://lrclib.net`) with active-line highlight, auto-scroll, click-to-seek, plain-lyrics fallback, and manual keyword search retry, rendered via a shared `LyricsPanel` in both Sidebar Tab `3` (`Lyrics`) and the Tab `1` split-stage `LYRICS` sub-tab (`stage-right-tab == 1`).

### Assumptions
1. Zero new Cargo crates: HTTP GET calls reuse `extractor::fetch_url_bytes` (`curl.exe` with `CREATE_NO_WINDOW`, `--max-time`, explicit `User-Agent`, and `512 KiB` response cap).
2. Lyrics are cached **in memory only** for the active session (`HashMap<String, LyricsEntry>` keyed by `track.id`); no disk persistence in V1.
3. Title cleaning handles common YouTube/SoundCloud noise (e.g., `(Official Music Video)`, `[Official Audio]`, `(Lyrics)`, `[4K]`, `| Channel`, `ft./feat.`) and extracts `(Option<artist>, track_name)` cleanly.
4. Fetching is strictly **lazy**: LRCLib is queried only when a Lyrics view is visible (`active-tab == 3` or `active-tab == 1 && stage-right-tab == 1`), or when the user explicitly clicks Search in the Lyrics panel.

### User Stories & Acceptance Criteria
1. **Lazy Fetch & Session Cache:**
   - Switching to Tab `3` or Tab `1` → `LYRICS` triggers `ensure-lyrics()` for the currently playing track if not already cached or in flight for that `track.id`.
   - Switching tracks (`activate_track`) only auto-fetches if a Lyrics view is currently visible; otherwise it loads from session cache if present or resets displayed state cleanly until Lyrics is opened.
   - Rapid track switches discard stale responses using a monotonic `lyrics_seq` counter.
2. **Title Cleaning & LRCLib Lookup:**
   - Auto-lookup uses cleaned `track_name` + optional `artist_name` (from `Artist - Title` split or `meta`) and track duration (when known) against `https://lrclib.net/api/get`, falling back to `https://lrclib.net/api/search?q=...` when exact lookup misses.
   - All requests set `User-Agent: SonaLite/3.1.1 (https://github.com/M4rcus-theIvel/sonalite)`.
3. **Synced Highlight, Auto-Scroll & Click-to-Seek:**
   - LRC timestamps (`[mm:ss.xx]`, `[mm:ss.xxx]`, `[mm:ss]`, including multi-timestamp lines) parse into sorted `LyricLine { time_secs: f64, text: String }` entries.
   - During playback (`on_progress`), SonaLite computes `active_lyric_index` and updates `lyrics-active-index` only when the index changes, highlighting the active line and smoothly auto-scrolling it into view.
   - Clicking any synced lyric line seeks playback directly to that line's timestamp (`seek-lyric(time_secs)`).
4. **Plain Lyrics Fallback & Manual Search Retry:**
   - When `syncedLyrics` is empty/unavailable and `plainLyrics` exists, the panel renders readable unsynced plain lines with a `Plain` badge (non-clickable).
   - The Lyrics panel always includes an editable search input (`lyrics-query`) + Search button (`search-lyrics`) so users can refine keywords and retry LRCLib manually if auto-match misses or picks the wrong version.
   - `FocusScope`'s global `Ctrl+V` handler guards the Lyrics search input so pasting text into it never triggers Quick Paste.

## Tech Stack
- **Language:** Rust (Edition 2021), zero new crates.
- **HTTP:** `extractor::fetch_url_bytes` (`curl.exe`).
- **UI:** Slint `1.9` (`ui/app.slint`), reusable `LyricsPanel` replacing both `LyricsPlaceholder` instances.
- **JSON Parsing:** Minimal inline JSON extractor + `\n` / `\"` / `\\` / `\uXXXX` (including UTF-16 surrogate pairs) unescaper consistent with SonaLite's zero-dependency parser style.

## Commands
- **Test:** `cargo test`
- **Build (Release):** `cargo build --release`
- **Update Knowledge Graph:** `graphify update .`

## Project Structure & Files Touched
- `src/extractor.rs` — Make `pub(crate) fn fetch_url_bytes(...)` accessible to `src/lyrics.rs` (existing helper at line 869).
- `src/lyrics.rs` — New ~200-line module:
  - `LyricLine { pub time_secs: f64, pub text: String }`, `LyricsData { Synced(Vec<LyricLine>), Plain(Vec<String>), NotFound }`, `LyricsEntry { pub data: LyricsData, pub query_used: String }`.
  - `clean_lyrics_query(title: &str, meta: &str) -> (Option<String>, String)`.
  - `parse_lrc(lrc: &str) -> Vec<LyricLine>`.
  - `active_lyric_index(lines: &[LyricLine], pos_secs: f64) -> i32`.
  - `fetch_lyrics(title: &str, meta: &str, duration_secs: Option<u64>, custom_query: Option<&str>) -> LyricsEntry`.
  - JSON response parsers (`parse_lrclib_get_json`, `parse_lrclib_search_json`).
- `ui/app.slint` — Replace `LyricsPlaceholder` with reusable `LyricsPanel` in both `active-tab == 3` and `active-tab == 1 && stage-right-tab == 1`; add `LyricRow` struct, `lyrics-*` properties, `ensure-lyrics` / `search-lyrics` / `seek-lyric` callbacks, auto-scroll on active line change, and `Ctrl+V` focus guard.
- `src/main.rs` — Declare `mod lyrics;`, manage `lyrics_cache`, `lyrics_seq`, `lyrics_loaded_for`, spawn background fetch workers, update `lyrics-active-index` in `on_progress`, and handle `ensure-lyrics`, `search-lyrics`, and `seek-lyric`.

## Code Style
Follow SonaLite's zero-dependency patterns, explicit `CREATE_NO_WINDOW` subprocess execution, and `tr(vi, en)` localization:

```rust
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
}

pub enum LyricsData {
    Synced(Vec<LyricLine>),
    Plain(Vec<String>),
    NotFound,
}

pub fn active_lyric_index(lines: &[LyricLine], pos_secs: f64) -> i32 {
    if lines.is_empty() || pos_secs + 0.15 < lines[0].time_secs {
        return -1;
    }
    let idx = lines.partition_point(|l| l.time_secs <= pos_secs + 0.15);
    if idx == 0 { -1 } else { (idx - 1) as i32 }
}
```

## Testing Strategy
1. **Unit Tests (`src/lyrics.rs`):**
   - `clean_lyrics_query`: YouTube MV/4K/Official Audio/Lyrics/Vietnamese titles, `Artist - Title` dashes, `| Channel` suffixes, `meta` fallback.
   - `parse_lrc`: single & multi-timestamp lines (`[01:10.00][02:20.00]`), metadata tags (`[ti:]`, `[ar:]`) skipped, sub-second timestamps, sorted order, empty lines dropped.
   - `active_lyric_index`: empty slice, before first line, exact timestamp, between lines, lead tolerance (`+0.15s`), last line.
   - `parse_lrclib_get_json` & `parse_lrclib_search_json`: synced vs plain-only JSON, `\n` & `\uXXXX` / surrogate pair decoding, empty/404 handling, best-duration match selection.
2. **Regression & Build:** `cargo test`, `cargo build --release`, and `graphify update .` exit `0`.

## Boundaries
- **Always:** Fetch lazily only when Lyrics UI is open; keep `curl.exe` bounded (`max_bytes = 512 KiB`, `timeout = 8s`); maintain `VI`/`EN` UI strings; guard `Ctrl+V` on the lyrics search field.
- **Ask first:** Adding disk persistence for lyrics; adding external HTTP/JSON crates.
- **Never:** Fetch lyrics automatically for every queued/skipped track in background; block the Slint UI thread with synchronous HTTP requests.

## Success Criteria
1. Opening Tab `3` or Tab `1` → `LYRICS` while playing a song fetches and renders synced lyrics (or plain fallback) without freezing UI.
2. Active line highlights automatically as playback progresses and scrolls smoothly into view; clicking any synced line jumps playback to that timestamp.
3. Editing the query in the Lyrics search bar and clicking Search retries LRCLib and updates the display.
4. `cargo test`, `cargo build --release`, and `graphify update .` pass cleanly.

## Out of Scope (Deferred)
- Disk caching of `.lrc` files (V2).
- Word-by-word karaoke highlighting, lyrics translation, or romanization (V2).
- Multi-provider fallback beyond LRCLib (V2).

## Open Questions
1. **Resolved — Auto-scroll khi đổi câu:** Mặc định bật auto-scroll mỗi khi chuyển câu đang hát, kèm nút toggle `Auto` gọn nhẹ trên thanh tiêu đề Lyrics để tắt/bật tự do.
2. **Resolved — Fallback & khi không có lời trên LRCLib:** Nếu `/api/get` không khớp chính xác thì tự động fallback sang `/api/search?q=...` và ưu tiên chọn bản có `syncedLyrics` gần thời lượng bài hát nhất. Khi không có sẵn bản ghi nào trên LRCLib thì bỏ qua nhẹ nhàng (hiển thị trạng thái không có lời sạch sẽ, không bật popup/toast lỗi).
