//! 平台相关的小功能：工作区、双击间隔、线程优先级、文件对话框与右键菜单。
//!
//! Windows 用原生的对话框与菜单。其他平台不绑定 GTK / AppKit：文件对话框借系统里现成的
//! zenity / kdialog / osascript（见 [`dialogs`]），右键菜单用窗口内自己画的（见 `ui::menu`）。

pub mod appicon;
pub mod assoc;
pub mod clipboard;
pub mod clock;
pub mod colorspace;
#[cfg(windows)]
pub mod com;
mod dialogs;
#[cfg(windows)]
mod folder;
pub mod opacity;
pub mod popup;
// macOS：访达交来的文件（见该模块）
#[cfg(target_os = "macos")]
pub mod openfiles;
pub mod printing;
pub mod properties;
#[cfg(any(not(windows), test))]
mod reveal;
pub mod runner;
pub mod theme;
pub mod trash;
pub mod wallpaper;

pub use dialogs::{run as external_dialog, Answer, Request};

use std::borrow::Cow;
use std::cell::Cell;
use std::ffi::{OsStr, OsString};
#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use winit::monitor::MonitorHandle;
#[cfg(windows)]
use winit::platform::windows::MonitorHandleExtWindows;

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE, HWND, INVALID_HANDLE_VALUE, POINT},
    Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    },
    Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
    System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE,
    },
    System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
    UI::{
        Controls::Dialogs::{
            GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
            OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
        Input::KeyboardAndMouse::GetDoubleClickTime,
        Shell::ShellExecuteW,
        WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetForegroundWindow,
            MessageBoxW, PostMessageW, SetForegroundWindow, TrackPopupMenuEx, HMENU, MB_ICONERROR,
            MB_OK, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL,
            TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL,
        },
    },
};

use crate::external;
#[cfg(any(windows, test))]
use crate::i18n::tr;
use crate::view::Rect;

const DEFAULT_AREA: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1280.0,
    h: 720.0,
};

/// 右键菜单的一项。
///
/// 默认所有平台都用窗口内自己画的菜单（见 `ui::menu`）；Windows 上设了 `PIKNA_MENU=native` 才交给原生菜单
/// （[`popup_menu`]），见 [`native_menu`]。
/// 标签里 `\t` 后面是右对齐的快捷键提示（两种菜单都是这个约定）；固定的文字借用，
/// 带着随配置变化的快捷键提示的标签是现拼的。
pub enum MenuEntry<'a> {
    Item {
        id: u32,
        label: Cow<'a, str>,
        checked: bool,
        enabled: bool,
    },
    Separator,
    /// 带子菜单的一项：点开后展开 `items`。
    Submenu {
        label: Cow<'a, str>,
        items: Vec<MenuEntry<'a>>,
    },
}

/// 窗口所在显示器的工作区（物理像素）；`monitor` 取自窗口自己（`Window::current_monitor`）。
///
/// 窗口已经摆在某块屏上时，翻页、缩放、开面板都得在这块屏上排布，不能被光标拉到另一块屏去
/// （用键盘操作时光标常停在别的屏上）。窗口说不出自己在哪块屏（`None`）时才看光标。
#[cfg(windows)]
pub fn work_area(monitor: Option<MonitorHandle>) -> Rect {
    let monitor = monitor.map_or_else(cursor_monitor, |m| m.hmonitor() as HMONITOR);
    // SAFETY: 传入的都是本函数内有效的局部结构体指针，MONITORINFO.cbSize 已按 API 要求设置；
    // 句柄若已失效，系统只会让调用失败，这里就退回默认区域。
    unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            let r = info.rcWork;
            return Rect {
                x: r.left as f64,
                y: r.top as f64,
                w: (r.right - r.left) as f64,
                h: (r.bottom - r.top) as f64,
            };
        }
    }
    DEFAULT_AREA
}

/// 光标所在的显示器。
#[cfg(windows)]
fn cursor_monitor() -> HMONITOR {
    let mut pt = POINT { x: 0, y: 0 };
    // SAFETY: 只写入局部变量 `pt`，两个调用都没有别的前置条件。
    unsafe {
        GetCursorPos(&mut pt);
        MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
    }
}

