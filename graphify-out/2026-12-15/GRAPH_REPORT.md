# Graph Report - SonaLite  (2026-12-15)

## Corpus Check
- 25 files · ~35,382 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 8 file(s) not represented in the graph (top: (none) 3, .ico 1, .rc 1)

## Summary
- 846 nodes · 1860 edges · 36 communities (29 shown, 7 thin omitted)
- Extraction: 89% EXTRACTED · 11% INFERRED · 0% AMBIGUOUS · INFERRED: 196 edges (avg confidence: 0.85)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `a4ec62f6`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- Win32 FFI & System Tray
- main.rs
- extractor.rs
- AppBackend Event & Playback
- player.rs
- Offline Playlist JSON Parser
- GitHub Release CI Workflow
- settings.rs
- Function Specification (Pages 3–5)
- Global Keyboard Hook & Window
- Tray Action Events
- Tray Lifecycle Handle
- SleepTimerState
- Single Instance Mutex Guard
- Inno Setup & Winget Scripts
- Helper Window Handle
- SonaLite Crate Package
- Spec: UI Shell & Themes (`ui-shell-themes`) — V1
- Spec: Audio & DSP Controls (`audio-dsp-controls`) — V1
- .append_single
- QueueState
- LoopMode
- Capability Map: SonaLite V4 Upgrade
- Implementation Plan: `ui-shell-themes` (V1)
- todo.md
- ExtractMode
- lyrics.rs
- Spec: Synced Lyrics (`synced-lyrics`) — V1
- Spec: Playback History & Startup Resume (`history-resume`) — V1
- discord.rs
- smtc.rs
- Spec: Native Windows Integration (`windows-integration`) — V1
- get_window_rect
- pick_next_auto_search_track
- MiniMenuAction

## God Nodes (most connected - your core abstractions)
1. `run_app()` - 90 edges
2. `AppBackend` - 86 edges
3. `tr()` - 63 edges
4. `Track` - 34 edges
5. `MpvPlayer` - 26 edges
6. `is_en()` - 23 edges
7. `QueueState` - 19 edges
8. `CookieBrowser` - 17 edges
9. `classify_input()` - 16 edges
10. `JsonVal` - 14 edges

## Surprising Connections (you probably didn't know these)
- `extract_quick_paste_url()` --calls--> `is_supported_media_url()`  [INFERRED]
  src/main.rs → src/extractor.rs
- `parse_spotify_url()` --calls--> `tr()`  [INFERRED]
  src/extractor.rs → src/settings.rs
- `classify_input()` --calls--> `tr()`  [INFERRED]
  src/extractor.rs → src/settings.rs
- `find_ytdlp_in()` --calls--> `tr()`  [INFERRED]
  src/extractor.rs → src/settings.rs
- `format_ytdlp_error()` --calls--> `tr()`  [INFERRED]
  src/extractor.rs → src/settings.rs

## Import Cycles
- 2-file cycle: `src/player.rs -> src/settings.rs -> src/player.rs`
- 3-file cycle: `src/extractor.rs -> src/settings.rs -> src/player.rs -> src/extractor.rs`

## Communities (36 total, 7 thin omitted)

### Community 0 - "Win32 FFI & System Tray"
Cohesion: 0.01
Nodes (16): HELPER_CLASS_NAME, HELPER_WINDOW_TITLE, HELPER_WINDOW_TITLE_SMOKE, ID_TRAY_PLAY_PAUSE, ID_TRAY_QUIT, ID_TRAY_SHOW, MINI_CHROME_MASK, SINGLE_INSTANCE_MUTEX (+8 more)

### Community 1 - "main.rs"
Cohesion: 0.05
Nodes (23): Playback & Queue Management, SonaLite Desktop Music Player, consume_resume_seek(), extract_presence_meta(), extract_query_video_id(), extract_quick_paste_url(), format_speed(), main() (+15 more)

### Community 2 - "extractor.rs"
Cohesion: 0.05
Nodes (67): Multi-Source Streaming (YouTube, SoundCloud, Spotify Bridge), classify_input(), cookies_args(), cookies_args_for(), CREATE_NO_WINDOW, default_cookies_dirs(), DEFAULT_TIMEOUT_SECS, extract_audio_url() (+59 more)

