# Graph Report - SonaLite  (2026-12-15)

## Corpus Check
- 24 files · ~34,060 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 8 file(s) not represented in the graph (top: (none) 3, .ico 1, .rc 1)

## Summary
- 824 nodes · 1877 edges · 45 communities (37 shown, 8 thin omitted)
- Extraction: 89% EXTRACTED · 11% INFERRED · 0% AMBIGUOUS · INFERRED: 202 edges (avg confidence: 0.85)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `38959be6`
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
- fetch_thumbnail_rgba
- Global Keyboard Hook & Window
- Tray Action Events
- Tray Lifecycle Handle
- SleepTimerState
- to_wide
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
- JsonVal
- AudioDevice
- MpvPlayer
- classify_input
- is_safe_url
- CookieBrowser
- ThemeId
- Low-RAM Native Architecture (Slint + mpv Named Pipe IPC)
- parse_tracks_and_playlist_title
- can_retry_yt_0s_error
- pick_next_auto_search_track

## God Nodes (most connected - your core abstractions)
1. `run_app()` - 90 edges
2. `AppBackend` - 87 edges
3. `tr()` - 64 edges
4. `Track` - 34 edges
5. `MpvPlayer` - 26 edges
6. `is_en()` - 23 edges
7. `QueueState` - 19 edges
8. `CookieBrowser` - 17 edges
9. `classify_input()` - 16 edges
10. `JsonVal` - 14 edges

## Surprising Connections (you probably didn't know these)
- `extract_query_video_id()` --calls--> `is_valid_video_id()`  [INFERRED]
  src/main.rs → src/extractor.rs
- `extract_quick_paste_url()` --calls--> `is_supported_media_url()`  [INFERRED]
  src/main.rs → src/extractor.rs
- `run_app()` --calls--> `find_app_hwnd()`  [INFERRED]
  src/main.rs → src/tray.rs
- `run_app()` --calls--> `focus_app_window()`  [INFERRED]
  src/main.rs → src/tray.rs
- `run_app()` --calls--> `notify_existing_instance()`  [INFERRED]
  src/main.rs → src/tray.rs

## Import Cycles
- 2-file cycle: `src/player.rs -> src/settings.rs -> src/player.rs`
- 3-file cycle: `src/extractor.rs -> src/settings.rs -> src/player.rs -> src/extractor.rs`

## Communities (45 total, 8 thin omitted)

### Community 0 - "Win32 FFI & System Tray"
Cohesion: 0.01
Nodes (16): HELPER_CLASS_NAME, HELPER_WINDOW_TITLE, HELPER_WINDOW_TITLE_SMOKE, ID_TRAY_PLAY_PAUSE, ID_TRAY_QUIT, ID_TRAY_SHOW, MINI_CHROME_MASK, SINGLE_INSTANCE_MUTEX (+8 more)

### Community 1 - "main.rs"
Cohesion: 0.06
Nodes (17): Playback & Queue Management, consume_resume_seek(), extract_query_video_id(), extract_quick_paste_url(), format_speed(), main(), PrefetchedTrack, test_consume_resume_seek() (+9 more)

### Community 2 - "extractor.rs"
Cohesion: 0.12
Nodes (20): Multi-Source Streaming (YouTube, SoundCloud, Spotify Bridge), AUDIO_FORMAT_SELECTOR, cookies_args(), cookies_args_for(), CREATE_NO_WINDOW, default_cookies_dirs(), DEFAULT_TIMEOUT_SECS, find_ytdlp() (+12 more)

### Community 3 - "AppBackend Event & Playback"
Cohesion: 0.10
Nodes (14): history_path(), session_path(), default_lyrics_query(), AbLoopState, Active, Off, SetA, app_cookies_path() (+6 more)

### Community 4 - "player.rs"
Cohesion: 0.13
Nodes (17): build_mpv_af_string(), CREATE_NO_WINDOW, DEFAULT_PIPE, EQ_FREQS, find_json_key_value_start(), find_mpv(), find_mpv_exe_recursive(), find_mpv_in() (+9 more)

### Community 5 - "Offline Playlist JSON Parser"
Cohesion: 0.12
Nodes (35): Offline JSON Playlists, Track, extract_json_array_slice(), load_history_from(), load_session_from(), MAX_HISTORY, mk(), record_history_track() (+27 more)

### Community 6 - "GitHub Release CI Workflow"
Cohesion: 0.09
Nodes (21): runs-on, steps, jobs, build-installer, name, on, push, workflow_dispatch (+13 more)