/// 非 Windows 暂以整块显示器近似（尚不扣除面板/Dock）。
#[cfg(not(windows))]
pub fn work_area(monitor: Option<MonitorHandle>) -> Rect {
    monitor
        .map(|m| {
            let (p, s) = (m.position(), m.size());
            Rect {
                x: p.x as f64,
                y: p.y as f64,
                w: s.width as f64,
                h: s.height as f64,
            }
        })
        .unwrap_or(DEFAULT_AREA)
}

/// 新窗口（还没有显示器可问）出现在哪块屏：Windows 上是光标所在的那块——用户多半刚在那里
/// 点开了文件；其他平台没有可靠的光标位置，取主显示器 `primary`。
pub fn new_window_area(primary: Option<MonitorHandle>) -> Rect {
    work_area(if cfg!(windows) { None } else { primary })
}

/// 系统双击判定间隔（毫秒）。
#[cfg(windows)]
pub fn double_click_ms() -> u64 {
    // SAFETY: 无参数、无副作用的查询。
    unsafe { GetDoubleClickTime() as u64 }
}

#[cfg(not(windows))]
pub fn double_click_ms() -> u64 {
    400
}

thread_local! {
    /// 当前线程是不是让着界面的线程（调低过优先级）。
    static GENTLE: Cell<bool> = const { Cell::new(false) };
}

