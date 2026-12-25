#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod a11y;
// 会话核心先入库、暂未接线:看图窗口与贴图换用它的提交一到,这个豁免就删掉。
#[allow(dead_code, unused_imports)]
mod annotate;
mod app;
mod archive;
mod batch;
mod cache;
mod cancel;
mod cli;
mod codec;
mod compare;
mod config;
mod convert;
#[cfg(test)]
mod docs_tests;
mod edit;
mod encode;
mod external;
mod folder;
mod frames;
#[cfg(test)]
mod fuzz;
mod guard;
mod guide;
mod i18n;
mod instance;
mod jobs;
mod keymap;
mod loader;
mod lossless;
mod memory;
mod meta;
mod ocr;
mod origin;
mod pick;
mod picture;
mod pin;
mod platform;
mod rename;
mod sheet;
mod sideby;
mod source;
mod startup;
mod thumbs;
mod touch;
mod ui;
mod update;
mod view;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use winit::event_loop::EventLoop;

use crate::i18n::{tr, tr_fmt};

/// 配置里开了单实例：先试着把文件（与起始参数）交给已经开着的 pikna（或者登记成“那一个”）。
/// 要新窗口（`--new-window`）时不走这一步：自己开窗口，也不抢着登记成“那一个”。
fn claim_instance(
    settings: &config::Settings,
    file: Option<&Path>,
    start: startup::Start,
) -> Option<instance::Claim> {
    if !settings.config.single_instance || start.new_window {
        return None;
    }
    settings
        .instance_path()
        .map(|lock| instance::claim(lock, file, start))
}

/// 窗口系统的客户端库是运行时才加载的：键盘用的 libxkbcommon（X11 桌面还要 libxkbcommon-x11），
/// 缺了它们窗口系统的封装会 panic；X11 自己的几个库（libX11 等）缺了，则是创建事件循环时返回错误
/// （winit 的原话是“Failed to load one of xlib's shared libraries”）。原因照实说出来，再指明该装哪个包。
fn missing_library_hint(why: &str) -> &'static str {
    if why.contains("libxkbcommon") {
        tr("\n\n缺少键盘库 libxkbcommon。Debian / Ubuntu 请安装 libxkbcommon0 与 libxkbcommon-x11-0\
         （X11 桌面要用后者），Fedora 与 Arch 请安装 libxkbcommon 与 libxkbcommon-x11。")
    } else if why.contains("xlib's shared libraries") {
        tr("\n\n缺少 X11 的库。Debian / Ubuntu 请安装 libx11-6、libx11-xcb1、libxcursor1、libxi6 与 libxrandr2，\
         Fedora 与 RHEL 一族请安装 libX11、libX11-xcb、libXcursor、libXi 与 libXrandr，Arch 请安装 libx11、libxcursor、libxi 与 libxrandr。")
    } else {
        ""
    }
}

/// 旧版 macOS 从访达启动应用时会多塞一个 `-psn_0_12345` 的参数（进程序列号），不是用户给的。
fn is_process_serial(arg: &OsStr) -> bool {
    arg.to_str().is_some_and(|arg| arg.starts_with("-psn_"))
}