### Community 7 - "settings.rs"
Cohesion: 0.14
Nodes (10): find_rc_exe(), main(), Win32 Tray & Global Media Key Integration, COOKIE_BROWSER, EQ_PRESETS, LANG_EN, matching_eq_preset(), sanitize_discord_client_id() (+2 more)

### Community 8 - "fetch_thumbnail_rgba"
Cohesion: 0.25
Nodes (8): extract_spotify(), fetch_thumbnail_rgba(), fetch_url_bytes(), is_valid_video_id(), test_fetch_thumbnail_rejects_unsafe_url(), test_is_valid_video_id(), test_live_fetch_thumbnail_rgba(), fetch_lrclib_json()

### Community 9 - "Global Keyboard Hook & Window"
Cohesion: 0.29
Nodes (5): enum_app_window_proc(), EnumWindowSearch, helper_wnd_proc(), ll_keyboard_proc(), show_popup()

### Community 10 - "Tray Action Events"
Cohesion: 0.20
Nodes (9): emit_action(), HelperState, TrayAction, Next, Prev, Quit, Show, Stop (+1 more)

### Community 11 - "Tray Lifecycle Handle"
Cohesion: 0.25
Nodes (3): HAS_QUEUE, SMTC_ACTIVE, TrayHandle

### Community 12 - "SleepTimerState"
Cohesion: 0.20
Nodes (9): SleepTickAction, CountdownTick, FinishedPause, None, SleepTimerState, Countdown, EndOfTrack, Off (+1 more)

### Community 13 - "to_wide"
Cohesion: 0.18
Nodes (8): acquire_default_single_instance(), acquire_single_instance(), create_tray_icon(), notify_existing_instance(), save_json_dialog(), SingleInstanceGuard, test_single_instance_mutex_blocks_second_and_releases_on_drop(), to_wide()

### Community 18 - "Spec: UI Shell & Themes (`ui-shell-themes`) — V1"
Cohesion: 0.11
Nodes (18): 1. Sidebar Tab Index Contract (`AppWindow.active-tab`), 2. Theme Contract (`ThemeId` & `global Theme`), 3. Extensible `Settings` Contract (`src/settings.rs`), 4. Quick Paste (`Ctrl+V`) Contract, Assumptions, Boundaries, Boundary / Interface Contracts for Downstream Modules, Code Style (+10 more)

### Community 19 - "Spec: Audio & DSP Controls (`audio-dsp-controls`) — V1"
Cohesion: 0.14
Nodes (13): Assumptions, Boundaries, Capabilities & Acceptance Criteria, Code Style & Boundary Design, Commands, Objective, Open Questions, Out of Scope (Deferred) (+5 more)

### Community 20 - ".append_single"
Cohesion: 0.43
Nodes (5): mk(), test_pending_index_remaps_and_next_steps_past_pending(), test_prev_and_next_while_detached_and_empty_queue(), test_remove_group_while_detached_and_active(), test_remove_item_before_active_and_active_detached()

### Community 21 - "QueueState"
Cohesion: 0.25
Nodes (3): PlaylistGroup, QueueState, test_group_collapse_expand_rows()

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
Nodes (33): active_lyric_index(), active_lyric_index_tracks_playback_with_lead_tolerance(), clean_lyrics_query(), clean_lyrics_query_strips_noise_and_splits_artist(), collapse_spaces(), fetch_lyrics(), is_noise_tag(), json_string_field() (+25 more)

### Community 28 - "Spec: Synced Lyrics (`synced-lyrics`) — V1"
Cohesion: 0.14
Nodes (13): Assumptions, Boundaries, Code Style, Commands, Objective, Open Questions, Out of Scope (Deferred), Project Structure & Files Touched (+5 more)

### Community 29 - "Spec: Playback History & Startup Resume (`history-resume`) — V1"
Cohesion: 0.14
Nodes (13): Assumptions, Boundaries, Code Style, Commands, Objective, Open Questions, Out of Scope (Deferred), Project Structure & Files Touched (+5 more)

### Community 30 - "discord.rs"
Cohesion: 0.09
Nodes (18): build_activity_payload(), build_activity_payload_handles_unicode_clamping_and_timestamps(), build_clear_payload(), build_clear_payload_sets_null_activity_and_string_nonce(), clamp_discord_field(), connect_pipe(), discord_worker_loop(), DiscordCmd (+10 more)

### Community 31 - "smtc.rs"
Cohesion: 0.07
Nodes (12): SmtcAction, Next, Pause, Play, Prev, Stop, SmtcHandle, SmtcStatus (+4 more)

