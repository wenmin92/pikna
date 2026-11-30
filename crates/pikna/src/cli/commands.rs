//! 哪些第一个参数是命令行用法（而不是要打开的文件）。
//!
//! 这个文件不依赖别的任何东西：`pikna.exe` 用它决定“做完事就退出”还是“开窗口”，
//! Windows 的控制台入口 `pikna.com`（crates/pikna-com）用 `#[path]` 把同一个文件引进去，
//! 决定“等它做完，沿用它的退出码”还是“开了窗口就走”。两边认的命令不会各说各话。
//! 新增命令：这里加一项，`cli::parse` 里加一支（`cli/tests.rs` 里有测试对着这两处）。

/// 命令行用法的第一个参数：认得它就不开窗口，做完事退出。
pub const COMMANDS: [&str; 15] = [
    "convert",
    "ocr",
    "frames",
    "pin",
    "rename",
    "keys",
    "config",
    "register",
    "unregister",
    "set-default",
    "help",
    "-h",
    "--help",
    "-V",
    "--version",
];

/// 这个第一个参数是不是命令行用法。
pub fn is_command(first: &str) -> bool {
    COMMANDS.contains(&first)
}
