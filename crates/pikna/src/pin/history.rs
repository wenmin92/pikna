//! Closed-pin history ring buffer persisted in `<config_dir>/closed-pins.bin`.
//!
//! Closing a pin (`Esc`, double-click, `Ctrl+W`, menu Close) pushes its full clean bitmap
//! plus live `AnnotationScene` here so `Restore` (`Ctrl+Shift+F3` / `pikna pin --restore`)
//! brings it back with every annotation still editable. Destroying (`Shift+Esc`) skips history.

use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use super::{wire, Options, Pin};
use crate::config::Paths;

const FILE_NAME: &str = "closed-pins.bin";
const MAX_CLOSED: usize = 8;
const MAX_HISTORY_BYTES: usize = 64 * 1024 * 1024;

fn history_path() -> Option<PathBuf> {
    Paths::locate().and_then(|p| p.config.parent().map(|d| d.join(FILE_NAME)))
}

fn pin_est_bytes(pin: &Pin) -> usize {
    pin.bitmap
        .w
        .saturating_mul(pin.bitmap.h)
        .saturating_mul(4)
        .saturating_add(4096)
}

fn read_all_at(path: &std::path::Path) -> Vec<Pin> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    if bytes.len() > MAX_HISTORY_BYTES + 1024 * 1024 {
        return Vec::new();
    }
    let mut cur = Cursor::new(bytes.as_slice());
    match wire::read(&mut cur) {
        Ok((pins, _)) => pins,
        Err(_) => Vec::new(),
    }
}

fn write_all_at(path: &std::path::Path, pins: &[Pin]) -> Result<(), String> {
    if pins.is_empty() {
        let _ = fs::remove_file(path);
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut buf = Vec::new();
    wire::write(&mut buf, pins, Options::default()).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, &buf).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Push a closed pin onto the persistent history ring (evicting oldest entries when over budget).
pub fn push(pin: Pin) {
    let Some(path) = history_path() else {
        return;
    };
    let mut list = read_all_at(&path);
    push_in_list(&mut list, pin);
    let _ = write_all_at(&path, &list);
}

fn push_in_list(list: &mut Vec<Pin>, pin: Pin) {
    if pin.check().is_err() {
        return;
    }
    list.push(pin);
    while list.len() > MAX_CLOSED {
        list.remove(0);
    }
    while list.len() > 1 {
        let total: usize = list.iter().map(pin_est_bytes).sum();
        if total <= MAX_HISTORY_BYTES {
            break;
        }
        list.remove(0);
    }
}

/// Pop the most recently closed pin (if any) from persistent history.
pub fn pop_latest() -> Option<Pin> {
    let path = history_path()?;
    let mut list = read_all_at(&path);
    let popped = list.pop()?;
    let _ = write_all_at(&path, &list);
    Some(popped)
}

#[cfg(test)]
pub(super) fn roundtrip_in_dir(dir: &std::path::Path, pins: Vec<Pin>) -> Vec<Pin> {
    let path = dir.join(FILE_NAME);
    let mut list = Vec::new();
    for p in pins {
        push_in_list(&mut list, p);
    }
    write_all_at(&path, &list).expect("write closed-pins");
    let mut out = Vec::new();
    let mut loaded = read_all_at(&path);
    while let Some(p) = loaded.pop() {
        out.push(p);
    }
    out
}
