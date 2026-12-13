#![cfg_attr(not(test), windows_subsystem = "windows")]

mod extractor;
mod player;
mod playlist;
mod settings;
mod tray;

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use extractor::{
    classify_input, extract_audio_url, extract_tracks, fetch_thumbnail_rgba, is_valid_video_id,
    InputKind, SearchSource, Track,
};
use player::{MpvPlayer, DEFAULT_PIPE};
use settings::{
    is_en, load_settings_from, save_settings_to, set_lang, settings_path, tr, Settings,
};
use slint::{
    CloseRequestResponse, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer,
    SharedString, VecModel,
};
use tray::{
    acquire_default_single_instance, focus_app_window, notify_existing_instance, open_json_dialog,
    save_json_dialog, show_fatal_error, TrayAction, TrayHandle,
};

slint::include_modules!();

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtractMode {
    SearchOnly,
    PlayAndQueue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoopMode {
    Off,
    All,
    One,
}

impl LoopMode {
    fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Off => "Loop",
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
    history: Vec<usize>,
    playing_detached: bool,
    resume_index: Option<usize>,
}

impl QueueState {
    fn is_active(&self) -> bool {
        self.current_index.is_some() || self.playing_detached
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
            return Some(self.next_random_index(self.current_index, rng_state));
        }

        let candidate = if let Some(cur) = self.current_index {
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

struct AppBackend {
    ui: slint::Weak<AppWindow>,
    player: Arc<MpvPlayer>,
    tray: TrayHandle,
    settings: Settings,
    search_results: Vec<Track>,
    q: QueueState,
    pending_pl_tracks: Vec<Track>,
    is_paused: bool,
    is_loading: bool,
    search_inflight: u32,
    shuffle: bool,
    loop_mode: LoopMode,
    search_seq: u64,
    play_seq: u64,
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
                                if let Some(ui) = st.ui() {
                                    ui.set_active_tab(1);
                                }
                                st.play_index(start_idx, true);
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
        st.set_loading_track(false);
        st.is_paused = false;
        st.consecutive_errors = 0;
        st.sync_queue_model();
        st.player.play("av://lavfi:sine=frequency=440:duration=0.4");
    }

    fn play_search_item(&mut self, idx: usize) {
        let Some(track) = self.search_results.get(idx).cloned() else {
            return;
        };
        let q_idx = self.q.append_single(track);
        self.sync_queue_model();
        self.play_index(q_idx, true);
    }

    fn add_search_item(&mut self, idx: usize) {
        let Some(track) = self.search_results.get(idx).cloned() else {
            return;
        };
        let title = track.title.clone();
        let start_idx = self.q.append_single(track);
        self.sync_queue_model();
        self.set_status(&if is_en() {
            format!("Added to Queue: {title}")
        } else {
            format!("Đã thêm vào Queue: {title}")
        });
        if !self.q.is_active() {
            self.play_index(start_idx, false);
        }
    }

    fn play_queue_item(&mut self, idx: usize) {
        self.play_index(idx, true);
    }

    fn play_index(&mut self, idx: usize, record_history: bool) {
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

        self.play_seq += 1;
        let seq = self.play_seq;
        self.set_loading_track(true);
        self.consecutive_errors = 0;
        self.q.playing_detached = false;
        self.q.resume_index = None;
        self.q.current_index = Some(idx);

        let track = self.q.entries[idx].track.clone();
        if let Some(ui) = self.ui() {
            ui.set_now_title(track.title.clone().into());
            ui.set_status_text(
                tr("Đang lấy luồng âm thanh...", "Fetching audio stream...").into(),
            );
            ui.set_is_playing(false);
            ui.set_has_thumbnail(false);
            ui.set_thumbnail(Image::default());
        }
        self.reset_seek_ui();
        self.sync_queue_model();
        self.player.stop();

        if self.smoke_test && track.id == "smoke2" {
            self.smoke_exit_code = 0;
            Self::finish_quit(self);
            return;
        }

        let had_thumb = track.thumb.is_some() || is_valid_video_id(&track.id);
        if !self.smoke_test && had_thumb {
            Self::spawn_thumbnail_fetch(track.id.clone(), track.thumb.clone(), seq);
        }

        let vid = track.id;
        thread::spawn(move || {
            let res = extract_audio_url(&vid);
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| {
                    let mut st = rc.borrow_mut();
                    if seq != st.play_seq || st.quitting {
                        return;
                    }
                    match res {
                        Ok((url, resolved_thumb)) => {
                            st.set_loading_track(false);
                            st.is_paused = false;
                            st.player.play(&url);
                            if let Some(ui) = st.ui() {
                                ui.set_is_playing(true);
                                ui.set_status_text(tr("Đang phát", "Playing").into());
                            }
                            if !st.smoke_test && !had_thumb {
                                if let Some(t_url) = resolved_thumb {
                                    if let Some(cur) = st.q.current_index {
                                        if let Some(entry) = st.q.entries.get_mut(cur) {
                                            if entry.track.id == vid && entry.track.thumb.is_none()
                                            {
                                                entry.track.thumb = Some(t_url.clone());
                                            }
                                        }
                                    }
                                    Self::spawn_thumbnail_fetch(vid, Some(t_url), seq);
                                }
                            }
                        }
                        Err(err) => {
                            st.set_loading_track(false);
                            st.q.playing_detached = false;
                            st.q.resume_index = None;
                            st.sync_queue_model();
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
                        if seq != st.play_seq || st.quitting {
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

    fn on_progress(&mut self, pos: u64, dur: u64) {
        if self.is_loading || self.quitting || !self.q.is_active() || self.is_seeking {
            return;
        }
        if pos >= 2 {
            self.consecutive_errors = 0;
        }
        self.dur_secs = dur;
        self.pos_secs = pos.min(dur.max(pos));
        if let Some(ui) = self.ui() {
            ui.set_dur_secs(self.dur_secs.min(i32::MAX as u64) as i32);
            ui.set_pos_secs(self.pos_secs.min(i32::MAX as u64) as i32);
            ui.set_pos_text(format_time(self.pos_secs).into());
            ui.set_dur_text(format_time(self.dur_secs).into());
        }
    }

    fn on_mpv_eof(&mut self) {
        if self.is_loading || self.quitting || !self.q.is_active() {
            return;
        }
        self.consecutive_errors = 0;
        self.on_next(true);
    }

    fn on_mpv_error(&mut self, err: &str) {
        if self.is_loading || self.quitting || !self.q.is_active() {
            return;
        }
        if self.smoke_test {
            self.on_next(true);
            return;
        }
        self.consecutive_errors += 1;
        if self.consecutive_errors <= 2 && self.q.entries.len() > 1 && self.loop_mode != LoopMode::One
        {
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
            self.sync_queue_model();
            self.set_status(&format!("{}: {err}", tr("Lỗi phát", "Playback error")));
            if let Some(ui) = self.ui() {
                ui.set_is_playing(false);
            }
        }
    }

    fn on_next(&mut self, from_eof: bool) {
        let mut rng = self.rng_state;
        let next = self
            .q
            .next_index(from_eof, self.loop_mode, self.shuffle, &mut rng);
        self.rng_state = rng;

        if let Some(idx) = next {
            self.play_index(idx, true);
        } else {
            self.play_seq += 1;
            self.set_loading_track(false);
            if !from_eof && self.q.playing_detached {
                self.player.stop();
            }
            self.q.current_index = None;
            self.q.playing_detached = false;
            self.q.resume_index = None;
            self.is_paused = false;
            self.reset_seek_ui();
            self.sync_queue_model();
            self.set_status(tr("Đã phát hết hàng đợi", "Finished playing queue"));
            if let Some(ui) = self.ui() {
                ui.set_is_playing(false);
            }
        }
    }

    fn on_prev(&mut self) {
        if let Some(idx) = self.q.prev_index(self.loop_mode) {
            self.play_index(idx, false);
        }
    }

    fn on_toggle_pause(&mut self) {
        if !self.q.is_active() {
            if !self.q.entries.is_empty() {
                self.play_index(0, false);
            }
            return;
        }
        self.is_paused = !self.is_paused;
        self.player.set_pause(self.is_paused);
        if let Some(ui) = self.ui() {
            ui.set_is_playing(!self.is_paused);
            ui.set_status_text(if self.is_paused {
                tr("Tạm dừng", "Paused").into()
            } else {
                tr("Đang phát", "Playing").into()
            });
        }
    }

    fn on_media_stop(&mut self) {
        self.play_seq += 1;
        self.set_loading_track(false);
        self.is_paused = false;
        self.q.current_index = None;
        self.q.playing_detached = false;
        self.q.resume_index = None;
        self.player.stop();
        self.reset_seek_ui();
        if let Some(ui) = self.ui() {
            ui.set_is_playing(false);
            ui.set_has_thumbnail(false);
            ui.set_thumbnail(Image::default());
            ui.set_status_text(tr("Đã dừng phát", "Playback stopped").into());
        }
        self.sync_queue_model();
    }

    fn clear_queue(&mut self) {
        self.play_seq += 1;
        self.set_loading_track(false);
        self.is_paused = false;
        self.q.clear();
        self.player.stop();
        self.reset_seek_ui();
        if let Some(ui) = self.ui() {
            ui.set_is_playing(false);
            ui.set_has_thumbnail(false);
            ui.set_thumbnail(Image::default());
            ui.set_now_title(tr("Chưa phát bài nào", "Nothing playing").into());
            ui.set_status_text(tr("Đã xóa hàng đợi", "Queue cleared").into());
        }
        self.sync_queue_model();
    }

    fn append_playlist_to_queue(&mut self, name: String, tracks: Vec<Track>, verb_vi: &str, verb_en: &str) {
        let count = tracks.len();
        let was_active = self.q.is_active();
        let start_idx = self.q.append_group(name.clone(), tracks);
        self.sync_queue_model();
        if let Some(ui) = self.ui() {
            ui.set_active_tab(1);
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

    fn finish_quit(st: &mut Self) {
        if st.quitting {
            return;
        }
        st.quitting = true;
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

    let ui = AppWindow::new().map_err(|e| {
        format!(
            "{}: {e}",
            tr(
                "Không khởi tạo được giao diện Slint",
                "Failed to initialize Slint UI",
            )
        )
    })?;
    ui.set_light_theme(loaded_settings.light_theme);
    ui.set_lang_en(loaded_settings.lang_en);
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
        || {
            let _ = slint::invoke_from_event_loop(|| {
                with_backend(|rc| rc.borrow_mut().on_mpv_eof());
            });
        },
        |err| {
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| rc.borrow_mut().on_mpv_error(&err));
            });
        },
        |pos, dur| {
            let _ = slint::invoke_from_event_loop(move || {
                with_backend(|rc| rc.borrow_mut().on_progress(pos, dur));
            });
        },
    )?);
    player.set_volume(80);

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
        settings: loaded_settings,
        search_results: Vec::new(),
        q: QueueState::default(),
        pending_pl_tracks: Vec::new(),
        is_paused: false,
        is_loading: false,
        search_inflight: 0,
        shuffle: false,
        loop_mode: LoopMode::Off,
        search_seq: 0,
        play_seq: 0,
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

    {
        let rc = Rc::clone(&backend);
        ui.on_set_light_theme(move |light| {
            let mut st = rc.borrow_mut();
            st.settings.light_theme = light;
            if let Some(ui) = st.ui() {
                ui.set_light_theme(light);
            }
            let _ = save_settings_to(&settings_path(), st.settings);
        });
    }
    {
        let rc = Rc::clone(&backend);
        ui.on_set_lang_en(move |en| {
            let mut st = rc.borrow_mut();
            st.settings.lang_en = en;
            set_lang(en);
            let _ = save_settings_to(&settings_path(), st.settings);
            st.sync_queue_model();
            if let Some(ui) = st.ui() {
                ui.set_lang_en(en);
                if !st.q.is_active() {
                    ui.set_now_title(tr("Chưa phát bài nào", "Nothing playing").into());
                    ui.set_status_text(
                        tr(
                            "Nhập từ khóa để tìm hoặc dán link YouTube / SoundCloud / Spotify",
                            "Enter keywords to search or paste a YouTube / SoundCloud / Spotify link",
                        )
                        .into(),
                    );
                } else if st.is_loading {
                    ui.set_status_text(
                        tr("Đang lấy luồng âm thanh...", "Fetching audio stream...").into(),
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
        ui.on_remove_queue_item(move |idx| {
            if idx >= 0 {
                let mut st = rc.borrow_mut();
                st.q.remove_item(idx as usize);
                st.sync_queue_model();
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
                st.sync_queue_model();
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
            if st.q.is_active() && !st.is_loading && st.dur_secs > 0 {
                let pos = (secs.max(0) as u64).min(st.dur_secs);
                st.pos_secs = pos;
                st.player.seek(pos as f64);
                if let Some(ui) = st.ui() {
                    ui.set_pos_text(format_time(pos).into());
                }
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
            rc.borrow().player.set_volume(vol);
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
                    let title = if is_en() {
                        format!("Add '{}' to playlist", track.title)
                    } else {
                        format!("Thêm '{}' vào playlist", track.title)
                    };
                    st.open_pl_picker(vec![track], title);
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
                    let title = if is_en() {
                        format!("Add '{}' to playlist", track.title)
                    } else {
                        format!("Thêm '{}' vào playlist", track.title)
                    };
                    st.open_pl_picker(vec![track], title);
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
}
