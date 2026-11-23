#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod archive;
mod batch;
mod cache;
mod cli;
mod codec;
mod config;
mod convert;
mod edit;
mod encode;
mod external;
mod folder;
mod guard;
mod instance;
mod jobs;
mod keymap;
mod loader;
mod lossless;
mod meta;
mod origin;
mod picture;
mod platform;
mod sheet;
mod source;
mod ui;
mod view;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use winit::event_loop::EventLoop;

/// 配置里开了单实例：先试着把文件交给已经开着的 pikna（或者登记成“那一个”）。
fn claim_instance(settings: &config::Settings, file: Option<&Path>) -> Option<instance::Claim> {
    if !settings.config.single_instance {
        return None;
    }
    settings
        .instance_path()
        .map(|lock| instance::claim(lock, file))
}

fn main() {
    guard::install_hook();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // `pikna convert …` 之类的命令行用法：做完事就退出，不开窗口
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let path = args.first().map(PathBuf::from);
    let settings = config::Settings::load();
    // 文件交出去了就不用开窗口了
    let single = match claim_instance(&settings, path.as_deref()) {
        Some(instance::Claim::HandedOver) => return,
        Some(instance::Claim::Primary(single)) => single,
        None => None,
    };
    let event_loop = match EventLoop::<app::UserEvent>::with_user_event().build() {
        Ok(el) => el,
        Err(e) => {
            eprintln!("pikna: 无法创建事件循环: {e}");
            return;
        }
    };
    let proxy = event_loop.create_proxy();
    // 窗口还在、事件循环没停，才算收下别的进程交来的文件
    let registration = single.and_then(|single| {
        let proxy = proxy.clone();
        single.serve(move |file| proxy.send_event(app::UserEvent::Open(file)).is_ok())
    });
    let mut app = app::App::new(path, proxy, settings);
    // 事件循环里没被兜住的 panic 是界面代码自己的缺陷：先让用户看到原因再退出，
    // 别让窗口无声无息地消失
    let outcome = guard::run("运行", || event_loop.run_app(&mut app));
    // 退出前先撤掉登记：下面收拾后台作业可能要几秒，这期间新开的进程该自己开窗口，
    // 而不是把文件交给一个正在走的实例
    drop(registration);
    // 先收拾：窗口关掉，后台还在写的文件写完
    drop(app);
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(e)) => eprintln!("pikna: {e}"),
        Err(why) => {
            platform::report_crash(&format!("pikna 遇到了内部错误，需要退出。\n\n{why}"));
            std::process::exit(101);
        }
    }
}
