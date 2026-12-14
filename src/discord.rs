use std::fs::{File, OpenOptions};
use std::io::Read;
use std::io::Write;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Pipes::PeekNamedPipe;

use crate::player::json_escape;

enum DiscordCmd {
    Update {
        title: String,
        artist: String,
        start_epoch: Option<u64>,
        end_epoch: Option<u64>,
    },
    Clear,
    Reconnect(String),
    Shutdown,
}

#[derive(Default)]
pub struct DiscordHandle {
    tx: Option<mpsc::Sender<DiscordCmd>>,
    shutdown_flag: Option<Arc<AtomicBool>>,
    thread: Option<JoinHandle<()>>,
    enabled: bool,
    client_id: String,
}

impl DiscordHandle {
    pub fn set_config(&mut self, enabled: bool, client_id: &str) {
        let trimmed = client_id.trim();
        let should_run = enabled && !trimmed.is_empty();
        if !should_run {
            self.enabled = false;
            self.client_id = trimmed.to_string();
            self.shutdown();
            return;
        }

        if let Some(ref tx) = self.tx {
            if self.client_id != trimmed {
                self.client_id = trimmed.to_string();
                let _ = tx.send(DiscordCmd::Reconnect(self.client_id.clone()));
            }
            self.enabled = true;
            return;
        }

        self.enabled = true;
        self.client_id = trimmed.to_string();
        let flag = Arc::new(AtomicBool::new(false));
        let worker_flag = Arc::clone(&flag);
        let cid = self.client_id.clone();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || discord_worker_loop(rx, worker_flag, cid));
        self.tx = Some(tx);
        self.shutdown_flag = Some(flag);
        self.thread = Some(handle);
    }

    pub fn update_presence(
        &self,
        title: &str,
        artist: &str,
        start_epoch: Option<u64>,
        end_epoch: Option<u64>,
    ) {
        if let Some(ref tx) = self.tx {
            let _ = tx.send(DiscordCmd::Update {
                title: title.to_string(),
                artist: artist.to_string(),
                start_epoch,
                end_epoch,
            });
        }
    }

    pub fn clear_presence(&self) {
        if let Some(ref tx) = self.tx {
            let _ = tx.send(DiscordCmd::Clear);
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(ref flag) = self.shutdown_flag {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(DiscordCmd::Clear);
            let _ = tx.send(DiscordCmd::Shutdown);
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        self.shutdown_flag = None;
    }
}

impl Drop for DiscordHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn clamp_discord_field(s: &str, min_fallback: &str) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() < 2 {
        return min_fallback.to_string();
    }
    if trimmed.chars().count() <= 128 {
        return trimmed.to_string();
    }
    trimmed.chars().take(125).collect::<String>() + "..."
}

pub fn encode_ipc_frame(op: u32, json: &str) -> Vec<u8> {
    let payload = json.as_bytes();
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}

pub fn build_activity_payload(
    pid: u32,
    title: &str,
    artist: &str,
    start_epoch: Option<u64>,
    end_epoch: Option<u64>,
    nonce: u64,
) -> String {
    let details = clamp_discord_field(title, "SonaLite");
    let artist_trimmed = artist.trim();
    let state_part = if artist_trimmed.is_empty() {
        String::new()
    } else {
        format!(
            ",\"state\":{}",
            json_escape(&clamp_discord_field(artist_trimmed, "SonaLite"))
        )
    };
    let ts_part = match (start_epoch, end_epoch) {
        (Some(s), Some(e)) if e >= s => format!(",\"timestamps\":{{\"start\":{s},\"end\":{e}}}"),
        (Some(s), _) => format!(",\"timestamps\":{{\"start\":{s}}}"),
        _ => String::new(),
    };
    format!(
        "{{\"cmd\":\"SET_ACTIVITY\",\"args\":{{\"pid\":{pid},\"activity\":{{\"type\":2,\"details\":{}{}{} ,\"assets\":{{\"large_text\":\"SonaLite\"}}}}}},\"nonce\":\"{nonce}\"}}",
        json_escape(&details),
        state_part,
        ts_part,
    )
    .replace(" ,\"assets\"", ",\"assets\"")
}

pub fn build_clear_payload(pid: u32, nonce: u64) -> String {
    format!(
        "{{\"cmd\":\"SET_ACTIVITY\",\"args\":{{\"pid\":{pid},\"activity\":null}},\"nonce\":\"{nonce}\"}}"
    )
}