### Community 3 - "AppBackend Event & Playback"
Cohesion: 0.08
Nodes (23): history_path(), session_path(), default_lyrics_query(), AbLoopState, Active, Off, SetA, app_cookies_path() (+15 more)

### Community 4 - "player.rs"
Cohesion: 0.07
Nodes (20): AudioDevice, build_mpv_af_string(), CREATE_NO_WINDOW, DEFAULT_PIPE, EQ_FREQS, find_mpv(), find_mpv_exe_recursive(), find_mpv_in() (+12 more)

### Community 5 - "Offline Playlist JSON Parser"
Cohesion: 0.10
Nodes (31): find_rc_exe(), main(), Offline JSON Playlists, Track, extract_json_array_slice(), load_history_from(), load_session_from(), MAX_HISTORY (+23 more)

### Community 6 - "GitHub Release CI Workflow"
Cohesion: 0.09
Nodes (21): runs-on, steps, jobs, build-installer, name, on, push, workflow_dispatch (+13 more)

### Community 7 - "settings.rs"
Cohesion: 0.07
Nodes (25): Win32 Tray & Global Media Key Integration, COOKIE_BROWSER, CookieBrowser, Brave, Chrome, Edge, Firefox, None (+17 more)

### Community 8 - "Function Specification (Pages 3–5)"
Cohesion: 0.07
Nodes (29): 1. TeaCategory enumeration, 2. Tax class, 3. Tea interface, 4.1. Constructor, 4.2. getPriceAfterTax() method, 4.3. Overridden toString() method, 4.4. equals(OrderedItem) method, 4.5. equals(Object) method (+21 more)

### Community 9 - "Global Keyboard Hook & Window"
Cohesion: 0.31
Nodes (4): enum_app_window_proc(), EnumWindowSearch, helper_wnd_proc(), ll_keyboard_proc()

### Community 10 - "Tray Action Events"
Cohesion: 0.17
Nodes (10): create_tray_icon(), emit_action(), HelperState, TrayAction, Next, Prev, Quit, Show (+2 more)

### Community 11 - "Tray Lifecycle Handle"
Cohesion: 0.25
Nodes (3): HAS_QUEUE, SMTC_ACTIVE, TrayHandle

### Community 12 - "SleepTimerState"
Cohesion: 0.20
Nodes (9): SleepTickAction, CountdownTick, FinishedPause, None, SleepTimerState, Countdown, EndOfTrack, Off (+1 more)

### Community 13 - "Single Instance Mutex Guard"
Cohesion: 0.40
Nodes (4): acquire_default_single_instance(), acquire_single_instance(), SingleInstanceGuard, test_single_instance_mutex_blocks_second_and_releases_on_drop()

### Community 18 - "Spec: UI Shell & Themes (`ui-shell-themes`) — V1"
Cohesion: 0.11
Nodes (18): 1. Sidebar Tab Index Contract (`AppWindow.active-tab`), 2. Theme Contract (`ThemeId` & `global Theme`), 3. Extensible `Settings` Contract (`src/settings.rs`), 4. Quick Paste (`Ctrl+V`) Contract, Assumptions, Boundaries, Boundary / Interface Contracts for Downstream Modules, Code Style (+10 more)

### Community 19 - "Spec: Audio & DSP Controls (`audio-dsp-controls`) — V1"
Cohesion: 0.14
Nodes (13): Assumptions, Boundaries, Capabilities & Acceptance Criteria, Code Style & Boundary Design, Commands, Objective, Open Questions, Out of Scope (Deferred) (+5 more)

### Community 20 - ".append_single"
Cohesion: 0.36
Nodes (6): mk(), test_group_collapse_expand_rows(), test_pending_index_remaps_and_next_steps_past_pending(), test_prev_and_next_while_detached_and_empty_queue(), test_remove_group_while_detached_and_active(), test_remove_item_before_active_and_active_detached()

### Community 22 - "LoopMode"
Cohesion: 0.25
Nodes (5): LoopMode, All, Auto, Off, One

### Community 23 - "Capability Map: SonaLite V4 Upgrade"
Cohesion: 0.29
Nodes (6): Boundary Ownership, Build Order, Capability Map: SonaLite V4 Upgrade, Module Table, Out of Scope (Deferred to V2), Overview

### Community 26 - "ExtractMode"
Cohesion: 0.67
Nodes (3): ExtractMode, PlayAndQueue, SearchOnly

