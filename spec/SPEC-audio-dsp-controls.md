# Spec: Audio & DSP Controls (`audio-dsp-controls`) — V1

## Objective
Bring MotlySCL-grade audio control to SonaLite with **zero new DSP crates** by leveraging `mpv`'s built-in FFmpeg `lavfi` audio filter pipeline and IPC properties, hosted inside the reserved **Sidebar Tab `5` (`Audio & EQ`)** and **Bottom Player Bar**.

### Assumptions
1. All DSP filters (10-Band EQ, Pitch, Volume Normalization) run inside the existing `mpv.exe` process via `set_property` (`af`, `ab-loop-a`, `ab-loop-b`, `audio-device`) over Named Pipe IPC — zero Rust audio decoding crates added.
2. `Settings.loudnorm` (already persisted in `settings.json` by `ui-shell-themes`) is applied on startup and live-toggled from both `Audio & EQ` and `Settings`.
3. EQ band gains (`10 × i8` in `-12..=+12 dB`) and Pitch semitones (`-12..=+12`) persist in `settings.json` (backwards-compatible with existing files; active preset index is derived from `eq_bands` so `Settings` stays `Copy` with zero drift). Sleep Timer and A–B Loop are session-only (never persisted across restarts).

### Capabilities & Acceptance Criteria
1. **10-Band Equalizer + Presets:**
   - 10 bands: `32Hz`, `64Hz`, `125Hz`, `250Hz`, `500Hz`, `1kHz`, `2kHz`, `4kHz`, `8kHz`, `16kHz`, each adjustable from `-12 dB` to `+12 dB` (`1 dB` steps) via vertical sliders in `Audio & EQ` (`active-tab == 5`).
   - Built-in presets: `Flat` (all 0), `Bass Boost`, `Vocal`, `Rock`, `Pop`, `Classical`, `Electronic` (+ `Custom` indicator when manually tweaked), plus a one-click `Reset` button.
   - Auto-headroom / gain safety: apply negative preamp or `dynaudnorm` / `volume` protection so heavy boosts do not clip harshly.
