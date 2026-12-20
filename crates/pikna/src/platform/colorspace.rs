//! Marking the window's contents as sRGB so the system compositor interprets them right.
//!
//! The pixels put into the window buffer are sRGB values. On Windows and Linux the compositor
//! assumes as much, but macOS treats unmarked content as the display's own space — on the
//! Display-P3 panels of every recent Mac the picture comes out oversaturated. Telling the
//! window its contents are sRGB (one call, zero per-frame cost: the system does the conversion)
//! fixes that. Windows and Linux need nothing, so this is a no-op there.
//!
//! Not verified: nobody has run this on a real Mac yet — the call either works or is inert,
//! it cannot make anything worse (issue #40).

use winit::window::Window;

/// Tell the system the window's contents are sRGB. Returns `false` when the platform or the
/// window handle does not support it (nothing is lost then: the behaviour is what it always was).
#[cfg(target_os = "macos")]
pub fn mark_srgb(window: &Window) -> bool {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return false;
    };
    let view: *mut AnyObject = handle.ns_view.as_ptr().cast();
    // SAFETY: `ns_view` is the window's own view, valid while the window lives; `window` answers
    // the NSWindow it belongs to (null-checked), `sRGBColorSpace` is a shared object that needs
    // no releasing, and `setColorSpace:` retains its argument as any setter does.
    unsafe {
        let ns_window: *mut AnyObject = msg_send![view, window];
        if ns_window.is_null() {
            return false;
        }
        let space: *mut AnyObject = msg_send![class!(NSColorSpace), sRGBColorSpace];
        if space.is_null() {
            return false;
        }
        let _: () = msg_send![ns_window, setColorSpace: space];
    }
    true
}

/// Windows and Linux compositors already treat unmarked window contents as sRGB.
#[cfg(not(target_os = "macos"))]
pub fn mark_srgb(_window: &Window) -> bool {
    true
}
