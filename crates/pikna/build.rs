//! 构建脚本：
//!
//! - 把 `i18n/<语言>.tsv` 压成语言包（格式见 `src/i18n.rs`）；
//! - 给 Windows 的可执行文件嵌入图标、版本信息与清单（manifest）：资源脚本（.rc）在这里现写，
//!   好把 `Cargo.toml` 里的版本号带进去；图标与清单是 `resources/` 里的文件。图标由 `tools/make-icon.py` 生成。
//!   其他平台不做这一步。

use std::env;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;

use flate2::write::DeflateEncoder;
use flate2::Compression;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=i18n");
    println!("cargo:rerun-if-changed=resources/pikna.ico");
    println!("cargo:rerun-if-changed=resources/pikna.manifest");

    // 加一种语言：在这里加一行，放一份 `i18n/<语言>.tsv`，并在 `src/i18n.rs` 里认出它
    language_pack("en");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }
}

/// 语言包：`i18n/<语言>.tsv` → `OUT_DIR/<语言>.pack`。没有 tsv 就是一个空包。
fn language_pack(lang: &str) {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let tsv = fs::read_to_string(manifest_dir.join("i18n").join(format!("{lang}.tsv")))
        .unwrap_or_default();
    let pack = make_pack(lang, &tsv);
    fs::write(out_dir.join(format!("{lang}.pack")), pack).expect("无法写出语言包");
}

/// tsv 的一行：原文 TAB 译文（第三列起是给人看的备注，不进包）。`#` 开头的行与空行跳过；
/// 译文是空的表示还没翻译，也不进包。
fn make_pack(lang: &str, tsv: &str) -> Vec<u8> {
    let mut entries: Vec<(u32, String, String)> = Vec::new();
    for (number, line) in tsv.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = format!("{lang}.tsv 第 {} 行", number + 1); // i18n: keep
        let mut columns = line.split('\t');
        let key = unescape(columns.next().unwrap_or_default(), &at);
        let value = unescape(columns.next().unwrap_or_default(), &at);
        if value.is_empty() {
            continue;
        }
        assert!(
            !key.contains('\0') && !value.contains('\0'),
            "{at}：不能含 NUL"
        );
        entries.push((fnv1a(&key), key, value));
    }
    entries.sort_by_key(|entry| entry.0);
    for pair in entries.windows(2) {
        assert!(
            pair[0].0 != pair[1].0,
            "{lang}.tsv：这两条原文的哈希相同（重复了，或者碰巧撞上）：{:?} 与 {:?}",
            pair[0].1,
            pair[1].1
        );
    }

    let mut raw = Vec::new();
    for (_, _, value) in &entries {
        raw.extend_from_slice(value.as_bytes());
        raw.push(0);
    }
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(&raw).expect("压缩语言包");
    let packed = encoder.finish().expect("压缩语言包");

    let mut pack = Vec::with_capacity(12 + entries.len() * 4 + packed.len());
    pack.extend_from_slice(b"PKI1");
    pack.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    pack.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    for (hash, _, _) in &entries {
        pack.extend_from_slice(&hash.to_le_bytes());
    }
    pack.extend_from_slice(&packed);
    pack
}

/// `\\`、`\n`、`\t`、`\#` 还原成本来的字符；别的反斜杠写法是笔误，停下来。
/// （原文本身以 `#` 开头时，行首要写 `\#`，不然整行被当成注释。）
fn unescape(text: &str, at: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('#') => out.push('#'),
            other => panic!("{at}：不认识的转义 \\{}", other.unwrap_or(' ')),
        }
    }
    out
}

/// FNV-1a（32 位）。`src/i18n.rs` 里有同样的一份，那边的测试核对两边一致。
fn fnv1a(text: &str) -> u32 {
    let mut hash = 0x811c_9dc5_u32;
    for byte in text.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn windows_resources() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    // rc 的字符串里反斜杠是转义符，路径统一写成正斜杠
    let path = |name: &str| {
        manifest_dir
            .join("resources")
            .join(name)
            .display()
            .to_string()
            .replace('\\', "/")
    };

    let (major, minor, patch) = (
        env::var("CARGO_PKG_VERSION_MAJOR").unwrap(),
        env::var("CARGO_PKG_VERSION_MINOR").unwrap(),
        env::var("CARGO_PKG_VERSION_PATCH").unwrap(),
    );
    let version = format!("{major}.{minor}.{patch}");

    // 只用 ASCII：rc.exe 与 windres 对非 ASCII 字符的代码页看法不一致。
    // 数值常量都写成字面量，免得依赖各家工具链的 winver.h。
    let script = format!(
        r#"1 ICON "{icon}"
1 24 "{manifest}"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "FileDescription", "pikna - image viewer"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "pikna"
            VALUE "OriginalFilename", "pikna.exe"
            VALUE "ProductName", "pikna"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#,
        icon = path("pikna.ico"),
        manifest = path("pikna.manifest"),
    );

    let rc = out_dir.join("pikna.rc");
    fs::write(&rc, script).expect("无法写出资源脚本");
    // 缺少资源编译器（rc.exe 或 windres）就让构建失败：没有图标与清单的发布版是残次品
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .expect("嵌入资源失败（需要 rc.exe 或 windres）");
}
