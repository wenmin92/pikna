//! COM 的线程初始化（Windows）：系统解码器（WIC）与原生文件夹对话框都要用。

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

/// 把当前线程初始化成单线程套间；丢掉时配对反初始化。
pub struct Apartment(bool);

impl Apartment {
    pub fn enter() -> Self {
        // 必须是单线程套间：第一张图往往在窗口创建之前就解码，而 winit 创建窗口时的
        // OleInitialize 要求本线程是单线程套间，先被初始化成多线程套间会直接 panic。
        // WIC 与文件对话框都不挑套间模式，所以对其他线程也一视同仁。
        // SAFETY: 无指针参数。失败（线程已是另一种套间模式）时不需要配对释放，COM 照样可用。
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: 与 `enter` 里成功的 CoInitializeEx 配对。
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entering_twice_on_one_thread_is_fine() {
        // 回归：曾把 COM 初始化成多线程套间，之后 winit 的 OleInitialize 因
        // RPC_E_CHANGED_MODE 而 panic。同一线程重复进入（S_FALSE）也要能正常配对退出。
        let outer = Apartment::enter();
        let inner = Apartment::enter();
        drop(inner);
        drop(outer);
    }
}
