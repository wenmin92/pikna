//! `open_probe` 的测试：真的在临时目录里摆文件——它要分辨的正是磁盘上的真实情况。

use std::fs;
use std::path::PathBuf;

use super::{open_probe, OpenError};
use crate::folder::Order;

/// 临时目录，离开作用域即删除。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pikna-open-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn add(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 极小但完整的 PNG（1×1）。
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 98, 0, 1, 0, 0, 5, 0, 1, 13, 10,
    45, 180, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[test]
fn a_path_that_is_not_there_is_gone() {
    let dir = TempDir::new("gone");
    let missing = dir.0.join("no-such-file.jpg");
    assert!(matches!(
        open_probe(&missing, Order::default()),
        Err(OpenError::Gone)
    ));
    // 连母文件夹都没有的路径也是
    let deeper = dir.0.join("no-such-dir").join("x.jpg");
    assert!(matches!(
        open_probe(&deeper, Order::default()),
        Err(OpenError::Gone)
    ));
}

#[test]
fn an_image_file_opens_into_its_folders_list() {
    let dir = TempDir::new("image");
    let pic = dir.add("a.png", PNG);
    dir.add("b.png", PNG);
    let list = open_probe(&pic, Order::default()).unwrap();
    assert_eq!(list.len(), 2);
}

#[test]
fn a_folder_with_pictures_opens() {
    let dir = TempDir::new("folder");
    dir.add("a.png", PNG);
    let list = open_probe(&dir.0, Order::default()).unwrap();
    assert_eq!(list.len(), 1);
}

#[test]
fn an_empty_folder_is_a_failure_not_gone() {
    let dir = TempDir::new("empty");
    // 文件夹在、但里面没有可看的：不是“不存在”，不该归进 Gone（最近打开的条目不该因此摘掉）
    match open_probe(&dir.0, Order::default()) {
        Err(OpenError::Failed(why)) => assert!(!why.is_empty()),
        other => panic!("空文件夹该是 Failed，实得 {}", kind(&other)),
    }
}

#[test]
fn a_broken_archive_is_a_failure_not_gone() {
    let dir = TempDir::new("broken");
    let zip = dir.add("broken.zip", b"not a zip at all");
    match open_probe(&zip, Order::default()) {
        Err(OpenError::Failed(_)) => {}
        other => panic!("坏压缩包该是 Failed，实得 {}", kind(&other)),
    }
}

fn kind(result: &Result<crate::folder::FileList, OpenError>) -> &'static str {
    match result {
        Ok(_) => "Ok",
        Err(OpenError::Gone) => "Gone",
        Err(OpenError::Failed(_)) => "Failed",
    }
}

use super::gone;

/// "The file is really not there" is the only verdict that may trim a recent-files
/// entry. Windows ERROR_FILE_NOT_FOUND (2) and ERROR_PATH_NOT_FOUND (3) are positive
/// answers — the disk or the server answered, the file is not there. (Raw codes are
/// platform-specific, so this is the Windows half; unix is covered below.)
#[cfg(windows)]
#[test]
fn plain_not_found_errors_are_gone() {
    use std::io::Error;
    assert!(gone(&Error::from_raw_os_error(2)));
    assert!(gone(&Error::from_raw_os_error(3)));
}

/// Windows answers ERROR_BAD_NETPATH (53) when a network server cannot be reached
/// at all — after the full SMB timeout. It is a network-level failure, not proof
/// that the file is gone; yet Rust maps it to `ErrorKind::NotFound`, so a kind-based
/// check trims entries that are only temporarily unreachable (Issue #63). It must
/// not count as gone.
#[cfg(windows)]
#[test]
fn network_unreachable_is_not_gone_on_windows() {
    use std::io::{Error, ErrorKind};
    let bad_netpath = Error::from_raw_os_error(53);
    assert_eq!(
        bad_netpath.kind(),
        ErrorKind::NotFound,
        "premise: std files ERROR_BAD_NETPATH under NotFound — why kind cannot decide"
    );
    assert!(!gone(&bad_netpath));
    // network unreachable (1231) and semaphore timeout (121) are the same kind of thing
    assert!(!gone(&Error::from_raw_os_error(1231)));
    assert!(!gone(&Error::from_raw_os_error(121)));
}

/// On unix the kind itself is already the right answer: ENOENT means the file is
/// really not there; unreachable network filesystems fail with EIO/ETIMEDOUT-like
/// errors that never map to `NotFound`.
#[cfg(unix)]
#[test]
fn io_errors_that_are_not_enoent_are_not_gone_on_unix() {
    use std::io::Error;
    assert!(!gone(&Error::from_raw_os_error(5))); // EIO
    assert!(!gone(&Error::from_raw_os_error(110))); // ETIMEDOUT
    assert!(gone(&Error::from_raw_os_error(2))); // ENOENT
}

/// Errors without an OS code (constructed in-process) carry no positive answer
/// either; on Windows the raw-code check leaves them out of "gone".
/// (`fs::metadata` never produces these; the case is documented intent, and unix
/// classifies purely by kind, so this is Windows-specific.)
#[cfg(windows)]
#[test]
fn synthetic_errors_are_not_gone() {
    use std::io::{Error, ErrorKind};
    assert!(!gone(&Error::new(ErrorKind::NotFound, "made up")));
}
