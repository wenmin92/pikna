//! 测试用的替身与样张（只在测试里编译）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use pikna_raster::Bitmap;

/// 一个假的 tesseract：一个小脚本，被问语言就念 `langs.txt`，被叫去认图就把 `output.tsv` 原样吐出来
/// （有 `error.txt` 就把它写到错误输出、以失败退出），每次收到的命令行记在 `args.txt` 里。
/// 这样整条路（找程序、起进程、读输出）不必装 tesseract 也能在各系统上走一遍。
pub struct FakeTesseract {
    pub dir: PathBuf,
    pub exe: PathBuf,
}

impl FakeTesseract {
    /// 装了 `langs` 这几种语言数据；认图时输出 `tsv`。
    pub fn new(tag: &str, langs: &[&str], tsv: &str) -> FakeTesseract {
        // 测试是并行跑的：每个替身一个自己的文件夹
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("pikna-fake-tess-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut list = format!(
            "List of available languages in \"/usr/share/tessdata/\" ({}):\n",
            langs.len()
        );
        for lang in langs {
            list.push_str(lang);
            list.push('\n');
        }
        fs::write(dir.join("langs.txt"), list).unwrap();
        fs::write(dir.join("output.tsv"), tsv).unwrap();
        let exe = install_script(&dir);
        FakeTesseract { dir, exe }
    }

    /// 认图时失败：错误输出里写 `said`，退出码 1。
    pub fn failing(tag: &str, langs: &[&str], said: &str) -> FakeTesseract {
        let fake = FakeTesseract::new(tag, langs, "");
        fs::write(fake.dir.join("error.txt"), said).unwrap();
        fake
    }

    /// 认图时收到过的命令行，一次一行（Windows 上参数带着引号，这里去掉）。
    pub fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.join("args.txt"))
            .unwrap_or_default()
            .lines()
            .map(|line| line.replace('"', "").trim().to_string())
            .collect()
    }
}

impl Drop for FakeTesseract {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[cfg(unix)]
fn install_script(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let exe = dir.join("tesseract");
    let script = "#!/bin/sh\n\
        here=\"$(dirname \"$0\")\"\n\
        if [ \"$1\" = \"--list-langs\" ]; then cat \"$here/langs.txt\"; exit 0; fi\n\
        echo \"$@\" >> \"$here/args.txt\"\n\
        if [ -f \"$here/error.txt\" ]; then cat \"$here/error.txt\" >&2; exit 1; fi\n\
        cat \"$here/output.tsv\"\n";
    fs::write(&exe, script).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    wait_until_runnable(&exe);
    exe
}

/// 刚写好的脚本，别的测试线程恰好在这时 fork 的话，那个子进程在 exec 之前还攥着这个文件的写句柄，
/// 此时执行脚本会得到 ETXTBSY（Text file busy）。测试是并行跑的，别的线程一直在起进程，这样的巧合
/// 偶尔会有。先试跑到不再忙为止：写句柄在上面已经关掉，不会再有新的子进程带上它，
/// 之后真正的调用就不会撞上了。
#[cfg(unix)]
fn wait_until_runnable(exe: &Path) {
    for _ in 0..500 {
        let tried = std::process::Command::new(exe)
            .arg("--list-langs")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        match tried {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            // 跑起来了（或者别的原因跑不起来，那由用到它的测试去报）
            _ => return,
        }
    }
}

#[cfg(not(unix))]
fn install_script(dir: &Path) -> PathBuf {
    let exe = dir.join("tesseract.cmd");
    let script = "@echo off\r\n\
        if \"%~1\"==\"--list-langs\" (\r\n\
        type \"%~dp0langs.txt\"\r\n\
        exit /b 0\r\n\
        )\r\n\
        echo %*>>\"%~dp0args.txt\"\r\n\
        if exist \"%~dp0error.txt\" (\r\n\
        type \"%~dp0error.txt\" 1>&2\r\n\
        exit /b 1\r\n\
        )\r\n\
        type \"%~dp0output.tsv\"\r\n";
    fs::write(&exe, script).unwrap();
    exe
}

/// tesseract 5 的 TSV 输出的样子：两行英文、一行中文，外加几行层级 1 到 4 的版面信息。
pub const SAMPLE_TSV: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
1\t1\t0\t0\t0\t0\t0\t0\t640\t480\t-1\t\n\
2\t1\t1\t0\t0\t0\t10\t20\t300\t60\t-1\t\n\
3\t1\t1\t1\t0\t0\t10\t20\t300\t60\t-1\t\n\
4\t1\t1\t1\t1\t0\t10\t20\t200\t14\t-1\t\n\
5\t1\t1\t1\t1\t1\t10\t20\t50\t12\t96.5\tHello\n\
5\t1\t1\t1\t1\t2\t70\t22\t60\t14\t95.1\tworld\n\
4\t1\t1\t1\t2\t0\t10\t50\t90\t12\t-1\t\n\
5\t1\t1\t1\t2\t1\t10\t50\t90\t12\t93.0\tSecond\n\
2\t1\t2\t0\t0\t0\t10\t200\t100\t20\t-1\t\n\
5\t1\t2\t1\t1\t1\t10\t200\t30\t20\t90.0\t你\n\
5\t1\t2\t1\t1\t2\t45\t200\t30\t20\t90.0\t好\n";

/// 5×7 点阵的大写字母，按行从上到下，`#` 是笔画。只有样张用得上的这几个：
/// 点阵字不像真字体，引擎只认得其中一部分字形，样张里的词都是试过能认出来的。
fn glyph(letter: char) -> [&'static str; 7] {
    match letter {
        'E' => [
            "#####", "#....", "#....", "####.", "#....", "#....", "#####",
        ],
        'H' => [
            "#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
        'I' => [
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "#####",
        ],
        'L' => [
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ],
        'N' => [
            "#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#", "#...#",
        ],
        'O' => [
            ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
        'P' => [
            "####.", "#...#", "#...#", "####.", "#....", "#....", "#....",
        ],
        other => panic!("样张里没有字母 {other:?}"),
    }
}

/// 白底黑字的一行大写字母（`text` 里只能有 `glyph` 里有的字母和空格），每个点阵格画成
/// `scale`×`scale` 像素，四周留出 `scale * 6` 的白边。
pub fn block_text(text: &str, scale: usize) -> Bitmap {
    let margin = scale * 6;
    let advance = 6 * scale;
    let w = margin * 2 + text.chars().count() * advance - scale;
    let h = margin * 2 + 7 * scale;
    let mut px = vec![0xFFFF_FFFFu32; w * h];
    for (n, ch) in text.chars().enumerate().filter(|(_, c)| *c != ' ') {
        for (gy, row) in glyph(ch).iter().enumerate() {
            for (gx, _) in row.chars().enumerate().filter(|(_, c)| *c == '#') {
                for y in 0..scale {
                    let at = (margin + gy * scale + y) * w + margin + n * advance + gx * scale;
                    px[at..at + scale].fill(0xFF00_0000);
                }
            }
        }
    }
    Bitmap::from_argb(w, h, px, true)
}
