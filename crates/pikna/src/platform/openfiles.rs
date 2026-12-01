//! macOS：访达的“打开方式”、双击已关联的文件、把文件或文件夹拖到 Dock 图标上，系统都不是把路径放进
//! 命令行，而是发一个“打开文档”的事件，由应用的代理（`NSApplicationDelegate`）的
//! `application:openFiles:` 接收。winit 的代理没有实现它，所以事件循环建好之后，
//! 往它的代理类上补这个方法，把收到的文件交给 [`watch`] 登记的回调。
//!
//! 补一个方法，而不是另写一个代理换上去：winit 自己要用代理收“启动完成”“将要退出”的通知，
//! 换掉它就得把这些活全接过来。要补的方法在 `main` 里、`run_app` 之前加好：
//! 从访达双击文件启动时，这个事件在窗口出现之前就到了。
//!
//! 这一段只能在 macOS 上运行：测试用一个临时的代理类验证“补上方法后，发给它的文件到得了回调”，
//! 真实的访达与 Dock 没有在 CI 里驱动过。

use std::ffi::{c_char, CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::i18n::tr;
use objc2::ffi::{class_addMethod, objc_class, objc_object, object_getClass};
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{class, msg_send, sel};

/// 收到文件时调用；返回假表示没能收下（窗口已经在关了）。
type Forward = Box<dyn Fn(PathBuf) -> bool + Send + Sync>;

static FORWARD: OnceLock<Forward> = OnceLock::new();

/// `NSApplicationDelegateReplySuccess` 与 `NSApplicationDelegateReplyFailure`：
/// 处理完 `application:openFiles:` 要用 `replyToOpenOrPrint:` 告诉系统结果。
const REPLY_SUCCESS: usize = 0;
const REPLY_FAILURE: usize = 2;

/// 从 `NSArray<NSString>` 里取出路径（文件与文件夹都是路径）。
///
/// # Safety
/// `files` 要么是空指针，要么指向一个装着 `NSString` 的 `NSArray`。
unsafe fn paths(files: *mut AnyObject) -> Vec<PathBuf> {
    if files.is_null() {
        return Vec::new();
    }
    // SAFETY: 调用方保证 `files` 是 NSArray；下面只发它与 NSString 都认的消息，
    // 取出的字符串在数组活着、本次调用没返回之前一直有效，这里立刻拷成 PathBuf。
    unsafe {
        let count: usize = msg_send![files, count];
        (0..count)
            .filter_map(|index| {
                let item: *mut AnyObject = msg_send![files, objectAtIndex: index];
                if item.is_null() {
                    return None;
                }
                let utf8: *const c_char = msg_send![item, UTF8String];
                if utf8.is_null() {
                    return None;
                }
                let bytes = CStr::from_ptr(utf8).to_bytes();
                Some(PathBuf::from(OsStr::from_bytes(bytes)))
            })
            .collect()
    }
}

/// `application:openFiles:` 的实现。同时选了几个文件时只打开第一个：同一个文件夹里的其他图用翻页看就是，
/// 一次交几个会让后一个把前一个顶掉。
unsafe extern "C" fn open_files(
    _this: *mut AnyObject,
    _cmd: Sel,
    app: *mut AnyObject,
    files: *mut AnyObject,
) {
    // SAFETY: 系统按 `application:openFiles:` 的约定传来 NSArray<NSString>。
    let first = unsafe { paths(files) }.into_iter().next();
    let opened = match (first, FORWARD.get()) {
        (Some(file), Some(forward)) => forward(file),
        _ => false,
    };
    if !app.is_null() {
        let reply = if opened { REPLY_SUCCESS } else { REPLY_FAILURE };
        // SAFETY: `app` 是系统传来的 NSApplication，`replyToOpenOrPrint:` 接一个枚举值。
        let _: () = unsafe { msg_send![app, replyToOpenOrPrint: reply] };
    }
}

/// 给 `delegate` 所属的类补上 `application:openFiles:`。类里已经有这个方法（比如以后的 winit 自己实现了）
/// 就不去动它，也算成功。
///
/// # Safety
/// `delegate` 指向一个有效的 Objective-C 对象。
unsafe fn add_open_files(delegate: *mut AnyObject) -> Result<(), String> {
    let selector = sel!(application:openFiles:);
    // SAFETY: 参数都是有效的指针；`open_files` 的参数（对象、选择器、两个对象）与类型编码 `v@:@@`
    // （无返回值、self、_cmd、两个对象）一致，只是函数指针的类型被擦掉，这是 `class_addMethod` 的约定。
    unsafe {
        let class: *mut objc_class = object_getClass(delegate.cast::<objc_object>()).cast_mut();
        let imp: unsafe extern "C" fn() = std::mem::transmute::<
            unsafe extern "C" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject),
            unsafe extern "C" fn(),
        >(open_files);
        class_addMethod(class, selector.as_ptr(), Some(imp), c"v@:@@".as_ptr());
        let responds: Bool = msg_send![delegate, respondsToSelector: selector];
        if responds.as_bool() {
            Ok(())
        } else {
            Err(tr("应用代理没能接上“打开文件”的方法").to_string())
        }
    }
}

