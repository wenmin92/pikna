//! 命令行的模糊测试：什么样的参数都可能从脚本、快捷方式、别的程序里传进来，
//! 解析时不能 panic；读懂了的 `convert` 命令（尺寸、角度、颜色、百分比之类的数）交给转换引擎做，
//! 在一张小图上走一遍，也不能 panic、不能卡住。
//!
//! 样本是“一行一个参数”的文本（变异之后按换行拆开），带一份词典：选项名、冒号、逗号、
//! 百分号、井号、`--`、`=`、多字节字符……
//!
//! 通配符匹配（`*` 与 `?`）另外对着教科书上的动态规划做对照。

use std::ffi::OsString;
use std::time::Duration;

use pikna_raster::Bitmap;

use super::ocr::Job as OcrJob;
use super::{parse, wildcard_match, Command};
use crate::codec::{Decoded, Frame};
use crate::config::JpegPrefs;
use crate::convert;
use crate::encode::Format;
use crate::fuzz::{self, Sample};

/// 词典。
const WORDS: &[&[u8]] = &[
    b"\n",
    b"\n--\n",
    b"\n-o\n",
    b"\n-f\n",
    b"\n-q\n",
    b"\n-j\n",
    b"\n--resize\n",
    b"\n--fit\n",
    b"\n--crop\n",
    b"\n--expand\n",
    b"\n--pad\n",
    b"\n--rotate\n",
    b"\n--comment\n",
    b"\n--colors\n",
    b"\n--max-size\n",
    b"\n--sharpen\n",
    b"\n--replace-color\n",
    b"\n--levels\n",
    b"\n--balance\n",
    b"\n--lang\n",
    b"\n--engine\n",
    b"\n--page\n",
    b"\n--tesseract\n",
    b"=",
    b":",
    b",",
    b".",
    b"-",
    b"+",
    b"%",
    b"#",
    b"x",
    "×".as_bytes(),
    b"e",
    b"1e999",
    b"-1e999",
    b"nan",
    b"inf",
    b"0",
    b"-0",
    b"4294967296",
    b"9223372036854775808",
    b"18446744073709551616",
    b"expand",
    b"keep",
    b"crop",
    b"transparent",
    b"edge",
    b"#ff00ff80",
    b"kb",
    b"mib",
    "é".as_bytes(),
    "中".as_bytes(),
    "😀".as_bytes(),
    b"\xC3",
    b"\0",
];

/// 一个参数一行。
fn lines(args: &[&str]) -> Vec<u8> {
    args.join("\n").into_bytes()
}

fn seeds() -> Vec<Sample> {
    let all = lines(&[
        "convert",
        "in.png",
        "-o",
        "out\\",
        "-f",
        "jpg",
        "-q",
        "85",
        "--max-size",
        "200k",
        "--sampling",
        "420",
        "--progressive",
        "--comment",
        "© 2026 某某摄影",
        "--colors",
        "16",
        "--dither",
        "--png-level",
        "best",
        "--strip",
        "-j",
        "4",
        "--page",
        "2-5,9-",
        "--resize",
        "800x600:bicubic",
        "--fit",
        "1920:nearest",
        "--crop",
        "1,1,3,2",
        "--expand",
        "10,20:#ff000080",
        "--pad",
        "16x9:edge",
        "--rotate",
        "12.5:crop:transparent",
        "--flip",
        "h",
        "--brightness",
        "10",
        "--contrast",
        "-20",
        "--gamma",
        "1.5",
        "--saturation",
        "30",
        "--hue",
        "-90",
        "--blur",
        "1.5",
        "--sharpen",
        "150,1.2,3",
        "--gray",
        "--sepia",
        "--invert",
        "--emboss",
        "--edges",
        "--pixelate",
        "8",
        "--posterize",
        "4",
        "--equalize",
        "--denoise",
        "2,80",
        "--soft-focus",
        "5,60",
        "--diffuse",
        "10",
        "--oil-paint",
        "3,24",
        "--tint",
        "200,30",
        "--replace-color",
        "120,30,40,10,-10",
        "--levels",
        "20,230,1.2,g",
        "--auto-levels",
        "--shadows",
        "20",
        "--highlights",
        "-10",
        "--balance",
        "10,0,-10",
    ]);
    let samples = [
        ("everything", all),
        (
            "inline",
            lines(&[
                "convert",
                "--output=a.webp",
                "--quality=50",
                "--resize=50%",
                "--overwrite",
                "--comment=",
                "--",
                "-weird name.png",
            ]),
        ),
        (
            "resize",
            lines(&[
                "convert",
                "a.png",
                "--resize",
                "x300",
                "--resize",
                "10%:lanczos",
            ]),
        ),
        (
            "skip",
            lines(&[
                "convert",
                "*.png",
                "--skip-existing",
                "-f",
                "gif",
                "--expand",
                "5",
            ]),
        ),
        (
            "rotate",
            lines(&[
                "convert",
                "a.jpg",
                "--rotate",
                "-90",
                "--rotate",
                "33.3:keep:#aabbcc",
            ]),
        ),
        (
            "config",
            lines(&["config", "set", "view.background", "#202020"]),
        ),
        (
            "ocr",
            lines(&[
                "ocr",
                "scan.png",
                "-l",
                "zh-Hans,en",
                "--engine=tesseract",
                "--page",
                "2",
                "--json",
                "-o",
                "scan.json",
            ]),
        ),
        (
            "pin",
            lines(&[
                "pin",
                "shot.png",
                "-c",
                "--at",
                "10,-20",
                "--zoom",
                "150%",
                "--opacity=80",
                "--no-border",
            ]),
        ),
        ("keys", lines(&["config", "set", "keys.Ctrl+G", "fit"])),
        ("unset", lines(&["config", "unset", "tool.1"])),
        ("get", lines(&["config", "get", "slideshow.interval"])),
        ("list", lines(&["config", "list"])),
        ("register", lines(&["register", "--no-settings"])),
        ("version", lines(&["--version"])),
        ("path", lines(&["C:\\照片\\a b.jpg"])),
    ];
    samples
        .into_iter()
        .map(|(name, data)| Sample::new(&format!("args:{name}"), data))
        .collect()
}

