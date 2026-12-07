//! 触摸当鼠标用（Issue #36 的第一步）。
//!
//! Windows 与 Linux 的触屏、手写笔，窗口库（winit）只发 `Touch` 事件，不会再合成鼠标事件，
//! 不翻译的话点一下都没有反应。这里只做最朴素的一步：第一根落下的手指当鼠标，落下、移动、抬起
//! 就是左键按下、移动、放开，点按是点击，拖动是拖动；其余手指暂时不理（捏合、双指平移这些手势是
//! 下一步）。手指抬起之后补一个“指针离开”，悬停的高亮与提示才会撤掉。
//! Windows 上系统的窗口拖动只跟鼠标，手指拖窗口由调用方自己让窗口跟着走（[`TouchMouse::is_down`]
//! 用来分清这次拖动是不是手指发起的）。
//!
//! 与窗口系统无关的部分（[`TouchMouse::translate`]）可以拿合成的触点序列测试；接 winit 的只有
//! [`as_mouse`] 那一小段。没有在真正的触屏设备上试过，见 Issue #36。

use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, Touch, TouchPhase, WindowEvent};

/// 一次触摸翻出来的鼠标动作。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    /// 指针进了窗口。
    Enter,
    /// 指针移到这里（窗口坐标，物理像素）。
    Move(f64, f64),
    /// 左键按下。
    Press,
    /// 左键放开。
    Release,
    /// 指针离开了窗口。
    Leave,
}

/// 现在是哪根手指在当鼠标。每个会收鼠标事件的窗口各记一份。
#[derive(Debug, Default)]
pub struct TouchMouse {
    /// 第一根落下、还没抬起的手指。
    finger: Option<u64>,
}

impl TouchMouse {
    /// 现在有手指在当鼠标吗（落下了、还没抬起）。Windows 上系统的窗口拖动（`drag_window`）只跟鼠标，
    /// 手指拖窗口得自己挪（实测过），靠它分清一次拖动是手指还是鼠标发起的。
    pub fn is_down(&self) -> bool {
        self.finger.is_some()
    }

    /// 一次触点变化（手指编号、阶段、位置）翻成要依次交给窗口的鼠标动作；
    /// 不是当鼠标的那根手指的变化，什么也不产生。
    pub fn translate(&mut self, id: u64, phase: TouchPhase, at: (f64, f64)) -> Vec<Pointer> {
        let (x, y) = at;
        match phase {
            TouchPhase::Started => match self.finger {
                None => {
                    self.finger = Some(id);
                    vec![Pointer::Enter, Pointer::Move(x, y), Pointer::Press]
                }
                // 同一根手指又报一次“落下”（漏了一次抬起）：不再按第二次
                Some(own) if own == id => vec![Pointer::Move(x, y)],
                // 第二根手指：手势是下一步的事，现在不理
                Some(_) => Vec::new(),
            },
            TouchPhase::Moved if self.finger == Some(id) => vec![Pointer::Move(x, y)],
            TouchPhase::Ended if self.finger == Some(id) => {
                self.finger = None;
                vec![Pointer::Move(x, y), Pointer::Release, Pointer::Leave]
            }
            // 系统收回了这次触摸（比如判成了手掌）：没有最后的位置可信，原地放开
            TouchPhase::Cancelled if self.finger == Some(id) => {
                self.finger = None;
                vec![Pointer::Release, Pointer::Leave]
            }
            _ => Vec::new(),
        }
    }
}

/// 接 winit：把一次触摸翻成鼠标的窗口事件，依次交给原来处理鼠标的那条路。
pub fn as_mouse(touch: &Touch, state: &mut TouchMouse) -> Vec<WindowEvent> {
    let device_id = touch.device_id;
    let at = (touch.location.x, touch.location.y);
    state
        .translate(touch.id, touch.phase, at)
        .into_iter()
        .map(|pointer| match pointer {
            Pointer::Enter => WindowEvent::CursorEntered { device_id },
            Pointer::Move(x, y) => WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(x, y),
            },
            Pointer::Press => WindowEvent::MouseInput {
                device_id,
                state: ElementState::Pressed,
                button: MouseButton::Left,
            },
            Pointer::Release => WindowEvent::MouseInput {
                device_id,
                state: ElementState::Released,
                button: MouseButton::Left,
            },
            Pointer::Leave => WindowEvent::CursorLeft { device_id },
        })
        .collect()
}

#[cfg(test)]
mod tests;