/// 开始接收访达等交来的文件：每来一个就调用 `forward`。
/// 要在主线程上、事件循环（连同 NSApplication 与它的代理）建好之后、`run_app` 之前调用。
pub fn watch(forward: impl Fn(PathBuf) -> bool + Send + Sync + 'static) -> Result<(), String> {
    FORWARD
        .set(Box::new(forward))
        .map_err(|_| tr("已经在接收了").to_string())?;
    // SAFETY: 在主线程上、窗口系统建好之后调用（见上）；`NSApplication` 与它的 `delegate` 都是 AppKit 的标准方法，
    // 代理对象由 NSApplication 持有，下面只借用。
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut AnyObject = msg_send![app, delegate];
        if delegate.is_null() {
            return Err(tr("窗口系统的应用代理还没有建好").to_string());
        }
        add_open_files(delegate)?;
        // 重新交一次代理：AppKit 在设置代理时会看它实现了哪些方法，补的方法要让它重新看一遍
        let _: () = msg_send![app, setDelegate: delegate];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ffi::CString;
    use std::ptr::null_mut;
    use std::sync::Mutex;

    use objc2::declare::ClassBuilder;
    use objc2::runtime::NSObject;
    use objc2::ClassType;

    use super::*;

    static GOT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    fn ns_string(text: &str) -> *mut AnyObject {
        let text = CString::new(text).unwrap();
        // SAFETY: NSString 的类方法，参数是以 0 结尾的 UTF-8。
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    fn ns_array(items: &[*mut AnyObject]) -> *mut AnyObject {
        // SAFETY: NSMutableArray 的类方法与 addObject:；元素都是有效的 NSString。
        unsafe {
            let array: *mut AnyObject = msg_send![class!(NSMutableArray), array];
            for &item in items {
                let _: () = msg_send![array, addObject: item];
            }
            array
        }
    }

    /// 一个什么也不会的代理类的实例，像 winit 的代理一样。
    fn bare_delegate() -> *mut AnyObject {
        let builder = ClassBuilder::new("PiknaTestDelegate", NSObject::class())
            .expect("测试用的代理类名没有被占用");
        let class = builder.register();
        // SAFETY: 对一个刚注册的 NSObject 子类发 `new`。
        unsafe { msg_send![class, new] }
    }

    #[test]
    fn files_sent_to_the_delegate_reach_the_callback() {
        let set = FORWARD.set(Box::new(|file| {
            GOT.lock().unwrap().push(file);
            true
        }));
        assert!(set.is_ok(), "别的测试没有登记过回调");
        let delegate = bare_delegate();
        // SAFETY: `delegate` 是刚建出来的有效对象；消息的参数是有效的 NSString 与 NSArray，
        // 应用传空指针（给空对象发消息什么也不做，正好省掉回执）。
        unsafe {
            let before: Bool =
                msg_send![delegate, respondsToSelector: sel!(application:openFiles:)];
            assert!(!before.as_bool(), "补方法之前代理不该认得它");
            add_open_files(delegate).unwrap();
            // 再补一次不出错：类里已经有了
            add_open_files(delegate).unwrap();
            let files = ns_array(&[ns_string("/tmp/空 格/图.png"), ns_string("/tmp/b.png")]);
            let _: () = msg_send![delegate, application: null_mut::<AnyObject>(), openFiles: files];
        }
        // 只交第一个，路径里的空格与汉字原样
        assert_eq!(
            *GOT.lock().unwrap(),
            vec![PathBuf::from("/tmp/空 格/图.png")]
        );
    }

    #[test]
    fn an_empty_or_missing_list_yields_no_paths() {
        // SAFETY: 空指针与空数组都是 `paths` 接受的。
        unsafe {
            assert!(paths(null_mut()).is_empty());
            assert!(paths(ns_array(&[])).is_empty());
        }
    }
}
