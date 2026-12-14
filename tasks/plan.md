# Implementation Plan: `ui-shell-themes` (V1)

## Component Dependencies
1. **Foundation (`Cargo.toml`, `src/player.rs`, `src/extractor.rs`)**
   - Add `Win32_System_DataExchange` and `Win32_System_Memory` features to `windows-sys`.
   - Add `json_bool_field` in `src/player.rs` with strict JSON delimiter boundary checks.
   - Add `is_supported_media_url` in `src/extractor.rs` validating YouTube, SoundCloud, and Spotify URLs (rejecting arbitrary web URLs, multi-line strings, and unsafe schemes).
2. **Data & OS Helpers (`src/settings.rs`, `src/tray.rs`)** — depends on Foundation
   - Introduce `ThemeId` (6 presets) and extensible `Settings` with manual `Default` (`resume_on_startup: true`) and backwards-compatible `settings.json` parsing.
   - Implement RAII-guarded Win32 `read_clipboard_text()` in `src/tray.rs` bounded by `GlobalSize` and max 4096 UTF-16 code units.
3. **UI Shell (`ui/app.slint`)** — parallelizable once Theme/Settings contract is fixed
   - Refactor `global Theme` to `theme-id: int` (`0..5`) with legible per-theme accent/active contrast.
   - Add `152px` Left Sidebar (`active-tab` `0..6`), remove top 3-tab bar and settings modal, update speed popover `x` to `408px`, wrap Settings tab in `DarkScrollView`, add placeholder views for tabs `3..5`, and add window `FocusScope` (`forward-focus: key-scope`) for `Ctrl+V`.
4. **Backend Wiring (`src/main.rs`)** — depends on Data/OS Helpers and UI Shell
   - Bind `theme_id`, `resume_on_startup`, `loudnorm`, `discord_rpc`, and `quick_paste` callbacks.
   - Add `extract_quick_paste_url` and unit tests.
5. **Verification**
   - `cargo test` (via VS 18 `vcvars64.bat`), `cargo build --release`, `graphify update .`, and manual UI verification checklist.
