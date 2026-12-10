use serde_json::{json, Value};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicU64, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
};

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

static NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

pub struct DiscordIpc {
    client_id: String,
    handle: Option<HANDLE>,
    pub username: String,
}

impl DiscordIpc {
    pub fn new(client_id: String) -> Self {
        Self {
            client_id,
            handle: None,
            username: String::new(),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.handle.is_some()
    }

    pub fn connect(&mut self) -> Result<String, String> {
        self.disconnect();
        if self.client_id.len() < 17 || !self.client_id.chars().all(|c| c.is_ascii_digit()) {
            return Err("Invalid Discord Client ID".to_string());
        }

        let mut last_err = String::from("Discord desktop app not running");
        for i in 0..10 {
            let pipe_name = format!(r"\\.\pipe\discord-ipc-{i}");
            let wide: Vec<u16> = OsStr::new(&pipe_name)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();

            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    HANDLE::default(),
                )
            };

            let Ok(h) = handle else {
                continue;
            };
            if h == INVALID_HANDLE_VALUE {
                continue;
            }

            self.handle = Some(h);
            let handshake = json!({
                "v": 1,
                "client_id": self.client_id
            });
            if let Err(e) = self.write_frame(OP_HANDSHAKE, &handshake) {
                last_err = e;
                self.disconnect();
                continue;
            }

            match self.read_frame() {
                Ok((OP_FRAME, val)) => {
                    if val.get("evt").and_then(|v| v.as_str()) == Some("READY") {
                        let user = val
                            .pointer("/data/user/username")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Discord")
                            .to_string();
                        self.username = user.clone();
                        return Ok(user);
                    }
                    last_err = format!("Unexpected handshake response: {val}");
                    self.disconnect();
                }
                Ok((OP_CLOSE, val)) => {
                    let msg = val
                        .get("message")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Closed by Discord")
                        .to_string();
                    self.disconnect();
                    return Err(msg);
                }
                Ok(_) => {
                    self.disconnect();
                }
                Err(e) => {
                    last_err = e;
                    self.disconnect();
                }
            }
        }

        Err(last_err)
    }

    pub fn set_activity(&mut self, activity: Option<Value>) -> Result<(), String> {
        let nonce = format!(
            "utau-{}-{}",
            std::process::id(),
            NONCE_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": {
                "pid": std::process::id(),
                "activity": activity
            },
            "nonce": nonce
        });

        self.write_frame(OP_FRAME, &payload)?;

        // Read response frame (handle any PING along the way)
        for _ in 0..4 {
            let (op, val) = self.read_frame()?;
            match op {
                OP_PING => {
                    let _ = self.write_frame(OP_PONG, &val);
                }
                OP_CLOSE => {
                    self.disconnect();
                    return Err("Discord closed IPC connection".to_string());
                }
                OP_FRAME => {
                    if val.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
                        let msg = val
                            .pointer("/data/message")
                            .and_then(|v| v.as_str())
                            .unwrap_or("RPC error");
                        return Err(msg.to_string());
                    }
                    if val.get("nonce").and_then(|v| v.as_str()) == Some(nonce.as_str()) {
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn clear_activity(&mut self) {
        if self.is_connected() {
            let _ = self.set_activity(None);
        }
    }

    pub fn disconnect(&mut self) {
        if let Some(h) = self.handle.take() {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }

    fn write_frame(&mut self, op: u32, payload: &Value) -> Result<(), String> {
        let h = self.handle.ok_or_else(|| "Not connected".to_string())?;
        let body = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(&body);

        let mut written_total = 0usize;
        while written_total < frame.len() {
            let mut written = 0u32;
            let res = unsafe {
                WriteFile(h, Some(&frame[written_total..]), Some(&mut written), None)
            };
            if let Err(e) = res {
                self.disconnect();
                return Err(format!("WriteFile failed: {e}"));
            }
            if written == 0 {
                self.disconnect();
                return Err("Pipe closed on write".to_string());
            }
            written_total += written as usize;
        }
        Ok(())
    }

    fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), String> {
        let h = self.handle.ok_or_else(|| "Not connected".to_string())?;
        let mut read_total = 0usize;
        while read_total < buf.len() {
            let mut n = 0u32;
            let res = unsafe {
                ReadFile(h, Some(&mut buf[read_total..]), Some(&mut n), None)
            };
            if let Err(e) = res {
                self.disconnect();
                return Err(format!("ReadFile failed: {e}"));
            }
            if n == 0 {
                self.disconnect();
                return Err("Pipe closed on read".to_string());
            }
            read_total += n as usize;
        }
        Ok(())
    }

    fn read_frame(&mut self) -> Result<(u32, Value), String> {
        let mut header = [0u8; 8];
        self.read_exact(&mut header)?;
        let op = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if len > 2 * 1024 * 1024 {
            self.disconnect();
            return Err("Invalid IPC frame length".to_string());
        }
        let mut body = vec![0u8; len];
        self.read_exact(&mut body)?;
        let val: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        Ok((op, val))
    }
}

impl Drop for DiscordIpc {
    fn drop(&mut self) {
        self.disconnect();
    }
}
