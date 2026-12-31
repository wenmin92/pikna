#!/usr/bin/env python3
"""发布流水线（.github/workflows/release.yml，Issue #13）用的几个小工具；本机也能跑。

    python tools/release.py plan   [--ref refs/tags/v0.1.0] [--github-output FILE]
    python tools/release.py notes  --repo wenmin92/pikna --tag v0.1.0 [--dist DIR] [--out FILE]
    python tools/release.py sums   DIR
    python tools/release.py leaks  FILE...
    python tools/release.py --selftest

plan    读根 Cargo.toml 里的版本号，核对：标签（若是打标签触发的）就是 v<版本号>；CHANGELOG.md 里有这个版本
        的一节；正式版的那一节不再写着 (unreleased)。不通过就以非零退出，什么都没发出去之前就停下。
        通过则把 version、prerelease 写进 --github-output（GITHUB_OUTPUT）。
notes   生成 GitHub Release 的说明：CHANGELOG 里那一版的一节（相对链接改成指向这个标签的绝对链接），
        再加下载表、校验和的用法、没有签名的说明。预发布版（版本号带 -rc.1 之类）取的是它那个版本的一节。
sums    给目录里的每个文件算 SHA-256，写成 sha256sum 认得的 SHA256SUMS。
leaks   成品里不许带着构建机的目录（用户名、CARGO_HOME、检出目录）：比如源码路径没有被重映射，
        panic 信息里就会留下它们。有就失败。
"""
import argparse
import hashlib
import os
import re
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# MAJOR.MINOR.PATCH，预发布版后面可以跟 -rc.1 之类（CONTRIBUTING.md 的“版本号”一节）
VERSION_RE = re.compile(r"^(\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z][0-9A-Za-z.-]*)?$")

# 包的文件名里“系统”那一段对应的说法（Release 说明里的下载表用）
PLATFORMS = [
    ("windows-x86_64.zip", "Windows, 64-bit", "`pikna.exe`, `pikna.com` (for terminals), `README.txt`, `LICENSE`, `THIRD-PARTY-NOTICES.txt`"),
    ("linux-x86_64.tar.gz", "Linux, x86_64 (glibc 2.28 or newer)", "`pikna`, `README.txt`, `pikna.desktop`, `pikna.png`, `LICENSE`, `THIRD-PARTY-NOTICES.txt`"),
    ("linux-aarch64.tar.gz", "Linux, ARM64 (glibc 2.28 or newer)", "`pikna`, `README.txt`, `pikna.desktop`, `pikna.png`, `LICENSE`, `THIRD-PARTY-NOTICES.txt`"),
    ("macos-aarch64.zip", "macOS, Apple silicon", "`Pikna.app`"),
]


def workspace_version(cargo_toml: str) -> str:
    """根 Cargo.toml 的 [workspace.package] 里的 version。"""
    section = None
    for line in cargo_toml.splitlines():
        s = line.strip()
        if s.startswith("["):
            section = s
            continue
        if section == "[workspace.package]":
            m = re.match(r'version\s*=\s*"([^"]+)"', s)
            if m:
                return m.group(1)
    raise SystemExit("Cargo.toml 的 [workspace.package] 里没有 version")


def split_version(version: str):
    """(基础版本号 X.Y.Z, 是不是预发布版)；不合规矩就退出。"""
    m = VERSION_RE.match(version)
    if not m:
        raise SystemExit(f"版本号 {version!r} 不是 X.Y.Z 或 X.Y.Z-rc.N 的写法")
    return f"{m.group(1)}.{m.group(2)}.{m.group(3)}", bool(m.group(4))


def changelog_section(changelog: str, base: str):
    """CHANGELOG 里 `## <base> …` 那一节：(标题行, 正文)；没有则为 None。"""
    lines = changelog.splitlines()
    start = next(
        (i for i, line in enumerate(lines) if re.match(rf"^##\s+{re.escape(base)}(\s|$)", line)),
        None,
    )
    if start is None:
        return None
    end = next((j for j in range(start + 1, len(lines)) if lines[j].startswith("## ")), len(lines))
    return lines[start], "\n".join(lines[start + 1 : end]).strip("\n")


