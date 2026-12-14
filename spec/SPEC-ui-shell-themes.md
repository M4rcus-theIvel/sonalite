# Spec: UI Shell & Themes (`ui-shell-themes`) — V1

## Objective
Upgrade SonaLite's 3-tab `760×480` window into an extensible **Left-Sidebar Shell** (`880×540` minimum) capable of hosting all V4 capabilities (`Search`, `Queue`, `Playlists`, `Lyrics`, `History`, `Audio/EQ`, `Settings`) without cluttering the transport bar, while introducing **6 Theme Presets** and **global `Ctrl+V` Quick Paste** for instant playback/queueing from copied links.

### Assumptions
1. SonaLite remains a **Windows-only** native application using Slint `1.9` (`backend-winit`, `renderer-software`) with zero WebView/Electron overhead.
2. Existing `settings.json` files containing `"theme": "light"` or `"theme": "dark"` must continue loading identically without migration errors.
3. No new external crates (`serde`, `arboard`, etc.) are added in this module; Win32 clipboard access uses `windows-sys` (already in `Cargo.toml`) or `OpenClipboard`/`GetClipboardData` via FFI.

### User Stories & Acceptance Criteria
- **Sidebar Navigation:** As a listener, I can switch cleanly between `Search`, `Queue`, `Playlists`, `Lyrics`, `History`, `Audio/EQ`, and `Settings` from a fixed left sidebar while the Search bar (or top bar) and Now-Playing transport bar remain accessible.
- **Theme Presets:** As a listener, I can pick any of 6 themes (*Dark*, *Light*, *OLED Pitch Black*, *Midnight Navy*, *Nord Arctic*, *Rosé Pine*) in the `Settings` page (and optionally cycle quickly), and my choice persists across restarts in `settings.json`.
- **Settings Page:** As a listener, I have a dedicated `Settings` view for Theme Preset, Language (`VI` / `EN`), and placeholder/persisted toggles reserved for downstream modules (`Resume on startup`, `Volume Normalization`, `Discord Rich Presence`), freeing space in the header.
- **Quick Paste (`Ctrl+V`):** As a listener, when no text input field is focused, pressing `Ctrl+V` reads the Windows clipboard; if it contains a valid YouTube, SoundCloud, or Spotify URL, SonaLite processes it directly without forcing me to click the search input first. If the clipboard holds non-URL text, nothing happens.

## Tech Stack
- **Language:** Rust (Edition 2021)
- **UI Framework:** `slint = "1.9"` (`compat-1-2`, `std`, `backend-winit`, `renderer-software`)
- **Win32 API:** `windows-sys = "0.59"` (plus `Win32_System_DataExchange` / `Win32_System_Memory` if clipboard reading is implemented via `windows-sys`, or existing `extern "system"` declarations in `src/tray.rs`)
- **Media & IPC:** Existing `extractor.rs`, `player.rs`, `playlist.rs` (zero new dependencies)

## Commands
On Windows (run inside `vcvars64.bat` if `link.exe` is not on `PATH`):
- **Test:** `cargo test`
- **Build (Release):** `cargo build --release`
- **Smoke Test (live GUI + mpv):** `.\target\release\sonalite.exe --smoke-test`
- **Update Knowledge Graph:** `graphify update .`

## Project Structure
Files touched by `ui-shell-themes`:
- `ui/app.slint` — Replace top 3-tab strip with Left Sidebar (`0..6`), resize window defaults (`min-width: 880px`, `min-height: 540px`, `preferred-width: 960px`, `preferred-height: 600px`), refactor `global Theme` from `light: bool` to `theme-id: int` (`0..5`) with 6 palettes, add `Settings` view (`active-tab == 6`), add clean placeholder empty states for `Lyrics` (`3`), `History` (`4`), and `Audio/EQ` (`5`), and add global `FocusScope` key handler for `Ctrl+V`.
- `src/settings.rs` — Introduce `ThemeId` enum, extend `Settings` struct with `theme: ThemeId` and future-safe boolean flags (`resume_on_startup`, `loudnorm`, `discord_rpc`), preserve backwards compatibility for `"light"` / `"dark"`, and add unit tests.
- `src/tray.rs` — Add safe UTF-16 Win32 clipboard text reader helper (`read_clipboard_text() -> Option<String>`) using `OpenClipboard`, `GetClipboardData(CF_UNICODETEXT)`, `GlobalLock`/`GlobalUnlock`, `CloseClipboard` (with bounded max length e.g. 4096 chars).
- `src/main.rs` — Wire `theme_id` and `Settings` callbacks between `AppWindow` and `AppBackend`, implement `on_quick_paste()` with `classify_input` URL guard, and add unit tests for URL-only clipboard filtering.