/// 5×3 的小图，有不透明的、半透明的和全透明的像素。
fn tiny() -> Bitmap {
    let px = (0..15u32)
        .map(|i| match i % 3 {
            0 => 0xFF00_0000 | ((i * 16) << 16) | ((255 - i * 16) << 8) | 0x40,
            1 => 0x8040_2010,
            _ => 0,
        })
        .collect();
    Bitmap::from_argb(5, 3, px, false)
}

/// 处理之后超过这么多像素，就不再往下编码了：再往后只是在比谁的压缩慢，与解析无关。
const BIG: usize = 2_000_000;

/// 读懂了的 `ocr` 命令：要么列语言，要么有图可认；页码在说好的范围里；语言都是规范的写法。
fn check_ocr(job: &OcrJob) -> Result<(), String> {
    // 列语言就不该有图；不列语言就该有图
    if job.list_languages != job.inputs.is_empty() {
        return Err("既没有输入又不是列语言（或者两样都有）却解析成功了".to_string());
    }
    if job.json && job.single {
        return Err("--json 与 --single 同时有效".to_string());
    }
    if job.page.is_some_and(|page| page >= 100_000) {
        return Err(format!("页码 {:?} 超出范围", job.page));
    }
    for tag in job.languages.iter().flatten() {
        if tag.is_empty() || tag.contains(char::is_whitespace) {
            return Err(format!("语言“{tag}”不是规范的写法"));
        }
    }
    Ok(())
}

fn check(_: &Sample, data: &[u8]) -> Result<(), String> {
    let text = String::from_utf8_lossy(data);
    let args: Vec<OsString> = text.split('\n').map(OsString::from).collect();
    let job = match parse(&args) {
        Ok(Command::Convert(job)) => job,
        Ok(Command::Ocr(job)) => return check_ocr(&job),
        _ => return Ok(()),
    };
    // 读懂了的命令，各项数值都在说好的范围里
    if !(1..=100).contains(&job.quality) {
        return Err(format!("质量 {} 不在 1..=100", job.quality));
    }
    if let Some(colors) = job.colors {
        if !(2..=256).contains(&colors) {
            return Err(format!("颜色数 {colors} 不在 2..=256"));
        }
    }
    if let Some(jobs) = job.jobs {
        if !(1..=64).contains(&jobs) {
            return Err(format!("并行个数 {jobs} 不在 1..=64"));
        }
    }
    if let Some(bytes) = job.max_bytes {
        if bytes == 0 || bytes > u64::from(JpegPrefs::MAX_KB) * 1024 {
            return Err(format!("大小上限 {bytes} 字节不在说好的范围里"));
        }
    }
    if job.inputs.is_empty() {
        return Err("没有输入却解析成功了".to_string());
    }
    // 处理的步骤在小图上走一遍：该报错的报错（尺寸太大、起点在图外），不能 panic
    let mut bmp = tiny();
    for step in &job.steps {
        bmp = match step.apply(bmp) {
            Ok(done) => done,
            Err(_) => return Ok(()),
        };
        if bmp.w.saturating_mul(bmp.h) > BIG {
            return Ok(());
        }
    }
    // 再连编码一起走一遍
    let decoded = Decoded::of(
        vec![Frame {
            bmp: tiny(),
            delay: Duration::ZERO,
        }],
        "PNG",
        None,
    );
    let _ = convert::render(decoded, job.format.unwrap_or(Format::Png), &job.request());
    Ok(())
}

