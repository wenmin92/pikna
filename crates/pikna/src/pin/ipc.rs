//! Loopback TCP IPC server/client for the running `pikna __pin` host process.
//!
//! Allows opening new pins inside the existing host, toggling hide/show of all live
//! pins without losing their non-destructive annotation scenes, and restoring closed pins.

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{wire, Options, Pin};
use crate::config::Paths;

const LOCK_NAME: &str = "pin-host.lock";
const GREETING: &str = "pikna-pin-ipc 1";
const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
const IO_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_CMD_BYTES: u64 = 128 * 1024 * 1024;

/// Commands delivered from the viewer or CLI to the running `pikna __pin` host.
#[derive(Debug)]
pub enum IpcCmd {
    Open(Vec<Pin>, Options),
    ToggleHide,
    RestoreClosed,
}

/// Active IPC registration owned by the `pikna __pin` event loop; removed on drop.
pub struct Registration {
    path: PathBuf,
    token: String,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let ours = read_lock(&self.path)
            .is_some_and(|t| parse_lock(&t).is_some_and(|(_, tok)| tok == self.token));
        if ours {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn lock_path() -> Option<PathBuf> {
    Paths::locate().and_then(|p| p.config.parent().map(|d| d.join(LOCK_NAME)))
}

/// Start listening for IPC commands on loopback and publish `<config_dir>/pin-host.lock`.
pub fn serve(deliver: impl Fn(IpcCmd) -> bool + Send + 'static) -> Option<Registration> {
    let path = lock_path()?;
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = new_token();
    let content = format!("{port} {token}\n");
    write_lock(&path, &content).ok()?;
    let tok_clone = token.clone();
    thread::Builder::new()
        .name("pikna-pin-ipc".into())
        .spawn(move || accept_loop(&listener, &tok_clone, &deliver))
        .ok()?;
    Some(Registration { path, token })
}

/// Try to send `pins` to an already-running `pikna __pin` host.
/// Returns `true` if delivered, `false` if no live host answered.
pub fn try_open(pins: &[Pin], options: Options) -> bool {
    let mut payload = Vec::new();
    if wire::write(&mut payload, pins, options).is_err() {
        return false;
    }
    send_raw("open", &payload)
}

/// Ask the running `pikna __pin` host to toggle hide/show of all live pins.
pub fn try_toggle_hide() -> bool {
    send_raw("toggle", &[])
}

/// Ask the running `pikna __pin` host to restore the most recently closed pin.
pub fn try_restore_closed() -> bool {
    send_raw("restore", &[])
}

fn send_raw(cmd: &str, payload: &[u8]) -> bool {
    let Some(path) = lock_path() else {
        return false;
    };
    let Some(text) = read_lock(&path) else {
        return false;
    };
    let Some((port, token)) = parse_lock(&text) else {
        return false;
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let header = format!("{GREETING} {token}\n{cmd}\n");
    if stream.write_all(header.as_bytes()).is_err() {
        return false;
    }
    if cmd == "open"
        && (stream
            .write_all(&(payload.len() as u64).to_le_bytes())
            .is_err()
            || stream.write_all(payload).is_err())
    {
        return false;
    }
    let _ = stream.flush();
    let mut reply = String::new();
    BufReader::new(&stream).read_line(&mut reply).is_ok() && reply.trim_end() == "ok"
}

fn accept_loop(listener: &TcpListener, token: &str, deliver: &dyn Fn(IpcCmd) -> bool) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => handle_conn(&stream, token, deliver),
            Err(_) => thread::sleep(Duration::from_millis(80)),
        }
    }
}

fn handle_conn(stream: &TcpStream, token: &str, deliver: &dyn Fn(IpcCmd) -> bool) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let mut reader = BufReader::new(stream.take(MAX_CMD_BYTES));
    let mut head = String::new();
    if reader.read_line(&mut head).is_err() {
        return;
    }
    let Some(tok) = head
        .trim_end()
        .strip_prefix(GREETING)
        .and_then(|s| s.strip_prefix(' '))
    else {
        return;
    };
    if tok != token {
        return;
    }
    let mut cmd_line = String::new();
    if reader.read_line(&mut cmd_line).is_err() {
        return;
    }
    let cmd = match cmd_line.trim_end() {
        "toggle" => IpcCmd::ToggleHide,
        "restore" => IpcCmd::RestoreClosed,
        "open" => {
            let mut len_b = [0u8; 8];
            if reader.read_exact(&mut len_b).is_err() {
                return;
            }
            let len = u64::from_le_bytes(len_b) as usize;
            if len == 0 || len > MAX_CMD_BYTES as usize {
                return;
            }
            let mut payload = vec![0u8; len];
            if reader.read_exact(&mut payload).is_err() {
                return;
            }
            let Ok((pins, options)) = wire::read(&mut payload.as_slice()) else {
                return;
            };
            IpcCmd::Open(pins, options)
        }
        _ => return,
    };
    if deliver(cmd) {
        let mut out = stream;
        let _ = out.write_all(b"ok\n");
    }
}

fn read_lock(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn parse_lock(text: &str) -> Option<(u16, String)> {
    let mut parts = text.split_whitespace();
    let port: u16 = parts.next()?.parse().ok()?;
    let token = parts.next()?.to_string();
    if token.len() < 8 {
        return None;
    }
    Some((port, token))
}

#[cfg(unix)]
fn write_lock(path: &Path, text: &str) -> io::Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(text.as_bytes())
}

#[cfg(not(unix))]
fn write_lock(path: &Path, text: &str) -> io::Result<()> {
    fs::write(path, text)
}

fn new_token() -> String {
    let mut h = RandomState::new().build_hasher();
    h.write_u128(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    );
    let a = h.finish();
    let mut h2 = RandomState::new().build_hasher();
    h2.write_u32(std::process::id());
    let b = h2.finish();
    format!("{a:016x}{b:016x}")
}
