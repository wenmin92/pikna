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
