use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::extractor::unescape_json_string;
use crate::settings::{is_en, tr};

pub const EQ_FREQS: [u32; 10] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub name: String,
    pub description: String,
}

/// Builds a deterministic mpv `af` lavfi filter chain combining 10-band EQ, Pitch, and Loudnorm.
pub fn build_mpv_af_string(eq: &[i8; 10], pitch_semitones: i8, loudnorm: bool) -> String {
    let mut filters: Vec<String> = Vec::new();
    let max_boost = eq.iter().map(|&g| g.clamp(-12, 12)).max().unwrap_or(0);
    if !loudnorm && max_boost > 0 {
        filters.push(format!("volume=-{max_boost}dB"));
    }
    for (&freq, &gain) in EQ_FREQS.iter().zip(eq.iter()) {
        let g = gain.clamp(-12, 12);
        if g != 0 {
            filters.push(format!("equalizer=f={freq}:t=o:w=1:g={g}"));
        }
    }
    let pitch = pitch_semitones.clamp(-12, 12);
    if pitch != 0 {
        let scale = 2.0_f64.powf(pitch as f64 / 12.0);
        let rate = (48000.0 * scale).round() as u32;
        let inv = (1.0 / scale).clamp(0.5, 2.0);
        filters.push(format!(
            "aresample=48000,asetrate={rate},aresample=48000,atempo={inv:.5}"
        ));
    }
    if loudnorm {
        filters.push("dynaudnorm=f=150:g=15".to_string());
    }
    if filters.is_empty() {
        String::new()
    } else {
        format!("lavfi=[{}]", filters.join(","))
    }
}

pub(crate) fn json_raw_str_token(val: &str) -> Option<&str> {
    let bytes = val.as_bytes();
    if bytes.first().copied() != Some(b'"') {
        return None;
    }
    let mut i = 1usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            return Some(&val[..=i]);
        }
        i += 1;
    }
    None
}

pub fn parse_audio_device_list(json_line: &str) -> Vec<AudioDevice> {
    let trimmed = json_line.trim();
    let arr_slice = if let Some(data_start) = find_json_key_value_start(trimmed, "data") {
        data_start
    } else if trimmed.starts_with('[') {
        trimmed
    } else {
        return Vec::new();
    };
    let Some(after_open) = arr_slice.strip_prefix('[') else {
        return Vec::new();
    };

    let bytes = after_open.as_bytes();
    let mut i = 0usize;
    let mut in_str = false;
    let mut obj_start: Option<usize> = None;
    let mut depth = 0usize;
    let mut out = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => {
                if depth == 0 {
                    obj_start = Some(i);
                }
                depth += 1;
            }
            b'}' => {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        if let Some(start) = obj_start.take() {
                            let obj = &after_open[start..=i];
                            let name = find_json_key_value_start(obj, "name")
                                .and_then(json_raw_str_token)
                                .and_then(unescape_json_string);
                            let desc = find_json_key_value_start(obj, "description")
                                .and_then(json_raw_str_token)
                                .and_then(unescape_json_string)
                                .unwrap_or_default();
                            if let Some(name) = name.filter(|n| !n.is_empty()) {
                                let description = if desc.is_empty() { name.clone() } else { desc };
                                out.push(AudioDevice { name, description });
                            }
                        }
                    }
                }
            }
            b']' if depth == 0 => break,
            _ => {}
        }
        i += 1;
    }
    out
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const DEFAULT_PIPE: &str = r"\\.\pipe\sonalite_mpv";

