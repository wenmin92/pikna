//! 单槽缓存：全进程只记住最近打开的那一个压缩包。
//!
//! 带状态的解码器（RAR 的固实压缩、7z 的固实块、压缩过的 TAR）要让所有解码线程共用同一个，
//! 各解各的就白白重复了从头解码的功夫；而看图时同一刻只会翻一个压缩包，一个槽就够了。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::Stamp;

pub struct Slot<T>(Mutex<Option<Current<T>>>);

struct Current<T> {
    path: PathBuf,
    stamp: Stamp,
    value: Arc<T>,
}

impl<T> Slot<T> {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Current<T>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 路径、指纹都对得上才算命中。
    pub fn get(&self, path: &Path, stamp: Stamp) -> Option<Arc<T>> {
        let slot = self.lock();
        let current = slot.as_ref()?;
        (current.stamp == stamp && current.path == path).then(|| current.value.clone())
    }

    /// 槽里现在的那一个，不管是哪个压缩包。
    pub fn current(&self) -> Option<Arc<T>> {
        self.lock().as_ref().map(|c| c.value.clone())
    }

    /// 换成新的；旧的在没人用之后随之释放。
    pub fn put(&self, path: &Path, stamp: Stamp, value: Arc<T>) {
        *self.lock() = Some(Current {
            path: path.to_path_buf(),
            stamp,
            value,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;

    fn stamp(secs: u64, len: u64) -> Stamp {
        (SystemTime::UNIX_EPOCH + Duration::from_secs(secs), len)
    }

    #[test]
    fn the_slot_keeps_one_value_and_a_different_path_or_stamp_misses() {
        let slot = Slot::new();
        assert!(slot.current().is_none());

        let first = Arc::new("first");
        slot.put(Path::new("a.7z"), stamp(1, 10), first.clone());
        assert!(Arc::ptr_eq(
            &slot.get(Path::new("a.7z"), stamp(1, 10)).unwrap(),
            &first
        ));
        assert!(slot.get(Path::new("b.7z"), stamp(1, 10)).is_none());
        assert!(slot.get(Path::new("a.7z"), stamp(2, 10)).is_none());
        assert!(slot.get(Path::new("a.7z"), stamp(1, 11)).is_none());

        // 换成新的之后，旧的就不在槽里了
        let second = Arc::new("second");
        slot.put(Path::new("a.7z"), stamp(2, 10), second.clone());
        assert!(Arc::ptr_eq(&slot.current().unwrap(), &second));
        assert!(slot.get(Path::new("a.7z"), stamp(1, 10)).is_none());
        assert!(slot.get(Path::new("a.7z"), stamp(2, 10)).is_some());
        assert_eq!(Arc::strong_count(&first), 1);
    }
}
