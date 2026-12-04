#!/usr/bin/env python3
"""中英文档的对齐检查（tools/site/build.py 用它）。

文档有两份：中文在 docs/ 与仓库根，英文在 docs/en/（以及仓库根的 README.md / README.zh-CN.md 这一对）。
译文迟早会被改丢，所以建站时核对两件事：

  1. 结构对得上（错误，会让建站失败）：标题的层级与章节号、表格的行列数、代码块的个数与语种、
     图片的文件名、列表项的个数、由程序生成的段落标记，按“节”逐一比较。译文可以改写句子，
     但不能少一节、少一行表格、少一条列表项。
  2. 译文没有过期（只提醒，不拦截）：英文页末尾有一行 `<!-- translated-from: 12 位十六进制 -->`，
     记着它是照哪一版中文译的（中文全文去掉生成段、换行统一后的 SHA-256 前 12 位）。
     中文改了而英文没跟着看过，这个戳就对不上，建站时提醒；看过、改好了，运行
     `python tools/site/build.py --stamp` 重新盖戳。

结构对得上不等于译对了，那是人（和审校）的事；这里只管最容易悄悄坏掉的那一半。
"""
from __future__ import annotations

import hashlib
import posixpath
import re
from dataclasses import dataclass, field

# 使用说明里由程序生成的段落（见 crates/pikna/src/docs_tests.rs）：两种语言各自由测试核对，不算人译的内容
GENERATED_BLOCK = re.compile(r"<!--\s*generated:[^\s>]+\s*-->.*?<!--\s*/generated\s*-->", re.S)
GENERATED_OPEN = re.compile(r"<!--\s*generated:(?P<name>[^\s>]+)\s*-->")
STAMP = re.compile(r"\n*<!--\s*translated-from:\s*(?P<hash>[0-9a-f]{12})\s*-->\s*\Z")
LEADING_NUMBER = re.compile(r"^\s*(\d+)\.")


@dataclass
class Section:
    """一节：一个标题加上它下面（到下一个标题之前）的内容。第 0 节是第一个标题之前的部分。"""

    level: int
    title: str
    tables: list[tuple[int, int]] = field(default_factory=list)  # (行数，列数)
    fences: list[str] = field(default_factory=list)  # 代码块的语种标记
    images: list[str] = field(default_factory=list)  # 图片的文件名（不含目录：中英文各用各的文件夹）
    items: int = 0  # 列表项（含嵌套）
    generated: list[str] = field(default_factory=list)  # 生成段的名字

    @property
    def number(self) -> str | None:
        found = LEADING_NUMBER.match(self.title)
        return found.group(1) if found else None


def inline_text(token) -> str:
    out = []
    for child in token.children or []:
        if child.type in ("text", "code_inline"):
            out.append(child.content)
        elif child.type in ("softbreak", "hardbreak"):
            out.append(" ")
    return "".join(out)


def sections(md, text: str) -> list[Section]:
    out = [Section(0, "")]
    table: list[int] | None = None
    tokens = md.parse(text.replace("\r\n", "\n"), {})
    for i, tok in enumerate(tokens):
        kind = tok.type
        if kind == "heading_open":
            out.append(Section(int(tok.tag[1]), inline_text(tokens[i + 1])))
        elif kind == "table_open":
            table = [0, 0]
        elif table is not None and kind == "tr_open":
            table[0] += 1
        elif table is not None and kind == "th_open" and table[0] == 1:
            table[1] += 1
        elif table is not None and kind == "table_close":
            out[-1].tables.append((table[0], table[1]))
            table = None
        elif kind == "fence":
            out[-1].fences.append(tok.info.strip())
        elif kind == "list_item_open":
            out[-1].items += 1
        elif kind == "html_block":
            out[-1].generated += [m.group("name") for m in GENERATED_OPEN.finditer(tok.content)]
        elif kind == "inline":
            for child in tok.children or []:
                if child.type == "image":
                    out[-1].images.append(posixpath.basename(str(child.attrGet("src") or "")))
    return out


def describe(parts: list[Section], index: int) -> str:
    if index >= len(parts):
        return "（没有了）"
    part = parts[index]
    return f"“{part.title}”（h{part.level}）"


