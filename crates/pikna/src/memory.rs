//! 内存够不够：打开一张超大的图之前先看一眼。
//!
//! 内存不够的时候，Rust 的分配器申请失败就直接结束进程（Windows 上是 0xC0000409，Linux 上多半是被
//! OOM killer 杀掉），连没保存的修改一起丢；照片再大也只该是“打不开，原因是内存不足”。
//! 解码器各自读到图像尺寸之后、动手申请缓冲区之前，调用 [`ensure`]。
//!
//! 只在读得到可用内存的平台上检查（Windows、Linux、macOS）；读不到就当够用，和以前一样。
//! macOS 上没有 Linux 那样现成的“可用内存”，估得宽松（见 [`macos_room`]）：拿不准时放行。

use crate::i18n::{n_, tr_fmt, Msg};

/// 解码并显示一张图的内存峰值，约每像素这么多字节。
///
/// 实测（Windows，每种格式一张 1 亿到 2.7 亿像素的图）：5～7.3 字节每像素，其中 4 字节是最终的位图，
/// 其余是缩放用的金字塔与解码中途的缓冲；BMP 还要另加读进内存的文件本身。取 8，略有余量。
pub(crate) const DECODE_BYTES_PER_PIXEL: u64 = 8;

/// 内存不足这类错误里都有的那句话。缓存据此不记下这次失败（见 [`is_shortage`]）。
/// 靠它认，所以凡是说“内存不足”的提示，每种语言的译文里都要带着它在那种语言里的说法
/// （英文是 “out of memory”）：测试把关，见 `every_message_about_a_shortage_says_so_in_every_language`。
pub(crate) const SHORTAGE: Msg = n_("内存不足");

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
        Some(room) if need > room => Err(tr_fmt!(
            "内存不足：{what}要约 {need} MiB，眼下只剩约 {room} MiB 可用；关掉一些程序后再试",
            what = what,
            need = need.div_ceil(1 << 20),
            room = room >> 20
        )),
        _ => Ok(()),
    }
}

/// 这条错误说的是内存不足吗？这种失败只和当时的内存有关，不该像“文件坏了”那样记下来：
/// 腾出内存之后再翻到这张图，应当重新试一次。
///
/// 不管这句话是哪种语言说的都认：缓存里存着的错误、别的进程说出的错误，语言都可能不是眼下这一种。
pub(crate) fn is_shortage(why: &str) -> bool {
    SHORTAGE.occurs_in(why)
}

/// 内核的内存统计里，与“还能再要多少”有关的几类页（单位：页）。
#[cfg(any(test, target_os = "macos"))]
struct VmPages {
    /// 空闲页（内核把推测性预读的页也记在这里）。
    free: u64,
    /// 不活跃页：很久没碰过，要用时可以丢掉（文件缓存）或压缩、换出（程序的内存）。
    inactive: u64,
    /// 程序声明了“可以清除”的页。
    purgeable: u64,
    /// 文件缓存页：要用时直接丢掉就行。
    external: u64,
}