def plan(ref: str, cargo_toml: str, changelog: str) -> dict:
    """核对版本号、标签与更新日志；返回 version、base、prerelease、tag、errors、warnings。"""
    version = workspace_version(cargo_toml)
    base, prerelease = split_version(version)
    tag = ref[len("refs/tags/") :] if ref.startswith("refs/tags/") else None
    errors, warnings = [], []
    if tag is not None and tag != f"v{version}":
        errors.append(
            f"标签是 {tag}，而 Cargo.toml 里的版本是 {version}：要打标签的提交，就是改版本号的那个提交（见 CONTRIBUTING.md）"
        )
    section = changelog_section(changelog, base)
    if section is None:
        # 手动演练（没有标签）只是提醒；真发布没有更新日志就不行
        (errors if tag is not None else warnings).append(f"CHANGELOG.md 里没有 {base} 这一节")
    elif tag is not None and not prerelease and "unreleased" in section[0].lower():
        errors.append(f"CHANGELOG.md 里 {base} 那一节的标题还写着 (unreleased)，正式版要换成发布日期")
    return {
        "version": version,
        "base": base,
        "prerelease": prerelease,
        "tag": tag,
        "errors": errors,
        "warnings": warnings,
    }


def absolute_links(markdown: str, repo: str, tag: str) -> str:
    """仓库里的相对链接在 Release 页面上是断的：改成指向这个标签的那一版文件的绝对链接。"""

    def fix(m):
        target = m.group(1)
        if target.startswith("./"):
            target = target[2:]
        return f"](https://github.com/{repo}/blob/{tag}/{target})"

    return re.sub(r"\]\((?!https?://|#|mailto:)([^)\s]+)\)", fix, markdown)


def release_notes(repo: str, tag: str, version: str, changelog: str, files: list) -> str:
    """GitHub Release 的说明（英文）。`files` 是要发布的文件名。"""
    base, prerelease = split_version(version)
    section = changelog_section(changelog, base)
    body = absolute_links(section[1], repo, tag) if section else ""
    out = []
    if prerelease:
        out.append(
            f"> **Pre-release `{version}`**: a build to try out and to report problems with, "
            f"not the final {base}. Things may still change before it."
        )
    if body:
        out.append(body)

    rows = []
    for suffix, system, inside in PLATFORMS:
        for name in files:
            if name.endswith(suffix):
                rows.append(f"| {system} | `{name}` | {inside} |")
    known = {n for n in files for suffix, _, _ in PLATFORMS if n.endswith(suffix)}
    rows += [f"| | `{n}` | |" for n in sorted(files) if n not in known and n != "SHA256SUMS"]
    if rows:
        out.append("### Downloads\n\n| System | File | What is inside |\n| --- | --- | --- |\n" + "\n".join(rows))

    out.append(
        "### Checking a download\n\n"
        "`SHA256SUMS` lists the SHA-256 checksum of every file above. Compare the one for the file you "
        "downloaded with `sha256sum <file>` (Linux), `shasum -a 256 <file>` (macOS) or "
        "`Get-FileHash <file>` (PowerShell / `pwsh`)."
    )
    out.append(
        "### First run\n\n"
        "These builds are not code-signed or notarized, so Windows SmartScreen and macOS Gatekeeper ask you to "
        f"confirm the first launch. [Installation](https://github.com/{repo}/blob/{tag}/docs/en/install.md) "
        "explains what to click, how to put the program where you want it, and what Linux needs besides the "
        "program itself."
    )
    return "\n\n".join(out) + "\n"