pub fn find_mpv_in(
    exe_dir: Option<&Path>,
    path_env: Option<&str>,
    local_appdata: Option<&str>,
    program_files: Option<&str>,
    program_files_x86: Option<&str>,
) -> Result<PathBuf, String> {
    // Explicitly resolve mpv.exe (never mpv.com, which leaves an orphan mpv.exe on kill).
    if let Some(dir) = exe_dir {
        let cand = dir.join("mpv.exe");
        if cand.is_file() {
            return Ok(cand);
        }
    }

    if let Some(paths) = path_env {
        for dir in env::split_paths(paths) {
            let cand = dir.join("mpv.exe");
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }

    if let Some(local) = local_appdata {
        let local_path = Path::new(local);
        let winget_link = local_path
            .join("Microsoft")
            .join("WinGet")
            .join("Links")
            .join("mpv.exe");
        if winget_link.is_file() {
            return Ok(winget_link);
        }
        let pkgs = local_path.join("Microsoft").join("WinGet").join("Packages");
        if let Ok(entries) = fs::read_dir(pkgs) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("shinchiro.mpv") {
                    if let Some(found) = find_mpv_exe_recursive(&entry.path(), 3) {
                        return Ok(found);
                    }
                }
            }
        }
    }

    for base_opt in [program_files, program_files_x86, local_appdata] {
        if let Some(base) = base_opt {
            let base_path = Path::new(base);
            for folder in ["MPV Player", "mpv", r"Programs\MPV Player"] {
                let cand = base_path.join(folder).join("mpv.exe");
                if cand.is_file() {
                    return Ok(cand);
                }
            }
        }
    }

    Err(tr(
        "Không tìm thấy mpv.exe. Hãy cài đặt shinchiro.mpv.",
        "mpv.exe not found. Please install shinchiro.mpv.",
    )
    .to_string())
}

