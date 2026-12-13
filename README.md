# SonaLite

Ultra-lightweight multi-source desktop music player for Windows built with Rust, Slint, and mpv. Stream from YouTube, SoundCloud, and Spotify links with global media keys and system tray support.

Designed for low steady-state memory usage with no console window and no embedded web browser.

---

## Features

- **Multi-Source Streaming**
  - **YouTube**: Inline 10-result keyword search (`ytsearch10:`), plus direct video, playlist, album, and mix URLs (`list=`).
  - **SoundCloud**: Native search (`scsearch10:`) via the `YT` / `SC` source toggle or `sc:` prefix, plus direct track and set/playlist URLs (`soundcloud.com`, `m.soundcloud.com`, `on.soundcloud.com`).
  - **Spotify Bridge**: Paste public `open.spotify.com` track, playlist, or album links (no Spotify Premium, API key, or OAuth required). Metadata is fetched from Spotify's public embed endpoint (up to 100 tracks per playlist) and audio is lazily resolved via YouTube (`ytsearch1:<artist> - <title> audio`) with automatic fallback to SoundCloud (`scsearch1:`).
- **Low-RAM Native Architecture**
  - Single native Windows GUI executable (`windows_subsystem = "windows"`), using Slint's software renderer (`renderer-software`) with zero browser/WebView overhead.
  - Streams audio-only through `mpv.exe` over a Windows Named Pipe JSON IPC connection (`--no-video`, `--demuxer-max-bytes=2M`, `--demuxer-max-back-bytes=1M`).
- **Playback & Queue Management**
  - Queue with collapsible playlist groups, track reordering/removal, shuffle, and loop modes (`Off`, `Loop:All`, `Loop:1`).
  - Seek bar, volume slider, playback speed presets (`0.5x`, `0.75x`, `1.0x`, `1.25x`, `1.5x`, `1.75x`, `2.0x`), and JPEG album art thumbnails (with graceful fallback to a default icon).
- **Offline Playlists**
  - Save, load, edit, and delete local playlists in `playlists/*.json`, plus **Import JSON** and **Export JSON** via native Windows file dialogs.
- **Desktop Integration**
  - System tray icon with context menu (Show/Hide, Play/Pause, Quit) — closing the window minimizes to the tray.
  - System-wide global media keys (`Play/Pause`, `Next`, `Previous`, `Stop`) via Win32 `WH_KEYBOARD_LL` while the queue is active.
  - **Dark / Light** theme toggle and **EN / VI** UI language toggle (persisted in `settings.json`).
- **Optional YouTube Cookies**
  - Automatically detects `cookies.txt` placed next to the executable or in the working directory and passes `--cookies` to `yt-dlp`.

---

## Installation (Windows 10/11)

Download the latest single-file installer (`SonaLite-Setup-<version>.exe`) from the [Releases](https://github.com/M4rcus-theIvel/sonalite/releases) page and open it to install:

- Installs per-user into `%LOCALAPPDATA%\Programs\SonaLite` (no administrator prompt required).
- Creates Start Menu and optional Desktop shortcuts, plus an entry in Windows Installed Apps / Programs and Features for clean uninstallation.
- Automatically checks and installs `mpv` and `yt-dlp` via `winget` if they are missing (can be unchecked during setup).
- > **Upgrading note:** If SonaLite is minimized to the system tray, quit it from the tray icon before running a newer installer.

---

## Prerequisites

### Platform
- **Windows 10 / Windows 11** (uses Win32 APIs, Windows Named Pipes, and Windows `curl.exe`).

### Runtime Dependencies
- [`mpv`](https://mpv.io/) (`mpv.exe`, e.g. `winget install shinchiro.mpv`)
- [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) (`yt-dlp.exe`, e.g. `winget install yt-dlp.yt-dlp`)
- `curl.exe` (included out of the box on Windows 10/11)

`ytmusic-lite.exe` automatically looks for `mpv.exe` and `yt-dlp.exe` next to the executable, in `PATH`, and in standard WinGet / Program Files locations.

### Build Dependencies (when building from source)
- **Rust MSVC toolchain** (Edition 2021)
- **Windows 10 SDK** (`rc.exe` is required by `build.rs` to compile `assets/app.rc` into the executable icon/resources)

---

## Build & Run

```powershell
# Run unit tests
cargo test

# Build release executable
cargo build --release

# Launch the app
.\target\release\ytmusic-lite.exe
```

### Smoke Test
```powershell
.\target\release\ytmusic-lite.exe --smoke-test
```
> **Note:** `--smoke-test` opens the GUI window, requires an active internet connection along with `yt-dlp.exe`, `mpv.exe`, and `curl.exe`, verifies Unicode search & JPEG thumbnail loading, and briefly plays a 440 Hz sine test tone through `mpv` to confirm end-of-file auto-advance.

### Building the Single-File Installer
Requires [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`):

```powershell
.\installer\build-installer.ps1
```
This builds the release binary and outputs `dist\SonaLite-Setup-<version>.exe`. Pass `-SkipBuild` if `target\release\ytmusic-lite.exe` is already built.

---

## Usage

- **Search**: Type keywords into the search bar and press `Enter`. Click the `YT` / `SC` pill next to the search box to switch the default search source between YouTube and SoundCloud, or prefix queries with `yt:` / `sc:`.
- **Direct Links**: Paste any YouTube, SoundCloud, or Spotify (`open.spotify.com/track|playlist|album/...`) URL and press `Enter` to play or queue immediately.
- **Search Results**: Double-click a result (or select and click Play / `+ Queue`) to play or append it without interrupting the currently playing track.

---

## Project Structure

```text
.
├── .github/
│   └── workflows/
│       └── release.yml # Builds and publishes SonaLite-Setup-<version>.exe on v* tags
├── assets/          # Application icon and Windows .rc resource script
├── installer/
│   ├── build-installer.ps1 # Builds release binary and compiles Inno Setup installer
│   ├── install-deps.ps1    # Installs mpv & yt-dlp via winget if missing
│   └── sonalite.iss        # Inno Setup 6 installer script
├── src/
│   ├── extractor.rs # Input classification, yt-dlp runner, Spotify embed parser, JPEG thumbnails
│   ├── main.rs      # Slint UI bindings, queue/playback state machine, event loop
│   ├── player.rs    # mpv process & Windows Named Pipe JSON IPC controller
│   ├── playlist.rs  # Local playlist JSON serialization & file management
│   ├── settings.rs  # Theme & language persistence (settings.json)
│   └── tray.rs      # Win32 system tray, global media key hook, native file dialogs
├── ui/
│   └── app.slint    # Slint declarative UI (Dark/Light themes, EN/VI localization)
├── build.rs         # Compiles Slint UI and Windows resource file (app.rc)
├── Cargo.toml
└── LICENSE
```

---

## License

Licensed under the [MIT License](LICENSE).