def compare(md, zh_text: str, en_text: str) -> list[str]:
    """两份文档结构上的差别，一条一句话；没有差别就是空的。"""
    zh, en = sections(md, zh_text), sections(md, en_text)
    zh_levels, en_levels = [s.level for s in zh], [s.level for s in en]
    if zh_levels != en_levels:
        first = next((i for i, (a, b) in enumerate(zip(zh_levels, en_levels)) if a != b), min(len(zh), len(en)))
        return [
            f"标题的层级对不上：中文有 {len(zh) - 1} 个标题，英文有 {len(en) - 1} 个；"
            f"第一处不同是第 {first} 个标题，中文是 {describe(zh, first)}，英文是 {describe(en, first)}"
        ]
    problems: list[str] = []
    for z, e in zip(zh, en):
        where = f"“{z.title}” 一节（英文 “{e.title}”）" if z.title else "文档开头（第一个标题之前）"
        for what, a, b in (
            ("章节号", z.number, e.number),
            ("表格的行列数", z.tables, e.tables),
            ("代码块的语种", z.fences, e.fences),
            ("图片", z.images, e.images),
            ("列表项的个数", z.items, e.items),
            ("生成段", z.generated, e.generated),
        ):
            if a != b:
                problems.append(f"{where}：{what}对不上，中文是 {a}，英文是 {b}")
    return problems


def fingerprint(zh_text: str) -> str:
    """中文原文的指纹：去掉生成段、统一换行、去掉每行行尾的空白与首尾空行。"""
    text = GENERATED_BLOCK.sub("", zh_text.replace("\r\n", "\n"))
    text = "\n".join(line.rstrip() for line in text.strip().splitlines())
    return hashlib.sha256(text.encode("utf-8")).hexdigest()[:12]


def read_stamp(en_text: str) -> str | None:
    found = STAMP.search(en_text.replace("\r\n", "\n"))
    return found.group("hash") if found else None


def with_stamp(en_text: str, digest: str) -> str:
    """把戳写在英文页的末尾（已有的换掉）：前面空一行，文件以换行结尾。"""
    body = STAMP.sub("", en_text.replace("\r\n", "\n")).rstrip("\n")
    return f"{body}\n\n<!-- translated-from: {digest} -->\n"


def selftest(md) -> list[str]:
    failures: list[str] = []

    def check(name: str, got, want) -> None:
        if got != want:
            failures.append(f"parity {name}：得到 {got!r}，应为 {want!r}")

    base_zh = "# 标题\n\n简介\n\n## 1. 一\n\n- 甲\n- 乙\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```text\nx\n```\n\n![图](images/a.jpg)\n\n## 2. 二\n"
    base_en = "# Title\n\nIntro\n\n## 1. One\n\n- A\n- B\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```text\ny\n```\n\n![pic](images/en/a.jpg)\n\n## 2. Two\n"
    check("同构不报", compare(md, base_zh, base_en), [])
    check("换行风格不影响", compare(md, base_zh.replace("\n", "\r\n"), base_en), [])
    check("少一条列表项", len(compare(md, base_zh, base_en.replace("- B\n", ""))), 1)
    check("表格少一列", len(compare(md, base_zh, base_en.replace("| a | b |\n|---|---|\n| 1 | 2 |", "| a |\n|---|\n| 1 |"))), 1)
    check("代码块语种不同", len(compare(md, base_zh, base_en.replace("```text", "```sh"))), 1)
    check("图片文件名不同", len(compare(md, base_zh, base_en.replace("a.jpg", "b.jpg"))), 1)
    check("少一节", len(compare(md, base_zh, base_en.replace("## 2. Two\n", ""))), 1)
    check("章节号不同", len(compare(md, base_zh, base_en.replace("## 2. Two", "## 3. Two"))), 1)
    gen_zh = base_zh + "\n<!-- generated:keys -->\n| k |\n|---|\n| v |\n<!-- /generated -->\n"
    check("缺生成段", len(compare(md, gen_zh, base_en)), 2)  # 生成段名字，外加里面那张表

    # 指纹：生成段、换行风格、行尾空白都不改变它；正文一变就变
    check("指纹稳定", fingerprint(gen_zh), fingerprint(base_zh))
    check("指纹不受换行影响", fingerprint(base_zh.replace("\n", "\r\n")), fingerprint(base_zh))
    check("指纹不受行尾空白影响", fingerprint(base_zh.replace("简介", "简介  ")), fingerprint(base_zh))
    check("正文变了指纹变", fingerprint(base_zh.replace("甲", "丙")) != fingerprint(base_zh), True)
    check("指纹是 12 位", len(fingerprint(base_zh)), 12)

    # 戳：写进去读得出来，重写会换掉旧的，不会越盖越多
    stamped = with_stamp(base_en, "0123456789ab")
    check("读戳", read_stamp(stamped), "0123456789ab")
    check("没有戳", read_stamp(base_en), None)
    check("重盖", with_stamp(stamped, "ba9876543210").count("translated-from"), 1)
    check("重盖读新的", read_stamp(with_stamp(stamped, "ba9876543210")), "ba9876543210")
    check("盖戳不改正文", with_stamp(stamped, "0123456789ab").startswith(base_en.rstrip("\n")), True)
    check("盖了戳结构不变", compare(md, base_zh, stamped), [])
    return failures