fn find_mpv_exe_recursive(dir: &Path, depth: usize) -> Option<PathBuf> {
    let direct = dir.join("mpv.exe");
    if direct.is_file() {
        return Some(direct);
    }
    if depth == 0 {
        return None;
    }
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_mpv_exe_recursive(&path, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

pub fn find_mpv() -> Result<PathBuf, String> {
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let path_env = env::var("PATH").ok();
    let local_appdata = env::var("LOCALAPPDATA").ok();
    let program_files = env::var("ProgramFiles").ok();
    let program_files_x86 = env::var("ProgramFiles(x86)").ok();
    find_mpv_in(
        exe_dir.as_deref(),
        path_env.as_deref(),
        local_appdata.as_deref(),
        program_files.as_deref(),
        program_files_x86.as_deref(),
    )
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '"' => out.push_str(r#"\""#),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) fn find_json_key_value_start<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let start = i + 1;
        i += 1;
        let mut escaped = false;
        while i < bytes.len() {
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            if bytes[i] == b'\\' {
                escaped = true;
                i += 1;
                continue;
            }
            if bytes[i] == b'"' {
                break;
            }
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let token = &line[start..i];
        i += 1;
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if token == key && j < bytes.len() && bytes[j] == b':' {
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            return Some(&line[j..]);
        }
    }
    None
}

pub fn json_u64_field(line: &str, key: &str) -> Option<u64> {
    let val = find_json_key_value_start(line, key)?;
    let digits_len = val.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return None;
    }
    let after = val[digits_len..].bytes().next();
    if matches!(
        after,
        None | Some(b',') | Some(b'}') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')
    ) {
        val[..digits_len].parse::<u64>().ok()
    } else {
        None
    }
}

pub fn json_f64_field(line: &str, key: &str) -> Option<f64> {
    let val = find_json_key_value_start(line, key)?;
    let num_len = val
        .bytes()
        .take_while(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'))
        .count();
    if num_len == 0 {
        return None;
    }
    let after = val[num_len..].bytes().next();
    if matches!(
        after,
        None | Some(b',') | Some(b'}') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')
    ) {
        val[..num_len].parse::<f64>().ok()
    } else {
        None
    }
}

pub fn json_str_field(line: &str, key: &str) -> Option<String> {
    let val = find_json_key_value_start(line, key)?;
    let rest = val.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

pub fn json_bool_field(line: &str, key: &str) -> Option<bool> {
    let val = find_json_key_value_start(line, key)?;
    let (parsed, len) = if val.starts_with("true") {
        (true, 4)
    } else if val.starts_with("false") {
        (false, 5)
    } else {
        return None;
    };
    let after = val.as_bytes().get(len).copied();
    if matches!(
        after,
        None | Some(b',') | Some(b'}') | Some(b']') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')
    ) {
        Some(parsed)
    } else {
        None
    }
}

pub fn process_event_stream<R, F, E, P>(
    reader: &mut R,
    closed: &AtomicBool,
    on_eof: &F,
    on_error: &E,
    on_progress: &P,
) where
    R: BufRead,
    F: Fn(u64),
    E: Fn(u64, String),
    P: Fn(u64, u64, u64),
{
    let mut raw_buf = Vec::with_capacity(256);
    let mut stream_gen: u64 = 0;
    let mut cur_pos: u64 = 0;
    let mut cur_dur: u64 = 0;
    let mut last_sent: (u64, u64) = (u64::MAX, u64::MAX);

    while !closed.load(Ordering::Relaxed) {
        raw_buf.clear();
        match reader.read_until(b'\n', &mut raw_buf) {
            Ok(0) => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
            Ok(_) => {
                // Use lossy UTF-8 so non-UTF-8 media tags/Windows errors never kill event_thread.
                let line = String::from_utf8_lossy(&raw_buf);
                match json_str_field(&line, "event").as_deref() {
                    Some("start-file") => {
                        stream_gen += 1;
                        cur_pos = 0;
                        cur_dur = 0;
                        last_sent = (u64::MAX, u64::MAX);
                    }
                    Some("end-file") => {
                        match json_str_field(&line, "reason").as_deref() {
                            Some("eof") => on_eof(stream_gen),
                            Some("error") => {
                                let err = json_str_field(&line, "file_error").unwrap_or_else(|| {
                                    tr("Lỗi phát âm thanh", "Audio playback error").to_string()
                                });
                                on_error(stream_gen, err);
                            }
                            _ => {}
                        }
                        cur_pos = 0;
                        cur_dur = 0;
                        last_sent = (u64::MAX, u64::MAX);
                    }
                    Some("property-change") => {
                        let prop_id = json_u64_field(&line, "id");
                        let val = json_f64_field(&line, "data")
                            .filter(|v| v.is_finite() && *v >= 0.0)
                            .map(|v| v as u64)
                            .unwrap_or(0);
                        match prop_id {
                            Some(1) => cur_pos = val,
                            Some(2) => cur_dur = val,
                            _ => continue,
                        }
                        if (cur_pos, cur_dur) != last_sent {
                            last_sent = (cur_pos, cur_dur);
                            on_progress(stream_gen, cur_pos, cur_dur);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

pub struct MpvPlayer {
    child: Mutex<Option<Child>>,
    cmd_pipe: Mutex<Option<BufReader<File>>>,
    req_id: AtomicU64,
    play_gen: AtomicU64,
    closed: Arc<AtomicBool>,
    event_thread: Mutex<Option<JoinHandle<()>>>,
}

impl MpvPlayer {
    pub fn new<F, E, P>(
        pipe_name: &str,
        on_eof: F,
        on_error: E,
        on_progress: P,
    ) -> Result<Self, String>
    where
        F: Fn(u64) + Send + Sync + 'static,
        E: Fn(u64, String) + Send + Sync + 'static,
        P: Fn(u64, u64, u64) + Send + Sync + 'static,
    {
        let mpv_bin = find_mpv()?;
        let ipc_arg = format!("--input-ipc-server={pipe_name}");
        let mut child = Command::new(mpv_bin)
            .args([
                "--no-video",
                "--no-terminal",
                "--idle=yes",
                "--ytdl=no",
                "--audio-display=no",
                "--demuxer-max-bytes=2M",
                "--demuxer-max-back-bytes=1M",
                "--stream-lavf-o=reconnect=1,reconnect_streamed=1,reconnect_delay_max=3",
                &ipc_arg,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| {
                format!(
                    "{}: {e}",
                    tr("Không khởi chạy được mpv.exe", "Failed to launch mpv.exe")
                )
            })?;

        let cmd_file = match Self::connect_pipe(&mut child, pipe_name) {
            Ok(f) => f,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };

        let mut event_file = match Self::connect_pipe(&mut child, pipe_name) {
            Ok(f) => f,
            Err(e) => {
                drop(cmd_file);
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };

        let _ = event_file.write_all(
            b"{\"command\":[\"observe_property\",1,\"time-pos\"]}\n\
              {\"command\":[\"observe_property\",2,\"duration\"]}\n",
        );
        let _ = event_file.flush();

        let closed = Arc::new(AtomicBool::new(false));
        let closed_evt = Arc::clone(&closed);

        let player = Self {
            child: Mutex::new(Some(child)),
            cmd_pipe: Mutex::new(Some(BufReader::new(cmd_file))),
            req_id: AtomicU64::new(0),
            play_gen: AtomicU64::new(0),
            closed,
            event_thread: Mutex::new(None),
        };

        player.send_command_raw(r#"["disable_event","all"]"#);

        let handle = thread::spawn(move || {
            let mut reader = BufReader::new(event_file);
            process_event_stream(&mut reader, &closed_evt, &on_eof, &on_error, &on_progress);
        });
        *player.event_thread.lock().unwrap() = Some(handle);

        Ok(player)
    }

    fn connect_pipe(child: &mut Child, pipe_name: &str) -> Result<File, String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut last_err = String::new();
        while Instant::now() < deadline {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(if is_en() {
                    format!("mpv exited early with status {status}")
                } else {
                    format!("mpv thoát sớm với mã {status}")
                });
            }
            match OpenOptions::new().read(true).write(true).open(pipe_name) {
                Ok(f) => return Ok(f),
                Err(e) => {
                    last_err = e.to_string();
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
        Err(if is_en() {
            format!("Failed to connect to IPC pipe {pipe_name}: {last_err}")
        } else {
            format!("Không kết nối được IPC pipe {pipe_name}: {last_err}")
        })
    }

    fn send_command_response(&self, cmd_array_json: &str) -> Option<String> {
        if self.closed.load(Ordering::Relaxed) {
            return None;
        }
        let mut guard = self.cmd_pipe.lock().unwrap();
        let reader = guard.as_mut()?;
        let req_id = self.req_id.fetch_add(1, Ordering::Relaxed) + 1;
        let payload = format!(r#"{{"command":{cmd_array_json},"request_id":{req_id}}}"#);
        if reader.get_mut().write_all(payload.as_bytes()).is_err()
            || reader.get_mut().write_all(b"\n").is_err()
            || reader.get_mut().flush().is_err()
        {
            return None;
        }

        let mut raw_buf = Vec::with_capacity(128);
        loop {
            raw_buf.clear();
            match reader.read_until(b'\n', &mut raw_buf) {
                Ok(0) => return None,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return None,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&raw_buf);
                    if json_u64_field(&line, "request_id") == Some(req_id) {
                        return Some(line.into_owned());
                    }
                }
            }
        }
    }

    fn send_command_raw(&self, cmd_array_json: &str) -> bool {
        self.send_command_response(cmd_array_json).is_some()
    }

    pub fn play(&self, url: &str) -> u64 {
        let gen = self.play_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let escaped = json_escape(url);
        self.send_command_raw(&format!(r#"["loadfile",{escaped},"replace"]"#));
        self.send_command_raw(r#"["set_property","pause",false]"#);
        gen
    }

    pub fn set_pause(&self, paused: bool) {
        self.send_command_raw(&format!(r#"["set_property","pause",{paused}]"#));
    }

    pub fn set_volume(&self, level: i32) {
        let clamped = level.clamp(0, 100);
        self.send_command_raw(&format!(r#"["set_property","volume",{clamped}]"#));
    }

    pub fn seek(&self, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        let s = seconds.max(0.0);
        self.send_command_raw(&format!(r#"["seek",{s:.2},"absolute"]"#));
    }

    pub fn set_speed(&self, speed: f64) {
        if !speed.is_finite() {
            return;
        }
        let s = speed.clamp(0.25, 4.0);
        self.send_command_raw(&format!(r#"["set_property","speed",{s:.2}]"#));
    }

    pub fn set_audio_filters(&self, af: &str) {
        let escaped = json_escape(af);
        self.send_command_raw(&format!(r#"["set_property","af",{escaped}]"#));
    }

    pub fn set_ab_loop(&self, a: Option<u64>, b: Option<u64>) {
        let a_val = a.map_or_else(|| "\"no\"".to_string(), |v| v.to_string());
        let b_val = b.map_or_else(|| "\"no\"".to_string(), |v| v.to_string());
        self.send_command_raw(&format!(r#"["set_property","ab-loop-a",{a_val}]"#));
        self.send_command_raw(&format!(r#"["set_property","ab-loop-b",{b_val}]"#));
    }

    pub fn list_audio_devices(&self) -> Vec<AudioDevice> {
        let Some(resp) = self.send_command_response(r#"["get_property","audio-device-list"]"#)
        else {
            return Vec::new();
        };
        parse_audio_device_list(&resp)
    }

    pub fn set_audio_device(&self, name: &str) {
        let escaped = json_escape(name);
        self.send_command_raw(&format!(r#"["set_property","audio-device",{escaped}]"#));
    }

    pub fn stop(&self) {
        self.send_command_raw(r#"["stop"]"#);
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }

        // Best-effort quit without waiting for a response (mpv quit sends no reply).
        if let Ok(mut guard) = self.cmd_pipe.lock() {
            if let Some(reader) = guard.as_mut() {
                let _ = reader.get_mut().write_all(b"{\"command\":[\"quit\"]}\n");
                let _ = reader.get_mut().flush();
            }
        }

        // Stop mpv first so the server side breaks the event pipe before joining/closing.
        if let Ok(mut child_guard) = self.child.lock() {
            if let Some(mut child) = child_guard.take() {
                let deadline = Instant::now() + Duration::from_millis(500);
                let mut exited = false;
                while Instant::now() < deadline {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        exited = true;
                        break;
                    }
                    thread::sleep(Duration::from_millis(25));
                }
                if !exited {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }

        if let Ok(mut handle_guard) = self.event_thread.lock() {
            if let Some(handle) = handle_guard.take() {
                let _ = handle.join();
            }
        }

        if let Ok(mut guard) = self.cmd_pipe.lock() {
            *guard = None;
        }
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_json_helpers_and_boundaries() {
        assert_eq!(json_escape("a\"b\\c\n\x07"), r#""a\"b\\c\n\u0007""#);

        let line1 = r#"{"event":"end-file","reason":"eof"}"#;
        assert_eq!(json_str_field(line1, "event").as_deref(), Some("end-file"));
        assert_eq!(json_str_field(line1, "reason").as_deref(), Some("eof"));

        let line2 = r#"{"data":"\"request_id\":99","request_id":10,"error":"success"}"#;
        assert_eq!(json_u64_field(line2, "request_id"), Some(10));
        assert_ne!(json_u64_field(r#"{"request_id":10}"#, "request_id"), Some(1));
        assert_eq!(json_u64_field(r#"{"request_id":1}"#, "request_id"), Some(1));

        let prog = r#"{"event":"property-change","id":1,"name":"time-pos","data":125.432}"#;
        assert_eq!(json_f64_field(prog, "data"), Some(125.432));
        let prog_null = r#"{"event":"property-change","id":2,"name":"duration","data":null}"#;
        assert_eq!(json_f64_field(prog_null, "data"), None);

        let bools = r#"{"a":true,"b":false,"c":true_ish,"d":"true"}"#;
        assert_eq!(json_bool_field(bools, "a"), Some(true));
        assert_eq!(json_bool_field(bools, "b"), Some(false));
        assert_eq!(json_bool_field(bools, "c"), None);
        assert_eq!(json_bool_field(bools, "d"), None);
        assert_eq!(json_bool_field(bools, "missing"), None);
    }

    #[test]
    fn test_event_parser_survives_non_utf8_bytes() {
        let mut payload = Vec::new();
        payload.extend_from_slice(b"{\"event\":\"log\",\"text\":\"\xFF\xFE\"}\n");
        payload.extend_from_slice(b"{\"event\":\"start-file\",\"playlist_entry_id\":1}\n");
        payload.extend_from_slice(b"{\"event\":\"property-change\",\"id\":2,\"data\":120.5}\n");
        payload.extend_from_slice(b"{\"event\":\"property-change\",\"id\":1,\"data\":5.2}\n");
        payload.extend_from_slice(b"{\"event\":\"end-file\",\"reason\":\"eof\",\"playlist_entry_id\":1}\n");
        payload.extend_from_slice(b"{\"event\":\"start-file\",\"playlist_entry_id\":2}\n");
        payload.extend_from_slice(b"{\"event\":\"property-change\",\"id\":1,\"data\":1.0}\n");

        let mut reader = Cursor::new(payload);
        let closed = AtomicBool::new(false);
        let eof_gens = Mutex::new(Vec::new());
        let progress_calls = Mutex::new(Vec::new());

        process_event_stream(
            &mut reader,
            &closed,
            &|gen| {
                eof_gens.lock().unwrap().push(gen);
            },
            &|_, _| {},
            &|gen, pos, dur| {
                progress_calls.lock().unwrap().push((gen, pos, dur));
            },
        );

        assert_eq!(*eof_gens.lock().unwrap(), vec![1]);
        assert_eq!(
            *progress_calls.lock().unwrap(),
            vec![(1, 0, 120), (1, 5, 120), (2, 1, 0)]
        );
    }

    #[test]
    fn test_find_mpv_in_prefers_exe_over_com() {
        let base = env::temp_dir().join(format!("sonalite_test_mpv_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("mpv.com"), b"").unwrap();
        let exe = base.join("mpv.exe");
        fs::write(&exe, b"").unwrap();

        let path_str = base.to_string_lossy().into_owned();
        assert_eq!(
            find_mpv_in(None, Some(&path_str), None, None, None).unwrap(),
            exe
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_build_mpv_af_string() {
        assert_eq!(build_mpv_af_string(&[0; 10], 0, false), "");

        let mut bass = [0i8; 10];
        bass[0] = 6;
        bass[1] = 20; // clamps to 12
        let af_eq = build_mpv_af_string(&bass, 0, false);
        assert_eq!(
            af_eq,
            "lavfi=[volume=-12dB,equalizer=f=32:t=o:w=1:g=6,equalizer=f=64:t=o:w=1:g=12]"
        );

        let af_pitch = build_mpv_af_string(&[0; 10], 1, false);
        assert!(af_pitch.starts_with("lavfi=[aresample=48000,asetrate="));
        assert!(af_pitch.contains(",aresample=48000,atempo="));

        let af_all = build_mpv_af_string(&[2, 0, 0, 0, 0, 0, 0, 0, 0, -2], -12, true);
        assert!(!af_all.contains("volume=-"));
        assert!(af_all.contains("equalizer=f=32:t=o:w=1:g=2"));
        assert!(af_all.contains("equalizer=f=16000:t=o:w=1:g=-2"));
        assert!(af_all.contains("aresample=48000,asetrate=24000,aresample=48000,atempo=2.00000"));
        assert!(af_all.ends_with(",dynaudnorm=f=150:g=15]"));
    }

    #[test]
    fn test_parse_audio_device_list() {
        let resp = r#"{"data":[{"name":"auto","description":"Autoselect device"},{"name":"wasapi/{0.0.0.00000000}.{1234-abcd}","description":"Speakers (Realtek\u0020\"HD\" Audio)"}],"request_id":7,"error":"success"}"#;
        let devs = parse_audio_device_list(resp);
        assert_eq!(
            devs,
            vec![
                AudioDevice {
                    name: "auto".into(),
                    description: "Autoselect device".into(),
                },
                AudioDevice {
                    name: "wasapi/{0.0.0.00000000}.{1234-abcd}".into(),
                    description: "Speakers (Realtek \"HD\" Audio)".into(),
                },
            ]
        );
        assert!(parse_audio_device_list(r#"{"error":"property unavailable"}"#).is_empty());
    }
}