def sums(directory: Path) -> str:
    """目录里每个文件一行：`<sha256>  <文件名>`（sha256sum -c 认得的格式）。"""
    lines = []
    for f in sorted(p for p in directory.iterdir() if p.is_file() and p.name != "SHA256SUMS"):
        h = hashlib.sha256()
        with open(f, "rb") as fh:
            for chunk in iter(lambda: fh.read(1 << 20), b""):
                h.update(chunk)
        lines.append(f"{h.hexdigest()}  {f.name}")
    return "\n".join(lines) + "\n" if lines else ""


def builder_paths() -> list:
    """构建机上不该出现在成品里的目录：家目录、CARGO_HOME、RUSTUP_HOME、检出目录。"""
    paths = set()
    for key in ("HOME", "USERPROFILE", "CARGO_HOME", "RUSTUP_HOME", "GITHUB_WORKSPACE"):
        value = os.environ.get(key)
        if value and len(value) >= 6:
            paths.add(value.rstrip("/\\"))
    home = os.path.expanduser("~")
    if len(home) >= 6:
        paths.add(home.rstrip("/\\"))
    found = set()
    for p in paths:
        # 同一个目录在成品里可能写成正斜杠，也可能写成反斜杠
        found.update({p, p.replace("\\", "/"), p.replace("/", "\\")})
    return sorted(found)


def leaks(files: list, needles: list) -> list:
    """每个文件里，哪些目录被原样写进去了：[(文件, 目录, 次数)]。"""
    hits = []
    for f in files:
        data = Path(f).read_bytes()
        for n in needles:
            count = data.count(n.encode("utf-8"))
            if count:
                hits.append((str(f), n, count))
    return hits


# ---- 命令行 ------------------------------------------------------------------------------


def cmd_plan(args) -> int:
    result = plan(
        args.ref,
        (ROOT / "Cargo.toml").read_text(encoding="utf-8"),
        (ROOT / "CHANGELOG.md").read_text(encoding="utf-8"),
    )
    for w in result["warnings"]:
        print(f"注意：{w}")
    for e in result["errors"]:
        print(f"错误：{e}")
        print(f"::error::{e}")
    if result["errors"]:
        return 1
    kind = "预发布版" if result["prerelease"] else "正式版"
    print(f"版本 {result['version']}（{kind}），标签 {result['tag'] or '（没有：手动演练，不会发布）'}")
    if args.github_output:
        with open(args.github_output, "a", encoding="utf-8") as out:
            out.write(f"version={result['version']}\n")
            out.write(f"prerelease={'true' if result['prerelease'] else 'false'}\n")
    return 0


def cmd_notes(args) -> int:
    version = args.tag[1:] if args.tag.startswith("v") else args.tag
    files = sorted(p.name for p in Path(args.dist).iterdir() if p.is_file()) if args.dist else []
    text = release_notes(
        args.repo,
        args.tag,
        version,
        (ROOT / "CHANGELOG.md").read_text(encoding="utf-8"),
        files,
    )
    if args.out:
        Path(args.out).write_text(text, encoding="utf-8")
    else:
        sys.stdout.write(text)
    return 0


def cmd_sums(args) -> int:
    text = sums(Path(args.dir))
    if not text:
        print("错误：目录里没有文件", file=sys.stderr)
        return 1
    (Path(args.dir) / "SHA256SUMS").write_text(text, encoding="utf-8", newline="\n")
    sys.stdout.write(text)
    return 0


def cmd_leaks(args) -> int:
    needles = builder_paths()
    hits = leaks(args.files, needles)
    if not hits:
        print(f"ok    {len(args.files)} 个文件里没有构建机的目录（查了 {len(needles)} 种写法）")
        return 0
    for f, n, count in hits:
        print(f"FAIL  {f}: 带着构建机的目录 {n!r}，{count} 处")
    print("      源码路径没有被重映射（tools/size-gate.ps1 的 Get-RemapFlags）；panic 信息里会留着这些目录")
    return 1


# ---- 自检 --------------------------------------------------------------------------------