/// 把当前线程调到低于普通的优先级（预读线程用，不和界面争 CPU）。
/// 其他平台暂不调整线程本身（需要 libc 的 nice，等 Linux/macOS 里程碑再做），但照样记下“让着界面”：
/// 这个线程拉起的子进程（见 `codec::isolated`）据此降一档优先级。
pub fn lower_thread_priority() {
    GENTLE.with(|g| g.set(true));
    #[cfg(windows)]
    // SAFETY: 只调整调用线程自己的优先级。
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// 当前线程是不是调低过优先级的线程。
#[cfg_attr(not(feature = "isolated"), allow(dead_code))]
pub fn is_gentle_thread() -> bool {
    GENTLE.with(Cell::get)
}

/// 命令行模式：发布版是图形界面程序，没有自己的控制台，借用启动它的那个终端来输出。
/// 输出已经被重定向（`> 文件`、管道）的那一路不动。调试版本来就是控制台程序，什么也不用做。
#[cfg(windows)]
pub fn attach_console() {
    // SAFETY: 都是 Win32 控制台的标准用法；CONOUT$ 的名字缓冲区以 0 结尾，调用期间有效，
    // 打开的句柄交给 SetStdHandle 之后由进程持有到退出。
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let current = GetStdHandle(which);
            if !current.is_null() && current != INVALID_HANDLE_VALUE {
                continue;
            }
            let console = CreateFileW(
                wide("CONOUT$").as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if console != INVALID_HANDLE_VALUE {
                SetStdHandle(which, console);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn attach_console() {}

/// 程序不得不退出时让用户看到原因：Windows 的发布版没有控制台，写 stderr 谁也看不见，弹个消息框；
/// 其他平台写到 stderr。
#[cfg(windows)]
pub fn report_crash(text: &str) {
    // SAFETY: 两个字符串都以 0 结尾，调用期间有效；没有父窗口，消息框自己跑一个模态循环。
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(text).as_ptr(),
            wide("pikna").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
pub fn report_crash(text: &str) {
    eprintln!("pikna: {text}");
}

#[cfg(windows)]
fn hwnd_of(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

/// 窗口在系统里的句柄，交给要“挂在这个窗口上”的系统提问用（Windows 的 HWND）；其他平台是 0。
pub fn native_handle(window: &Window) -> usize {
    #[cfg(windows)]
    {
        hwnd_of(window).map_or(0, |h| h as usize)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        0
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 文件对话框里的一组过滤：说明，加上扩展名（小写、不含点）。
/// 拥有自己的字符串，好随请求一起交给后台线程。
#[derive(Clone, Debug)]
pub struct FileFilter {
    pub label: String,
    pub exts: Vec<String>,
}

impl FileFilter {
    pub fn new(label: &str, exts: &[&str]) -> Self {
        Self {
            label: label.to_string(),
            exts: exts.iter().map(|e| e.to_string()).collect(),
        }
    }
}

/// 对话框要的过滤器串：“说明\0模式\0说明\0模式\0\0”。
/// `with_all` 为真时末尾附上“所有文件”（打开用；保存时不该让人存成任意类型）。
#[cfg(any(windows, test))]
fn filter_string(filters: &[FileFilter], with_all: bool) -> Vec<u16> {
    let mut out: Vec<u16> = Vec::new();
    let mut part = |text: &str| {
        out.extend(text.encode_utf16());
        out.push(0);
    };
    for f in filters {
        part(&f.label);
        part(
            &f.exts
                .iter()
                .map(|e| format!("*.{e}"))
                .collect::<Vec<_>>()
                .join(";"),
        );
    }
    if with_all {
        part(tr("所有文件"));
        part("*.*");
    }
    out.push(0);
    out
}

#[cfg(windows)]
fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 读出对话框文件名缓冲区里以 0 结尾的路径。
#[cfg(windows)]
fn path_from_buffer(buf: &[u16]) -> PathBuf {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    PathBuf::from(OsString::from_wide(&buf[..len]))
}

/// 系统“另存为”对话框：预填 `file_name`，从 `start_dir` 开始浏览，默认选中第 `filter` 组过滤，
/// 目标已存在时由系统询问是否覆盖。
#[cfg(windows)]
fn save_file_dialog(
    window: &Window,
    filters: &[FileFilter],
    file_name: &str,
    start_dir: Option<&Path>,
    filter: usize,
) -> Answer {
    let Some(owner) = hwnd_of(window) else {
        return Answer::Unavailable(tr("拿不到窗口句柄").to_string());
    };
    let filter_buf = filter_string(filters, false);
    let dir = start_dir.map(wide_path);
    // 用户没写扩展名时系统补的默认扩展名：取所选格式的主扩展名
    let def_ext = filters
        .get(filter)
        .and_then(|f| f.exts.first())
        .map(|e| wide(e));
    let mut file = vec![0u16; 32768];
    for (slot, unit) in file.iter_mut().zip(file_name.encode_utf16().take(259)) {
        *slot = unit;
    }
    // SAFETY: 全零的 OPENFILENAMEW 是合法初值；随后填入的指针都指向本函数内存活到调用结束的缓冲区。
    let ok = unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = filter_buf.as_ptr();
        ofn.nFilterIndex = filter as u32 + 1;
        if let Some(d) = &dir {
            ofn.lpstrInitialDir = d.as_ptr();
        }
        if let Some(e) = &def_ext {
            ofn.lpstrDefExt = e.as_ptr();
        }
        ofn.lpstrFile = file.as_mut_ptr();
        ofn.nMaxFile = file.len() as u32;
        ofn.Flags = OFN_EXPLORER
            | OFN_OVERWRITEPROMPT
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY;
        let ok = GetSaveFileNameW(&mut ofn);
        (ok != 0).then_some(ofn.nFilterIndex as usize)
    };
    match ok {
        None => Answer::Cancelled,
        Some(index) => Answer::Save {
            path: path_from_buffer(&file),
            filter: index.saturating_sub(1).min(filters.len().saturating_sub(1)),
        },
    }
}

/// 系统“打开文件”对话框；默认选中第一组过滤，从 `start_dir` 开始浏览，取消返回 `None`。
#[cfg(windows)]
fn open_file_dialog(
    window: &Window,
    filters: &[FileFilter],
    start_dir: Option<&Path>,
) -> Option<PathBuf> {
    let owner = hwnd_of(window)?;
    let filter = filter_string(filters, true);
    let dir = start_dir.map(wide_path);
    let mut file = vec![0u16; 32768];
    // SAFETY: 全零的 OPENFILENAMEW 是合法初值；随后填入的指针都指向本函数内存活到调用结束的缓冲区。
    let ok = unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = filter.as_ptr();
        if let Some(d) = &dir {
            ofn.lpstrInitialDir = d.as_ptr();
        }
        ofn.nFilterIndex = 1;
        ofn.lpstrFile = file.as_mut_ptr();
        ofn.nMaxFile = file.len() as u32;
        ofn.Flags = OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY;
        GetOpenFileNameW(&mut ofn)
    };
    if ok == 0 {
        return None;
    }
    Some(path_from_buffer(&file))
}

/// 系统“选择文件夹”对话框，从 `start` 开始浏览；取消返回 `None`。
#[cfg(windows)]
fn pick_folder(window: &Window, start: Option<&Path>) -> Option<PathBuf> {
    let owner = hwnd_of(window)?;
    folder::pick(windows::Win32::Foundation::HWND(owner), start)
}

/// 弹出原生文件对话框，等用户选完再返回答案。只有 Windows 有：对话框自带模态循环，
/// 同步弹出就行。其他平台返回 `None`，由调用方把请求交给 [`external_dialog`] 在后台线程里跑。
#[cfg(windows)]
pub fn native_dialog(window: &Window, request: &Request) -> Option<Answer> {
    let as_path = |picked: Option<PathBuf>| picked.map_or(Answer::Cancelled, Answer::Path);
    Some(match request {
        Request::Open { filters, current } => as_path(open_file_dialog(
            window,
            filters,
            current.as_deref().and_then(Path::parent),
        )),
        Request::Save {
            filters,
            name,
            start,
            selected,
        } => save_file_dialog(window, filters, name, start.as_deref(), *selected),
        Request::Folder { start } => as_path(pick_folder(window, start.as_deref())),
    })
}

#[cfg(not(windows))]
pub fn native_dialog(_window: &Window, _request: &Request) -> Option<Answer> {
    None
}

/// 主窗口在窗口系统里的编号，好让外部的对话框程序把自己挂在它上面（X11 的 window id）。
/// Wayland、Windows 与 macOS 没有这样的编号。
// X11 的窗口号是 `c_ulong`：64 位上本就是 u64，32 位上是 u32，所以转换对后者是必要的。
#[cfg(all(unix, not(target_os = "macos")))]
#[allow(clippy::unnecessary_cast)]
pub fn parent_window_id(window: &Window) -> Option<u64> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(h) => Some(h.window as u64),
        RawWindowHandle::Xcb(h) => Some(u64::from(h.window.get())),
        _ => None,
    }
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
pub fn parent_window_id(_window: &Window) -> Option<u64> {
    None
}

/// 窗口系统让不让程序自己把窗口置顶：Wayland 没有这样的协议（winit 也就什么都做不了），其余都行。
#[cfg(all(unix, not(target_os = "macos")))]
pub fn can_pin(window: &Window) -> bool {
    !matches!(
        window.window_handle().map(|h| h.as_raw()),
        Ok(RawWindowHandle::Wayland(_))
    )
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
pub fn can_pin(_window: &Window) -> bool {
    true
}

/// 把菜单项（含子菜单）追加到 `menu` 里。子菜单挂在父菜单上，销毁父菜单时一并销毁。
///
/// # Safety
/// `menu` 必须是有效的弹出菜单句柄。
#[cfg(windows)]
unsafe fn append_entries(menu: HMENU, entries: &[MenuEntry]) {
    for e in entries {
        match e {
            MenuEntry::Separator => {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            }
            MenuEntry::Item {
                id,
                label,
                checked,
                enabled,
            } => {
                let mut flags = MF_STRING;
                if *checked {
                    flags |= MF_CHECKED;
                }
                if !*enabled {
                    flags |= MF_GRAYED;
                }
                AppendMenuW(menu, flags, *id as usize, wide(label).as_ptr());
            }
            MenuEntry::Submenu { label, items } => {
                let sub = CreatePopupMenu();
                if sub.is_null() {
                    continue;
                }
                append_entries(sub, items);
                AppendMenuW(
                    menu,
                    MF_POPUP | MF_STRING,
                    sub as usize,
                    wide(label).as_ptr(),
                );
            }
        }
    }
}

/// 在屏幕坐标 `at` 处弹出原生右键菜单，返回选中项的 `id`；点到菜单外面返回 `None`。
///
/// 本窗口不在前台时不弹（返回 `None`）：弹菜单要先 `SetForegroundWindow`，窗口不在前台时这一下
/// 会从别的程序手里抢焦点——比如刚被某个全局快捷键叫出来的截图画面。
#[cfg(windows)]
pub fn popup_menu(window: &Window, at: (i32, i32), entries: &[MenuEntry]) -> Option<u32> {
    let owner = hwnd_of(window)?;
    // SAFETY: 菜单句柄由本函数创建并在返回前销毁；传给 API 的字符串缓冲区在调用期间有效。
    unsafe {
        if GetForegroundWindow() != owner {
            return None;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        append_entries(menu, entries);
        // 不先把窗口设为前台，菜单在点到别处后不会自动收起
        SetForegroundWindow(owner);
        let chosen = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.0,
            at.1,
            owner,
            std::ptr::null(),
        );
        PostMessageW(owner, WM_NULL, 0, 0);
        DestroyMenu(menu);
        (chosen > 0).then_some(chosen as u32)
    }
}

/// 其他平台没有原生的弹出菜单（[`native_menu`] 为假，调用方不会走到这里）。
#[cfg(not(windows))]
pub fn popup_menu(_window: &Window, _at: (i32, i32), _entries: &[MenuEntry]) -> Option<u32> {
    None
}

/// 右键菜单用系统原生的吗？默认不用：三个系统都用窗口内自己画的深色菜单，与界面其余部分一致
/// （Issue #3）。只有 Windows 有现成的原生菜单，环境变量 `PIKNA_MENU=native` 可以改用它：
/// 它是系统画的浅色菜单，不受窗口大小的限制，屏幕阅读器通常读得到（没有真的试过），自绘的菜单读不到。
pub fn native_menu() -> bool {
    cfg!(windows) && std::env::var_os("PIKNA_MENU").is_some_and(|v| v == "native")
}

/// 在文件管理器里选中该文件。
#[cfg(windows)]
pub fn reveal_in_file_manager(path: &Path) {
    let args = format!("/select,\"{}\"", path.display());
    let mut exe: Vec<u16> = OsString::from("explorer.exe").encode_wide().collect();
    exe.push(0);
    // SAFETY: 各字符串都以 0 结尾且在调用期间有效；不需要返回值。
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            exe.as_ptr(),
            wide(&args).as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(not(windows))]
pub fn reveal_in_file_manager(path: &Path) {
    reveal::reveal(path);
}

/// 用系统的文本编辑器打开文件：Windows 是记事本，macOS 是默认的文本编辑器（`open -t`），
/// 其他系统交给 `xdg-open`。启动后不等它结束。
pub fn open_in_text_editor(path: &Path) -> Result<(), String> {
    let (program, mut args) = if cfg!(windows) {
        ("notepad.exe", Vec::new())
    } else if cfg!(target_os = "macos") {
        ("open", vec![OsString::from("-t")])
    } else {
        ("xdg-open", Vec::new())
    };
    args.push(path.as_os_str().to_os_string());
    external::spawn(OsStr::new(program), &args, None)
}

/// 用默认浏览器打开网址：Windows 请 ShellExecute 按默认程序处理 `https` 协议，
/// macOS 是 `open`，其他系统交给 `xdg-open`。程序自己不联网——联网的是用户点开的浏览器
/// （Issue #34）。启动后不等它结束；Windows 的 ShellExecute 拿不到明确的结果，
/// 只能把调用发出去，所以总是返回成功。
pub fn open_in_browser(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut text: Vec<u16> = OsString::from(url).encode_wide().collect();
        text.push(0);
        // SAFETY: 字符串以 0 结尾且在调用期间有效；返回值不需要（小于等于 32 才是失败，
        // 但浏览器多半已经起来了，报错只会误导，见函数说明）。
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                std::ptr::null(),
                text.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        external::spawn(OsStr::new(program), &[OsString::from(url)], None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 把以 0 分隔的 UTF-16 串拆成文本段。
    fn parts(units: &[u16]) -> Vec<String> {
        units
            .split(|&c| c == 0)
            .map(String::from_utf16_lossy)
            .collect()
    }

    fn two_filters() -> [FileFilter; 2] {
        [
            FileFilter::new("图像", &["png", "jpg"]),
            FileFilter::new("压缩包", &["zip"]),
        ]
    }

    #[test]
    fn filter_string_pairs_labels_with_patterns_and_ends_with_all_files() {
        let f = filter_string(&two_filters(), true);
        assert_eq!(&f[f.len() - 2..], &[0, 0], "以两个连续的 0 结尾");
        assert_eq!(
            parts(&f[..f.len() - 1]),
            [
                "图像",
                "*.png;*.jpg",
                "压缩包",
                "*.zip",
                "所有文件",
                "*.*",
                ""
            ]
        );
    }

    #[test]
    fn save_filters_do_not_offer_all_files() {
        let f = filter_string(&two_filters(), false);
        assert_eq!(&f[f.len() - 2..], &[0, 0]);
        assert_eq!(
            parts(&f[..f.len() - 1]),
            ["图像", "*.png;*.jpg", "压缩包", "*.zip", ""]
        );
    }
}
