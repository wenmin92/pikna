//! 内存够不够：打开一张超大的图之前先看一眼。
//!
//! 内存不够的时候，Rust 的分配器申请失败就直接结束进程（Windows 上是 0xC0000409，Linux 上多半是被
//! OOM killer 杀掉），连没保存的修改一起丢；照片再大也只该是“打不开，原因是内存不足”。
//! 解码器各自读到图像尺寸之后、动手申请缓冲区之前，调用 [`ensure`]。
//!
//! 只在读得到可用内存的平台上检查（Windows、Linux）；读不到就当够用，和以前一样。

/// 解码并显示一张图的内存峰值，约每像素这么多字节。
///
/// 实测（Windows，每种格式一张 1 亿到 2.7 亿像素的图）：5～7.3 字节每像素，其中 4 字节是最终的位图，
/// 其余是缩放用的金字塔与解码中途的缓冲；BMP 还要另加读进内存的文件本身。取 8，略有余量。
pub(crate) const DECODE_BYTES_PER_PIXEL: u64 = 8;

/// 内存不足这类错误的开头。缓存据此不记下这次失败（见 [`is_shortage`]）。
const SHORTAGE: &str = "内存不足";

/// 环境变量：把“可用内存”压低到这么多 MiB，假装机器很紧张。测试内存不足时怎么收场用的
/// （真把系统的内存耗尽去试，其他程序也跟着遭殃）。
const PRETEND_ENV: &str = "PIKNA_AVAILABLE_MEMORY_MIB";

/// 这个进程还能再向系统要多少内存（字节）；读不到就是 `None`。
pub(crate) fn available() -> Option<u64> {
    let pretend = std::env::var(PRETEND_ENV)
        .ok()
        .and_then(|mib| mib.trim().parse::<u64>().ok())
        .map(|mib| mib.saturating_mul(1 << 20));
    match (imp::available(), pretend) {
        (Some(real), Some(pretend)) => Some(real.min(pretend)),
        (real, pretend) => real.or(pretend),
    }
}

/// 要 `need` 字节够不够；不够就用一句人话说明。`what` 是要做的事，例如“打开这张 16384×16384 的图”。
pub(crate) fn ensure(need: u64, what: &str) -> Result<(), String> {
    check(need, available(), what)
}

/// [`ensure`] 的内核：可用内存由调用方给，方便测试。
pub(crate) fn check(need: u64, available: Option<u64>, what: &str) -> Result<(), String> {
    match available {
        Some(room) if need > room => Err(format!(
            "{SHORTAGE}：{what}要约 {} MiB，眼下只剩约 {} MiB 可用；关掉一些程序后再试",
            need.div_ceil(1 << 20),
            room >> 20
        )),
        _ => Ok(()),
    }
}

/// 这条错误说的是内存不足吗？这种失败只和当时的内存有关，不该像“文件坏了”那样记下来：
/// 腾出内存之后再翻到这张图，应当重新试一次。
pub(crate) fn is_shortage(why: &str) -> bool {
    why.contains(SHORTAGE)
}

/// 进程 `pid` 眼下实际占着多少内存（字节）；读不到（进程没了、不是自己的）就是 `None`。
///
/// 只有 macOS 要它：那里没有能限住子进程内存的机制，渲染用的子进程由主进程一边等一边量
/// （见 `codec::isolated`），模糊测试的看门狗量的是测试进程自己。
#[cfg(all(target_os = "macos", any(test, feature = "isolated")))]
pub(crate) fn footprint(pid: u32) -> Option<u64> {
    imp::footprint(pid)
}

