#![cfg_attr(not(test), windows_subsystem = "windows")]

mod discord;
mod extractor;
mod history;
mod lyrics;
mod player;
mod playlist;
mod settings;
mod smtc;
mod tray;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use discord::DiscordHandle;

use extractor::{
    classify_input, extract_audio_url, extract_audio_url_youtube_fallback, extract_tracks,
    fetch_thumbnail_rgba, is_supported_media_url, is_valid_video_id, is_youtube_track_id,
    InputKind, SearchSource, Track,
};
use history::{
    history_path, load_history_from, load_session_from, record_history_track, save_history_to,
    save_session_to, session_path, SessionSnapshot,
};
use lyrics::{
    active_lyric_index, clean_lyrics_query, default_lyrics_query, fetch_lyrics, LyricsData,
    LyricsEntry,
};
use player::{build_mpv_af_string, AudioDevice, MpvPlayer, DEFAULT_PIPE};
use settings::{
    is_en, load_settings_from, matching_eq_preset, sanitize_discord_client_id, save_settings_to,
    set_cookie_browser, set_lang, settings_path, tr, CookieBrowser, Settings, ThemeId, EQ_PRESETS,
};
use slint::{
    CloseRequestResponse, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer,
    SharedString, Timer, TimerMode, VecModel,
};
use smtc::{SmtcAction, SmtcHandle, SmtcStatus};
use tray::{
    acquire_default_single_instance, compute_mini_bottom_right_rect, find_app_hwnd,
    focus_app_window, get_window_rect, notify_existing_instance, open_cookies_dialog,
    open_json_dialog, read_clipboard_text, save_json_dialog, set_window_frameless,
    set_window_topmost_and_rect, show_fatal_error, show_mini_popup_menu, start_window_drag,
    MiniMenuAction, TrayAction, TrayHandle, WindowRect,
};

slint::include_modules!();

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtractMode {
    SearchOnly,
    PlayAndQueue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopMode {
    Off,
    Auto,
    All,
    One,
}

impl LoopMode {
    fn next(self) -> Self {
        match self {
            Self::Off => Self::Auto,
            Self::Auto => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Off => "Loop",
            Self::Auto => "Auto",
            Self::All => "Loop:All",
            Self::One => "Loop:1",
        }
    }
}

#[derive(Debug, Clone)]
struct QueueEntry {
    track: Track,
    group_id: Option<u64>,
}

#[derive(Debug, Clone)]
struct PlaylistGroup {
    name: String,
    expanded: bool,
}

#[derive(Debug, Default)]
struct QueueState {
    entries: Vec<QueueEntry>,
    groups: HashMap<u64, PlaylistGroup>,
    next_group_id: u64,
    current_index: Option<usize>,
    pending_index: Option<usize>,
    last_played_id: Option<String>,
    history: Vec<usize>,
    playing_detached: bool,
    resume_index: Option<usize>,
}

impl QueueState {
    fn is_active(&self) -> bool {
        self.current_index.is_some() || self.playing_detached
    }

    fn is_active_or_pending(&self) -> bool {
        self.is_active() || self.pending_index.is_some()
    }

    fn append_single(&mut self, track: Track) -> usize {
        let idx = self.entries.len();
        self.entries.push(QueueEntry {
            track,
            group_id: None,
        });
        idx
    }

    fn append_group(&mut self, name: String, tracks: Vec<Track>) -> usize {
        let start_idx = self.entries.len();
        if tracks.is_empty() {
            return start_idx;
        }
        self.next_group_id += 1;
        let gid = self.next_group_id;
        self.groups.insert(
            gid,
            PlaylistGroup {
                name,
                expanded: false,
            },
        );
        for track in tracks {
            self.entries.push(QueueEntry {
                track,
                group_id: Some(gid),
            });
        }
        start_idx
    }

    fn toggle_group(&mut self, gid: u64) {
        if let Some(g) = self.groups.get_mut(&gid) {
            g.expanded = !g.expanded;
        }
    }

    fn remove_item(&mut self, idx: usize) {
        if idx >= self.entries.len() {
            return;
        }
        let removed = self.entries.remove(idx);
        if let Some(gid) = removed.group_id {
            if !self.entries.iter().any(|e| e.group_id == Some(gid)) {
                self.groups.remove(&gid);
            }
        }

        self.history.retain(|&h| h != idx);
        for h in &mut self.history {
            if *h > idx {
                *h -= 1;
            }
        }

        if self.pending_index == Some(idx) {
            self.pending_index = None;
        } else if let Some(p) = self.pending_index {
            if p > idx {
                self.pending_index = Some(p - 1);
            }
        }

        if self.current_index == Some(idx) {
            self.current_index = None;
            self.playing_detached = true;
            self.resume_index = Some(idx);
        } else if let Some(cur) = self.current_index {
            if cur > idx {
                self.current_index = Some(cur - 1);
            }
        } else if let Some(res) = self.resume_index {
            if res > idx {
                self.resume_index = Some(res - 1);
            }
        }
    }

    fn remove_group(&mut self, gid: u64) {
        if !self.groups.contains_key(&gid) && !self.entries.iter().any(|e| e.group_id == Some(gid))
        {
            return;
        }
        let old_len = self.entries.len();
        let mut old_to_new: Vec<Option<usize>> = Vec::with_capacity(old_len);
        let mut kept_before: Vec<usize> = Vec::with_capacity(old_len);
        let mut new_entries = Vec::with_capacity(old_len);

        for entry in self.entries.drain(..) {
            kept_before.push(new_entries.len());
            if entry.group_id == Some(gid) {
                old_to_new.push(None);
            } else {
                let new_idx = new_entries.len();
                old_to_new.push(Some(new_idx));
                new_entries.push(entry);
            }
        }
        self.entries = new_entries;
        self.groups.remove(&gid);

        self.history = self
            .history
            .iter()
            .filter_map(|&h| old_to_new.get(h).copied().flatten())
            .collect();

        if let Some(p) = self.pending_index {
            self.pending_index = old_to_new.get(p).copied().flatten();
        }

        if let Some(cur) = self.current_index {
            if let Some(Some(new_cur)) = old_to_new.get(cur) {
                self.current_index = Some(*new_cur);
            } else {
                self.current_index = None;
                self.playing_detached = true;
                self.resume_index = Some(kept_before.get(cur).copied().unwrap_or(0));
            }
        } else if let Some(res) = self.resume_index {
            let mapped = old_to_new
                .get(res)
                .copied()
                .flatten()
                .unwrap_or_else(|| kept_before.get(res).copied().unwrap_or(self.entries.len()));
            self.resume_index = Some(mapped);
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.groups.clear();
        self.history.clear();
        self.current_index = None;
        self.pending_index = None;
        self.last_played_id = None;
        self.playing_detached = false;
        self.resume_index = None;
    }

    fn next_random_index(&self, cur: Option<usize>, rng_state: &mut u64) -> usize {
        *rng_state = rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let len = self.entries.len();
        if len <= 1 {
            return 0;
        }
        let pick = ((*rng_state >> 33) as usize) % (len - 1);
        match cur {
            Some(c) if pick >= c => pick + 1,
            _ => pick,
        }
    }

    fn next_index(
        &self,
        from_eof: bool,
        loop_mode: LoopMode,
        shuffle: bool,
        rng_state: &mut u64,
    ) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        if from_eof && loop_mode == LoopMode::One {
            if let Some(cur) = self.current_index {
                return Some(cur);
            }
        }
        if shuffle && self.entries.len() > 1 {
            let anchor = if !from_eof {
                self.pending_index.or(self.current_index)
            } else {
                self.current_index
            };
            return Some(self.next_random_index(anchor, rng_state));
        }

        let candidate = if !from_eof {
            if let Some(p) = self.pending_index {
                p + 1
            } else if let Some(cur) = self.current_index {
                cur + 1
            } else if self.playing_detached {
                self.resume_index.unwrap_or(0)
            } else {
                0
            }
        } else if let Some(cur) = self.current_index {
            cur + 1
        } else if self.playing_detached {
            self.resume_index.unwrap_or(0)
        } else {
            0
        };

        if candidate < self.entries.len() {
            Some(candidate)
        } else if loop_mode == LoopMode::All {
            Some(0)
        } else {
            None
        }
    }

    fn prev_index(&mut self, loop_mode: LoopMode) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        while let Some(prev) = self.history.pop() {
            if prev < self.entries.len() && Some(prev) != self.current_index {
                return Some(prev);
            }
        }
        if let Some(cur) = self.current_index {
            if cur > 0 {
                return Some(cur - 1);
            }
        } else if self.playing_detached {
            if let Some(res) = self.resume_index {
                if res > 0 {
                    return Some((res - 1).min(self.entries.len() - 1));
                }
            }
        }
        if loop_mode == LoopMode::All {
            Some(self.entries.len() - 1)
        } else {
            None
        }
    }

    fn tracks_snapshot(&self) -> Vec<Track> {
        self.entries.iter().map(|e| e.track.clone()).collect()
    }

    fn group_tracks(&self, gid: u64) -> Option<(String, Vec<Track>)> {
        let tracks: Vec<Track> = self
            .entries
            .iter()
            .filter(|e| e.group_id == Some(gid))
            .map(|e| e.track.clone())
            .collect();
        if tracks.is_empty() {
            return None;
        }
        let name = self
            .groups
            .get(&gid)
            .map(|g| g.name.clone())
            .unwrap_or_else(|| "Playlist".to_string());
        Some((name, tracks))
    }

    fn build_rows(&self) -> Vec<QueueRow> {
        self.build_rows_lang(is_en())
    }

    fn build_rows_lang(&self, en: bool) -> Vec<QueueRow> {
        let mut rows = Vec::new();
        let mut i = 0;
        while i < self.entries.len() {
            if let Some(gid) = self.entries[i].group_id {
                let start = i;
                while i < self.entries.len() && self.entries[i].group_id == Some(gid) {
                    i += 1;
                }
                let end = i;
                let group = self.groups.get(&gid);
                let name = group.map(|g| g.name.as_str()).unwrap_or("Playlist");
                let expanded = group.map(|g| g.expanded).unwrap_or(false);
                let group_active = self
                    .current_index
                    .map(|cur| cur >= start && cur < end)
                    .unwrap_or(false);
                let count = end - start;
                let meta = if en {
                    format!("{count} tracks")
                } else {
                    format!("{count} bài")
                };

                rows.push(QueueRow {
                    title: name.into(),
                    meta: meta.into(),
                    active: group_active,
                    is_group: true,
                    expanded,
                    indented: false,
                    queue_idx: -1,
                    group_id: gid as i32,
                });

                if expanded {
                    for idx in start..end {
                        let t = &self.entries[idx].track;
                        rows.push(QueueRow {
                            title: t.title.clone().into(),
                            meta: t.meta.clone().into(),
                            active: self.current_index == Some(idx),
                            is_group: false,
                            expanded: false,
                            indented: true,
                            queue_idx: idx as i32,
                            group_id: gid as i32,
                        });
                    }
                }
            } else {
                let t = &self.entries[i].track;
                rows.push(QueueRow {
                    title: t.title.clone().into(),
                    meta: t.meta.clone().into(),
                    active: self.current_index == Some(i),
                    is_group: false,
                    expanded: false,
                    indented: false,
                    queue_idx: i as i32,
                    group_id: -1,
                });
                i += 1;
            }
        }
        rows
    }
}

struct PrefetchedTrack {
    track_id: String,
    url: String,
    resolved_thumb: Option<String>,
}