SAMPLE_CARGO = """[workspace]
members = ["crates/a"]

[workspace.package]
version = "0.1.0"
edition = "2021"
"""

SAMPLE_CHANGELOG = """# Changelog

Intro.

## 0.2.0 (unreleased)

Newer things.

## 0.1.0 (2026-12-20)

First paragraph with a [guide](docs/en/usage.md#top) and [site](https://example.org/x) and [here](#local).

### Added

- One.
- Two, see [Install](./docs/en/install.md).

## 0.0.9 (2026-01-01)

Old.
"""


def selftest() -> int:
    ok = True

    def check(cond, what):
        nonlocal ok
        print(("ok    " if cond else "FAIL  ") + what)
        ok = ok and bool(cond)

    check(workspace_version(SAMPLE_CARGO) == "0.1.0", "读到 [workspace.package] 里的版本")
    check(split_version("0.1.0") == ("0.1.0", False), "正式版")
    check(split_version("0.1.0-rc.1") == ("0.1.0", True), "预发布版")
    for bad in ("0.1", "v0.1.0", "0.1.0-", "1.2.3.4"):
        try:
            split_version(bad)
            check(False, f"{bad!r} 应当被拒绝")
        except SystemExit:
            check(True, f"{bad!r} 被拒绝")

    head, body = changelog_section(SAMPLE_CHANGELOG, "0.1.0")
    check(head.startswith("## 0.1.0") and "First paragraph" in body and "Old." not in body, "取出 0.1.0 那一节")
    check(changelog_section(SAMPLE_CHANGELOG, "0.1") is None, "0.1 不会匹配 0.1.0")
    check(changelog_section(SAMPLE_CHANGELOG, "0.3.0") is None, "没有的版本为 None")

    good = plan("refs/tags/v0.1.0", SAMPLE_CARGO, SAMPLE_CHANGELOG)
    check(not good["errors"] and good["version"] == "0.1.0" and not good["prerelease"], "标签与版本一致就通过")
    wrong = plan("refs/tags/v0.1.1", SAMPLE_CARGO, SAMPLE_CHANGELOG)
    check(len(wrong["errors"]) == 1, "标签与版本不一致就失败")
    dry = plan("refs/heads/main", SAMPLE_CARGO, SAMPLE_CHANGELOG)
    check(not dry["errors"] and dry["tag"] is None, "没有标签（手动演练）不检查标签")
    no_section = plan("refs/tags/v0.1.0", SAMPLE_CARGO, "# Changelog\n\n## 0.2.0 (unreleased)\n")
    check(len(no_section["errors"]) == 1, "真发布缺更新日志就失败")
    dry_no_section = plan("refs/heads/main", SAMPLE_CARGO, "# Changelog\n")
    check(not dry_no_section["errors"] and dry_no_section["warnings"], "演练缺更新日志只是提醒")
    unreleased = SAMPLE_CHANGELOG.replace("## 0.1.0 (2026-12-20)", "## 0.1.0 (unreleased)")
    check(len(plan("refs/tags/v0.1.0", SAMPLE_CARGO, unreleased)["errors"]) == 1, "正式版不许还写着 unreleased")
    rc_cargo = SAMPLE_CARGO.replace('version = "0.1.0"', 'version = "0.1.0-rc.1"')
    rc = plan("refs/tags/v0.1.0-rc.1", rc_cargo, unreleased)
    check(not rc["errors"] and rc["prerelease"], "预发布版可以还写着 unreleased")

    fixed = absolute_links(body, "o/r", "v0.1.0")
    check("](https://github.com/o/r/blob/v0.1.0/docs/en/usage.md#top)" in fixed, "相对链接改成绝对的")
    check("](https://github.com/o/r/blob/v0.1.0/docs/en/install.md)" in fixed, "./ 开头的也改")
    check("](https://example.org/x)" in fixed and "](#local)" in fixed, "外部链接与页内锚点不动")

    names = [
        "pikna-0.1.0-linux-x86_64.tar.gz",
        "pikna-0.1.0-windows-x86_64.zip",
        "pikna-0.1.0-macos-aarch64.zip",
        "SHA256SUMS",
        "notes-extra.txt",
    ]
    text = release_notes("o/r", "v0.1.0", "0.1.0", SAMPLE_CHANGELOG, names)
    check("### Downloads" in text and "| Windows, 64-bit | `pikna-0.1.0-windows-x86_64.zip` |" in text, "说明里有下载表")
    check("`README.txt`" in text.split("| Windows, 64-bit |", 1)[1].splitlines()[0], "Windows zip 的内容清单里有 README.txt")
    linux_row = text.split("| Linux, x86_64 (glibc 2.28 or newer) |", 1)[1].splitlines()[0]
    check(all(p in linux_row for p in ("`README.txt`", "`pikna.desktop`", "`pikna.png`")), "Linux tar.gz 的内容清单里有说明、桌面入口与图标")
    check("`notes-extra.txt`" in text and "`SHA256SUMS` |" not in text, "不认识的文件也列出，校验和文件不列在表里")
    check("Pre-release" not in text, "正式版没有预发布的提示")
    check("blob/v0.1.0/docs/en/install.md" in text, "指向这个标签的安装指南")
    rc_text = release_notes("o/r", "v0.1.0-rc.1", "0.1.0-rc.1", SAMPLE_CHANGELOG, names)
    check(rc_text.startswith("> **Pre-release `0.1.0-rc.1`**"), "预发布版的说明开头有提示")

    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        # 两个众所周知的 SHA-256 测试向量：“abc”与空串
        (d / "b.zip").write_bytes(b"")
        (d / "a.zip").write_bytes(b"abc")
        got = sums(d).splitlines()
        check(
            got
            == [
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  a.zip",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  b.zip",
            ],
            "校验和按文件名排序，格式是 sha256sum 的",
        )
        (d / "SHA256SUMS").write_text("x")
        check(len(sums(d).splitlines()) == 2, "校验和文件自己不参与计算")

        clean = d / "clean.bin"
        clean.write_bytes(b"nothing to see here \x00\x01")
        dirty = d / "dirty.bin"
        dirty.write_bytes(b"panic at C:\\Users\\someone\\.cargo\\registry\\src\\x.rs and /home/someone/.cargo")
        needles = ["C:\\Users\\someone", "/home/someone"]
        check(leaks([clean], needles) == [], "干净的文件查不出")
        found = leaks([dirty], needles)
        check([n for _, n, _ in found] == ["C:\\Users\\someone", "/home/someone"], "带着家目录的文件查得出")
    check(all("\\" in p or "/" in p for p in builder_paths()), "构建机目录的清单里都是路径")

    print("selftest ok" if ok else "selftest FAILED")
    return 0 if ok else 1


def main() -> int:
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    if len(sys.argv) == 2 and sys.argv[1] == "--selftest":
        return selftest()
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("plan")
    p.add_argument("--ref", default=os.environ.get("GITHUB_REF", ""), help="GITHUB_REF，如 refs/tags/v0.1.0")
    p.add_argument("--github-output", default=None, help="把 version、prerelease 追加写进这个文件（GITHUB_OUTPUT）")
    p.set_defaults(func=cmd_plan)
    p = sub.add_parser("notes")
    p.add_argument("--repo", required=True, help="OWNER/REPO")
    p.add_argument("--tag", required=True)
    p.add_argument("--dist", default=None, help="放着要发布的文件的目录（下载表按它列）")
    p.add_argument("--out", default=None)
    p.set_defaults(func=cmd_notes)
    p = sub.add_parser("sums")
    p.add_argument("dir")
    p.set_defaults(func=cmd_sums)
    p = sub.add_parser("leaks")
    p.add_argument("files", nargs="+")
    p.set_defaults(func=cmd_leaks)
    args = parser.parse_args()
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