/// 本机装着多少物理内存（字节）；放在容器里、cgroup 给了上限的话取那个上限；读不到就是 `None`。
///
/// 只有模糊测试要它：同时跑几份检查，得看机器的内存撑得起几份（见 `fuzz::checks_at_once`）。
#[cfg(test)]
pub(crate) fn total() -> Option<u64> {
    imp::total()
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    fn status() -> Option<MEMORYSTATUSEX> {
        // SAFETY: 全零是 MEMORYSTATUSEX 合法的初始值；按文档先填好 dwLength 再交给系统填写。
        unsafe {
            let mut status: MEMORYSTATUSEX = std::mem::zeroed();
            status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            (GlobalMemoryStatusEx(&mut status) != 0).then_some(status)
        }
    }

    pub(super) fn available() -> Option<u64> {
        let status = status()?;
        // ullAvailPageFile 是“本进程还能提交的内存”（系统剩余的提交额度，作业对象另设的上限也算在内）；
        // ullAvailVirtual 是进程地址空间里还剩的。哪个小听哪个的。
        Some(status.ullAvailPageFile.min(status.ullAvailVirtual))
    }

    #[cfg(test)]
    pub(super) fn total() -> Option<u64> {
        Some(status()?.ullTotalPhys)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::fs;

    /// `/proc/meminfo` 里 `key`（连冒号，如 `MemTotal:`）那一行的数，单位 KiB。
    fn kib(info: &str, key: &str) -> Option<u64> {
        info.lines().find_map(|line| {
            line.strip_prefix(key)?
                .trim()
                .strip_suffix("kB")?
                .trim()
                .parse::<u64>()
                .ok()
        })
    }

    pub(super) fn available() -> Option<u64> {
        let info = fs::read_to_string("/proc/meminfo").ok()?;
        // 可回收的缓存已经算在 MemAvailable 里；交换区也算，真不够用时系统会把别人换出去
        let mut room = (kib(&info, "MemAvailable:")? + kib(&info, "SwapFree:").unwrap_or(0)) << 10;
        if let Some(left) = cgroup_room() {
            room = room.min(left);
        }
        Some(room)
    }

    #[cfg(test)]
    pub(super) fn total() -> Option<u64> {
        let info = fs::read_to_string("/proc/meminfo").ok()?;
        let mut total = kib(&info, "MemTotal:")? << 10;
        if let Some(limit) = cgroup_number("memory.max") {
            total = total.min(limit);
        }
        Some(total)
    }

    /// 本进程所在的 cgroup 里某个文件里的数；没有这个文件、里面写的不是数字都是 `None`。
    /// （没设上限时 `memory.max` 里写的是 "max"，解析不成数字，也就没有这一层限制。）
    fn cgroup_number(name: &str) -> Option<u64> {
        let own = fs::read_to_string("/proc/self/cgroup").ok()?;
        let path = own.lines().find_map(|line| line.strip_prefix("0::"))?;
        fs::read_to_string(format!("/sys/fs/cgroup{}/{name}", path.trim_end()))
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
    }

    /// 容器（或 systemd 的资源限制）给本进程所在的 cgroup 定了上限的话，上限还剩多少。
    fn cgroup_room() -> Option<u64> {
        Some(cgroup_number("memory.max")?.saturating_sub(cgroup_number("memory.current")?))
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    #[cfg(all(target_os = "macos", any(test, feature = "isolated")))]
    use std::mem::MaybeUninit;

    pub(super) fn available() -> Option<u64> {
        None
    }

    /// `hw.memsize`：装着多少物理内存。
    #[cfg(all(test, target_os = "macos"))]
    pub(super) fn total() -> Option<u64> {
        let mut bytes = 0_u64;
        let mut size = std::mem::size_of::<u64>();
        // SAFETY: 名字是以 NUL 结尾的 C 字符串；`bytes` 正好放得下这一项（一个 u64），`size` 写明了它的大小；
        // 不设新值（newp 为空）。
        let status = unsafe {
            libc::sysctlbyname(
                c"hw.memsize".as_ptr(),
                std::ptr::from_mut(&mut bytes).cast::<libc::c_void>(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        (status == 0 && size == std::mem::size_of::<u64>()).then_some(bytes)
    }

    #[cfg(all(test, not(target_os = "macos")))]
    pub(super) fn total() -> Option<u64> {
        None
    }

    /// 进程的“物理占用”（含被压缩的部分）：活动监视器里“内存”那一列就是它。
    #[cfg(all(target_os = "macos", any(test, feature = "isolated")))]
    pub(super) fn footprint(pid: u32) -> Option<u64> {
        let pid = libc::c_int::try_from(pid).ok()?;
        let mut usage = MaybeUninit::<libc::rusage_info_v0>::uninit();
        // SAFETY: `usage` 够放一份 `rusage_info_v0`，传的版本号就是它；失败时不去读它。
        let status = unsafe {
            libc::proc_pid_rusage(
                pid,
                libc::RUSAGE_INFO_V0,
                usage.as_mut_ptr().cast::<libc::rusage_info_t>(),
            )
        };
        if status != 0 {
            return None;
        }
        // SAFETY: 调用成功，内核已经把整份结构填好。
        Some(unsafe { usage.assume_init() }.ri_phys_footprint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enough_room_or_no_idea_passes() {
        assert!(check(1 << 30, Some(2 << 30), "x").is_ok());
        assert!(check(1 << 30, Some(1 << 30), "x").is_ok(), "刚好够也算够");
        assert!(check(u64::MAX, None, "x").is_ok(), "读不到可用内存就不拦");
    }

    #[test]
    fn a_shortage_says_what_is_needed_and_what_is_left() {
        let why = check(3 << 30, Some(1 << 30), "打开这张 16384×16384 的图").unwrap_err();
        assert!(why.starts_with("内存不足"), "{why}");
        assert!(why.contains("打开这张 16384×16384 的图"), "{why}");
        assert!(
            why.contains("3072 MiB") && why.contains("1024 MiB"),
            "{why}"
        );
        assert!(is_shortage(&why));
        // 零头向上取整：要 1 字节也不会说成 0 MiB
        assert!(check(1, Some(0), "x").unwrap_err().contains("1 MiB"));
    }

    #[test]
    fn only_shortages_are_told_from_other_failures() {
        assert!(!is_shortage("图像尺寸过大"));
        assert!(!is_shortage("PNG: 数据损坏"));
        assert!(is_shortage("内存不足：x"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_footprint_of_this_very_process_can_be_read() {
        let own = footprint(std::process::id()).expect("自己的进程总该量得到");
        // 跑着测试的进程，占用至少有几 MiB；一个不存在的进程量不到
        assert!(own > 4 << 20, "{own}");
        assert!(footprint(u32::MAX).is_none());
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn this_machine_tells_how_much_memory_is_left() {
        // 跑得起测试的机器上，至少还有几十 MiB 可用
        let room = available().expect("Windows 与 Linux 应当读得到");
        assert!(room > 32 << 20, "{room}");
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn this_machine_tells_how_much_memory_it_has() {
        // 跑得起测试的机器上，装着的内存至少有几百 MiB
        let total = total().expect("Windows、Linux 与 macOS 应当读得到");
        assert!(total > 256 << 20, "{total}");
    }
}