fn main() -> ExitCode {
    guard::install_hook();
    i18n::init();
    let args: Vec<OsString> = std::env::args_os()
        .skip(1)
        .filter(|arg| !(cfg!(target_os = "macos") && is_process_serial(arg)))
        .collect();
    // 被主进程拉起来替它渲染 SVG 之类有风险的文件：做完就退出，不碰配置、不开窗口
    if let Some(code) = codec::serve_isolated(&args) {
        std::process::exit(code);
    }
    // 被拉起来贴图：窗口开着就一直在，最后一张关掉才退出
    if let Some(code) = pin::serve(&args) {
        std::process::exit(code);
    }
    // Normal startup reads the configured language before any user-facing command-line text;
    // helper processes above do not read configuration and inherit the parent's language instead.
    config::configure_language();
    // `pikna convert …` 之类的命令行用法：做完事就退出，不开窗口
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    // 看图的起始参数（--fullscreen 之类）；剩下的是要打开的路径，只看第一个
    let (start, paths) = match startup::split(&args) {
        Ok(split) => split,
        Err(why) => {
            platform::attach_console();
            eprintln!("pikna: {why}");
            return ExitCode::from(2);
        }
    };
    let path = paths.first().map(PathBuf::from);
    let settings = config::Settings::load();
    // 文件交出去了就不用开窗口了
    let single = match claim_instance(&settings, path.as_deref(), start) {
        Some(instance::Claim::HandedOver) => return ExitCode::SUCCESS,
        Some(instance::Claim::Primary(single)) => single,
        None => None,
    };
    // 缺窗口系统的库时 build 是 panic 而不是返回错误：兜住，让用户看到缺什么，别吐一串 panic 信息。
    // 失败时用返回而不是 `exit`：登记单实例的文件要靠析构撤掉
    let event_loop = match guard::run(tr("连接窗口系统"), || {
        EventLoop::<app::UserEvent>::with_user_event().build()
    }) {
        Ok(Ok(el)) => el,
        Ok(Err(e)) => {
            eprintln!("{}", tr_fmt!("pikna: 无法创建事件循环: {e}", e = e));
            // 缺的是库的话，说出该装哪个包（没缺就没有这一行）
            let hint = missing_library_hint(&e.to_string());
            if !hint.is_empty() {
                eprintln!("{}", hint.trim());
            }
            return ExitCode::FAILURE;
        }
        Err(why) => {
            platform::report_crash(&tr_fmt!(
                "无法连接窗口系统。\n\n{why}{hint}",
                why = why,
                hint = missing_library_hint(&why)
            ));
            return ExitCode::FAILURE;
        }
    };
    let proxy = event_loop.create_proxy();
    // macOS：访达的“打开方式”与拖到 Dock 图标上的文件不走命令行而是事件，得在 run_app 之前接上
    #[cfg(target_os = "macos")]
    {
        let proxy = proxy.clone();
        if let Err(why) = platform::openfiles::watch(move |file| {
            proxy
                .send_event(app::UserEvent::Open(Some(file), startup::Start::default()))
                .is_ok()
        }) {
            eprintln!(
                "{}",
                tr_fmt!(
                    "pikna: 接不上访达交来的文件，“打开方式”与拖到 Dock 图标上会打不开：{why}",
                    why = why
                )
            );
        }
    }
    // 窗口还在、事件循环没停，才算收下别的进程交来的文件
    let registration = single.and_then(|single| {
        let proxy = proxy.clone();
        single.serve(move |file, start| proxy.send_event(app::UserEvent::Open(file, start)).is_ok())
    });
    let mut app = app::App::new(path, start, proxy, settings);
    // 事件循环里没被兜住的 panic 是界面代码自己的缺陷：先让用户看到原因再退出，
    // 别让窗口无声无息地消失
    let outcome = guard::run(tr("运行"), || event_loop.run_app(&mut app));
    // 退出前先撤掉登记：下面收拾后台作业可能要几秒，这期间新开的进程该自己开窗口，
    // 而不是把文件交给一个正在走的实例
    drop(registration);
    // 先收拾：窗口关掉，后台还在写的文件写完
    drop(app);
    match outcome {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            eprintln!("pikna: {e}");
            ExitCode::FAILURE
        }
        Err(why) => {
            platform::report_crash(&tr_fmt!(
                "pikna 遇到了内部错误，需要退出。\n\n{why}{hint}",
                why = why,
                hint = missing_library_hint(&why)
            ));
            ExitCode::from(101)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::{is_process_serial, missing_library_hint};
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};

    #[test]
    fn the_finders_process_serial_is_told_from_real_arguments() {
        assert!(is_process_serial(OsStr::new("-psn_0_12345")));
        for real in ["-psn", "psn_0_1", "照片.jpg", "--help", "convert", "-p"] {
            assert!(!is_process_serial(OsStr::new(real)), "{real}");
        }
    }

    #[test]
    fn a_missing_keyboard_library_names_the_packages_to_install() {
        // winit 找不到键盘库时 panic 的原文（X11 与 Wayland 各一种）
        for why in [
            "连接窗口系统过程中程序内部出错：Library libxkbcommon-x11.so could not be loaded.（xkbcommon-dl-0.4.2/src/x11.rs:59:28）",
            "连接窗口系统过程中程序内部出错：Library libxkbcommon.so could not be loaded.",
        ] {
            let hint = missing_library_hint(why);
            assert!(
                hint.contains("libxkbcommon-x11-0") && hint.contains("Fedora"),
                "{why}"
            );
        }
    }

    #[test]
    fn missing_x11_libraries_name_the_packages_to_install() {
        // winit 在 X11 的库加载不上、又没有 Wayland 可退时，创建事件循环返回的错误（按它的 Display 文字）
        for why in [
            "Failed to load one of xlib's shared libraries",
            "os error at /winit/src/lib.rs:1:1: Failed to load one of xlib's shared libraries",
        ] {
            let hint = missing_library_hint(why);
            assert!(
                hint.contains("libx11-6")
                    && hint.contains("libXrandr")
                    && hint.contains("libxrandr"),
                "{why}"
            );
            assert!(
                !hint.contains("libxkbcommon"),
                "{why}：说的该是 X11，不是键盘库"
            );
        }
    }

    #[test]
    fn other_failures_get_no_hint() {
        assert_eq!(missing_library_hint("解码过程中程序内部出错：索引越界"), "");
        assert_eq!(missing_library_hint(""), "");
        // 别的创建事件循环的失败（比如连不上 X 服务器）也不该被说成缺库
        assert_eq!(
            missing_library_hint("X11 connection error: cannot open display"),
            ""
        );
    }

    #[test]
    fn the_hint_about_a_missing_library_is_given_in_english_when_asked_to() {
        with_lang(Lang::En, || {
            let hint = missing_library_hint(
                "Connecting to the window system failed because of an internal error: \
                 Library libxkbcommon.so could not be loaded.",
            );
            assert!(hint.starts_with("\n\nThe keyboard library libxkbcommon is missing."));
            assert!(
                hint.contains("libxkbcommon-x11-0") && hint.contains("Fedora"),
                "{hint}"
            );
            assert!(!has_cjk(hint), "{hint}");
            assert_eq!(
                missing_library_hint("Decode failed: index out of bounds"),
                ""
            );
            let hint = missing_library_hint("Failed to load one of xlib's shared libraries");
            assert!(
                hint.starts_with("\n\nThe X11 libraries are missing."),
                "{hint}"
            );
            assert!(hint.contains("Fedora") && !has_cjk(hint), "{hint}");
        });
    }
}
