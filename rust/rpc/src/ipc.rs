//! Discord local RPC: framed JSON over a Unix socket / Windows named pipe.

use serde_json::{Value, json};
use std::io::{Read, Write};

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Stream = std::fs::File;

#[derive(Debug)]
pub enum SetError {
    Rejected(String),
    Io(String),
}

impl std::fmt::Display for SetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetError::Rejected(m) => write!(f, "Discord rejected the activity: {m}"),
            SetError::Io(m) => f.write_str(m),
        }
    }
}

pub struct Ipc {
    client_id: String,
    stream: Option<Stream>,
}

fn candidates() -> Vec<String> {
    if cfg!(windows) {
        return (0..10).map(|i| format!(r"\\.\pipe\discord-ipc-{i}")).collect();
    }
    let mut bases: Vec<String> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().filter_map(|v| std::env::var(v).ok()).collect();
    bases.push("/tmp".into());
    let mut out = Vec::new();
    for b in bases {
        // Native clients (official, Serein, Vesktop...) use the base; the
        // official Flatpak / Snap their own folders; any other Flatpak client
        // (Serein's, Vesktop's...) `app/<its id>`.
        let mut dirs = vec![b.clone(), format!("{b}/app/com.discordapp.Discord"), format!("{b}/snap.discord")];
        if let Ok(apps) = std::fs::read_dir(format!("{b}/app")) {
            let mut more: Vec<String> = apps.flatten().map(|e| e.path().to_string_lossy().into_owned()).filter(|d| !dirs.contains(d)).collect();
            more.sort();
            dirs.extend(more);
        }
        for dir in dirs {
            for i in 0..10 {
                out.push(format!("{dir}/discord-ipc-{i}"));
            }
        }
    }
    out
}

/// How long to wait for a Discord client's reply. Third-party clients (Serein)
/// look the application up online before answering; a stalled one must not
/// hang the daemon.
const REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

impl Ipc {
    pub fn new(client_id: &str) -> Self {
        Self { client_id: client_id.to_string(), stream: None }
    }

    pub fn connected(&self) -> bool {
        self.stream.is_some()
    }

    pub fn connect(&mut self) -> Result<(), String> {
        for p in candidates() {
            #[cfg(unix)]
            let s = Stream::connect(&p);
            #[cfg(windows)]
            let s = std::fs::OpenOptions::new().read(true).write(true).open(&p);
            if let Ok(s) = s {
                #[cfg(unix)]
                let _ = (s.set_read_timeout(Some(REPLY_TIMEOUT)), s.set_write_timeout(Some(REPLY_TIMEOUT)));
                self.stream = Some(s);
                match self.handshake() {
                    Ok(()) => {
                        crate::log(&format!("Connected to Discord IPC at {p}"));
                        return Ok(());
                    }
                    Err(_) => self.stream = None,
                }
            }
        }
        Err("No Discord IPC socket found (is Discord running?)".into())
    }

    fn send(&mut self, op: u32, payload: &Value) -> Result<(), String> {
        let s = self.stream.as_mut().ok_or("not connected")?;
        let body = payload.to_string().into_bytes();
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(&body);
        s.write_all(&frame).map_err(|e| e.to_string())
    }

    fn recv(&mut self) -> Result<(u32, Value), String> {
        let s = self.stream.as_mut().ok_or("not connected")?;
        let mut h = [0u8; 8];
        s.read_exact(&mut h).map_err(|e| e.to_string())?;
        let op = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
        let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
        let mut b = vec![0u8; len];
        s.read_exact(&mut b).map_err(|e| e.to_string())?;
        Ok((op, serde_json::from_slice(&b).unwrap_or(Value::Null)))
    }

    fn handshake(&mut self) -> Result<(), String> {
        self.send(OP_HANDSHAKE, &json!({"v": 1, "client_id": self.client_id}))?;
        let (_, v) = self.recv()?;
        if v["evt"] != "READY" {
            return Err(format!("unexpected handshake response: {v}"));
        }
        Ok(())
    }

    /// Set (or clear) the activity. `Err(Rejected)` when Discord answered
    /// with an ERROR (e.g. a field this client doesn't know); any other
    /// error means the connection is gone.
    pub fn set_activity(&mut self, activity: Option<Value>) -> Result<(), SetError> {
        let nonce = uuid::Uuid::new_v4().to_string();
        let msg = json!({"cmd": "SET_ACTIVITY", "args": {"pid": std::process::id(), "activity": activity}, "nonce": nonce});
        self.send(OP_FRAME, &msg).map_err(SetError::Io)?;
        // The reply carries our nonce; skip anything else Discord sends.
        for _ in 0..8 {
            let (op, v) = self.recv().map_err(SetError::Io)?;
            if op == OP_CLOSE {
                self.stream = None;
                return Err(SetError::Io(format!("Discord closed the connection: {v}")));
            }
            if v["nonce"] != nonce.as_str() {
                continue;
            }
            if v["evt"] == "ERROR" {
                return Err(SetError::Rejected(v["data"]["message"].as_str().unwrap_or("unknown error").to_string()));
            }
            return Ok(());
        }
        Err(SetError::Io("no reply to SET_ACTIVITY".into()))
    }

    pub fn close(&mut self) {
        if self.stream.is_some() {
            let _ = self.send(OP_CLOSE, &json!({}));
        }
        self.stream = None;
    }
}

#[cfg(test)]
mod tests {
    /// Sends a real card through whatever Discord client is running (official,
    /// Serein...), then clears it: LUMI_RPC_LIVE_CLIENT_ID=<app id> cargo test
    /// -p lumisound-rpc live_client_takes_a_card -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_client_takes_a_card() {
        let Ok(id) = std::env::var("LUMI_RPC_LIVE_CLIENT_ID") else { return };
        let mut ipc = super::Ipc::new(&id);
        ipc.connect().expect("a Discord client is running");
        let title = crate::fit_text(&"夜に駆ける".repeat(20));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        let card = serde_json::json!({"type": 2, "details": title, "state": "by YOASOBI",
            "timestamps": {"start": now, "end": now + 240_000},
            "assets": {"large_image": "lumisound", "large_text": crate::fit_text("Rust engine · test card")},
            "buttons": [{"label": "Listen", "url": "https://example.com"}], "status_display_type": 2});
        ipc.set_activity(Some(card)).expect("the card is taken");
        std::thread::sleep(std::time::Duration::from_secs(3));
        ipc.set_activity(None).expect("the card is cleared");
        ipc.close();
    }
}