#[test]
fn the_seeds_parse_the_way_they_are_meant_to() {
    for sample in seeds() {
        let text = String::from_utf8(sample.data.clone()).expect("样本是文本");
        let args: Vec<OsString> = text.split('\n').map(OsString::from).collect();
        match (sample.name.as_str(), parse(&args)) {
            (
                "args:everything" | "args:inline" | "args:resize" | "args:skip" | "args:rotate",
                got,
            ) => {
                assert!(
                    matches!(got, Ok(Command::Convert(_))),
                    "{}：{got:?}",
                    sample.name
                );
            }
            ("args:path", got) => assert!(got.is_err(), "{}：{got:?}", sample.name),
            (name, got) => assert!(got.is_ok(), "{name}：{got:?}"),
        }
        check(&sample, &sample.data).unwrap_or_else(|why| panic!("{}：{why}", sample.name));
    }
}

#[test]
fn command_lines_survive_mutation() {
    fuzz::campaign_with_words(&seeds(), 1, WORDS, &check);
}

/// 随机改字节很难凑出“语法对、数值离谱”的命令，所以另外逐个选项把边界上的数填进去：
/// 要么说“超出范围”，要么老老实实做完，不能溢出、不能 panic。
#[test]
fn extreme_numbers_are_refused_or_handled() {
    const EXTREMES: &[&str] = &[
        "0",
        "1",
        "2",
        "7",
        "255",
        "256",
        "1000",
        "32767",
        "32768",
        "65535",
        "65536",
        "2147483647",
        "2147483648",
        "4294967295",
        "4294967296",
        "9223372036854775807",
        "9223372036854775808",
        "-1",
        "-180",
        "-2147483648",
        "0.1",
        "0.05",
        "1e9",
        "1e-9",
        "1e300",
        "-1e300",
        "nan",
        "inf",
        "1.5k",
        "99999999m",
    ];
    // 选项与参数的写法，`{}` 是要填数的地方
    const SHAPES: &[(&str, &str)] = &[
        ("--resize", "{}x{}"),
        ("--resize", "{}x"),
        ("--resize", "x{}"),
        ("--resize", "{}%"),
        ("--fit", "{}"),
        ("--crop", "{},{},{},{}"),
        ("--expand", "{}"),
        ("--expand", "{},{}"),
        ("--expand", "{},{},{},{}"),
        ("--pad", "{}x{}"),
        ("--rotate", "{}"),
        ("--rotate", "{}:keep"),
        ("--rotate", "{}:crop"),
        ("--rotate", "45:expand:#00000000"),
        ("--blur", "{}"),
        ("--sharpen", "{},{},{}"),
        ("--brightness", "{}"),
        ("--contrast", "{}"),
        ("--gamma", "{}"),
        ("--saturation", "{}"),
        ("--hue", "{}"),
        ("--pixelate", "{}"),
        ("--posterize", "{}"),
        ("--denoise", "{},{}"),
        ("--soft-focus", "{},{}"),
        ("--diffuse", "{}"),
        ("--oil-paint", "{},{}"),
        ("--tint", "{},{}"),
        ("--replace-color", "{},{},{},{},{}"),
        ("--levels", "{},{}"),
        ("--levels", "{},{},{}"),
        ("--levels", "{},{},{},r"),
        ("--shadows", "{}"),
        ("--highlights", "{}"),
        ("--balance", "{},{},{}"),
        ("--colors", "{}"),
        ("-q", "{}"),
        ("-j", "{}"),
        ("--page", "{}"),
        ("--page", "{}-{}"),
        ("--page", "{}-"),
        ("--page", "{},{},{}"),
        ("--max-size", "{}"),
        ("--max-size", "{}k"),
    ];
    let mut tried = 0;
    for (option, shape) in SHAPES {
        let holes = shape.matches("{}").count();
        for (i, value) in EXTREMES.iter().enumerate() {
            // 每个位置轮流填这个数，别的位置填个平常的；再来一遍所有位置都填它
            let mut fills: Vec<Vec<&str>> = (0..holes)
                .map(|at| {
                    (0..holes)
                        .map(|hole| if hole == at { *value } else { "3" })
                        .collect()
                })
                .collect();
            fills.push(vec![*value; holes]);
            fills.push(
                (0..holes)
                    .map(|hole| EXTREMES[(i + hole * 7) % EXTREMES.len()])
                    .collect(),
            );
            for fill in fills {
                let mut spec = String::new();
                let mut rest = *shape;
                for part in &fill {
                    let (before, after) = rest.split_once("{}").expect("洞的数目数过了");
                    spec.push_str(before);
                    spec.push_str(part);
                    rest = after;
                }
                spec.push_str(rest);
                let data = lines(&["convert", "in.png", option, &spec]);
                check(&Sample::new("args:extreme", Vec::new()), &data)
                    .unwrap_or_else(|why| panic!("{option} {spec}：{why}"));
                tried += 1;
            }
        }
    }
    assert!(tried > 3000, "只试了 {tried} 种");
}