fn pick_next_auto_search_track(
    search_results: &[Track],
    queue_entries: &[QueueEntry],
    last_track_id: Option<&str>,
) -> Option<Track> {
    if search_results.is_empty() {
        return None;
    }
    let start = last_track_id
        .and_then(|id| search_results.iter().position(|t| t.id == id))
        .map(|k| k + 1)
        .unwrap_or(0);
    let queued_ids: HashSet<&str> = queue_entries.iter().map(|e| e.track.id.as_str()).collect();
    search_results
        .get(start..)?
        .iter()
        .find(|t| !queued_ids.contains(t.id.as_str()))
        .cloned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AbLoopState {
    Off,
    SetA(u64),
    Active { a: u64, b: u64 },
}

impl AbLoopState {
    fn toggle(&mut self, pos: u64) -> Option<(Option<u64>, Option<u64>)> {
        match *self {
            Self::Off => {
                *self = Self::SetA(pos);
                Some((Some(pos), None))
            }
            Self::SetA(a) => {
                if pos == a {
                    return None;
                }
                let (lo, hi) = if pos < a { (pos, a) } else { (a, pos) };
                *self = Self::Active { a: lo, b: hi };
                Some((Some(lo), Some(hi)))
            }
            Self::Active { .. } => {
                *self = Self::Off;
                Some((None, None))
            }
        }
    }

    fn clear(&mut self) {
        *self = Self::Off;
    }

    fn ui_state(self) -> i32 {
        match self {
            Self::Off => 0,
            Self::SetA(_) => 1,
            Self::Active { .. } => 2,
        }
    }

    fn ui_text(self) -> String {
        match self {
            Self::Off => String::new(),
            Self::SetA(a) => format!("A {}", format_time(a)),
            Self::Active { a, b } => format!("{} - {}", format_time(a), format_time(b)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SleepTimerState {
    Off,
    Countdown {
        remaining_secs: u64,
        pre_fade_vol: Option<i32>,
    },
    EndOfTrack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SleepTickAction {
    None,
    CountdownTick {
        remaining_secs: u64,
        fade_vol: Option<i32>,
    },
    FinishedPause {
        restore_vol: i32,
    },
}

impl SleepTimerState {
    fn tick(&mut self, current_user_vol: i32) -> SleepTickAction {
        let Self::Countdown {
            remaining_secs,
            pre_fade_vol,
        } = self
        else {
            return SleepTickAction::None;
        };
        if *remaining_secs <= 1 {
            let restore_vol = pre_fade_vol.unwrap_or(current_user_vol);
            *self = Self::Off;
            return SleepTickAction::FinishedPause { restore_vol };
        }
        *remaining_secs -= 1;
        let fade_vol = if *remaining_secs <= 5 {
            let pf = *pre_fade_vol.get_or_insert(current_user_vol);
            Some((pf * (*remaining_secs - 1) as i32) / 5)
        } else {
            None
        };
        SleepTickAction::CountdownTick {
            remaining_secs: *remaining_secs,
            fade_vol,
        }
    }
}

struct AppBackend {
    ui: slint::Weak<AppWindow>,
    player: Arc<MpvPlayer>,
    tray: TrayHandle,
    smtc: Option<SmtcHandle>,
    discord: DiscordHandle,
    mini_mode: bool,
    mini_always_on_top: bool,
    saved_window_style: Option<i32>,
    saved_normal_rect: Option<WindowRect>,
    saved_was_maximized: bool,
    presence_dur_synced: bool,
    premature_eof_retried_id: Option<String>,
    settings: Settings,
    eq_model: Rc<VecModel<i32>>,
    volume: i32,
    ab_loop: AbLoopState,
    sleep_timer: SleepTimerState,
    sleep_slint_timer: Timer,
    audio_device_names: Vec<String>,
    selected_audio_device_name: String,
    play_history: Vec<Track>,
    active_track: Option<Track>,
    lyrics_cache: HashMap<String, LyricsEntry>,
    lyrics_seq: u64,
    lyrics_loaded_for: Option<String>,
    lyrics_inflight_id: Option<String>,
    lyrics_active_index: i32,
    pending_resume_seek: Option<(String, u64)>,
    active_resume_seek: Option<(u64, u64)>,
    search_results: Vec<Track>,
    q: QueueState,
    pending_pl_tracks: Vec<Track>,
    prefetched: Option<PrefetchedTrack>,
    prefetch_inflight_id: Option<String>,
    loading_title: Option<String>,
    is_paused: bool,
    is_loading: bool,
    search_inflight: u32,
    shuffle: bool,
    loop_mode: LoopMode,
    search_seq: u64,
    play_seq: u64,
    thumb_seq: u64,
    active_stream_gen: u64,
    mpv_at_eof: bool,
    consecutive_errors: u32,
    pos_secs: u64,
    dur_secs: u64,
    is_seeking: bool,
    dialog_open: bool,
    quitting: bool,
    smoke_test: bool,
    smoke_exit_code: i32,
    rng_state: u64,
}

thread_local! {
    static BACKEND: RefCell<Option<Rc<RefCell<AppBackend>>>> = const { RefCell::new(None) };
}

fn with_backend<F: FnOnce(&Rc<RefCell<AppBackend>>)>(f: F) {
    let rc = BACKEND.with(|b| b.borrow().as_ref().cloned());
    if let Some(rc) = rc {
        f(&rc);
    }
}

fn format_speed(s: f64) -> String {
    let scaled = (s * 100.0).round() as i32;
    if scaled % 10 == 0 {
        format!("{:.1}x", scaled as f64 / 100.0)
    } else {
        format!("{:.2}x", scaled as f64 / 100.0)
    }
}

fn format_time(secs: u64) -> String {
    if secs >= 3600 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        format!("{h}:{m:02}:{s:02}")
    } else {
        let m = secs / 60;
        let s = secs % 60;
        format!("{m:02}:{s:02}")
    }
}

impl AppBackend {
    fn ui(&self) -> Option<AppWindow> {
        self.ui.upgrade()
    }

    fn set_status(&self, msg: &str) {
        if let Some(ui) = self.ui() {
            ui.set_status_text(msg.into());
        }
    }

    fn set_loading_track(&mut self, loading: bool) {
        self.is_loading = loading;
        if let Some(ui) = self.ui() {
            ui.set_is_loading_track(loading);
        }
    }

    fn sync_search_model(&self) {
        if let Some(ui) = self.ui() {
            let items: Vec<TrackItem> = self
                .search_results
                .iter()
                .map(|t| TrackItem {
                    title: t.title.clone().into(),
                    meta: t.meta.clone().into(),
                    active: false,
                })
                .collect();
            ui.set_search_results(ModelRc::new(VecModel::from(items)));
            ui.set_selected_search(-1);
        }
    }

    fn sync_queue_model(&self) {
        if let Some(ui) = self.ui() {
            let rows = self.q.build_rows();
            ui.set_queue_rows(ModelRc::new(VecModel::from(rows)));
            ui.set_queue_count(self.q.entries.len() as i32);
        }
        self.tray.set_has_queue(!self.q.entries.is_empty() || self.q.playing_detached);
    }

    fn sync_playlists_model(&self) {
        if let Some(ui) = self.ui() {
            let names: Vec<SharedString> = playlist::list_playlists(&playlist::playlists_dir())
                .into_iter()
                .map(SharedString::from)
                .collect();
            ui.set_playlist_names(ModelRc::new(VecModel::from(names)));
        }
    }

    fn sync_history_model(&self) {
        if let Some(ui) = self.ui() {
            let items: Vec<TrackItem> = self
                .play_history
                .iter()
                .map(|t| TrackItem {
                    title: t.title.clone().into(),
                    meta: t.meta.clone().into(),
                    active: false,
                })
                .collect();
            ui.set_history_items(ModelRc::new(VecModel::from(items)));
        }
    }

    fn save_session_snapshot(&self) {
        if self.smoke_test {
            return;
        }
        let pos = self
            .active_resume_seek
            .map(|(_, p)| p)
            .unwrap_or(self.pos_secs);
        let snap = SessionSnapshot {
            current_index: self.q.current_index,
            pos_secs: pos,
            dur_secs: self.dur_secs,
            tracks: self.q.tracks_snapshot(),
        };
        let _ = save_session_to(&session_path(), &snap);
    }

    fn clear_resume_seeks(&mut self) {
        self.pending_resume_seek = None;
        self.active_resume_seek = None;
    }

    fn clear_unloaded_detached(&mut self) {
        if self.active_stream_gen == 0 && self.q.playing_detached {
            self.q.playing_detached = false;
            self.q.resume_index = None;
            self.active_track = None;
            self.is_paused = false;
            self.clear_resume_seeks();
            self.reset_seek_ui();
            self.reset_lyrics_ui();
            self.sync_external_presence();
            if let Some(ui) = self.ui() {
                ui.set_is_playing(false);
                ui.set_now_title(tr("Chưa phát bài nào", "Nothing playing").into());
                ui.set_status_text(
                    tr(
                        "Nhập từ khóa để tìm hoặc dán link YouTube / SoundCloud / Spotify",
                        "Enter keywords to search or paste a YouTube / SoundCloud / Spotify link",
                    )
                    .into(),
                );
            }
        }
    }

    fn is_lyrics_visible(&self) -> bool {
        self.ui().is_some_and(|u| {
            let tab = u.get_active_tab();
            tab == 3 || (tab == 1 && u.get_stage_right_tab() == 1)
        })
    }

    fn reset_lyrics_ui(&mut self) {
        self.lyrics_seq += 1;
        self.lyrics_loaded_for = None;
        self.lyrics_inflight_id = None;
        self.lyrics_active_index = -1;
        if let Some(ui) = self.ui() {
            ui.set_lyrics_lines(ModelRc::new(VecModel::default()));
            ui.set_lyrics_mode(0);
            ui.set_lyrics_active_index(-1);
            ui.set_lyrics_query("".into());
        }
    }

    fn apply_lyrics_entry(&mut self, track_id: Option<&str>, entry: &LyricsEntry) {
        self.lyrics_inflight_id = None;
        self.lyrics_loaded_for = track_id.map(|s| s.to_string());

        let (mode, rows): (i32, Vec<LyricRow>) = match &entry.data {
            LyricsData::Synced(lines) => (
                2,
                lines
                    .iter()
                    .map(|l| LyricRow {
                        text: l.text.clone().into(),
                    })
                    .collect(),
            ),
            LyricsData::Plain(lines) => (
                3,
                lines
                    .iter()
                    .map(|l| LyricRow {
                        text: l.clone().into(),
                    })
                    .collect(),
            ),
            LyricsData::NotFound => (4, Vec::new()),
        };

        let active_idx = match &entry.data {
            LyricsData::Synced(lines) if track_id.is_some() => {
                active_lyric_index(lines, self.pos_secs as f64)
            }
            _ => -1,
        };
        self.lyrics_active_index = active_idx;

        if let Some(ui) = self.ui() {
            ui.set_lyrics_query(entry.query_used.clone().into());
            ui.set_lyrics_lines(ModelRc::new(VecModel::from(rows)));
            ui.set_lyrics_mode(mode);
            ui.set_lyrics_active_index(active_idx);
        }
    }

    fn ensure_lyrics(&mut self, custom_query: Option<String>) {
        if self.smoke_test {
            return;
        }
        let cleaned_custom = custom_query
            .as_deref()
            .map(|q| q.trim().to_string())
            .filter(|q| !q.is_empty());
        if custom_query.is_some() && cleaned_custom.is_none() {
            return;
        }

        let track_opt = self.active_track.clone();
        if track_opt.is_none() && cleaned_custom.is_none() {
            if let Some(ui) = self.ui() {
                ui.set_lyrics_lines(ModelRc::new(VecModel::default()));
                ui.set_lyrics_mode(0);
                ui.set_lyrics_active_index(-1);
            }
            return;
        }

        let track_id = track_opt.as_ref().map(|t| t.id.clone());
        if cleaned_custom.is_none() {
            if let Some(ref tid) = track_id {
                if self.lyrics_loaded_for.as_deref() == Some(tid.as_str())
                    || self.lyrics_inflight_id.as_deref() == Some(tid.as_str())
                {
                    return;
                }
                if let Some(cached) = self.lyrics_cache.get(tid).cloned() {
                    self.apply_lyrics_entry(Some(tid), &cached);
                    return;
                }
            }
        }

        self.lyrics_seq += 1;
        let seq = self.lyrics_seq;
        self.lyrics_inflight_id = track_id.clone();

        let (title, meta, prefill_query, dur) = match &track_opt {
            Some(t) => {
                let q = cleaned_custom
                    .clone()
                    .unwrap_or_else(|| default_lyrics_query(&t.title, &t.meta));
                let d = (self.dur_secs > 0).then_some(self.dur_secs);
                (t.title.clone(), t.meta.clone(), q, d)
            }
            None => (
                String::new(),
                String::new(),
                cleaned_custom.clone().unwrap_or_default(),
                None,
            ),
        };

        if cleaned_custom.is_some() {
            self.lyrics_loaded_for = None;
            self.lyrics_active_index = -1;
        }
        if let Some(ui) = self.ui() {
            ui.set_lyrics_query(prefill_query.into());
            ui.set_lyrics_lines(ModelRc::new(VecModel::default()));
            ui.set_lyrics_active_index(-1);
            ui.set_lyrics_mode(1);
        }

        thread::spawn(move || {
            let entry = fetch_lyrics(&title, &meta, dur, cleaned_custom.as_deref());
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| {
                    let mut st = rc.borrow_mut();
                    if st.quitting || seq != st.lyrics_seq {
                        return;
                    }
                    let current_id = st.active_track.as_ref().map(|t| t.id.clone());
                    if track_id != current_id {
                        return;
                    }
                    if let Some(ref tid) = track_id {
                        if entry.data != LyricsData::NotFound {
                            st.lyrics_cache.insert(tid.clone(), entry.clone());
                        }
                        st.apply_lyrics_entry(Some(tid), &entry);
                    } else {
                        st.apply_lyrics_entry(None, &entry);
                    }
                });
            });
        });
    }

    fn update_lyrics_highlight_at(&mut self, pos_secs: f64) {
        let Some(tid) = self.active_track.as_ref().map(|t| t.id.as_str()) else {
            return;
        };
        if self.lyrics_loaded_for.as_deref() != Some(tid) {
            return;
        }
        let Some(entry) = self.lyrics_cache.get(tid) else {
            return;
        };
        let LyricsData::Synced(lines) = &entry.data else {
            return;
        };
        let idx = active_lyric_index(lines, pos_secs);
        if idx != self.lyrics_active_index {
            self.lyrics_active_index = idx;
            if let Some(ui) = self.ui() {
                ui.set_lyrics_active_index(idx);
            }
        }
    }

    fn on_seek_lyric(&mut self, line_idx: i32) {
        if line_idx < 0 || self.active_stream_gen == 0 || !self.q.is_active() || self.mpv_at_eof {
            return;
        }
        let Some(tid) = self.active_track.as_ref().map(|t| t.id.as_str()) else {
            return;
        };
        if self.lyrics_loaded_for.as_deref() != Some(tid) {
            return;
        }
        let Some(entry) = self.lyrics_cache.get(tid) else {
            return;
        };
        let LyricsData::Synced(lines) = &entry.data else {
            return;
        };
        let Some(line) = lines.get(line_idx as usize) else {
            return;
        };
        let target = if self.dur_secs > 0 {
            line.time_secs.max(0.0).min(self.dur_secs as f64)
        } else {
            line.time_secs.max(0.0)
        };
        self.clear_resume_seeks();
        self.pos_secs = target.floor() as u64;
        self.player.seek(target);
        if let Some(ui) = self.ui() {
            ui.set_pos_secs(self.pos_secs.min(i32::MAX as u64) as i32);
            ui.set_pos_text(format_time(self.pos_secs).into());
        }
        self.update_lyrics_highlight_at(target);
        self.sync_external_presence();
        self.save_session_snapshot();
    }

    fn sync_external_presence(&mut self) {
        let Some(ref track) = self.active_track else {
            if let Some(ref smtc) = self.smtc {
                smtc.clear();
            }
            self.discord.clear_presence();
            return;
        };

        let (title, artist) = extract_presence_meta(track);
        let is_actively_playing =
            self.active_stream_gen != 0 && self.q.is_active() && !self.mpv_at_eof && !self.is_paused;

        if let Some(ref smtc) = self.smtc {
            smtc.set_metadata(&title, &artist);
            smtc.set_status(if is_actively_playing {
                SmtcStatus::Playing
            } else if self.q.is_active() || self.is_paused {
                SmtcStatus::Paused
            } else {
                SmtcStatus::Stopped
            });
        }

        if is_actively_playing {
            let now_epoch = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .ok();
            let start_epoch = now_epoch.map(|now| now.saturating_sub(self.pos_secs));
            let end_epoch = match (start_epoch, (self.dur_secs > 0).then_some(self.dur_secs)) {
                (Some(start), Some(dur)) => Some(start + dur),
                _ => None,
            };
            self.presence_dur_synced = self.dur_secs > 0;
            self.discord
                .update_presence(&title, &artist, start_epoch, end_epoch);
        } else {
            self.discord.clear_presence();
        }
    }

    fn toggle_mini_mode(&mut self) {
        let Some(ui) = self.ui() else {
            return;
        };
        let app_hwnd = find_app_hwnd("SonaLite");
        if !self.mini_mode {
            let was_max = ui.window().is_maximized();
            self.saved_was_maximized = was_max;
            if was_max {
                ui.window().set_maximized(false);
            }
            self.saved_normal_rect = get_window_rect(app_hwnd);
            self.mini_mode = true;
            ui.set_speed_menu_open(false);
            ui.set_picker_open(false);
            ui.set_search_input_focused(false);
            ui.set_playlist_input_focused(false);
            ui.set_lyrics_input_focused(false);
            ui.set_discord_id_focused(false);
            ui.set_mini_mode(true);
            Timer::single_shot(Duration::from_millis(20), || {
                with_backend(|rc| {
                    let mut st = rc.borrow_mut();
                    if !st.mini_mode || st.quitting {
                        return;
                    }
                    let Some(ui) = st.ui() else {
                        return;
                    };
                    let hwnd = find_app_hwnd("SonaLite");
                    let on_top = st.mini_always_on_top;
                    set_window_frameless(hwnd, true, &mut st.saved_window_style);
                    let sf = ui.window().scale_factor().max(1.0);
                    let phys_w = (360.0 * sf).round() as i32;
                    let phys_h = (74.0 * sf).round() as i32;
                    let margin = (12.0 * sf).round() as i32;
                    let rect = compute_mini_bottom_right_rect(phys_w, phys_h, margin);
                    set_window_topmost_and_rect(hwnd, on_top, rect);
                });
            });
        } else {
            self.mini_mode = false;
            ui.set_mini_mode(false);
            set_window_frameless(app_hwnd, false, &mut self.saved_window_style);
            if let Some(rect) = self.saved_normal_rect.take() {
                set_window_topmost_and_rect(app_hwnd, false, Some(rect));
            } else {
                set_window_topmost_and_rect(app_hwnd, false, None);
                ui.window().set_size(slint::LogicalSize::new(960.0, 600.0));
            }
            if std::mem::take(&mut self.saved_was_maximized) {
                ui.window().set_maximized(true);
            }
        }
    }

    fn on_smtc_play(&mut self) {
        if self.active_stream_gen == 0 || self.mpv_at_eof || !self.q.is_active() || self.is_paused
        {
            self.on_toggle_pause();
        }
    }

    fn on_smtc_pause(&mut self) {
        if self.active_stream_gen != 0 && self.q.is_active() && !self.mpv_at_eof && !self.is_paused
        {
            self.on_toggle_pause();
        }
    }

    fn reset_seek_ui(&mut self) {
        self.pos_secs = 0;
        self.dur_secs = 0;
        self.is_seeking = false;
        if let Some(ui) = self.ui() {
            ui.set_pos_secs(0);
            ui.set_dur_secs(0);
            ui.set_pos_text("00:00".into());
            ui.set_dur_text("00:00".into());
        }
    }

    fn submit_search(me: &Rc<RefCell<Self>>, raw_query: &str) {
        let query = raw_query.trim().to_string();
        if query.is_empty() {
            return;
        }

        let source = me
            .borrow()
            .ui()
            .map(|u| {
                if u.get_search_source() == 1 {
                    SearchSource::SoundCloud
                } else {
                    SearchSource::YouTube
                }
            })
            .unwrap_or(SearchSource::YouTube);

        let mode = match classify_input(&query, source, 10) {
            Ok(InputKind::Single(_))
            | Ok(InputKind::Playlist(_))
            | Ok(InputKind::SpotifyTrack(_))
            | Ok(InputKind::SpotifyCollection { .. }) => ExtractMode::PlayAndQueue,
            Ok(InputKind::Search(_)) => ExtractMode::SearchOnly,
            Err(e) => {
                me.borrow().set_status(&e);
                return;
            }
        };

        let (seq, limit) = {
            let mut st = me.borrow_mut();
            st.search_inflight += 1;
            if let Some(ui) = st.ui() {
                ui.set_is_searching(true);
            }
            match mode {
                ExtractMode::SearchOnly => {
                    st.search_seq += 1;
                    st.set_status(tr("Đang tìm 10 kết quả...", "Searching 10 results..."));
                    (st.search_seq, 10usize)
                }
                ExtractMode::PlayAndQueue => {
                    st.play_seq += 1;
                    st.set_loading_track(false);
                    st.q.pending_index = None;
                    st.loading_title = None;
                    st.set_status(tr(
                        "Đang tải link để phát ngay...",
                        "Loading link to play now...",
                    ));
                    (st.play_seq, 1usize)
                }
            }
        };

        thread::spawn(move || {
            let res = extract_tracks(&query, source, limit);
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| {
                    let mut st = rc.borrow_mut();
                    st.search_inflight = st.search_inflight.saturating_sub(1);
                    if let Some(ui) = st.ui() {
                        ui.set_is_searching(st.search_inflight > 0);
                    }
                    match res {
                        Ok((kind, pl_title, tracks)) => match mode {
                            ExtractMode::SearchOnly => {
                                if seq != st.search_seq {
                                    return;
                                }
                                st.search_results = tracks;
                                st.sync_search_model();
                                if let Some(ui) = st.ui() {
                                    ui.set_active_tab(0);
                                }
                                let n = st.search_results.len();
                                st.set_status(&if is_en() {
                                    format!("Found {n} results — double-click to add to Queue")
                                } else {
                                    format!("Tìm thấy {n} kết quả — bấm đúp để thêm vào Queue")
                                });

                                if st.smoke_test {
                                    let valid_vi = !st.search_results.is_empty()
                                        && st.search_results.iter().any(|t| {
                                            t.title.chars().any(|c| c as u32 > 127)
                                                && !t.title.contains('\u{FFFD}')
                                        });
                                    if !valid_vi {
                                        st.smoke_exit_code = 2;
                                        Self::finish_quit(&mut st);
                                    } else {
                                        let thumb_id = st.search_results[0].id.clone();
                                        let thumb_url = st.search_results[0].thumb.clone();
                                        if let Ok((w, h, rgba)) =
                                            fetch_thumbnail_rgba(&thumb_id, thumb_url.as_deref())
                                        {
                                            if let Some(ui) = st.ui() {
                                                let buf =
                                                    SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                                                        &rgba, w, h,
                                                    );
                                                ui.set_thumbnail(Image::from_rgba8(buf));
                                                ui.set_has_thumbnail(true);
                                            }
                                            Self::run_smoke_eof_check(&mut st);
                                        } else {
                                            st.smoke_exit_code = 2;
                                            Self::finish_quit(&mut st);
                                        }
                                    }
                                }
                            }
                            ExtractMode::PlayAndQueue => {
                                if seq != st.play_seq {
                                    return;
                                }
                                let matched_offset = match &kind {
                                    InputKind::Playlist(target) => extract_query_video_id(target)
                                        .and_then(|vid| tracks.iter().position(|t| t.id == vid))
                                        .unwrap_or(0),
                                    _ => 0,
                                };
                                let start_idx = match kind {
                                    InputKind::Playlist(_) => {
                                        let name =
                                            pl_title.unwrap_or_else(|| "Playlist".to_string());
                                        st.q.append_group(name, tracks)
                                    }
                                    InputKind::SpotifyCollection { .. } => {
                                        let name = pl_title.unwrap_or_else(|| {
                                            tr("Playlist Spotify", "Spotify Playlist").to_string()
                                        });
                                        st.q.append_group(name, tracks)
                                    }
                                    _ => {
                                        let first = st.q.entries.len();
                                        for t in tracks {
                                            st.q.append_single(t);
                                        }
                                        first
                                    }
                                };
                                st.sync_queue_model();
                                st.clear_resume_seeks();
                                st.save_session_snapshot();
                                if let Some(ui) = st.ui() {
                                    ui.set_active_tab(1);
                                }
                                st.play_index(start_idx + matched_offset, true);
                            }
                        },
                        Err(err) => {
                            let stale = match mode {
                                ExtractMode::SearchOnly => seq != st.search_seq,
                                ExtractMode::PlayAndQueue => seq != st.play_seq,
                            };
                            if !stale {
                                st.set_status(&format!("{}: {err}", tr("Lỗi", "Error")));
                                if st.smoke_test && mode == ExtractMode::SearchOnly {
                                    st.smoke_exit_code = 2;
                                    Self::finish_quit(&mut st);
                                }
                            }
                        }
                    }
                });
            });
        });
    }

    fn run_smoke_eof_check(st: &mut Self) {
        st.q.clear();
        st.q.append_single(Track {
            id: "smoke1".into(),
            title: "Smoke Sine 1".into(),
            meta: String::new(),
            thumb: None,
        });
        st.q.append_single(Track {
            id: "smoke2".into(),
            title: "Smoke Sine 2".into(),
            meta: String::new(),
            thumb: None,
        });
        st.q.current_index = Some(0);
        st.q.pending_index = None;
        st.loading_title = None;
        st.set_loading_track(false);
        st.is_paused = false;
        st.mpv_at_eof = false;
        st.consecutive_errors = 0;
        st.sync_queue_model();
        st.active_stream_gen = st.player.play("av://lavfi:sine=frequency=440:duration=0.4");
    }

    fn play_search_item(&mut self, idx: usize) {
        let Some(track) = self.search_results.get(idx).cloned() else {
            return;
        };
        self.clear_resume_seeks();
        let q_idx = self.q.append_single(track);
        self.sync_queue_model();
        self.play_index(q_idx, true);
    }

    fn add_track_to_queue(&mut self, track: Track) {
        let title = track.title.clone();
        let start_idx = self.q.append_single(track);
        self.sync_queue_model();
        self.save_session_snapshot();
        self.set_status(&if is_en() {
            format!("Added to Queue: {title}")
        } else {
            format!("Đã thêm vào Queue: {title}")
        });
        if !self.q.is_active_or_pending() {
            self.play_index(start_idx, false);
        }
    }

    fn add_search_item(&mut self, idx: usize) {
        if let Some(track) = self.search_results.get(idx).cloned() {
            self.add_track_to_queue(track);
        }
    }

    fn play_history_item(&mut self, idx: usize) {
        let Some(track) = self.play_history.get(idx).cloned() else {
            return;
        };
        self.clear_resume_seeks();
        let q_idx = self.q.append_single(track);
        self.sync_queue_model();
        self.play_index(q_idx, true);
    }

    fn add_history_item(&mut self, idx: usize) {
        if let Some(track) = self.play_history.get(idx).cloned() {
            self.add_track_to_queue(track);
        }
    }

    fn clear_history(&mut self) {
        self.play_history.clear();
        self.sync_history_model();
        let _ = save_history_to(&history_path(), &self.play_history);
        self.set_status(tr("Đã xóa lịch sử phát", "Playback history cleared"));
    }

    fn open_pl_picker_for_track(&mut self, track: Track) {
        let title = if is_en() {
            format!("Add '{}' to playlist", track.title)
        } else {
            format!("Thêm '{}' vào playlist", track.title)
        };
        self.open_pl_picker(vec![track], title);
    }

    fn play_queue_item(&mut self, idx: usize) {
        self.clear_resume_seeks();
        self.play_index(idx, true);
    }

    fn activate_track(
        &mut self,
        idx: usize,
        record_history: bool,
        url: String,
        resolved_thumb: Option<String>,
    ) {
        if idx >= self.q.entries.len() {
            return;
        }
        if record_history {
            if let Some(cur) = self.q.current_index {
                if cur != idx {
                    self.q.history.push(cur);
                }
            }
        }

        self.q.pending_index = None;
        self.loading_title = None;
        self.mpv_at_eof = false;
        self.is_paused = false;
        self.consecutive_errors = 0;
        self.q.playing_detached = false;
        self.q.resume_index = None;
        self.q.current_index = Some(idx);
        self.set_loading_track(false);
        self.prefetched = None;

        let track = self.q.entries[idx].track.clone();
        self.q.last_played_id = Some(track.id.clone());
        if self.premature_eof_retried_id.as_deref() != Some(track.id.as_str()) {
            self.premature_eof_retried_id = None;
        }
        self.active_track = Some(track.clone());
        self.presence_dur_synced = false;
        self.lyrics_seq += 1;
        self.lyrics_loaded_for = None;
        self.lyrics_inflight_id = None;
        self.lyrics_active_index = -1;

        self.reset_seek_ui();
        self.clear_ab_loop_silent();
        if let Some(ui) = self.ui() {
            ui.set_now_title(track.title.clone().into());
            ui.set_status_text(tr("Đang phát", "Playing").into());
            ui.set_is_playing(true);
            ui.set_has_thumbnail(false);
            ui.set_thumbnail(Image::default());
        }
        self.sync_queue_model();
        self.active_stream_gen = self.player.play(&url);
        self.active_resume_seek =
            consume_resume_seek(&mut self.pending_resume_seek, &track.id)
                .map(|pos| (self.active_stream_gen, pos));
        self.sync_external_presence();

        if let Some(cached) = self.lyrics_cache.get(&track.id).cloned() {
            self.apply_lyrics_entry(Some(&track.id), &cached);
        } else if self.is_lyrics_visible() {
            self.ensure_lyrics(None);
        } else if let Some(ui) = self.ui() {
            ui.set_lyrics_lines(ModelRc::new(VecModel::default()));
            ui.set_lyrics_mode(0);
            ui.set_lyrics_active_index(-1);
            ui.set_lyrics_query(default_lyrics_query(&track.title, &track.meta).into());
        }

        if !self.smoke_test {
            record_history_track(&mut self.play_history, track.clone());
            self.sync_history_model();
            let _ = save_history_to(&history_path(), &self.play_history);
            self.save_session_snapshot();
        }

        self.thumb_seq += 1;
        let t_seq = self.thumb_seq;
        let had_thumb = track.thumb.is_some() || is_valid_video_id(&track.id);
        if !self.smoke_test {
            if had_thumb {
                Self::spawn_thumbnail_fetch(track.id.clone(), track.thumb.clone(), t_seq);
            } else if let Some(t_url) = resolved_thumb {
                if let Some(entry) = self.q.entries.get_mut(idx) {
                    if entry.track.id == track.id && entry.track.thumb.is_none() {
                        entry.track.thumb = Some(t_url.clone());
                    }
                }
                Self::spawn_thumbnail_fetch(track.id.clone(), Some(t_url), t_seq);
            }
        }
    }

    fn play_index(&mut self, idx: usize, record_history: bool) {
        self.play_index_internal(idx, record_history, false);
    }

    fn play_index_internal(&mut self, idx: usize, record_history: bool, yt_fallback: bool) {
        if idx >= self.q.entries.len() {
            return;
        }
        let track = self.q.entries[idx].track.clone();

        if self.smoke_test && track.id == "smoke2" {
            self.smoke_exit_code = 0;
            Self::finish_quit(self);
            return;
        }

        self.play_seq += 1;
        let seq = self.play_seq;

        if !yt_fallback
            && self
                .prefetched
                .as_ref()
                .is_some_and(|p| p.track_id == track.id)
        {
            if let Some(p) = self.prefetched.take() {
                self.activate_track(idx, record_history, p.url, p.resolved_thumb);
                return;
            }
        }

        self.q.pending_index = Some(idx);
        self.loading_title = Some(track.title.clone());
        self.set_loading_track(true);
        let status_prefix = if yt_fallback {
            tr("Đang thử lại luồng YouTube", "Retrying YouTube stream")
        } else {
            tr("Đang tải", "Loading")
        };
        self.set_status(&format!("{status_prefix}: {}", track.title));

        let vid = track.id;
        thread::spawn(move || {
            let res = if yt_fallback {
                extract_audio_url_youtube_fallback(&vid)
            } else {
                extract_audio_url(&vid)
            };
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| {
                    let mut st = rc.borrow_mut();
                    if seq != st.play_seq || st.quitting {
                        return;
                    }
                    st.set_loading_track(false);
                    st.loading_title = None;
                    let target_idx = st.q.pending_index.take();
                    match res {
                        Ok((url, resolved_thumb)) => {
                            if let Some(t_idx) = target_idx.filter(|&i| {
                                st.q.entries.get(i).is_some_and(|e| e.track.id == vid)
                            }) {
                                st.activate_track(t_idx, record_history, url, resolved_thumb);
                            } else if st.mpv_at_eof {
                                st.on_next(true);
                            } else if !st.q.is_active() {
                                st.set_status(tr(
                                    "Nhập từ khóa để tìm hoặc dán link YouTube / SoundCloud / Spotify",
                                    "Enter keywords to search or paste a YouTube / SoundCloud / Spotify link",
                                ));
                            } else if st.is_paused {
                                st.set_status(tr("Tạm dừng", "Paused"));
                            } else {
                                st.set_status(tr("Đang phát", "Playing"));
                            }
                        }
                        Err(err) => {
                            if st.mpv_at_eof || !st.q.is_active() {
                                if let Some(ui) = st.ui() {
                                    ui.set_is_playing(false);
                                }
                            }
                            st.set_status(&format!(
                                "{}: {err}",
                                tr("Lỗi lấy audio", "Audio error")
                            ));
                        }
                    }
                });
            });
        });
    }

    fn spawn_thumbnail_fetch(vid: String, thumb_url: Option<String>, seq: u64) {
        thread::spawn(move || {
            if let Ok((w, h, rgba)) = fetch_thumbnail_rgba(&vid, thumb_url.as_deref()) {
                let _ = slint::invoke_from_event_loop(move || {
                    with_backend(|rc| {
                        let st = rc.borrow();
                        if seq != st.thumb_seq || st.quitting {
                            return;
                        }
                        if let Some(ui) = st.ui() {
                            let buf =
                                SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, w, h);
                            ui.set_thumbnail(Image::from_rgba8(buf));
                            ui.set_has_thumbnail(true);
                        }
                    });
                });
            }
        });
    }

    fn peek_next_track_id(&self) -> Option<String> {
        let mut rng = self.rng_state;
        if let Some(next_idx) = self
            .q
            .next_index(true, self.loop_mode, self.shuffle, &mut rng)
        {
            return self.q.entries.get(next_idx).map(|e| e.track.id.clone());
        }
        if self.loop_mode == LoopMode::Auto {
            let anchor_id = self
                .q
                .current_index
                .and_then(|i| self.q.entries.get(i))
                .map(|e| e.track.id.as_str())
                .or(self.q.last_played_id.as_deref());
            return pick_next_auto_search_track(&self.search_results, &self.q.entries, anchor_id)
                .map(|t| t.id);
        }
        None
    }

    fn maybe_prefetch_next(&mut self) {
        let Some(next_id) = self.peek_next_track_id() else {
            return;
        };
        if self
            .prefetched
            .as_ref()
            .is_some_and(|p| p.track_id == next_id)
            || self.prefetch_inflight_id.as_deref() == Some(next_id.as_str())
        {
            return;
        }
        self.prefetch_inflight_id = Some(next_id.clone());
        let id_for_thread = next_id.clone();
        thread::spawn(move || {
            let res = extract_audio_url(&id_for_thread);
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| {
                    let mut st = rc.borrow_mut();
                    if st.quitting {
                        return;
                    }
                    let still_current =
                        st.prefetch_inflight_id.as_deref() == Some(next_id.as_str());
                    if still_current {
                        st.prefetch_inflight_id = None;
                    }
                    if let Ok((url, resolved_thumb)) = res {
                        if still_current
                            && st.peek_next_track_id().as_deref() == Some(next_id.as_str())
                        {
                            st.prefetched = Some(PrefetchedTrack {
                                track_id: next_id,
                                url,
                                resolved_thumb,
                            });
                        }
                    }
                });
            });
        });
    }

    fn on_progress(&mut self, gen: u64, pos: u64, dur: u64) {
        if gen != self.active_stream_gen
            || self.quitting
            || !self.q.is_active()
            || self.is_seeking
            || self.mpv_at_eof
        {
            return;
        }
        if pos >= 2 {
            self.consecutive_errors = 0;
            self.premature_eof_retried_id = None;
        }
        let mut effective_pos = pos;
        if let Some((seek_gen, target_pos)) = self.active_resume_seek {
            if seek_gen == gen && dur > 0 {
                self.active_resume_seek = None;
                let clamped = target_pos.min(dur.saturating_sub(1));
                if clamped > 1 {
                    self.player.seek(clamped as f64);
                    effective_pos = clamped;
                }
            }
        }
        self.dur_secs = dur;
        self.pos_secs = effective_pos.min(dur.max(effective_pos));
        if let Some(ui) = self.ui() {
            ui.set_dur_secs(self.dur_secs.min(i32::MAX as u64) as i32);
            ui.set_pos_secs(self.pos_secs.min(i32::MAX as u64) as i32);
            ui.set_pos_text(format_time(self.pos_secs).into());
            ui.set_dur_text(format_time(self.dur_secs).into());
        }
        self.update_lyrics_highlight_at(self.pos_secs as f64);
        if !self.presence_dur_synced && dur > 0 {
            self.sync_external_presence();
        }
        if !self.smoke_test && !self.is_loading && dur > 0 && dur.saturating_sub(pos) <= 15 {
            self.maybe_prefetch_next();
        }
    }

    fn on_mpv_eof(&mut self, gen: u64) {
        if gen != self.active_stream_gen || self.quitting || !self.q.is_active() {
            return;
        }
        self.mpv_at_eof = true;
        if self.is_loading {
            if let Some(ui) = self.ui() {
                ui.set_is_playing(false);
            }
            return;
        }
        if !self.smoke_test && self.pos_secs == 0 && (self.dur_secs == 0 || self.dur_secs > 1) {
            if let Some(cur) = self.q.current_index {
                if let Some(tid) = self.q.entries.get(cur).map(|e| e.track.id.clone()) {
                    if should_retry_premature_eof(self.premature_eof_retried_id.as_deref(), &tid) {
                        let use_yt_fallback = is_youtube_track_id(&tid);
                        self.premature_eof_retried_id = Some(tid);
                        self.prefetched = None;
                        self.play_index_internal(cur, false, use_yt_fallback);
                        return;
                    }
                }
            }
            self.on_mpv_error(
                gen,
                tr("Luồng phát ngắt sớm ở 0s", "Stream closed early at 0s"),
            );
            return;
        }
        self.consecutive_errors = 0;
        if matches!(self.sleep_timer, SleepTimerState::EndOfTrack) {
            self.sleep_timer = SleepTimerState::Off;
            self.is_paused = true;
            self.clear_ab_loop_silent();
            if let Some(ui) = self.ui() {
                ui.set_is_playing(false);
                ui.set_sleep_mode(0);
                ui.set_sleep_countdown("".into());
            }
            self.set_status(tr(
                "Đã tạm dừng theo hẹn giờ hết bài",
                "Paused by end-of-track sleep timer",
            ));
            self.sync_external_presence();
            return;
        }
        self.on_next(true);
    }

    fn on_mpv_error(&mut self, gen: u64, err: &str) {
        if gen != self.active_stream_gen || self.quitting || !self.q.is_active() {
            return;
        }
        self.mpv_at_eof = true;
        if self.is_loading {
            if let Some(ui) = self.ui() {
                ui.set_is_playing(false);
            }
            return;
        }
        if self.smoke_test {
            self.on_next(true);
            return;
        }
        if self.pos_secs == 0 && (self.dur_secs == 0 || self.dur_secs > 1) {
            if let Some(cur) = self.q.current_index {
                if let Some(tid) = self.q.entries.get(cur).map(|e| e.track.id.clone()) {
                    if can_retry_yt_0s_error(
                        self.premature_eof_retried_id.as_deref(),
                        &tid,
                        self.pos_secs,
                        self.dur_secs,
                    ) {
                        self.premature_eof_retried_id = Some(tid);
                        self.prefetched = None;
                        self.play_index_internal(cur, false, true);
                        return;
                    }
                }
            }
        }
        self.consecutive_errors += 1;
        let mut probe_rng = self.rng_state;
        let has_next_queue = self
            .q
            .next_index(true, self.loop_mode, self.shuffle, &mut probe_rng)
            .is_some();
        let has_auto = self.loop_mode == LoopMode::Auto
            && pick_next_auto_search_track(
                &self.search_results,
                &self.q.entries,
                self.q.last_played_id.as_deref(),
            )
            .is_some();
        let can_skip = self.consecutive_errors <= 2
            && self.loop_mode != LoopMode::One
            && (has_next_queue || has_auto);
        if can_skip {
            self.set_status(&if is_en() {
                format!("Stream error ({err}), skipping...")
            } else {
                format!("Lỗi luồng ({err}), tự chuyển bài...")
            });
            self.on_next(true);
        } else {
            self.q.playing_detached = false;
            self.q.resume_index = None;
            self.q.current_index = None;
            self.active_track = None;
            self.premature_eof_retried_id = None;
            self.prefetched = None;
            self.prefetch_inflight_id = None;
            self.mpv_at_eof = false;
            self.thumb_seq += 1;
            self.sync_queue_model();
            self.clear_ab_loop_silent();
            self.clear_resume_seeks();
            self.reset_lyrics_ui();
            self.save_session_snapshot();
            self.sync_external_presence();
            self.set_status(&format!("{}: {err}", tr("Lỗi phát", "Playback error")));
            if let Some(ui) = self.ui() {
                ui.set_is_playing(false);
            }
        }
    }

    fn on_next(&mut self, from_eof: bool) {
        self.clear_resume_seeks();
        let mut rng = self.rng_state;
        let next = self
            .q
            .next_index(from_eof, self.loop_mode, self.shuffle, &mut rng);
        self.rng_state = rng;

        if let Some(idx) = next {
            self.play_index(idx, true);
        } else if self.loop_mode == LoopMode::Auto {
            let anchor_id = self
                .q
                .pending_index
                .or(self.q.current_index)
                .and_then(|i| self.q.entries.get(i))
                .map(|e| e.track.id.as_str())
                .or(self.q.last_played_id.as_deref());
            if let Some(track) =
                pick_next_auto_search_track(&self.search_results, &self.q.entries, anchor_id)
            {
                let idx = self.q.append_single(track);
                self.sync_queue_model();
                self.play_index(idx, true);
                return;
            }
            self.finish_queue_ended(from_eof);
        } else {
            self.finish_queue_ended(from_eof);
        }
    }

    fn finish_queue_ended(&mut self, from_eof: bool) {
        self.play_seq += 1;
        self.thumb_seq += 1;
        self.set_loading_track(false);
        self.loading_title = None;
        self.q.pending_index = None;
        self.prefetched = None;
        self.prefetch_inflight_id = None;
        self.mpv_at_eof = false;
        if !from_eof && self.q.playing_detached {
            self.player.stop();
        }
        self.q.current_index = None;
        self.q.playing_detached = false;
        self.q.resume_index = None;
        self.active_track = None;
        self.premature_eof_retried_id = None;
        self.is_paused = false;
        self.reset_seek_ui();
        self.clear_ab_loop_silent();
        self.clear_resume_seeks();
        self.reset_lyrics_ui();
        self.sync_queue_model();
        self.save_session_snapshot();
        self.sync_external_presence();
        self.set_status(tr("Đã phát hết hàng đợi", "Finished playing queue"));
        if let Some(ui) = self.ui() {
            ui.set_is_playing(false);
        }
    }

    fn on_prev(&mut self) {
        self.clear_resume_seeks();
        if let Some(idx) = self.q.prev_index(self.loop_mode) {
            self.play_index(idx, false);
        }
    }

    fn on_toggle_pause(&mut self) {
        if self.is_loading && (self.active_stream_gen == 0 || !self.q.is_active() || self.mpv_at_eof) {
            return;
        }
        if self.active_stream_gen == 0 {
            if let Some(cur) = self.q.current_index {
                self.play_index(cur, false);
            } else if !self.q.entries.is_empty() {
                self.clear_resume_seeks();
                self.play_index(0, false);
            }
            return;
        }
        if self.mpv_at_eof {
            if let Some(cur) = self.q.current_index {
                self.play_index(cur, false);
            } else if !self.q.entries.is_empty() {
                self.play_index(0, false);
            }
            return;
        }
        if !self.q.is_active() {
            if !self.q.entries.is_empty() {
                self.play_index(0, false);
            }
            return;
        }
        self.is_paused = !self.is_paused;
        self.player.set_pause(self.is_paused);
        if self.is_paused {
            self.save_session_snapshot();
        }
        if let Some(ui) = self.ui() {
            ui.set_is_playing(!self.is_paused);
            ui.set_status_text(if self.is_paused {
                tr("Tạm dừng", "Paused").into()
            } else {
                tr("Đang phát", "Playing").into()
            });
        }
        self.sync_external_presence();
    }

    fn on_media_stop(&mut self) {
        self.play_seq += 1;
        self.thumb_seq += 1;
        self.set_loading_track(false);
        self.loading_title = None;
        self.q.pending_index = None;
        self.prefetched = None;
        self.prefetch_inflight_id = None;
        self.mpv_at_eof = false;
        self.is_paused = false;
        self.q.current_index = None;
        self.q.playing_detached = false;
        self.q.resume_index = None;
        self.active_track = None;
        self.premature_eof_retried_id = None;
        self.player.stop();
        self.reset_seek_ui();
        self.clear_ab_loop_silent();
        self.clear_resume_seeks();
        self.reset_lyrics_ui();
        if let Some(ui) = self.ui() {
            ui.set_is_playing(false);
            ui.set_has_thumbnail(false);
            ui.set_thumbnail(Image::default());
            ui.set_status_text(tr("Đã dừng phát", "Playback stopped").into());
        }
        self.sync_queue_model();
        self.save_session_snapshot();
        self.sync_external_presence();
    }

    fn clear_queue(&mut self) {
        self.play_seq += 1;
        self.thumb_seq += 1;
        self.set_loading_track(false);
        self.loading_title = None;
        self.prefetched = None;
        self.prefetch_inflight_id = None;
        self.mpv_at_eof = false;
        self.is_paused = false;
        self.active_track = None;
        self.premature_eof_retried_id = None;
        self.q.clear();
        self.player.stop();
        self.reset_seek_ui();
        self.clear_ab_loop_silent();
        self.clear_resume_seeks();
        self.reset_lyrics_ui();
        if let Some(ui) = self.ui() {
            ui.set_is_playing(false);
            ui.set_has_thumbnail(false);
            ui.set_thumbnail(Image::default());
            ui.set_now_title(tr("Chưa phát bài nào", "Nothing playing").into());
            ui.set_status_text(tr("Đã xóa hàng đợi", "Queue cleared").into());
        }
        self.sync_queue_model();
        self.save_session_snapshot();
        self.sync_external_presence();
    }

    fn append_playlist_to_queue(&mut self, name: String, tracks: Vec<Track>, verb_vi: &str, verb_en: &str) {
        let count = tracks.len();
        let was_active = self.q.is_active_or_pending();
        let start_idx = self.q.append_group(name.clone(), tracks);
        self.sync_queue_model();
        self.save_session_snapshot();
        if let Some(ui) = self.ui() {
            ui.set_active_tab(1);
        }
        if self.is_lyrics_visible() {
            self.ensure_lyrics(None);
        }
        self.set_status(&if is_en() {
            format!("{verb_en} '{name}' ({count} tracks) — click group to expand")
        } else {
            format!("{verb_vi} '{name}' ({count} bài) — bấm vào nhóm để mở")
        });
        if !was_active {
            self.play_index(start_idx, false);
        }
    }

    fn save_playlist(&mut self, raw_name: &str) {
        let tracks = self.q.tracks_snapshot();
        if tracks.is_empty() {
            self.set_status(tr("Hàng đợi đang trống", "Queue is empty"));
            return;
        }
        let Some(clean) = playlist::sanitize_name(raw_name) else {
            self.set_status(tr(
                "Nhập tên playlist hợp lệ để lưu",
                "Enter a valid playlist name to save",
            ));
            return;
        };
        let dir = playlist::playlists_dir();
        match playlist::save_playlist(&dir, &clean, &tracks) {
            Ok(_) => {
                self.sync_playlists_model();
                if let Some(ui) = self.ui() {
                    ui.set_playlist_name_input(clean.clone().into());
                }
                self.set_status(&if is_en() {
                    format!("Saved playlist '{clean}' ({} tracks)", tracks.len())
                } else {
                    format!("Đã lưu playlist '{clean}' ({} bài)", tracks.len())
                });
            }
            Err(e) => self.set_status(&format!("{}: {e}", tr("Lỗi", "Error"))),
        }
    }

    fn load_playlist(&mut self, name: &str) {
        let Some(clean) = playlist::sanitize_name(name) else {
            self.set_status(tr("Tên playlist không hợp lệ", "Invalid playlist name"));
            return;
        };
        let path = playlist::playlists_dir().join(format!("{clean}.json"));
        match playlist::load_playlist(&path) {
            Ok(tracks) => {
                self.append_playlist_to_queue(clean, tracks, "Đã thêm playlist", "Added playlist")
            }
            Err(e) => self.set_status(&format!("{}: {e}", tr("Lỗi", "Error"))),
        }
    }

    fn delete_playlist(&mut self, name: &str) {
        let Some(clean) = playlist::sanitize_name(name) else {
            return;
        };
        let dir = playlist::playlists_dir();
        match playlist::delete_playlist(&dir, &clean) {
            Ok(()) => {
                self.sync_playlists_model();
                self.set_status(&if is_en() {
                    format!("Deleted playlist '{clean}'")
                } else {
                    format!("Đã xóa playlist '{clean}'")
                });
            }
            Err(e) => self.set_status(&format!("{}: {e}", tr("Lỗi", "Error"))),
        }
    }

    fn update_playlist(&mut self, name: &str) {
        let tracks = self.q.tracks_snapshot();
        if tracks.is_empty() {
            self.set_status(tr("Hàng đợi đang trống", "Queue is empty"));
            return;
        }
        let Some(clean) = playlist::sanitize_name(name) else {
            self.set_status(tr("Tên playlist không hợp lệ", "Invalid playlist name"));
            return;
        };
        let dir = playlist::playlists_dir();
        let path = dir.join(format!("{clean}.json"));
        if !path.is_file() {
            self.set_status(&if is_en() {
                format!("Playlist '{clean}' not found")
            } else {
                format!("Không tìm thấy playlist '{clean}'")
            });
            return;
        }
        match playlist::save_playlist(&dir, &clean, &tracks) {
            Ok(_) => {
                self.sync_playlists_model();
                self.set_status(&if is_en() {
                    format!("Updated playlist '{clean}' ({} tracks)", tracks.len())
                } else {
                    format!("Đã cập nhật playlist '{clean}' ({} bài)", tracks.len())
                });
            }
            Err(e) => self.set_status(&format!("{}: {e}", tr("Lỗi", "Error"))),
        }
    }

    fn open_pl_picker(&mut self, tracks: Vec<Track>, title: String) {
        if tracks.is_empty() {
            return;
        }
        self.pending_pl_tracks = tracks;
        self.sync_playlists_model();
        if let Some(ui) = self.ui() {
            ui.set_picker_title(title.into());
            ui.set_picker_open(true);
        }
    }

    fn close_pl_picker(&mut self) {
        self.pending_pl_tracks.clear();
        if let Some(ui) = self.ui() {
            ui.set_picker_open(false);
        }
    }

    fn confirm_add_to_playlist(&mut self, target_name: &str) {
        let incoming = std::mem::take(&mut self.pending_pl_tracks);
        if let Some(ui) = self.ui() {
            ui.set_picker_open(false);
        }
        if incoming.is_empty() {
            return;
        }
        let dir = playlist::playlists_dir();
        match playlist::append_to_playlist(&dir, target_name, &incoming) {
            Ok((added, skipped)) => {
                self.sync_playlists_model();
                if skipped > 0 {
                    self.set_status(&if is_en() {
                        format!(
                            "Added {added} tracks to '{target_name}' ({skipped} duplicates skipped)"
                        )
                    } else {
                        format!("Đã thêm {added} bài vào '{target_name}' (bỏ qua {skipped} trùng)")
                    });
                } else {
                    self.set_status(&if is_en() {
                        format!("Added {added} tracks to '{target_name}'")
                    } else {
                        format!("Đã thêm {added} bài vào '{target_name}'")
                    });
                }
            }
            Err(e) => self.set_status(&format!("{}: {e}", tr("Lỗi", "Error"))),
        }
    }

    fn import_playlist(me: &Rc<RefCell<Self>>) {
        {
            let mut st = me.borrow_mut();
            if st.dialog_open {
                return;
            }
            st.dialog_open = true;
        }
        thread::spawn(move || {
            let chosen = open_json_dialog();
            let loaded = chosen.map(|p| {
                let name = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Playlist Import")
                    .to_string();
                (name, playlist::load_playlist(&p))
            });
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| {
                    let mut st = rc.borrow_mut();
                    st.dialog_open = false;
                    if let Some((name, res)) = loaded {
                        match res {
                            Ok(tracks) => st.append_playlist_to_queue(
                                name,
                                tracks,
                                "Đã import",
                                "Imported",
                            ),
                            Err(e) => {
                                st.set_status(&format!("{}: {e}", tr("Lỗi import", "Import error")))
                            }
                        }
                    }
                });
            });
        });
    }

    fn export_playlist(me: &Rc<RefCell<Self>>) {
        let tracks = {
            let mut st = me.borrow_mut();
            if st.dialog_open {
                return;
            }
            let snap = st.q.tracks_snapshot();
            if snap.is_empty() {
                st.set_status(tr("Hàng đợi đang trống", "Queue is empty"));
                return;
            }
            st.dialog_open = true;
            snap
        };
        thread::spawn(move || {
            let chosen = save_json_dialog();
            let saved = chosen.map(|p| {
                let json = playlist::serialize_tracks(&tracks);
                fs::write(p, json.as_bytes()).map(|()| tracks.len())
            });
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| {
                    let mut st = rc.borrow_mut();
                    st.dialog_open = false;
                    if let Some(res) = saved {
                        match res {
                            Ok(n) => st.set_status(&if is_en() {
                                format!("Exported {n} tracks to JSON file")
                            } else {
                                format!("Đã export {n} bài ra file JSON")
                            }),
                            Err(e) => {
                                st.set_status(&format!("{}: {e}", tr("Lỗi export", "Export error")))
                            }
                        }
                    }
                });
            });
        });
    }

    fn apply_audio_filters(&self) {
        let af = build_mpv_af_string(
            &self.settings.eq_bands,
            self.settings.pitch_semitones,
            self.settings.loudnorm,
        );
        self.player.set_audio_filters(&af);
    }

    fn sync_eq_model_from_settings(&self) {
        for (i, &g) in self.settings.eq_bands.iter().enumerate() {
            self.eq_model.set_row_data(i, g as i32);
        }
        if let Some(ui) = self.ui() {
            ui.set_eq_preset_idx(matching_eq_preset(&self.settings.eq_bands));
        }
    }

    fn set_eq_band(&mut self, idx: usize, val: i32) {
        if idx >= 10 {
            return;
        }
        let g = val.clamp(-12, 12) as i8;
        if self.settings.eq_bands[idx] == g {
            return;
        }
        self.settings.eq_bands[idx] = g;
        self.eq_model.set_row_data(idx, g as i32);
        if let Some(ui) = self.ui() {
            ui.set_eq_preset_idx(matching_eq_preset(&self.settings.eq_bands));
        }
        self.apply_audio_filters();
    }

    fn select_eq_preset(&mut self, preset_idx: i32) {
        let Some((_, bands)) = EQ_PRESETS.get(preset_idx as usize) else {
            return;
        };
        self.settings.eq_bands = *bands;
        self.sync_eq_model_from_settings();
        self.apply_audio_filters();
        let _ = save_settings_to(&settings_path(), &self.settings);
    }

    fn reset_eq(&mut self) {
        self.settings.eq_bands = [0; 10];
        self.sync_eq_model_from_settings();
        self.apply_audio_filters();
        let _ = save_settings_to(&settings_path(), &self.settings);
    }

    fn set_pitch(&mut self, semitones: i32) {
        let p = semitones.clamp(-12, 12) as i8;
        if self.settings.pitch_semitones == p {
            return;
        }
        self.settings.pitch_semitones = p;
        if let Some(ui) = self.ui() {
            ui.set_pitch_semitones(p as i32);
        }
        self.apply_audio_filters();
        let _ = save_settings_to(&settings_path(), &self.settings);
    }

    fn clear_ab_loop_silent(&mut self) {
        if self.ab_loop != AbLoopState::Off {
            self.ab_loop.clear();
            self.player.set_ab_loop(None, None);
            if let Some(ui) = self.ui() {
                ui.set_ab_loop_state(0);
                ui.set_ab_loop_text("".into());
            }
        }
    }

    fn toggle_ab_loop(&mut self) {
        if self.ab_loop == AbLoopState::Off
            && (self.active_stream_gen == 0 || !self.q.is_active() || self.mpv_at_eof || self.dur_secs == 0)
        {
            self.set_status(tr(
                "Hãy phát một bài trước khi đặt A-B Loop",
                "Play a track before setting A-B Loop",
            ));
            return;
        }
        if let Some((a, b)) = self.ab_loop.toggle(self.pos_secs) {
            self.player.set_ab_loop(a, b);
            if let Some(ui) = self.ui() {
                ui.set_ab_loop_state(self.ab_loop.ui_state());
                ui.set_ab_loop_text(self.ab_loop.ui_text().into());
            }
        }
    }

    fn set_sleep_timer(&mut self, mode: i32) {
        if let SleepTimerState::Countdown {
            pre_fade_vol: Some(pf),
            ..
        } = self.sleep_timer
        {
            self.player.set_volume(pf);
        }
        match mode {
            1..=4 => {
                let mins = [15u64, 30, 45, 60][(mode - 1) as usize];
                let secs = mins * 60;
                self.sleep_timer = SleepTimerState::Countdown {
                    remaining_secs: secs,
                    pre_fade_vol: None,
                };
                self.sleep_slint_timer.start(
                    TimerMode::Repeated,
                    Duration::from_secs(1),
                    || {
                        with_backend(|rc| rc.borrow_mut().on_sleep_tick());
                    },
                );
                if let Some(ui) = self.ui() {
                    ui.set_sleep_mode(mode);
                    ui.set_sleep_countdown(format_time(secs).into());
                }
            }
            5 => {
                self.sleep_slint_timer.stop();
                self.sleep_timer = SleepTimerState::EndOfTrack;
                if let Some(ui) = self.ui() {
                    ui.set_sleep_mode(5);
                    ui.set_sleep_countdown("".into());
                }
            }
            _ => {
                self.sleep_slint_timer.stop();
                self.sleep_timer = SleepTimerState::Off;
                if let Some(ui) = self.ui() {
                    ui.set_sleep_mode(0);
                    ui.set_sleep_countdown("".into());
                }
            }
        }
    }

    fn on_sleep_tick(&mut self) {
        if self.quitting {
            self.sleep_slint_timer.stop();
            return;
        }
        match self.sleep_timer.tick(self.volume) {
            SleepTickAction::None => {
                self.sleep_slint_timer.stop();
            }
            SleepTickAction::CountdownTick {
                remaining_secs,
                fade_vol,
            } => {
                if let Some(v) = fade_vol {
                    self.player.set_volume(v);
                }
                if let Some(ui) = self.ui() {
                    ui.set_sleep_countdown(format_time(remaining_secs).into());
                }
            }
            SleepTickAction::FinishedPause { restore_vol } => {
                self.sleep_slint_timer.stop();
                if self.q.is_active() && !self.mpv_at_eof {
                    self.is_paused = true;
                    self.player.set_pause(true);
                }
                self.player.set_volume(restore_vol);
                if let Some(ui) = self.ui() {
                    ui.set_is_playing(false);
                    ui.set_sleep_mode(0);
                    ui.set_sleep_countdown("".into());
                }
                self.set_status(tr(
                    "Đã tạm dừng theo hẹn giờ ngủ",
                    "Paused by sleep timer",
                ));
                self.sync_external_presence();
            }
        }
    }

    fn spawn_audio_devices_refresh(&self) {
        let player = Arc::clone(&self.player);
        thread::spawn(move || {
            let devices = player.list_audio_devices();
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| rc.borrow_mut().apply_audio_devices(devices));
            });
        });
    }

    fn apply_audio_devices(&mut self, devices: Vec<AudioDevice>) {
        if self.quitting {
            return;
        }
        self.audio_device_names = devices.iter().map(|d| d.name.clone()).collect();
        let selected_idx = self
            .audio_device_names
            .iter()
            .position(|n| n == &self.selected_audio_device_name)
            .unwrap_or(0);
        if let Some(name) = self.audio_device_names.get(selected_idx) {
            self.selected_audio_device_name = name.clone();
        }
        let labels: Vec<SharedString> = devices
            .into_iter()
            .map(|d| SharedString::from(d.description))
            .collect();
        if let Some(ui) = self.ui() {
            ui.set_audio_devices(ModelRc::new(VecModel::from(labels)));
            ui.set_selected_audio_device(selected_idx as i32);
        }
    }

    fn select_audio_device(&mut self, idx: usize) {
        let Some(name) = self.audio_device_names.get(idx).cloned() else {
            return;
        };
        self.selected_audio_device_name = name.clone();
        self.player.set_audio_device(&name);
        if let Some(ui) = self.ui() {
            ui.set_selected_audio_device(idx as i32);
        }
    }

    fn finish_quit(st: &mut Self) {
        if st.quitting {
            return;
        }
        st.save_session_snapshot();
        st.quitting = true;
        st.sleep_slint_timer.stop();
        st.smtc = None;
        st.discord.shutdown();
        st.tray.shutdown();
        st.player.close();
        if let Some(ui) = st.ui() {
            let _ = ui.hide();
        }
        let _ = slint::quit_event_loop();
    }
}

