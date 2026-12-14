# Spec: Native Windows Integration (`windows-integration`) — V1

## Objective
Add native Windows desktop integration to SonaLite across three pillars while preserving SonaLite's ultra-low footprint:
1. **Floating Miniplayer (`Ctrl+M`)** on the single existing `AppWindow` (`~360×112` logical px, Always-on-Top via Win32 `SetWindowPos`, instant restore to saved normal size and position).
2. **Windows SMTC (System Media Transport Controls)** displaying track title, artist/source, playback status, and Prev/Play-Pause/Next controls in the Windows 10/11 Quick Settings / Lock Screen flyout, with automatic fallback to `WH_KEYBOARD_LL` media keys if SMTC initialization fails.
3. **Opt-in Discord Rich Presence** (gated by `Settings.discord_rpc`, default `false`) via pure Win32 Named Pipe (`\\.\pipe\discord-ipc-0..9`) with zero external Discord crates, failing silently when Discord is closed.

### Assumptions
1. Single-window architecture: Miniplayer toggles `mini-mode: bool` inside `AppWindow` rather than creating a second Slint window (avoids duplicate `renderer-software` memory).
2. `src/tray.rs` already maintains `SonaLiteTrayHelper` (`HELPER_HWND`) and `enum_app_window_proc` to locate the main `SonaLite` HWND.
3. `Settings.discord_rpc` and its toggle in Tab `6` (`Settings`) are already implemented and persisted in `settings.json`.
4. Enabling full Windows SMTC requires adding the minimal `windows` WinRT crate (`Media`, `Win32_System_WinRT`, `Win32_Foundation`) to `Cargo.toml` (only new crate across V4; gated on Open Question 1).

### User Stories & Acceptance Criteria
1. **Floating Miniplayer (`Ctrl+M`):**
   - Pressing `Ctrl+M` (when no text input has focus) or clicking the `Miniplayer (Ctrl+M)` button in the left sidebar switches to Miniplayer mode.
   - Entering Miniplayer saves the current window `RECT` (`GetWindowRect`), sets `HWND_TOPMOST` via `SetWindowPos`, and shrinks the window to a clean `360×112` strip showing: 48×48 thumbnail, track title + status, slim top seek/progress indicator, Prev / Play-Pause / Next buttons, and an Expand button.
   - Pressing `Ctrl+M` again or clicking Expand removes `HWND_TOPMOST` (`HWND_NOTOPMOST`) and restores the saved window size and position.
2. **Windows SMTC (Media Flyout + Media Keys):**
   - When a track plays, pauses, or stops, Windows 10/11 Media Flyout updates track title, artist/source, and playback state (`Playing` / `Paused` / `Stopped`).
   - Clicking Play, Pause, Next, Previous, or Stop in the Windows Media Flyout invokes the corresponding `AppBackend` action cleanly.
   - When SMTC is active (`SMTC_ACTIVE == true`), `WH_KEYBOARD_LL` avoids double-triggering media key events; if SMTC fails to initialize, `WH_KEYBOARD_LL` remains active as automatic fallback.
3. **Opt-in Discord Rich Presence:**
   - Default `discord_rpc == false`: zero background Discord worker threads or pipe probes on startup.
   - When enabled, a background worker connects lazily to `\\.\pipe\discord-ipc-0..9`, performs the Discord IPC v1 handshake (`op=0`), sends `SET_ACTIVITY` (`type: 2` "Listening", track title, artist/source, timestamps when playing), and clears activity when paused, stopped, or toggled off.
   - Missing Discord client or broken pipe never blocks the UI thread or raises error dialogs.

## Tech Stack
- **Language:** Rust (Edition 2021).
- **UI:** Slint `1.9` (`ui/app.slint`, single `AppWindow` with `mini-mode`).
- **Win32 Windowing & Named Pipes:** Existing `windows-sys 0.59` (`SetWindowPos`, `GetWindowRect`, `CreateFileW` / `WriteFile` / `ReadFile` on `\\.\pipe\discord-ipc-*`).
- **Windows SMTC (pending Q1):** Minimal `windows` crate (`Media`, `Win32_System_WinRT`, `Win32_Foundation`).

## Commands
- **Test:** `cargo test`
- **Build (Release):** `cargo build --release`
- **Update Knowledge Graph:** `graphify update .`