// ───────────────────────────── 通配符 ─────────────────────────────

/// 教科书上的做法：逐格填表，`*` 吃掉零个或多个字符，`?` 恰好一个。
fn textbook(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let mut row = vec![false; n.len() + 1];
    row[0] = true;
    for &pc in &p {
        let mut next = vec![false; n.len() + 1];
        next[0] = row[0] && pc == '*';
        for j in 1..=n.len() {
            next[j] = match pc {
                '*' => next[j - 1] || row[j],
                '?' => row[j - 1],
                c => row[j - 1] && c == n[j - 1],
            };
        }
        row = next;
    }
    row[n.len()]
}

/// 第一行是模式，其余是名字：每个名字都要和教科书的答案一致。
fn wildcards(_: &Sample, data: &[u8]) -> Result<(), String> {
    let text = String::from_utf8_lossy(data);
    let mut lines = text.split('\n');
    let pattern = lines.next().unwrap_or_default();
    for name in lines {
        let (got, want) = (wildcard_match(pattern, name), textbook(pattern, name));
        if got != want {
            return Err(format!(
                "模式 {pattern:?} 对 {name:?}：匹配说 {got}，教科书说 {want}"
            ));
        }
    }
    Ok(())
}

#[test]
fn wildcards_agree_with_the_textbook() {
    let cases = [
        "*.png\nphoto.PNG\nphoto.png.bak\n.png\npng\n",
        "a*b*c\naXXbYYc\nabc\nacb\naXbc\nab",
        "???.jpg\nabc.jpg\nab.jpg\nabcd.jpg\n中文字.JPG",
        "**a**\nbanana\na\nb\n",
        "*?*\nx\n\nxy",
        "é*\nÉa\né\nea",
        "a*a*a*a*a*b\naaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "\n\nx",
        "İ*\ni̇x\nİx",
    ];
    for case in cases {
        wildcards(&Sample::new("x", Vec::new()), case.as_bytes())
            .unwrap_or_else(|why| panic!("{case:?}：{why}"));
    }
}

const PATTERN_WORDS: &[&[u8]] = &[b"*", b"?", b"\n", b"**", "É".as_bytes(), "İ".as_bytes()];

#[test]
fn wildcards_survive_mutation() {
    let samples: Vec<Sample> = [
        "*.png\nphoto.PNG\nphoto.png.bak\n.png\npng",
        "a*b*c\naXXbYYc\nabc\nacb\naXbc\nab",
        "???.jpg\nabc.jpg\nab.jpg\nabcd.jpg\n中文字.JPG",
        "**a**\nbanana\na\nb",
        "é*\nÉa\né\nea\nİx",
    ]
    .iter()
    .map(|text| Sample::new("wildcard:x", text.as_bytes().to_vec()))
    .collect();
    fuzz::campaign_with_words(&samples, 1, PATTERN_WORDS, &wildcards);
}

#[test]
#[ignore = "重现一份存下来的数据：见 fuzz::replay 的说明"]
fn replay() {
    fuzz::replay(&check);
}