## Boundary / Interface Contracts for Downstream Modules

### 1. Sidebar Tab Index Contract (`AppWindow.active-tab`)
Downstream modules MUST bind to these fixed `active-tab` indices:
- `0`: `Search`
- `1`: `Queue`
- `2`: `Playlists`
- `3`: `Lyrics` *(reserved placeholder in V1 shell; owned by `synced-lyrics`)*
- `4`: `History` *(reserved placeholder in V1 shell; owned by `history-resume`)*
- `5`: `Audio/EQ` *(reserved placeholder in V1 shell; owned by `audio-dsp-controls`)*
- `6`: `Settings` *(owned by `ui-shell-themes`; downstream toggles attach here)*

### 2. Theme Contract (`ThemeId` & `global Theme`)
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeId {
    #[default]
    Dark = 0,
    Light = 1,
    Oled = 2,
    Midnight = 3,
    Nord = 4,
    RosePine = 5,
}
```
Serialization keys in `settings.json` (`"theme"` field):
- `ThemeId::Dark` ↔ `"dark"`
- `ThemeId::Light` ↔ `"light"`
- `ThemeId::Oled` ↔ `"oled"`
- `ThemeId::Midnight` ↔ `"midnight"`
- `ThemeId::Nord` ↔ `"nord"`
- `ThemeId::RosePine` ↔ `"rose-pine"`
- Unknown or missing values default safely to `ThemeId::Dark`.

In `ui/app.slint`, `global Theme` exposes `in-out property <int> theme-id: 0;` and derives all semantic tokens (`bg`, `card`, `border`, `surface`, `text-primary`, `text-secondary`, `accent`, etc.) from `theme-id`, maintaining readable foreground/background contrast across all 6 presets:
- **0 — Dark:** Spotify-inspired charcoal (`bg: #121212`, `card: #1E1E1E`, `accent: #1DB954`)
- **1 — Light:** Clean daylight gray/white (`bg: #F4F5F7`, `card: #FFFFFF`, `accent: #1DB954`)
- **2 — OLED Pitch Black:** True `#000000` canvas (`bg: #000000`, `card: #0C0C0C`, `border: #1F1F1F`, `accent: #1DB954`)
- **3 — Midnight Navy:** Deep navy/indigo (`bg: #0B1120`, `card: #111A2E`, `border: #1E293B`, `accent: #38BDF8`)
- **4 — Nord Arctic:** Polar Night / Frost (`bg: #2E3440`, `card: #3B4252`, `border: #434C5E`, `accent: #88C0D0`)
- **5 — Rosé Pine:** Warm muted plum/pine (`bg: #191724`, `card: #1F1D2E`, `border: #26233A`, `accent: #EBBCBA` / `#31748F`)

### 3. Extensible `Settings` Contract (`src/settings.rs`)
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub theme: ThemeId,
    pub lang_en: bool,
    pub resume_on_startup: bool, // default: true (consumed by history-resume)
    pub loudnorm: bool,          // default: false (consumed by audio-dsp-controls)
    pub discord_rpc: bool,       // default: false (consumed by windows-integration)
}
```
- Uses the existing zero-dependency JSON field readers (`json_str_field` + new `json_bool_field` in `src/player.rs` or `src/settings.rs`) so missing keys in older `settings.json` files fall back to defaults cleanly.
- Downstream modules can enable/hook into these booleans without changing `settings.json` schema again.

### 4. Quick Paste (`Ctrl+V`) Contract
- Only triggers from the window-level `FocusScope` when `Ctrl` is held, key is `'v'` / `'V'`, and **no** `TextInput` currently holds focus (when a `TextInput` is focused, Slint's built-in paste operates normally).
- Clipboard text is passed through `extract_quick_paste_url(raw: &str) -> Option<String>`:
  - Trims whitespace, rejects multi-line or oversized (`> 2048` chars) strings, checks `is_safe_url(trimmed, false)` and confirms it is a supported YouTube, SoundCloud, or Spotify media URL via `extractor::is_supported_media_url(raw)` (covering `InputKind::Single`, `InputKind::Playlist`, `InputKind::SpotifyTrack`, and `InputKind::SpotifyCollection`, while rejecting arbitrary non-media HTTP URLs).
  - Plain text in the clipboard is ignored silently (does not overwrite the search box or show an error toast).

## Code Style
Follow existing SonaLite conventions — manual zero-dependency JSON helpers, bilingual `tr(vi, en)` strings, and self-contained unit tests in `#[cfg(test)] mod tests`:

