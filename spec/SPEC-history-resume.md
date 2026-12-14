# Spec: Playback History & Startup Resume (`history-resume`) — V1

## Objective
Add persistent **Playback History** (last 50 played tracks) in Sidebar Tab `4` (`History`) and **Startup Session Resume** (restoring the previous queue, active track, and playback timestamp in **Paused** state without auto-playing or blocking app launch on `yt-dlp`).

### Assumptions
1. Data files (`history.json`, `session.json`) live alongside `settings.json` (exe dir with cwd fallback) and reuse SonaLite's existing zero-dependency JSON parsers (`playlist::serialize_tracks`, `playlist::parse_tracks_json`, `player::json_u64_field`).
2. `Settings.resume_on_startup` (already persisted by `ui-shell-themes`, default `true`) gates startup restoration; when disabled, SonaLite starts with an empty queue (history still records tracks).
3. Startup resume **never** spawns `yt-dlp` on launch and **never** starts audio unexpectedly — audio URL extraction and seeking to the saved timestamp happen lazily only when the user clicks **Play** (or resumes).

### User Stories & Acceptance Criteria
1. **Playback History (Last 50 Tracks):**
   - Whenever a track starts playing (`activate_track`), it is inserted at index `0` (most recent first) of `history.json`, deduplicating any older entry with the same `track.id` and capping total entries at `50`.
   - Tab `4` (`History`) displays the list (`history-items: [TrackItem]`) with double-click / `Play`, `+Queue`, `+PL` (add to playlist), and a `Clear History` button.
   - Sidebar item `History` displays a count badge when non-empty.
2. **Startup Session Resume (Paused):**
   - SonaLite saves `session.json` on track activation, queue modifications/clear, and clean exit (`finish_quit`), storing `current_index`, `pos_secs`, `dur_secs`, and the queue tracks.
   - On launch (when `resume_on_startup == true` and `session.json` contains a non-empty queue and valid `current_index`), SonaLite populates the Queue, highlights the restored track, displays its title, `pos_secs` / `dur_secs` timestamps, and `Paused` status, and sets `pending_resume_seek` without calling `mpv` or `yt-dlp`.
   - When the user clicks **Play** (`on_toggle_pause`) on that restored track, SonaLite extracts its audio URL via `play_index`, starts playback, and once `mpv` emits its first progress/playback readiness (`on_progress` or `activate_track` follow-up), seeks automatically to `pending_resume_seek` and clears it.
   - If the user manually picks a different track, seeks manually, stops, or clears the queue before hitting Play, `pending_resume_seek` is cleared so stale timestamps never jump a different track.

## Tech Stack
- **Language:** Rust (Edition 2021), zero new crates.
- **UI:** Slint `1.9` (`ui/app.slint`, tab `active-tab == 4`).
- **Serialization:** Existing `playlist::serialize_tracks` / `playlist::parse_tracks_json` and `player::json_u64_field`.

## Commands
- **Test:** `cargo test`
- **Build (Release):** `cargo build --release`
- **Update Knowledge Graph:** `graphify update .`

## Project Structure & Files Touched
- `src/history.rs` — Dedicated ~120-line module with `HistoryStore` (50-track dedup/cap, load/save `history.json`) and `SessionSnapshot` (`current_index`, `pos_secs`, `dur_secs`, `tracks`, load/save `session.json`).
- `ui/app.slint` — Replace Tab `4` placeholder with `History` list (`history-items: [TrackItem]`, Play / `+Queue` / `+PL`, `Clear History`) and optional sidebar count badge.
- `src/main.rs` — Declare `mod history;`, record played tracks in `activate_track`, wire Tab `4` callbacks (`play-history-item`, `add-history-item`, `open-pl-picker-history`, `clear-history`), restore `SessionSnapshot` on startup in Paused state, apply `pending_resume_seek` safely after lazy extraction, and persist `SessionSnapshot` on state changes & `finish_quit`.
- `.gitignore` — Add `/history.json` and `/session.json`.

## Code Style
Follow existing SonaLite zero-dependency JSON & bilingual `tr(vi, en)` patterns:

```rust
pub const MAX_HISTORY: usize = 50;

pub fn record_history_track(items: &mut Vec<Track>, track: Track) {
    items.retain(|t| t.id != track.id);
    items.insert(0, track);
    if items.len() > MAX_HISTORY {
        items.truncate(MAX_HISTORY);
    }
}
```

## Testing Strategy
1. **Unit Tests (`src/history.rs`):**
   - `record_history_track`: inserts newest first, deduplicates existing `id` by moving it to index `0`, truncates cleanly at `50`.
   - `history.json` round-trip and missing/corrupt JSON safe fallback (`Vec::new()`).
   - `session.json` round-trip (`current_index`, `pos_secs`, `dur_secs`, `tracks`), out-of-bounds `current_index` clamping/rejection, and missing/corrupt fallback (`None`).
2. **Unit Tests (`src/main.rs`):**
   - `pending_resume_seek` lifecycle: applied only for the restored track index, cleared on track switch, manual seek, or queue clear.
3. **Regression & Build:** `cargo test`, `cargo build --release`, and `graphify update .` exit `0`.

## Boundaries
- **Always:** Keep startup instant (zero `yt-dlp` calls on launch); keep `VI`/`EN` localization complete; keep `cargo test` green.
- **Ask first:** Adding any external crate; changing file storage directories.
- **Never:** Auto-play audio on app startup; commit `history.json` or `session.json` to git; let corrupt JSON crash startup.

## Success Criteria
1. Playing any track adds it to the top of `History` (tab `4`), persisting up to 50 deduplicated tracks across restarts.
2. Users can play, `+Queue`, `+PL`, or `Clear History` directly from Tab `4`.
3. Reopening SonaLite with `resume_on_startup == true` restores the previous queue, active track title, and saved timestamp in `Paused` state; pressing Play fetches the stream and seeks to the saved timestamp.
4. `cargo test` and `cargo build --release` pass with exit code `0`.

## Out of Scope (Deferred)
- Preserving collapsible playlist group headers inside `session.json` (flat queue restore in V1 via `serialize_tracks`; group persistence deferred to V2 unless requested).
- Listening statistics / "Motly Wrapped" receipt export (V2).
- Fetching album art thumbnails on startup for the paused resumed track before Play (lazy fetch on Play keeps startup zero-network).

## Open Questions
1. **Resolved — Flat queue vs grouped queue in `session.json`:** Restores the queue as a flat track list in V1 (reusing `playlist::serialize_tracks`, zero extra schema).
2. **Resolved — Git ignore for local state files:** Added `/history.json` and `/session.json` to `.gitignore`.