2. **Pitch Control (`-12` to `+12` semitones):**
   - Slider/stepper in `Audio & EQ` (`-12` to `+12` semitones, default `0`, `Reset 0` button).
   - Computes pitch scale $2^{\text{semitones}/12}$ and builds a valid `mpv` `af` filter chain (`rubberband=pitch-scale=...` when supported, or deterministic fallback / `asetrate` + `aresample` + `atempo` compensation if `rubberband` is unavailable in the user's `mpv` build) without changing playback speed (`speed` stays independent).
3. **Volume Normalization (`Loudnorm`):**
   - Toggled from `Audio & EQ` and synced with `Settings.loudnorm` (`ui.loudnorm`).
   - Injects `dynaudnorm=f=150:g=15` (or `loudnorm`) into the unified `af` filter string so EQ + Pitch + Loudnorm compose cleanly without overwriting one another.
4. **A–B Section Loop:**
   - Compact `A-B` pill on the Bottom Player Bar (right control cluster) + detailed controls (`Set A`, `Set B`, `Clear`) inside `Audio & EQ`:
     - Click 1 (`Set A`): sets `ab-loop-a` to current `pos_secs` (`A` marker badge shown).
     - Click 2 (`Set B`): sets `ab-loop-b` to current `pos_secs` (must be `> A`; if `<= A`, swap or ignore safely) and activates loop (`A-B` highlighted in `Theme.accent`).
     - Click 3 (`Clear`): resets `ab-loop-a = "no"`, `ab-loop-b = "no"`.
   - Changing or stopping tracks automatically clears A–B Loop so the next track never loops stale timestamps.
5. **Output Device Selector:**
   - Queries `mpv` `get_property("audio-device-list")` over IPC (`src/player.rs`), lists available Windows audio output devices (plus `auto` / System Default), and switches live via `set_property("audio-device", name)`.
   - Includes a `Refresh` button in `Audio & EQ` to re-query newly plugged USB/Bluetooth headphones.
6. **Sleep Timer:**
   - Presets in `Audio & EQ`: `Off`, `15m`, `30m`, `45m`, `60m`, and `End of track` (`Hết bài này`), displaying remaining countdown (`MM:SS`) in `Audio & EQ` (and a subtle badge if active).
   - When countdown reaches last **5 seconds**: smoothly fades `mpv` volume down to `0` over 5 seconds, then pauses playback (`set_pause(true)`), restores the user's pre-fade volume level, and resets the timer to `Off`.
   - `End of track` mode intercepts `on_mpv_eof` before advancing to the next track: pauses cleanly instead of calling `on_next(true)` and resets to `Off`.

## Tech Stack
- **Language:** Rust (Edition 2021), zero new crates.
- **UI:** Slint `1.9` (`ui/app.slint`, tab `active-tab == 5` + compact `A-B` pill in Bottom Player Bar).
- **DSP & Devices:** `mpv.exe` Named Pipe JSON IPC (`src/player.rs`).

## Commands
- **Test:** `cargo test`
- **Build (Release):** `cargo build --release` *(quit running `sonalite.exe` from tray first)*
- **Update Knowledge Graph:** `graphify update .`

## Project Structure & Files Touched
- `src/player.rs` — Add unified audio filter builder (`build_mpv_af_string(eq: &[i8; 10], pitch: i8, loudnorm: bool)`), `send_command_response` (for `get_property` responses), `parse_audio_device_list`, `set_audio_filters`, `set_ab_loop`, `set_audio_device`, and unit tests.
- `src/settings.rs` — Persist `eq_bands: [i8; 10]` and `pitch_semitones: i8` in `settings.json` (backwards-compatible defaults: all `0`, preset index derived from `eq_bands`).
- `ui/app.slint` — Replace Tab `5` placeholder with full `Audio & EQ` view (preset pills, 10 vertical EQ sliders, Pitch control, Loudnorm switch, Sleep Timer pills + countdown, Output Device selector + Refresh) and add compact `A-B` pill to Bottom Player Bar.
- `src/main.rs` — Wire EQ, Pitch, Loudnorm, A–B Loop, Output Device, and Sleep Timer state + 1s timer tick (or `on_progress` / Slint `Timer` for smooth 1s countdown & 5s fade-out), plus unit tests for Sleep Timer state machine and A–B Loop transitions.

## Code Style & Boundary Design
```rust
/// Builds a deterministic mpv `--af` / `set_property("af", ...)` lavfi filter chain
/// combining 10-band EQ, Pitch, and Loudnorm without overwriting one another.
pub fn build_mpv_af_string(eq: &[i8; 10], pitch_semitones: i8, loudnorm: bool) -> String {
    let mut filters: Vec<String> = Vec::new();
    // 1. 10-band peaking equalizer filters for non-zero bands
    // 2. Pitch filter when pitch_semitones != 0
    // 3. dynaudnorm when loudnorm == true
    if filters.is_empty() {
        String::new()
    } else {
        format!("lavfi=[{}]", filters.join(","))
    }
}
```
- **EQ Frequencies:** `[32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000]` Hz, `width_type=o:width=1.0` (`equalizer=f=64:t=o:w=1:g=4`).

## Testing Strategy
1. **Unit Tests (`src/player.rs`):**
   - `build_mpv_af_string`: empty when flat + 0 pitch + no loudnorm; valid combined `lavfi=[...]` when EQ + Pitch + Loudnorm are active; clamps gains to `[-12, 12]` and pitch to `[-12, 12]`.
   - `parse_audio_device_list`: parses sample `mpv` JSON array `[{"name":"auto","description":"Autoselect device"}, ...]` including escaped quotes/Unicode descriptions.
2. **Unit Tests (`src/settings.rs`):**
   - `eq_bands` (`10` signed ints) and `pitch_semitones` round-trip cleanly; legacy `settings.json` without EQ/pitch keys loads defaults (`[0; 10]`, `0`).
3. **Unit Tests (`src/main.rs`):**
   - A–B Loop state transitions (`Off` → `SetA` → `Active(a, b)` → `Off`; clearing on track change; guarding `b <= a`).
   - Sleep Timer countdown & 5-second fade-out volume interpolation + `EndOfTrack` pause flag.
4. **Regression & Build:** `cargo test` and `cargo build --release` exit `0`.

## Boundaries
- **Always:** Keep `mpv` IPC non-blocking on UI thread; validate all numeric bounds (`[-12, 12]`, `[0, 100]`); keep `VI`/`EN` localization complete.
- **Ask first:** Adding any external crate; changing `settings.json` path.
- **Never:** Introduce Rust-side PCM decoding/resampling libraries; let Sleep Timer fade-out permanently overwrite the user's saved volume after pausing.

## Success Criteria
1. All 10 EQ bands, 7 presets, Loudnorm, and Pitch apply live during playback without restarting `mpv` or interrupting audio.
2. A–B Loop repeats `[A, B]` seamlessly and clears automatically on track switch.
3. Sleep Timer counts down accurately, fades out over the final 5 seconds, pauses playback, and restores original volume; `End of track` pauses at EOF.
4. Output Device dropdown/list switches Windows audio endpoints live via `mpv`.
5. `cargo test` and `cargo build --release` pass with exit code `0`.

## Out of Scope (Deferred)
- Real-time Spectrum Visualizer (V2 backlog).
- Per-track / per-playlist saved EQ profiles.
- Separate Pitch + Speed presets saved to `settings.json` (Speed remains session-only `1.0x`).

## Open Questions
1. **Resolved — Pitch filter compatibility across Windows `mpv` builds:** Uses `aresample=48000,asetrate=<rate>,aresample=48000,atempo=<1/scale>` (normalizing input sample rate before `asetrate` so 44.1 kHz and 48 kHz streams pitch accurately on 100% of Windows `mpv` builds).
2. **Resolved — Sleep Timer fade-out & paused state:** Pauses playback at the current track position after fading to `0` and immediately restores the user's pre-fade volume level.