/// macOS 上眼下还能再要多少内存（字节）的估计。
///
/// macOS 没有 Linux 的 `MemAvailable`，而且内存总是被文件缓存占得满满的：空闲页常常只剩一点点，
/// 但这不等于不够用，内核会把缓存丢掉，把不活跃的内存压缩或换出去。所以这里估得宽松：
/// 空闲、不活跃、可清除、文件缓存四类页都算作能腾出来的。后几类互有重叠，只会多算，不会少算；
/// 调用方再拿装着的内存当上限。拿不准的时候放行：偶尔放过一张其实有点吃紧的图（系统会换页，只是慢），
/// 好过拦下一张本来打得开的图。没有量过各种内存压力下准不准，只靠 macOS 的 CI 检查读得到、不会比装着的内存还多。
#[cfg(any(test, target_os = "macos"))]
fn macos_room(pages: &VmPages, page_size: u64) -> u64 {
    pages
        .free
        .saturating_add(pages.inactive)
        .saturating_add(pages.purgeable)
        .saturating_add(pages.external)
        .saturating_mul(page_size)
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
    #[cfg(target_os = "macos")]
    use std::mem::MaybeUninit;
    #[cfg(target_os = "macos")]
    use std::sync::OnceLock;

    // 这两个自己声明：`libc` 里的 `mach_host_self` 已标为过时（推荐另加 `mach2` 这个依赖，为两个函数不值得），
    // `host_page_size` 它没有
    #[cfg(target_os = "macos")]
    extern "C" {
        /// `<mach/mach_init.h>`：本机的主机端口。
        fn mach_host_self() -> libc::mach_port_t;
        /// `<mach/mach_host.h>`：内核的页大小，内核统计里的页数就是按它数的（Apple 芯片上是 16 KiB）。
        /// 不用 `sysconf(_SC_PAGESIZE)`：它量到的是进程的页大小，Rosetta 下的 x86_64 进程是 4 KiB，与统计里的页对不上。
        fn host_page_size(
            host: libc::host_t,
            out_page_size: *mut libc::vm_size_t,
        ) -> libc::kern_return_t;
    }

    /// 眼下还能再要多少内存，见 [`super::macos_room`]；读不到就是 `None`（那就不拦）。
    #[cfg(target_os = "macos")]
    pub(super) fn available() -> Option<u64> {
        static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
        // SAFETY: `mach_host_self` 没有前提条件；它每调用一次就给端口多记一次引用，所以只调一次，把端口记下来。
        let host = *HOST.get_or_init(|| unsafe { mach_host_self() });

        let mut page_size: libc::vm_size_t = 0;
        // SAFETY: `page_size` 放得下一个 `vm_size_t`；`host` 是本机的主机端口。
        if unsafe { host_page_size(host, &mut page_size) } != libc::KERN_SUCCESS {
            return None;
        }
        let page_size = u64::try_from(page_size).ok().filter(|&bytes| bytes > 0)?;

        let mut stats = MaybeUninit::<libc::vm_statistics64>::uninit();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        // SAFETY: `stats` 够放一份 `vm_statistics64`，`count` 写明了它能放多少个 `integer_t`（正是这份结构的大小）；
        // 失败时不去读它。
        let status = unsafe {
            libc::host_statistics64(
                host,
                libc::HOST_VM_INFO64,
                stats.as_mut_ptr().cast::<libc::integer_t>(),
                &mut count,
            )
        };
        if status != libc::KERN_SUCCESS {
            return None;
        }
        // SAFETY: 调用成功，内核已经把整份结构填好。
        let stats = unsafe { stats.assume_init() };
        let room = super::macos_room(
            &super::VmPages {
                free: u64::from(stats.free_count),
                inactive: u64::from(stats.inactive_count),
                purgeable: u64::from(stats.purgeable_count),
                external: u64::from(stats.external_page_count),
            },
            page_size,
        );
        // 几类页有重叠，加起来可能比装着的内存还多：装着多少就是上限
        Some(total().map_or(room, |installed| room.min(installed)))
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn available() -> Option<u64> {
        None
    }

    /// `hw.memsize`：装着多少物理内存。
    #[cfg(target_os = "macos")]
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
    use crate::i18n::tests::{has_cjk, tsv_entries};
    use crate::i18n::{lookup, with_lang, Lang};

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

    #[test]
    fn a_shortage_is_recognized_whichever_language_it_was_said_in() {
        for lang in Lang::ALL {
            let why = with_lang(lang, || check(3 << 30, Some(1 << 30), "x").unwrap_err());
            assert!(is_shortage(&why), "{lang:?}：{why}");
        }
        with_lang(Lang::En, || {
            let why = check(3 << 30, Some(1 << 30), "opening this 16384×16384 image").unwrap_err();
            assert_eq!(
                why,
                "out of memory: opening this 16384×16384 image needs about 3072 MiB, \
                 but only about 1024 MiB is available; close some programs and try again"
            );
            assert!(!has_cjk(&why), "{why}");
        });
        // 别的失败，哪种语言说的都不是；别处说“内存不足”的现成的话，英文里也认
        assert!(!is_shortage("PNG: corrupt data") && !is_shortage("PNG: 数据损坏"));
        assert!(is_shortage(
            "killed by the system (most likely out of memory)"
        ));
    }

    #[test]
    fn every_message_about_a_shortage_says_so_in_every_language() {
        let said = lookup(Lang::En, SHORTAGE.zh()).expect("“内存不足”本身要有译文");
        let mut seen = 0;
        for (key, value) in tsv_entries() {
            if !key.contains(SHORTAGE.zh()) {
                // 反过来也一样：译文说了 “out of memory”，原文就得说“内存不足”，
                // 否则 is_shortage 在两种语言下对同一句话的结论就不一样了
                assert!(
                    value.split('|').all(|form| !form.contains(said)),
                    "译文说了 {said:?}，原文却没说“内存不足”（is_shortage 会随语言变）：{key:?} → {value:?}"
                );
                continue;
            }
            seen += 1;
            for form in value.split('|') {
                assert!(
                    form.contains(said),
                    "说“内存不足”的提示，译文里也要带着 {said:?}：{key:?} → {value:?}"
                );
            }
        }
        assert!(seen >= 4, "该有好几句（眼下四句，只会越来越多）：{seen}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_footprint_of_this_very_process_can_be_read() {
        let own = footprint(std::process::id()).expect("自己的进程总该量得到");
        // 跑着测试的进程，占用至少有几 MiB；一个不存在的进程量不到
        assert!(own > 4 << 20, "{own}");
        assert!(footprint(u32::MAX).is_none());
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn this_machine_tells_how_much_memory_is_left() {
        // 跑得起测试的机器上，至少还有几十 MiB 可用
        let room = available().expect("Windows、Linux 与 macOS 应当读得到");
        assert!(room > 32 << 20, "{room}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_never_claims_more_room_than_the_installed_memory() {
        // 几类页有重叠，估出来的数得被装着的内存封住
        let room = available().expect("macOS 应当读得到");
        assert!(room <= total().expect("macOS 读得到装着多少内存"), "{room}");
    }

    #[test]
    fn macos_counts_every_kind_of_reclaimable_page_in_pages_of_the_kernel() {
        let pages = VmPages {
            free: 10,
            inactive: 20,
            purgeable: 3,
            external: 7,
        };
        // 四类相加，再乘页大小：Apple 芯片上一页 16 KiB，Intel 上 4 KiB
        assert_eq!(macos_room(&pages, 16384), 40 * 16384);
        assert_eq!(macos_room(&pages, 4096), 40 * 4096);
        let none = VmPages {
            free: 0,
            inactive: 0,
            purgeable: 0,
            external: 0,
        };
        assert_eq!(macos_room(&none, 16384), 0);
    }

    #[test]
    fn macos_room_saturates_instead_of_wrapping() {
        let huge = VmPages {
            free: u64::MAX,
            inactive: 1,
            purgeable: 1,
            external: 1,
        };
        assert_eq!(macos_room(&huge, 16384), u64::MAX);
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn this_machine_tells_how_much_memory_it_has() {
        // 跑得起测试的机器上，装着的内存至少有几百 MiB
        let total = total().expect("Windows、Linux 与 macOS 应当读得到");
        assert!(total > 256 << 20, "{total}");
    }
}