fn peek_available(file: &File) -> Option<usize> {
    let handle = file.as_raw_handle() as HANDLE;
    let mut avail: u32 = 0;
    let ok = unsafe {
        PeekNamedPipe(
            handle,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut avail,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(avail as usize)
}

fn drain_pipe_nonblocking(file: &mut File) {
    let mut buf = [0u8; 4096];
    for _ in 0..8 {
        let Some(avail) = peek_available(file) else {
            break;
        };
        if avail == 0 {
            break;
        }
        let to_read = avail.min(buf.len());
        if file.read_exact(&mut buf[..to_read]).is_err() {
            break;
        }
    }
}

fn connect_pipe(client_id: &str, shutdown_flag: &AtomicBool) -> Option<File> {
    if client_id.is_empty() {
        return None;
    }
    let handshake = format!("{{\"v\":1,\"client_id\":{}}}", json_escape(client_id));
    let frame = encode_ipc_frame(0, &handshake);

    for slot in 0..10 {
        if shutdown_flag.load(Ordering::Relaxed) {
            return None;
        }
        let path = format!(r"\\.\pipe\discord-ipc-{slot}");
        let Ok(mut file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        if file.write_all(&frame).is_err() {
            continue;
        }
        for _ in 0..20 {
            if shutdown_flag.load(Ordering::Relaxed) {
                return None;
            }
            if peek_available(&file).unwrap_or(0) > 0 {
                drain_pipe_nonblocking(&mut file);
                return Some(file);
            }
            thread::sleep(Duration::from_millis(20));
        }
        drain_pipe_nonblocking(&mut file);
        return Some(file);
    }
    None
}

fn send_ipc_json(pipe: &mut Option<File>, client_id: &str, shutdown_flag: &AtomicBool, json: &str) {
    if pipe.is_none() {
        *pipe = connect_pipe(client_id, shutdown_flag);
    }
    let Some(file) = pipe.as_mut() else {
        return;
    };
    drain_pipe_nonblocking(file);
    let frame = encode_ipc_frame(1, json);
    if file.write_all(&frame).is_err() {
        *pipe = None;
        return;
    }
    let _ = file.flush();
    drain_pipe_nonblocking(file);
}

fn discord_worker_loop(
    rx: mpsc::Receiver<DiscordCmd>,
    shutdown_flag: Arc<AtomicBool>,
    mut client_id: String,
) {
    let pid = std::process::id();
    let mut nonce = 1u64;
    let mut pipe: Option<File> = None;

    while let Ok(first) = rx.recv() {
        let mut cmd = first;
        // Coalesce burst updates while preserving Shutdown/Reconnect ordering.
        loop {
            match cmd {
                DiscordCmd::Shutdown => {
                    if let Some(mut file) = pipe.take() {
                        nonce += 1;
                        let clear = build_clear_payload(pid, nonce);
                        let _ = file.write_all(&encode_ipc_frame(1, &clear));
                    }
                    return;
                }
                DiscordCmd::Reconnect(ref new_id) => {
                    pipe = None;
                    client_id = new_id.clone();
                    break;
                }
                DiscordCmd::Update { .. } | DiscordCmd::Clear => match rx.try_recv() {
                    Ok(next) => cmd = next,
                    Err(_) => break,
                },
            }
        }

        if shutdown_flag.load(Ordering::Relaxed) {
            return;
        }

        match cmd {
            DiscordCmd::Update {
                title,
                artist,
                start_epoch,
                end_epoch,
            } => {
                nonce += 1;
                let json =
                    build_activity_payload(pid, &title, &artist, start_epoch, end_epoch, nonce);
                send_ipc_json(&mut pipe, &client_id, &shutdown_flag, &json);
            }
            DiscordCmd::Clear => {
                if pipe.is_some() {
                    nonce += 1;
                    let json = build_clear_payload(pid, nonce);
                    send_ipc_json(&mut pipe, &client_id, &shutdown_flag, &json);
                }
            }
            DiscordCmd::Reconnect(_) | DiscordCmd::Shutdown => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_ipc_frame_writes_le_header_and_utf8_payload() {
        let frame = encode_ipc_frame(1, r#"{"ok":true}"#);
        assert_eq!(&frame[..4], &1u32.to_le_bytes());
        assert_eq!(&frame[4..8], &(11u32).to_le_bytes());
        assert_eq!(&frame[8..], br#"{"ok":true}"#);
    }

    #[test]
    fn build_activity_payload_handles_unicode_clamping_and_timestamps() {
        let json = build_activity_payload(
            42,
            "Sơn Tùng \"M-TP\" \\Test",
            "",
            Some(1000),
            Some(1240),
            7,
        );
        assert!(json.contains(r#""type":2"#));
        assert!(json.contains(r#""details":"Sơn Tùng \"M-TP\" \\Test""#));
        assert!(!json.contains(r#""state":"#));
        assert!(json.contains(r#""timestamps":{"start":1000,"end":1240}"#));
        assert!(json.contains(r#""nonce":"7""#));

        let short = build_activity_payload(42, "X", "Nghệ sĩ", None, None, 8);
        assert!(short.contains(r#""details":"SonaLite""#));
        assert!(short.contains(r#""state":"Nghệ sĩ""#));
        assert!(!short.contains(r#""timestamps":"#));

        let long_title = "à".repeat(140);
        let clamped = clamp_discord_field(&long_title, "SonaLite");
        assert_eq!(clamped.chars().count(), 128);
        assert!(clamped.ends_with("..."));
    }

    #[test]
    fn build_clear_payload_sets_null_activity_and_string_nonce() {
        let json = build_clear_payload(99, 12);
        assert_eq!(
            json,
            r#"{"cmd":"SET_ACTIVITY","args":{"pid":99,"activity":null},"nonce":"12"}"#
        );
    }
}
