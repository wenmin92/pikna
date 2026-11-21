//! 构建脚本：给 Windows 的可执行文件嵌入图标、版本信息与清单（manifest）。
//!
//! 资源脚本（.rc）在这里现写，好把 `Cargo.toml` 里的版本号带进去；图标与清单是 `resources/` 里的文件。
//! 图标由 `tools/make-icon.py` 生成。其他平台什么也不做。

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=resources/imago.ico");
    println!("cargo:rerun-if-changed=resources/imago.manifest");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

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
            VALUE "FileDescription", "imago - image viewer"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "imago"
            VALUE "OriginalFilename", "imago.exe"
            VALUE "ProductName", "imago"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#,
        icon = path("imago.ico"),
        manifest = path("imago.manifest"),
    );

    let rc = out_dir.join("imago.rc");
    fs::write(&rc, script).expect("无法写出资源脚本");
    // 缺少资源编译器（rc.exe 或 windres）就让构建失败：没有图标与清单的发布版是残次品
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .expect("嵌入资源失败（需要 rc.exe 或 windres）");
}