### Community 27 - "lyrics.rs"
Cohesion: 0.12
Nodes (36): fetch_url_bytes(), active_lyric_index(), active_lyric_index_tracks_playback_with_lead_tolerance(), clean_lyrics_query(), clean_lyrics_query_strips_noise_and_splits_artist(), collapse_spaces(), fetch_lrclib_json(), fetch_lyrics() (+28 more)

### Community 28 - "Spec: Synced Lyrics (`synced-lyrics`) — V1"
Cohesion: 0.14
Nodes (13): Assumptions, Boundaries, Code Style, Commands, Objective, Open Questions, Out of Scope (Deferred), Project Structure & Files Touched (+5 more)

### Community 29 - "Spec: Playback History & Startup Resume (`history-resume`) — V1"
Cohesion: 0.14
Nodes (13): Assumptions, Boundaries, Code Style, Commands, Objective, Open Questions, Out of Scope (Deferred), Project Structure & Files Touched (+5 more)

### Community 30 - "discord.rs"
Cohesion: 0.12
Nodes (18): build_activity_payload(), build_activity_payload_handles_unicode_clamping_and_timestamps(), build_clear_payload(), build_clear_payload_sets_null_activity_and_string_nonce(), clamp_discord_field(), connect_pipe(), discord_worker_loop(), DiscordCmd (+10 more)

### Community 31 - "smtc.rs"
Cohesion: 0.07
Nodes (12): SmtcAction, Next, Pause, Play, Prev, Stop, SmtcHandle, SmtcStatus (+4 more)

### Community 32 - "Spec: Native Windows Integration (`windows-integration`) — V1"
Cohesion: 0.14
Nodes (13): Assumptions, Boundaries, Code Style, Commands, Objective, Open Questions, Out of Scope (Deferred), Project Structure & Files Touched (+5 more)

### Community 33 - "get_window_rect"
Cohesion: 0.29
Nodes (8): compute_mini_bottom_right_rect(), get_window_rect(), is_smtc_active(), mini_bottom_right_rect_in_work_area(), set_window_topmost_and_rect(), test_mini_bottom_right_rect_in_work_area(), test_smtc_active_flag_and_zero_hwnd_rect(), WindowRect

### Community 34 - "pick_next_auto_search_track"
Cohesion: 0.67
Nodes (3): pick_next_auto_search_track(), QueueEntry, test_pick_next_auto_search_track()

### Community 35 - "MiniMenuAction"
Cohesion: 0.40
Nodes (5): MiniMenuAction, Expand, HideToTray, Quit, ToggleOnTop

## Knowledge Gaps
- **56 isolated node(s):** `YouTube`, `SoundCloud`, `SpotifyCollection`, `Null`, `Bool` (+51 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 370 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **7 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `tr()` connect `AppBackend Event & Playback` to `Win32 FFI & System Tray`, `main.rs`, `extractor.rs`, `player.rs`, `Offline Playlist JSON Parser`, `settings.rs`, `lyrics.rs`?**
  _High betweenness centrality (0.113) - this node is a cross-community bridge._
- **Are the 24 inferred relationships involving `run_app()` (e.g. with `history_path()` and `load_history_from()`) actually correct?**
  _`run_app()` has 24 INFERRED edges - model-reasoned connections that need verification._
- **What connects `YouTube`, `SoundCloud`, `SpotifyCollection` to the rest of the system?**
  _56 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Win32 FFI & System Tray` be split into smaller, more focused modules?**
  _Cohesion score 0.014492753623188406 - nodes in this community are weakly interconnected._
- **Why does `AppBackend` connect `AppBackend Event & Playback` to `main.rs`, `get_window_rect`, `player.rs`, `Offline Playlist JSON Parser`, `settings.rs`, `Tray Lifecycle Handle`, `SleepTimerState`, `QueueState`, `LoopMode`, `lyrics.rs`, `discord.rs`, `smtc.rs`?**
  _High betweenness centrality (0.056) - this node is a cross-community bridge._
- **Are the 55 inferred relationships involving `tr()` (e.g. with `classify_input()` and `extract_audio_url()`) actually correct?**
  _`tr()` has 55 INFERRED edges - model-reasoned connections that need verification._
- **Should `main.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.05391120507399577 - nodes in this community are weakly interconnected._