```rust
pub fn load_settings_from(path: &Path) -> Settings {
    let Ok(raw) = fs::read_to_string(path) else {
        return Settings::default();
    };
    let theme = ThemeId::from_str(json_str_field(&raw, "theme").as_deref().unwrap_or("dark"));
    let lang_en = json_str_field(&raw, "lang").as_deref() == Some("en");
    Settings {
        theme,
        lang_en,
        resume_on_startup: json_bool_field(&raw, "resume_on_startup").unwrap_or(true),
        loudnorm: json_bool_field(&raw, "loudnorm").unwrap_or(false),
        discord_rpc: json_bool_field(&raw, "discord_rpc").unwrap_or(false),
    }
}
```

## Testing Strategy
1. **Unit Tests (`src/settings.rs`):**
   - `ThemeId` round-trip serialization/deserialization for all 6 presets (`dark`, `light`, `oled`, `midnight`, `nord`, `rose-pine`).
   - Legacy `settings.json` containing only `{"theme": "light", "lang": "en"}` loads with `ThemeId::Light`, `lang_en: true`, and default boolean flags (`resume_on_startup: true`, `loudnorm: false`, `discord_rpc: false`).
   - Missing file and malformed JSON safely return `Settings::default()`.
2. **Unit Tests (`src/main.rs`):**
   - `extract_quick_paste_url` accepts YouTube, SoundCloud, and Spotify URLs (including surrounding whitespace) and returns `None` for plain text, empty clipboard, `file://`/`javascript:` schemes, or search keywords.
3. **Regression & Build Verification:**
   - All existing unit tests pass (`cargo test`).
   - Release binary compiles cleanly (`cargo build --release`).
   - Manual visual check: verify all 7 sidebar tabs, window resize bounds (`880×540`), all 6 themes, `VI`/`EN` switching, and `Ctrl+V` URL paste while focus is outside `TextInput`.

## Boundaries
- **Always:**
  - Preserve existing queue, search, playlist, and transport bar behavior without regressions.
  - Keep all UI copy localized in both Vietnamese (`VI`) and English (`EN`) via `tr()` / `root.lang-en`.
  - Keep `cargo test` green and run `graphify update .` after code edits.
- **Ask first:**
  - Adding any new crate to `Cargo.toml`.
  - Changing the `settings.json` location or deleting user data files.
  - Changing `active-tab` indices after downstream specs start referencing them.
- **Never:**
  - Introduce Electron, WebView, or heavy runtime dependencies.
  - Break backwards compatibility with existing `settings.json` (`theme: "light"|"dark"`).
  - Remove or weaken existing unit tests.

## Success Criteria
1. `AppWindow` renders with the Left Sidebar containing 7 items (`Search`, `Queue`, `Playlists`, `Lyrics`, `History`, `Audio/EQ`, `Settings`) and minimum window size `880×540` with zero layout clipping.
2. All 6 Theme Presets (`Dark`, `Light`, `OLED Pitch Black`, `Midnight Navy`, `Nord Arctic`, `Rosé Pine`) apply live in `Settings` and persist across app restarts in `settings.json`.
3. Legacy `settings.json` files (`{"theme": "light", "lang": "en"}`) load cleanly with zero data loss.
4. `Ctrl+V` outside text inputs detects copied YouTube/SoundCloud/Spotify URLs and triggers playback/queueing, while ignoring plain text and never interfering with `Ctrl+V` inside `TextInput` fields.
5. `cargo test` (including new `ThemeId`, `Settings` backwards-compatibility, and Quick Paste tests) and `cargo build --release` exit with code `0`.

## Out of Scope (Deferred)
- Functional `Lyrics` fetcher/viewer (`synced-lyrics` spec).
- Functional `History` persistence & startup resume (`history-resume` spec).
- Functional 10-Band EQ, Pitch, A–B Loop, Output Device, Sleep Timer (`audio-dsp-controls` spec).
- Floating Miniplayer `Ctrl+M`, Windows SMTC, Discord Rich Presence (`windows-integration` spec).
- Spectrum Visualizer, Crossfade, Local Audio Cache, Cast/DLNA (V2 backlog).

## Open Questions
1. **Resolved — Quick Paste (`Ctrl+V`) behavior when music is already playing:** Submits directly via `AppBackend::submit_search` (matching pressing `Enter` in the search bar).
