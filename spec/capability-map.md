# Capability Map: SonaLite V4 Upgrade

## Overview
Upgrade **SonaLite** (Windows-only Rust + Slint `renderer-software` + `mpv` Named Pipe IPC music player) with selected audio DSP, lyrics, history/resume, theme/shell, and native Windows desktop integration features inspired by `MotlySCL`, while preserving SonaLite's multi-source architecture (YouTube, SoundCloud, Spotify Bridge) and ultra-low resource footprint.

## Module Table

| Module id | Responsibility | Depends on |
|---|---|---|
| `ui-shell-themes` | Left-sidebar `AppWindow` (`880×540` min), 6 Theme Presets (`Dark`, `Light`, `OLED Pitch Black`, `Midnight Navy`, `Nord Arctic`, `Rosé Pine`), dedicated `Settings` page, `Ctrl+V` quick-paste URL handler, and backwards-compatible `settings.json` schema | — |
| `audio-dsp-controls` | `mpv` IPC extensions for 10-band EQ + presets, Volume Normalization (`dynaudnorm`), Pitch (`-12..+12` semitones), A–B Loop, Output Device selector, Sleep Timer (`15/30/45/60m` or end-of-track with 5s fade-out → Pause), and `Audio/EQ` UI view | `ui-shell-themes` |
| `history-resume` | Local playback history (last 50 tracks) + persisted session state (queue, active track, timestamp) restored in `Paused` state on startup with lazy URL extraction + `History` UI view | `ui-shell-themes` |
| `synced-lyrics` | Lazy LRCLib (`lrclib.net`) fetcher via `curl.exe` when `Lyrics` view is open, YT/SC title cleaner, LRC parser, session cache, plain-lyrics fallback, manual query override, click-to-seek + `Lyrics` UI view | `ui-shell-themes` |
| `windows-integration` | Floating Miniplayer (`Ctrl+M`) on single `AppWindow` (`~360×110` Always-on-Top + restore), Windows SMTC via minimal `windows` WinRT crate (`WH_KEYBOARD_LL` fallback), and opt-in Discord Rich Presence via pure Win32 Named Pipe (`\\.\pipe\discord-ipc-0`, default OFF) | `ui-shell-themes` |

## Build Order

```text
ui-shell-themes ──▶ audio-dsp-controls, history-resume, synced-lyrics, windows-integration
```

Recommended sequential execution order:
`ui-shell-themes` → `audio-dsp-controls` → `history-resume` → `synced-lyrics` → `windows-integration`

## Boundary Ownership
- `ui-shell-themes` owns the shared `AppWindow` sidebar navigation contract (`active-tab` indices `0..6`), `Theme` palette contract (`theme-id: 0..5`), and extensible `Settings` schema in `src/settings.rs`.
- Downstream modules hook into the reserved sidebar tabs (`3: Lyrics`, `4: History`, `5: Audio/EQ`) and settings toggles without modifying the shell architecture.

## Out of Scope (Deferred to V2)
- Real-time Spectrum Visualizer (avoid continuous software-renderer redraw overhead).
- Crossfade / AutoMix between two tracks (avoid running two concurrent `mpv` audio pipelines).
- Local Audio Cache (`50 MB – 5 GB`) and Google Cast / DLNA network casting.
