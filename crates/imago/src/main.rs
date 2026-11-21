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
mod guard;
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
    guard::install_hook();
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
    // 事件循环里没被兜住的 panic 是界面代码自己的缺陷：先让用户看到原因再退出，
    // 别让窗口无声无息地消失
    let outcome = guard::run("运行", || event_loop.run_app(&mut app));
    // 先收拾：窗口关掉，后台还在写的文件写完
    drop(app);
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(e)) => eprintln!("imago: {e}"),
        Err(why) => {
            platform::report_crash(&format!("imago 遇到了内部错误，需要退出。\n\n{why}"));
            std::process::exit(101);
        }
    }
}