### Community 32 - "Spec: Native Windows Integration (`windows-integration`) — V1"
Cohesion: 0.14
Nodes (13): Assumptions, Boundaries, Code Style, Commands, Objective, Open Questions, Out of Scope (Deferred), Project Structure & Files Touched (+5 more)

### Community 33 - "get_window_rect"
Cohesion: 0.15
Nodes (14): compute_mini_bottom_right_rect(), get_window_rect(), is_smtc_active(), mini_bottom_right_rect_in_work_area(), MiniMenuAction, Expand, HideToTray, Quit (+6 more)

### Community 34 - "JsonVal"
Cohesion: 0.20
Nodes (11): JsonVal, Arr, Bool, Null, Num, Obj, Str, MiniJson<'a> (+3 more)

### Community 35 - "AudioDevice"
Cohesion: 0.67
Nodes (3): AudioDevice, parse_audio_device_list(), test_parse_audio_device_list()

### Community 37 - "classify_input"
Cohesion: 0.22
Nodes (14): classify_input(), extract_tracks(), InputKind, Playlist, Search, Single, SpotifyCollection, SpotifyTrack (+6 more)

### Community 38 - "is_safe_url"
Cohesion: 0.17
Nodes (15): extract_audio_url(), extract_audio_url_youtube_fallback(), is_safe_url(), is_soundcloud_host(), is_supported_media_url(), is_youtube_host(), is_youtube_track_id(), normalize_text() (+7 more)

### Community 39 - "CookieBrowser"
Cohesion: 0.18
Nodes (8): cookie_browser(), CookieBrowser, Brave, Chrome, Edge, Firefox, None, set_cookie_browser()

### Community 40 - "ThemeId"
Cohesion: 0.16
Nodes (10): load_settings_from(), parse_eq_bands(), Settings, ThemeId, Dark, Light, Midnight, Nord (+2 more)

### Community 42 - "parse_tracks_and_playlist_title"
Cohesion: 0.29
Nodes (6): format_meta(), parse_tracks_and_playlist_title(), parse_tracks_output(), test_parse_playlist_title_utf8(), test_parse_soundcloud_7col_and_stub_fallback(), test_parse_tracks_output_utf8_and_filters()

### Community 43 - "can_retry_yt_0s_error"
Cohesion: 0.67
Nodes (4): can_retry_yt_0s_error(), extract_presence_meta(), should_retry_premature_eof(), test_extract_presence_meta_cleans_yt_and_sc_titles()

### Community 45 - "pick_next_auto_search_track"
Cohesion: 0.67
Nodes (3): pick_next_auto_search_track(), QueueEntry, test_pick_next_auto_search_track()

## Knowledge Gaps
- **56 isolated node(s):** `Next`, `Prev`, `Quit`, `Show`, `Stop` (+51 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 348 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **8 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `tr()` connect `Offline Playlist JSON Parser` to `Win32 FFI & System Tray`, `main.rs`, `extractor.rs`, `JsonVal`, `AppBackend Event & Playback`, `classify_input`, `is_safe_url`, `player.rs`, `fetch_thumbnail_rgba`, `MpvPlayer`, `settings.rs`, `get_window_rect`, `Global Keyboard Hook & Window`, `to_wide`?**
  _High betweenness centrality (0.120) - this node is a cross-community bridge._
- **Are the 24 inferred relationships involving `run_app()` (e.g. with `history_path()` and `load_history_from()`) actually correct?**
  _`run_app()` has 24 INFERRED edges - model-reasoned connections that need verification._
- **What connects `Next`, `Prev`, `Quit` to the rest of the system?**
  _56 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Win32 FFI & System Tray` be split into smaller, more focused modules?**
  _Cohesion score 0.014492753623188406 - nodes in this community are weakly interconnected._
- **Why does `AppBackend` connect `AppBackend Event & Playback` to `main.rs`, `get_window_rect`, `MpvPlayer`, `Offline Playlist JSON Parser`, `ThemeId`, `Tray Lifecycle Handle`, `SleepTimerState`, `QueueState`, `LoopMode`, `lyrics.rs`, `discord.rs`, `smtc.rs`?**
  _High betweenness centrality (0.062) - this node is a cross-community bridge._
- **Are the 56 inferred relationships involving `tr()` (e.g. with `classify_input()` and `extract_audio_url()`) actually correct?**
  _`tr()` has 56 INFERRED edges - model-reasoned connections that need verification._
- **Should `main.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.06306306306306306 - nodes in this community are weakly interconnected._