fn run_app(smoke_test: bool) -> Result<i32, String> {
    let _instance_guard = if smoke_test {
        None
    } else {
        match acquire_default_single_instance() {
            Some(guard) => Some(guard),
            None => {
                notify_existing_instance();
                return Ok(0);
            }
        }
    };

    let loaded_settings = load_settings_from(&settings_path());
    set_lang(loaded_settings.lang_en);
    set_cookie_browser(loaded_settings.cookies_browser);

    let ui = AppWindow::new().map_err(|e| {
        format!(
            "{}: {e}",
            tr(
                "Không khởi tạo được giao diện Slint",
                "Failed to initialize Slint UI",
            )
        )
    })?;
    ui.set_theme_id(loaded_settings.theme.as_i32());
    ui.set_lang_en(loaded_settings.lang_en);
    ui.set_resume_on_startup(loaded_settings.resume_on_startup);
    ui.set_loudnorm(loaded_settings.loudnorm);
    ui.set_discord_rpc(loaded_settings.discord_rpc);
    ui.set_discord_client_id(loaded_settings.discord_client_id.clone().into());
    ui.set_cookies_browser(loaded_settings.cookies_browser.as_i32());
    ui.set_has_cookies_file(app_cookies_path().is_file());
    let eq_model = Rc::new(VecModel::from(
        loaded_settings
            .eq_bands
            .iter()
            .map(|&g| g as i32)
            .collect::<Vec<_>>(),
    ));
    ui.set_eq_bands(ModelRc::from(eq_model.clone()));
    ui.set_eq_preset_idx(matching_eq_preset(&loaded_settings.eq_bands));
    ui.set_pitch_semitones(loaded_settings.pitch_semitones as i32);
    ui.set_now_title(tr("Chưa phát bài nào", "Nothing playing").into());
    ui.set_status_text(
        tr(
            "Nhập từ khóa để tìm hoặc dán link YouTube / SoundCloud / Spotify",
            "Enter keywords to search or paste a YouTube / SoundCloud / Spotify link",
        )
        .into(),
    );

    let pipe_name = if smoke_test {
        format!(r"\\.\pipe\sonalite_mpv_{}", std::process::id())
    } else {
        DEFAULT_PIPE.to_string()
    };

    let player = Arc::new(MpvPlayer::new(
        &pipe_name,
        |gen| {
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| rc.borrow_mut().on_mpv_eof(gen));
            });
        },
        |gen, err| {
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| rc.borrow_mut().on_mpv_error(gen, &err));
            });
        },
        |gen, pos, dur| {
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| rc.borrow_mut().on_progress(gen, pos, dur));
            });
        },
    )?);
    player.set_volume(80);
    let init_af = build_mpv_af_string(
        &loaded_settings.eq_bands,
        loaded_settings.pitch_semitones,
        loaded_settings.loudnorm,
    );
    if !init_af.is_empty() {
        player.set_audio_filters(&init_af);
    }

    let tray = TrayHandle::spawn(smoke_test, |action| {
        let _ = slint::invoke_from_event_loop(move || {
            with_backend(|rc| match action {
                TrayAction::Show => {
                    let ui_opt = {
                        let st = rc.borrow();
                        if st.quitting {
                            None
                        } else {
                            st.ui()
                        }
                    };
                    if let Some(ui) = ui_opt {
                        ui.window().set_minimized(false);
                        let _ = ui.show();
                        focus_app_window("SonaLite");
                    }
                }
                TrayAction::TogglePause => rc.borrow_mut().on_toggle_pause(),
                TrayAction::Next => rc.borrow_mut().on_next(false),
                TrayAction::Prev => rc.borrow_mut().on_prev(),
                TrayAction::Stop => rc.borrow_mut().on_media_stop(),
                TrayAction::Quit => AppBackend::finish_quit(&mut rc.borrow_mut()),
            });
        });
    })?;

    let backend = Rc::new(RefCell::new(AppBackend {
        ui: ui.as_weak(),
        player,
        tray,
        smtc: None,
        discord: DiscordHandle::default(),
        mini_mode: false,
        mini_always_on_top: true,
        saved_window_style: None,
        saved_normal_rect: None,
        saved_was_maximized: false,
        presence_dur_synced: false,
        premature_eof_retried_id: None,
        settings: loaded_settings.clone(),
        eq_model,
        volume: 80,
        ab_loop: AbLoopState::Off,
        sleep_timer: SleepTimerState::Off,
        sleep_slint_timer: Timer::default(),
        audio_device_names: Vec::new(),
        selected_audio_device_name: "auto".to_string(),
        play_history: Vec::new(),
        active_track: None,
        lyrics_cache: HashMap::new(),
        lyrics_seq: 0,
        lyrics_loaded_for: None,
        lyrics_inflight_id: None,
        lyrics_active_index: -1,
        pending_resume_seek: None,
        active_resume_seek: None,
        search_results: Vec::new(),
        q: QueueState::default(),
        pending_pl_tracks: Vec::new(),
        prefetched: None,
        prefetch_inflight_id: None,
        loading_title: None,
        is_paused: false,
        is_loading: false,
        search_inflight: 0,
        shuffle: false,
        loop_mode: LoopMode::Off,
        search_seq: 0,
        play_seq: 0,
        thumb_seq: 0,
        active_stream_gen: 0,
        mpv_at_eof: false,
        consecutive_errors: 0,
        pos_secs: 0,
        dur_secs: 0,
        is_seeking: false,
        dialog_open: false,
        quitting: false,
        smoke_test,
        smoke_exit_code: 0,
        rng_state: std::process::id() as u64 ^ 0x9E37_79B9_7F4A_7C15,
    }));

    BACKEND.with(|b| {
        *b.borrow_mut() = Some(Rc::clone(&backend));
    });
    backend.borrow().sync_playlists_model();
    if !smoke_test {
        {
            let mut st = backend.borrow_mut();
            st.play_history = load_history_from(&history_path());
            st.sync_history_model();
            if loaded_settings.resume_on_startup {
                if let Some(snap) = load_session_from(&session_path()) {
                    for t in snap.tracks {
                        st.q.append_single(t);
                    }
                    if let Some(idx) = snap.current_index.filter(|&i| i < st.q.entries.len()) {
                        let track = st.q.entries[idx].track.clone();
                        let lrc_q = default_lyrics_query(&track.title, &track.meta);
                        st.q.current_index = Some(idx);
                        st.q.last_played_id = Some(track.id.clone());
                        st.active_track = Some(track.clone());
                        st.pos_secs = snap.pos_secs;
                        st.dur_secs = snap.dur_secs;
                        st.is_paused = true;
                        st.pending_resume_seek = (snap.pos_secs > 0).then_some((track.id, snap.pos_secs));
                        if let Some(ui) = st.ui() {
                            ui.set_now_title(track.title.into());
                            ui.set_status_text(tr("Tạm dừng", "Paused").into());
                            ui.set_is_playing(false);
                            ui.set_dur_secs(snap.dur_secs.min(i32::MAX as u64) as i32);
                            ui.set_pos_secs(snap.pos_secs.min(i32::MAX as u64) as i32);
                            ui.set_pos_text(format_time(snap.pos_secs).into());
                            ui.set_dur_text(format_time(snap.dur_secs).into());
                            ui.set_lyrics_query(lrc_q.into());
                        }
                    }
                    st.sync_queue_model();
                }
            }
        }
        backend.borrow().spawn_audio_devices_refresh();
        if loaded_settings.discord_rpc {
            let cid = loaded_settings.discord_client_id.clone();
            backend.borrow_mut().discord.set_config(true, &cid);
        }
    }

    {
        let rc = Rc::clone(&backend);
        ui.on_set_theme_id(move |id| {
            let mut st = rc.borrow_mut();
            let theme = ThemeId::from_i32(id);
            st.settings.theme = theme;
            if let Some(ui) = st.ui() {
                ui.set_theme_id(theme.as_i32());
            }
            let _ = save_settings_to(&settings_path(), &st.settings);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_resume_on_startup(move |val| {
            let mut st = rc.borrow_mut();
            st.settings.resume_on_startup = val;
            if let Some(ui) = st.ui() {
                ui.set_resume_on_startup(val);
            }
            let _ = save_settings_to(&settings_path(), &st.settings);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_loudnorm(move |val| {
            let mut st = rc.borrow_mut();
            st.settings.loudnorm = val;
            if let Some(ui) = st.ui() {
                ui.set_loudnorm(val);
            }
            st.apply_audio_filters();
            let _ = save_settings_to(&settings_path(), &st.settings);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_eq_band(move |idx, val| {
            if idx >= 0 {
                rc.borrow_mut().set_eq_band(idx as usize, val);
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_commit_eq(move || {
            let st = rc.borrow();
            let _ = save_settings_to(&settings_path(), &st.settings);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_select_eq_preset(move |idx| {
            rc.borrow_mut().select_eq_preset(idx);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_reset_eq(move || {
            rc.borrow_mut().reset_eq();
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_pitch(move |semitones| {
            rc.borrow_mut().set_pitch(semitones);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_toggle_ab_loop(move || {
            rc.borrow_mut().toggle_ab_loop();
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_clear_ab_loop(move || {
            rc.borrow_mut().clear_ab_loop_silent();
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_sleep_timer(move |mode| {
            rc.borrow_mut().set_sleep_timer(mode);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_select_audio_device(move |idx| {
            if idx >= 0 {
                rc.borrow_mut().select_audio_device(idx as usize);
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_refresh_audio_devices(move || {
            rc.borrow().spawn_audio_devices_refresh();
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_ensure_lyrics(move || {
            rc.borrow_mut().ensure_lyrics(None);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_search_lyrics(move |q| {
            rc.borrow_mut().ensure_lyrics(Some(q.to_string()));
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_seek_lyric(move |idx| {
            rc.borrow_mut().on_seek_lyric(idx);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_discord_rpc(move |val| {
            let mut st = rc.borrow_mut();
            st.settings.discord_rpc = val;
            let cid = st.settings.discord_client_id.clone();
            st.discord.set_config(val, &cid);
            if let Some(ui) = st.ui() {
                ui.set_discord_rpc(val);
            }
            let _ = save_settings_to(&settings_path(), &st.settings);
            st.sync_external_presence();
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_discord_client_id(move |raw| {
            let mut st = rc.borrow_mut();
            let cid = sanitize_discord_client_id(raw.as_str());
            st.settings.discord_client_id = cid.clone();
            let enabled = st.settings.discord_rpc;
            st.discord.set_config(enabled, &cid);
            if let Some(ui) = st.ui() {
                ui.set_discord_client_id(cid.into());
            }
            let _ = save_settings_to(&settings_path(), &st.settings);
            st.sync_external_presence();
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_toggle_mini_mode(move || {
            rc.borrow_mut().toggle_mini_mode();
        });
    }
    ui.on_drag_mini_window(|| {
        start_window_drag(find_app_hwnd("SonaLite"));
    });
    {
        let rc = Rc::clone(&backend);
        ui.on_open_mini_menu(move || {
            let on_top = rc.borrow().mini_always_on_top;
            let hwnd = find_app_hwnd("SonaLite");
            let Some(action) = show_mini_popup_menu(hwnd, on_top) else {
                return;
            };
            let mut st = rc.borrow_mut();
            if st.quitting {
                return;
            }
            match action {
                MiniMenuAction::Expand => st.toggle_mini_mode(),
                MiniMenuAction::ToggleOnTop => {
                    st.mini_always_on_top = !st.mini_always_on_top;
                    set_window_topmost_and_rect(find_app_hwnd("SonaLite"), st.mini_always_on_top, None);
                }
                MiniMenuAction::HideToTray => {
                    if let Some(ui) = st.ui() {
                        let _ = ui.hide();
                    }
                }
                MiniMenuAction::Quit => AppBackend::finish_quit(&mut st),
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_cookies_browser(move |id| {
            let mut st = rc.borrow_mut();
            let browser = CookieBrowser::from_i32(id);
            st.settings.cookies_browser = browser;
            set_cookie_browser(browser);
            if let Some(ui) = st.ui() {
                ui.set_cookies_browser(browser.as_i32());
            }
            let _ = save_settings_to(&settings_path(), &st.settings);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_import_cookies_file(move || {
            {
                let mut st = rc.borrow_mut();
                if st.dialog_open {
                    return;
                }
                st.dialog_open = true;
            }
            thread::spawn(move || {
                let outcome = open_cookies_dialog().map(|src| {
                    let dst = app_cookies_path();
                    validate_and_copy_cookies(&src, &dst)
                });
                let _ = slint::invoke_from_event_loop(move || {
                    with_backend(|rc| {
                        let mut st = rc.borrow_mut();
                        st.dialog_open = false;
                        if st.quitting {
                            return;
                        }
                        if let Some(res) = outcome {
                            match res {
                                Ok(()) => {
                                    st.settings.cookies_browser = CookieBrowser::None;
                                    set_cookie_browser(CookieBrowser::None);
                                    let _ = save_settings_to(&settings_path(), &st.settings);
                                    if let Some(ui) = st.ui() {
                                        ui.set_cookies_browser(CookieBrowser::None.as_i32());
                                        ui.set_has_cookies_file(true);
                                    }
                                    st.set_status(tr(
                                        "Đã nạp cookies.txt cho YouTube",
                                        "Imported cookies.txt for YouTube",
                                    ));
                                }
                                Err(e) => st.set_status(&e),
                            }
                        }
                    });
                });
            });
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_clear_cookies_file(move || {
            let st = rc.borrow();
            let path = app_cookies_path();
            if path.is_file() {
                if let Err(e) = fs::remove_file(&path) {
                    st.set_status(&format!("{}: {e}", tr("Không xóa được cookies.txt", "Failed to remove cookies.txt")));
                    return;
                }
            }
            if let Some(ui) = st.ui() {
                ui.set_has_cookies_file(path.is_file());
            }
            st.set_status(tr("Đã xóa cookies.txt", "Removed cookies.txt"));
        });
    }
    {
        let rc = Rc::clone(&backend);
        let last_paste = Rc::new(Cell::new(None::<Instant>));
        ui.on_quick_paste(move || {
            let now = Instant::now();
            if let Some(prev) = last_paste.get() {
                if now.duration_since(prev) < Duration::from_millis(350) {
                    return;
                }
            }
            if let Some(raw) = read_clipboard_text() {
                if let Some(url) = extract_quick_paste_url(&raw) {
                    last_paste.set(Some(now));
                    let ui_opt = rc.borrow().ui();
                    if let Some(ui) = ui_opt {
                        ui.set_search_text(url.clone().into());
                    }
                    AppBackend::submit_search(&rc, &url);
                }
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_lang_en(move |en| {
            let mut st = rc.borrow_mut();
            st.settings.lang_en = en;
            set_lang(en);
            let _ = save_settings_to(&settings_path(), &st.settings);
            st.sync_queue_model();
            if let Some(ui) = st.ui() {
                ui.set_lang_en(en);
                if let Some(ref title) = st.loading_title {
                    ui.set_status_text(
                        format!("{}: {title}", tr("Đang tải", "Loading")).into(),
                    );
                } else if !st.q.is_active() {
                    ui.set_now_title(tr("Chưa phát bài nào", "Nothing playing").into());
                    ui.set_status_text(
                        tr(
                            "Nhập từ khóa để tìm hoặc dán link YouTube / SoundCloud / Spotify",
                            "Enter keywords to search or paste a YouTube / SoundCloud / Spotify link",
                        )
                        .into(),
                    );
                } else if st.mpv_at_eof {
                    ui.set_status_text(
                        tr("Đã phát hết hàng đợi", "Finished playing queue").into(),
                    );
                } else if st.is_paused {
                    ui.set_status_text(tr("Tạm dừng", "Paused").into());
                } else {
                    ui.set_status_text(tr("Đang phát", "Playing").into());
                }
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_select_speed(move |val| {
            let v = val as f64;
            if !v.is_finite() {
                return;
            }
            let s = v.clamp(0.5, 2.0);
            let st = rc.borrow();
            st.player.set_speed(s);
            if let Some(ui) = st.ui() {
                ui.set_playback_speed(s as f32);
                ui.set_speed_label(format_speed(s).into());
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_submit_search(move |q| AppBackend::submit_search(&rc, q.as_str()));
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_play_search_item(move |idx| {
            if idx >= 0 {
                rc.borrow_mut().play_search_item(idx as usize);
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_add_search_item(move |idx| {
            if idx >= 0 {
                rc.borrow_mut().add_search_item(idx as usize);
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_play_queue_item(move |idx| {
            if idx >= 0 {
                rc.borrow_mut().play_queue_item(idx as usize);
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_play_history_item(move |idx| {
            if idx >= 0 {
                rc.borrow_mut().play_history_item(idx as usize);
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_add_history_item(move |idx| {
            if idx >= 0 {
                rc.borrow_mut().add_history_item(idx as usize);
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_open_pl_picker_history(move |idx| {
            if idx >= 0 {
                let mut st = rc.borrow_mut();
                if let Some(track) = st.play_history.get(idx as usize).cloned() {
                    st.open_pl_picker_for_track(track);
                }
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_clear_history(move || {
            rc.borrow_mut().clear_history();
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_remove_queue_item(move |idx| {
            if idx >= 0 {
                let mut st = rc.borrow_mut();
                st.q.remove_item(idx as usize);
                st.clear_unloaded_detached();
                st.sync_queue_model();
                st.save_session_snapshot();
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_toggle_queue_group(move |gid| {
            if gid > 0 {
                let mut st = rc.borrow_mut();
                st.q.toggle_group(gid as u64);
                st.sync_queue_model();
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_remove_queue_group(move |gid| {
            if gid > 0 {
                let mut st = rc.borrow_mut();
                st.q.remove_group(gid as u64);
                st.clear_unloaded_detached();
                st.sync_queue_model();
                st.save_session_snapshot();
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_clear_queue(move || rc.borrow_mut().clear_queue());
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_prev_track(move || rc.borrow_mut().on_prev());
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_toggle_pause(move || rc.borrow_mut().on_toggle_pause());
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_next_track(move || rc.borrow_mut().on_next(false));
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_toggle_shuffle(move || {
            let mut st = rc.borrow_mut();
            st.shuffle = !st.shuffle;
            if let Some(ui) = st.ui() {
                ui.set_shuffle_on(st.shuffle);
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_toggle_loop(move || {
            let mut st = rc.borrow_mut();
            st.loop_mode = st.loop_mode.next();
            if let Some(ui) = st.ui() {
                ui.set_loop_on(st.loop_mode != LoopMode::Off);
                ui.set_loop_label(st.loop_mode.label().into());
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_seek_preview(move |secs| {
            let mut st = rc.borrow_mut();
            st.is_seeking = true;
            let pos = (secs.max(0) as u64).min(st.dur_secs);
            if let Some(ui) = st.ui() {
                ui.set_pos_text(format_time(pos).into());
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_seek_commit(move |secs| {
            let mut st = rc.borrow_mut();
            st.is_seeking = false;
            if st.q.is_active() && !st.mpv_at_eof && st.dur_secs > 0 {
                let pos = (secs.max(0) as u64).min(st.dur_secs);
                if st.active_stream_gen == 0 {
                    if let Some(cur) = st.q.current_index {
                        if !st.is_loading {
                            st.pos_secs = pos;
                            let tid = st.q.entries[cur].track.id.clone();
                            st.pending_resume_seek = (pos > 0).then_some((tid, pos));
                            if let Some(ui) = st.ui() {
                                ui.set_pos_secs(pos.min(i32::MAX as u64) as i32);
                                ui.set_pos_text(format_time(pos).into());
                            }
                            st.update_lyrics_highlight_at(pos as f64);
                            st.save_session_snapshot();
                        }
                    }
                    return;
                }
                st.clear_resume_seeks();
                st.pos_secs = pos;
                st.player.seek(pos as f64);
                if let Some(ui) = st.ui() {
                    ui.set_pos_text(format_time(pos).into());
                }
                st.update_lyrics_highlight_at(pos as f64);
                st.sync_external_presence();
                st.save_session_snapshot();
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_seek_cancel(move || {
            let mut st = rc.borrow_mut();
            st.is_seeking = false;
            let pos = st.pos_secs;
            if let Some(ui) = st.ui() {
                ui.set_pos_secs(pos.min(i32::MAX as u64) as i32);
                ui.set_pos_text(format_time(pos).into());
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_volume_changed(move |vol| {
            let clamped = vol.clamp(0, 100);
            let mut st = rc.borrow_mut();
            st.volume = clamped;
            if let SleepTimerState::Countdown {
                pre_fade_vol: Some(ref mut pf),
                ..
            } = st.sleep_timer
            {
                *pf = clamped;
            }
            st.player.set_volume(clamped);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_save_playlist(move |name| rc.borrow_mut().save_playlist(name.as_str()));
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_load_playlist(move |name| rc.borrow_mut().load_playlist(name.as_str()));
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_update_playlist(move |name| rc.borrow_mut().update_playlist(name.as_str()));
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_delete_playlist(move |name| rc.borrow_mut().delete_playlist(name.as_str()));
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_open_pl_picker_search(move |idx| {
            if idx >= 0 {
                let mut st = rc.borrow_mut();
                if let Some(track) = st.search_results.get(idx as usize).cloned() {
                    st.open_pl_picker_for_track(track);
                }
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_open_pl_picker_queue(move |idx| {
            if idx >= 0 {
                let mut st = rc.borrow_mut();
                if let Some(entry) = st.q.entries.get(idx as usize) {
                    let track = entry.track.clone();
                    st.open_pl_picker_for_track(track);
                }
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_open_pl_picker_group(move |gid| {
            if gid > 0 {
                let mut st = rc.borrow_mut();
                if let Some((gname, tracks)) = st.q.group_tracks(gid as u64) {
                    let title = if is_en() {
                        format!("Add group '{gname}' ({} tracks)", tracks.len())
                    } else {
                        format!("Thêm nhóm '{gname}' ({} bài)", tracks.len())
                    };
                    st.open_pl_picker(tracks, title);
                }
            }
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_confirm_add_to_playlist(move |pname| {
            rc.borrow_mut().confirm_add_to_playlist(pname.as_str());
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_close_pl_picker(move || rc.borrow_mut().close_pl_picker());
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_import_playlist(move || AppBackend::import_playlist(&rc));
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_export_playlist(move || AppBackend::export_playlist(&rc));
    }

    ui.window().on_close_requested(|| CloseRequestResponse::HideWindow);

    ui.show().map_err(|e| {
        format!(
            "{}: {e}",
            tr(
                "Không hiển thị được cửa sổ Slint",
                "Failed to show Slint window",
            )
        )
    })?;

    if !smoke_test {
        let app_hwnd = find_app_hwnd("SonaLite");
        let smtc = SmtcHandle::new(app_hwnd, |action| {
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| match action {
                    SmtcAction::Play => rc.borrow_mut().on_smtc_play(),
                    SmtcAction::Pause => rc.borrow_mut().on_smtc_pause(),
                    SmtcAction::Next => rc.borrow_mut().on_next(false),
                    SmtcAction::Prev => rc.borrow_mut().on_prev(),
                    SmtcAction::Stop => rc.borrow_mut().on_media_stop(),
                });
            });
        });
        let mut st = backend.borrow_mut();
        st.smtc = smtc;
        st.sync_external_presence();
    }

    if smoke_test {
        let rc_search = Rc::clone(&backend);
        slint::Timer::single_shot(Duration::from_millis(300), move || {
            if let Some(ui) = rc_search.borrow().ui() {
                ui.set_search_text("nhạc chill nhẹ nhàng".into());
            }
            AppBackend::submit_search(&rc_search, "nhạc chill nhẹ nhàng");
        });

        let rc_timeout = Rc::clone(&backend);
        slint::Timer::single_shot(Duration::from_millis(14000), move || {
            let mut st = rc_timeout.borrow_mut();
            if !st.quitting {
                st.smoke_exit_code = 2;
                AppBackend::finish_quit(&mut st);
            }
        });
    }

    slint::run_event_loop_until_quit().map_err(|e| {
        format!(
            "{}: {e}",
            tr("Lỗi vòng lặp Slint", "Slint event loop error")
        )
    })?;

    let mut st = backend.borrow_mut();
    AppBackend::finish_quit(&mut st);
    let code = st.smoke_exit_code;
    drop(st);
    BACKEND.with(|b| {
        *b.borrow_mut() = None;
    });
    Ok(code)
}

fn main() {
    let smoke_test = std::env::args().skip(1).any(|a| a == "--smoke-test");
    match run_app(smoke_test) {
        Ok(code) => {
            if code != 0 {
                std::process::exit(code);
            }
        }
        Err(err) => {
            show_fatal_error(&err);
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Title {id}"),
            meta: String::new(),
            thumb: None,
        }
    }

    #[test]
    fn test_remove_item_before_active_and_active_detached() {
        let mut q = QueueState::default();
        q.append_single(mk("0"));
        q.append_single(mk("1"));
        q.append_single(mk("2"));
        q.current_index = Some(1);
        q.history.push(0);

        // Remove item before active -> active shifts down
        q.remove_item(0);
        assert_eq!(q.current_index, Some(0));
        assert!(q.history.is_empty());
        assert!(!q.playing_detached);

        // Remove active item -> detached playing, resume points to next track at index 0
        q.remove_item(0);
        assert_eq!(q.current_index, None);
        assert!(q.playing_detached);
        assert_eq!(q.resume_index, Some(0));
        assert_eq!(q.entries.len(), 1);
        assert_eq!(q.entries[0].track.id, "2");

        let mut rng = 1;
        assert_eq!(
            q.next_index(true, LoopMode::Off, false, &mut rng),
            Some(0)
        );
    }

    #[test]
    fn test_remove_group_while_detached_and_active() {
        let mut q = QueueState::default();
        q.append_single(mk("s0"));
        let g_start = q.append_group("PL1".into(), vec![mk("g1"), mk("g2"), mk("g3")]);
        q.append_single(mk("s4"));

        // Play g1, remove g1 -> detached with resume_index pointing to g2 (now at idx 1)
        q.current_index = Some(g_start);
        q.remove_item(g_start);
        assert!(q.playing_detached);
        assert_eq!(q.resume_index, Some(1));

        // Now delete the whole group PL1 -> resume_index must remap to s4 (new idx 1), NOT 0!
        let gid = q.entries[1].group_id.unwrap();
        q.remove_group(gid);
        assert!(q.playing_detached);
        assert_eq!(q.entries.len(), 2);
        assert_eq!(q.entries[1].track.id, "s4");
        assert_eq!(q.resume_index, Some(1));

        let mut rng = 1;
        assert_eq!(
            q.next_index(true, LoopMode::Off, false, &mut rng),
            Some(1)
        );
    }

    #[test]
    fn test_prev_and_next_while_detached_and_empty_queue() {
        let mut q = QueueState::default();
        q.append_single(mk("a"));
        q.append_single(mk("b"));
        q.append_single(mk("c"));
        q.current_index = Some(1);
        q.remove_item(1); // detached at resume_index = 1

        assert_eq!(q.prev_index(LoopMode::Off), Some(0));

        // Remove remaining tracks -> empty queue returns None cleanly
        q.remove_item(1);
        q.remove_item(0);
        let mut rng = 1;
        assert_eq!(q.next_index(true, LoopMode::All, false, &mut rng), None);
    }

    #[test]
    fn test_group_collapse_expand_rows() {
        let mut q = QueueState::default();
        q.append_single(mk("s0"));
        let g_start = q.append_group("Chill".into(), vec![mk("g1"), mk("g2")]);
        let gid = q.entries[g_start].group_id.unwrap();
        q.current_index = Some(g_start + 1);

        // Collapsed by default: 2 rows (s0 + group header marked active)
        let rows = q.build_rows_lang(false);
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].is_group);
        assert!(rows[1].is_group);
        assert!(!rows[1].expanded);
        assert!(rows[1].active);
        assert_eq!(rows[1].meta.as_str(), "2 bài");

        let rows_en = q.build_rows_lang(true);
        assert_eq!(rows_en[1].meta.as_str(), "2 tracks");

        // Expanded: 4 rows (s0 + header + 2 indented children, with g2 marked active & queue_idx=2)
        q.toggle_group(gid);
        let rows = q.build_rows_lang(false);
        assert_eq!(rows.len(), 4);
        assert!(rows[2].indented);
        assert_eq!(rows[2].queue_idx, 1);
        assert!(!rows[2].active);
        assert!(rows[3].indented);
        assert_eq!(rows[3].queue_idx, 2);
        assert!(rows[3].active);
    }

    #[test]
    fn test_format_speed_presets() {
        let cases = [
            (0.5, "0.5x"),
            (0.75, "0.75x"),
            (1.0, "1.0x"),
            (1.25, "1.25x"),
            (1.5, "1.5x"),
            (1.75, "1.75x"),
            (2.0, "2.0x"),
        ];
        for (val, expected) in cases {
            assert_eq!(format_speed(val), expected);
        }
    }

    #[test]
    fn test_loop_mode_cycle_and_labels() {
        let m = LoopMode::Off;
        assert_eq!(m.label(), "Loop");
        let m = m.next();
        assert_eq!(m, LoopMode::Auto);
        assert_eq!(m.label(), "Auto");
        let m = m.next();
        assert_eq!(m, LoopMode::All);
        assert_eq!(m.label(), "Loop:All");
        let m = m.next();
        assert_eq!(m, LoopMode::One);
        assert_eq!(m.label(), "Loop:1");
        assert_eq!(m.next(), LoopMode::Off);
    }

    #[test]
    fn test_pick_next_auto_search_track() {
        let search = vec![mk("a"), mk("b"), mk("c"), mk("d")];
        let queue = vec![
            QueueEntry {
                track: mk("a"),
                group_id: None,
            },
            QueueEntry {
                track: mk("c"),
                group_id: None,
            },
        ];

        // Current track is "a" (idx 0) -> starts at 1 ("b"), skips nothing since "b" not queued
        assert_eq!(
            pick_next_auto_search_track(&search, &queue, Some("a")).map(|t| t.id),
            Some("b".to_string())
        );

        // Current track is "b" (idx 1) -> starts at 2 ("c"), skips "c" (already queued), picks "d"
        assert_eq!(
            pick_next_auto_search_track(&search, &queue, Some("b")).map(|t| t.id),
            Some("d".to_string())
        );

        // Current track is "d" (last) -> exhausted
        assert_eq!(
            pick_next_auto_search_track(&search, &queue, Some("d")),
            None
        );

        // Current track not in search results -> starts at 0 ("a" queued -> picks "b")
        assert_eq!(
            pick_next_auto_search_track(&search, &queue, Some("external")).map(|t| t.id),
            Some("b".to_string())
        );
    }

    #[test]
    fn test_pending_index_remaps_and_next_steps_past_pending() {
        let mut q = QueueState::default();
        q.append_single(mk("s0"));
        q.append_group("PL".into(), vec![mk("g1"), mk("g2")]);
        q.append_single(mk("s3"));

        // Pending at s3 (idx 3), current at s0 (idx 0)
        q.current_index = Some(0);
        q.pending_index = Some(3);
        let mut rng = 1;
        // Manual next steps past pending_index (3) -> None in Off mode
        assert_eq!(q.next_index(false, LoopMode::Off, false, &mut rng), None);
        // Loop:All wraps to 0
        assert_eq!(q.next_index(false, LoopMode::All, false, &mut rng), Some(0));

        // Removing group PL (2 tracks at 1..3) shifts pending_index from 3 down to 1
        let gid = q.entries[1].group_id.unwrap();
        q.remove_group(gid);
        assert_eq!(q.pending_index, Some(1));

        // Removing pending item clears pending_index
        q.remove_item(1);
        assert_eq!(q.pending_index, None);
    }

    #[test]
    fn test_extract_quick_paste_url() {
        assert_eq!(
            extract_quick_paste_url("  https://www.youtube.com/watch?v=rFZHOHl-L8A  ").as_deref(),
            Some("https://www.youtube.com/watch?v=rFZHOHl-L8A")
        );
        assert_eq!(
            extract_quick_paste_url("https://soundcloud.com/artist/track").as_deref(),
            Some("https://soundcloud.com/artist/track")
        );
        assert_eq!(
            extract_quick_paste_url("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC")
                .as_deref(),
            Some("https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC")
        );
        assert_eq!(
            extract_quick_paste_url("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M")
                .as_deref(),
            Some("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M")
        );
        assert_eq!(extract_quick_paste_url("https://github.com/motly-suana/MotlySCL"), None);
        assert_eq!(extract_quick_paste_url("plain search keywords"), None);
        assert_eq!(extract_quick_paste_url(""), None);
    }

    #[test]
    fn test_extract_query_video_id() {
        assert_eq!(
            extract_query_video_id("https://www.youtube.com/watch?v=rFZHOHl-L8A&list=PL123"),
            Some("rFZHOHl-L8A")
        );
        assert_eq!(
            extract_query_video_id("https://www.youtube.com/watch?list=PL123&v=rFZHOHl-L8A#t=30"),
            Some("rFZHOHl-L8A")
        );
        assert_eq!(
            extract_query_video_id("https://youtu.be/rFZHOHl-L8A?list=PL123#t=10"),
            Some("rFZHOHl-L8A")
        );
        assert_eq!(
            extract_query_video_id("https://www.youtube.com/playlist?list=PL123"),
            None
        );
        assert_eq!(
            extract_query_video_id("https://www.youtube.com/watch?v=bad/id&list=PL123"),
            None
        );
    }

    #[test]
    fn test_ab_loop_state_transitions() {
        let mut ab = AbLoopState::Off;
        assert_eq!(ab.ui_state(), 0);
        assert_eq!(ab.toggle(15), Some((Some(15), None)));
        assert_eq!(ab.ui_state(), 1);
        // Same position ignored (prevents 0-sec loop freeze)
        assert_eq!(ab.toggle(15), None);
        // Swaps if B < A
        assert_eq!(ab.toggle(10), Some((Some(10), Some(15))));
        assert_eq!(ab.ui_state(), 2);
        assert_eq!(ab.ui_text(), "00:10 - 00:15");
        assert_eq!(ab.toggle(20), Some((None, None)));
        assert_eq!(ab.ui_state(), 0);
    }

    #[test]
    fn test_sleep_timer_fade_and_pause() {
        let mut st = SleepTimerState::Countdown {
            remaining_secs: 6,
            pre_fade_vol: None,
        };
        let expected_vols = [64, 48, 32, 16, 0];
        for exp in expected_vols {
            match st.tick(80) {
                SleepTickAction::CountdownTick {
                    fade_vol: Some(v), ..
                } => assert_eq!(v, exp),
                other => panic!("unexpected tick: {other:?}"),
            }
        }
        assert_eq!(
            st.tick(80),
            SleepTickAction::FinishedPause { restore_vol: 80 }
        );
        assert_eq!(st, SleepTimerState::Off);
    }

    #[test]
    fn test_consume_resume_seek() {
        let mut pending = Some(("vid_a".to_string(), 95));
        // Mismatched track clears pending without seeking
        assert_eq!(consume_resume_seek(&mut pending, "vid_b"), None);
        assert!(pending.is_none());

        let mut pending2 = Some(("vid_a".to_string(), 95));
        assert_eq!(consume_resume_seek(&mut pending2, "vid_a"), Some(95));
        assert!(pending2.is_none());

        let mut zero = Some(("vid_a".to_string(), 0));
        assert_eq!(consume_resume_seek(&mut zero, "vid_a"), None);
    }

    #[test]
    fn test_extract_presence_meta_cleans_yt_and_sc_titles() {
        let yt = Track {
            id: "dQw4w9WgXcQ".into(),
            title: "Sơn Tùng M-TP - Lạc Trôi (Official Music Video) [4K]".into(),
            meta: "[4:32 · Sơn Tùng M-TP]".into(),
            thumb: None,
        };
        assert_eq!(
            extract_presence_meta(&yt),
            ("Lạc Trôi".into(), "Sơn Tùng M-TP".into())
        );

        let sc = Track {
            id: "https://soundcloud.com/foo/bar".into(),
            title: "Đưa Nhau Đi Trốn".into(),
            meta: "[SC · 4:12 · Đen Vâu]".into(),
            thumb: None,
        };
        assert_eq!(
            extract_presence_meta(&sc),
            ("Đưa Nhau Đi Trốn".into(), "Đen Vâu".into())
        );

        assert!(should_retry_premature_eof(None, "vid_a"));
        assert!(!should_retry_premature_eof(Some("vid_a"), "vid_a"));
        assert!(should_retry_premature_eof(Some("vid_b"), "vid_a"));

        assert!(can_retry_yt_0s_error(None, "rYWLIJB214Q", 0, 0));
        assert!(can_retry_yt_0s_error(None, "rYWLIJB214Q", 0, 195));
        assert!(!can_retry_yt_0s_error(Some("rYWLIJB214Q"), "rYWLIJB214Q", 0, 0));
        assert!(!can_retry_yt_0s_error(None, "rYWLIJB214Q", 5, 195));
        assert!(!can_retry_yt_0s_error(
            None,
            "https://soundcloud.com/foo/bar",
            0,
            0
        ));
    }
}

fn should_retry_premature_eof(retried_id: Option<&str>, track_id: &str) -> bool {
    retried_id != Some(track_id)
}

fn can_retry_yt_0s_error(
    retried_id: Option<&str>,
    track_id: &str,
    pos_secs: u64,
    dur_secs: u64,
) -> bool {
    pos_secs == 0
        && (dur_secs == 0 || dur_secs > 1)
        && is_youtube_track_id(track_id)
        && should_retry_premature_eof(retried_id, track_id)
}

fn extract_presence_meta(track: &Track) -> (String, String) {
    let (artist_opt, cleaned_title) = clean_lyrics_query(&track.title, &track.meta);
    let title = if cleaned_title.is_empty() {
        track.title.trim().to_string()
    } else {
        cleaned_title
    };
    (title, artist_opt.unwrap_or_default())
}

fn consume_resume_seek(pending: &mut Option<(String, u64)>, track_id: &str) -> Option<u64> {
    pending
        .take()
        .and_then(|(id, pos)| (id == track_id && pos > 0).then_some(pos))
}

fn extract_query_video_id(url: &str) -> Option<&str> {
    let no_frag = url.split('#').next().unwrap_or("");
    if let Some((before_q, qs)) = no_frag.split_once('?') {
        if let Some(v) = qs.split('&').find_map(|p| p.strip_prefix("v=")) {
            if is_valid_video_id(v) {
                return Some(v);
            }
        }
        let after_scheme = before_q
            .strip_prefix("https://")
            .or_else(|| before_q.strip_prefix("http://"))?;
        if let Some((host, path)) = after_scheme.split_once('/') {
            let host_only = host.split(':').next().unwrap_or(host);
            if host_only.eq_ignore_ascii_case("youtu.be") {
                let seg = path.split('/').next().unwrap_or("");
                if is_valid_video_id(seg) {
                    return Some(seg);
                }
            }
        }
    }
    None
}

fn app_cookies_path() -> PathBuf {
    settings_path().with_file_name("cookies.txt")
}

fn validate_and_copy_cookies(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    const MAX_COOKIES_BYTES: usize = 2 * 1024 * 1024;
    let mut f = fs::File::open(src)
        .map_err(|e| format!("{}: {e}", tr("Không đọc được file cookies", "Failed to open cookies file")))?;
    let mut buf = Vec::new();
    f.by_ref()
        .take((MAX_COOKIES_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("{}: {e}", tr("Không đọc được file cookies", "Failed to read cookies file")))?;
    if buf.is_empty() || buf.len() > MAX_COOKIES_BYTES || buf.contains(&0) {
        return Err(tr(
            "File cookies.txt không hợp lệ (rỗng, nhị phân hoặc >2MB)",
            "Invalid cookies.txt file (empty, binary, or >2MB)",
        )
        .to_string());
    }
    let same_path = matches!(
        (fs::canonicalize(src), fs::canonicalize(dst)),
        (Ok(a), Ok(b)) if a == b
    );
    if !same_path {
        fs::copy(src, dst)
            .map_err(|e| format!("{}: {e}", tr("Không lưu được cookies.txt", "Failed to save cookies.txt")))?;
    }
    Ok(())
}

fn extract_quick_paste_url(raw: &str) -> Option<String> {
    if is_supported_media_url(raw) {
        Some(raw.trim().to_string())
    } else {
        None
    }
}
