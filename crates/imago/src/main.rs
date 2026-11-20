#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod archive;
mod batch;
mod cache;
mod cli;
mod codec;
mod convert;
mod edit;
mod encode;
mod folder;
mod jobs;
mod loader;
mod meta;
mod picture;
mod platform;
mod source;
mod ui;
mod view;

use std::ffi::OsString;
use std::path::PathBuf;

use winit::event_loop::EventLoop;

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // `imago convert …` 之类的命令行用法：做完事就退出，不开窗口
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let path = args.first().map(PathBuf::from);
    let event_loop = match EventLoop::<app::UserEvent>::with_user_event().build() {
        Ok(el) => el,
        Err(e) => {
            eprintln!("imago: 无法创建事件循环: {e}");
            return;
        }
    };
    let mut app = app::App::new(path, event_loop.create_proxy());
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("imago: {e}");
    }
}
