#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod archive;
mod cache;
mod codec;
mod edit;
mod encode;
mod folder;
mod jobs;
mod loader;
mod picture;
mod platform;
mod source;
mod ui;
mod view;

use std::path::PathBuf;

use winit::event_loop::EventLoop;

fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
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