## Project Structure & Files Touched
- `Cargo.toml` — Add minimal `windows` WinRT dependency if Q1 is approved (and `Win32_Storage_FileSystem` in `windows-sys` if needed for Named Pipe I/O).
- `src/tray.rs` — Export Win32 HWND window-mode helpers (`find_app_hwnd`, `get_window_rect`, `set_window_mini_mode`) and `set_smtc_active(bool)` guard for `WH_KEYBOARD_LL`.
- `src/smtc.rs` — New ~140-line wrapper around `SystemMediaTransportControls` (`SmtcHandle::new`, `set_metadata`, `set_status`).
- `src/discord.rs` — New ~170-line pure Win32 Named Pipe Discord IPC v1 client (`DiscordHandle`, `encode_ipc_frame`, `build_activity_payload`, worker loop).
- `src/settings.rs` — Optional `discord_client_id: String` (if Q2 selects user-configurable App ID) with backwards-compatible `settings.json` persistence.
- `ui/app.slint` — `mini-mode` state, `toggle-mini-mode()` callback, `Ctrl+M` shortcut in `key-scope`, clickable `Miniplayer (Ctrl+M)` sidebar button, and compact `MiniplayerView`.
- `src/main.rs` — Declare `mod smtc; mod discord;`, wire `toggle_mini_mode`, SMTC + Discord lifecycle updates (`activate_track`, `on_toggle_pause`, `on_seek_commit`, `on_seek_lyric`, `on_media_stop`, `clear_queue`, `finish_queue_ended`, `on_set_discord_rpc`, `finish_quit`).

## Code Style
Follow SonaLite's minimal, zero-bloat style, explicit Win32 handle RAII guards, and non-blocking background workers:

```rust
pub fn encode_ipc_frame(op: u32, json: &str) -> Vec<u8> {
    let payload = json.as_bytes();
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}
```

## Testing Strategy
1. **Unit Tests (`src/discord.rs`):**
   - `encode_ipc_frame`: verifies 8-byte little-endian `(op, len)` header + UTF-8 payload.
   - `build_activity_payload`: verifies valid JSON escaping (quotes, backslashes, Vietnamese UTF-8), `"type":2`, `timestamps` when playing vs omitted when paused, and `null` activity clear frame.
   - Pipe connect gracefully returns `None` when no `discord-ipc-*` pipe exists.
2. **Unit Tests (`src/smtc.rs` / `src/main.rs`):**
   - Metadata formatting (`extract_title_artist` reusing `lyrics::clean_lyrics_query` or `parse_meta_info`) and `SMTC_ACTIVE` atomic flag toggle.
3. **Regression & Build:** `cargo test`, `cargo build --release`, and `graphify update .` exit `0`.

## Boundaries
- **Always:** Keep `discord_rpc` opt-in (default `false`); never block the Slint UI thread on Discord IPC or WinRT init; clean up WinRT / tray / pipe handles in `finish_quit`; guard `Ctrl+M` when text inputs have focus.
- **Ask first:** Adding any crate beyond minimal `windows` for SMTC; opening external network connections for Discord/SMTC.
- **Never:** Create a second Slint window for Miniplayer; panic or show error popups when Discord is closed or SMTC is unavailable.

## Success Criteria
1. Pressing `Ctrl+M` or clicking `Miniplayer (Ctrl+M)` toggles an Always-on-Top `~360×112` compact player and restores the exact previous window geometry when exiting.
2. Windows 10/11 Media Flyout displays SonaLite playback info & controls (or `WH_KEYBOARD_LL` handles media keys cleanly on fallback) with no double-triggering.
3. Enabling Discord RPC updates Discord's Listening status when Discord is open and exits/clears cleanly when paused, stopped, or disabled.
4. `cargo test`, `cargo build --release`, and `graphify update .` exit `0`.

## Out of Scope (Deferred)
- Album art bitmap streaming (`IRandomAccessStreamReference`) to Windows SMTC thumbnail (can be added in V2).
- Custom Discord Rich Presence button links / multi-app detection beyond `discord-ipc-0..9`.

## Open Questions
1. **Resolved — Windows SMTC (`windows` crate):** Thêm crate `windows = "0.62"` (đã có sẵn trong `Cargo.lock`) với các feature WinRT Media tối thiểu để hỗ trợ đầy đủ Windows 10/11 SMTC, giữ `WH_KEYBOARD_LL` làm fallback tự động nếu SMTC không khởi tạo được.
2. **Resolved — Discord Application `client_id`:** Lưu `discord_client_id` (mặc định `""`, chỉ giữ ký tự số tối đa 32 ký tự) trong `settings.json`, kèm ô nhập gọn ngay dưới toggle `Discord Rich Presence` trong tab **Cài đặt**.
