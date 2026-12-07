#!/usr/bin/env python3
"""英文文本的守门：术语、拼写，以及英文文档里残留的汉字。

同一个概念，界面（语言包 en.tsv）、命令行帮助与英文文档里要用同一个说法。术语表是
tools/i18n/glossary.tsv（格式见文件开头的注释）。这里检查三件事：

  标签    语言包里原文恰好是术语（或术语加“…”）的条目——菜单项、按钮、命令名、设置名，用户一眼看到的那种——
          译文必须是术语表给的写法。长句子可以意译，不查。
  避免    术语表里“不许这么写”的（含美式拼写与撇号的规则）：语言包的全部译文、英文文档的正文里都不许出现。
          正文 = 去掉代码块与行内代码之后的文字：命令、键名、示例不归它管。
  汉字    英文文档的正文里不许有汉字（链接的目标也算：指向中文页的链接就是还没译完）。
          还没译完的文件登记在 HAN_PENDING 里，名单只会缩短：干净了就得删掉，不删也算错。
          有意留着汉字的行（比如英文自述开头指向中文版的链接），在那一行里写 <!-- i18n: keep -->。

它由 migrate.py 的 check 与 selftest 调用（CI 每次推送都在跑），也能单独查：
  python tools/i18n/migrate.py glossary
"""

import re
import tempfile
from dataclasses import dataclass
from pathlib import Path

GLOSSARY = Path("tools/i18n/glossary.tsv")
# 英文文档：目录（递归找 *.md）或文件。仓库根的 README.md 与 CONTRIBUTING.md 是英文的，中文版叫 *.zh-CN.md；
# CHANGELOG.md 只有英文一份（更新日志面向全球用户，不另写中文版）
ENGLISH_DOCS = ["docs/en", "README.md", "CONTRIBUTING.md", "CHANGELOG.md"]
# 正文里还留着汉字的英文文件（多半是指向中文页的链接）。译完一页就删一项；全删光之后这张名单就不该再有人写。
HAN_PENDING: set[str] = set()

# 汉字，加上中文才用的标点：日文汉字、全角的标点与符号块（、。《》「」全角逗号冒号分号问号括号波浪线）。
# 英文里也用的弯引号 “” 与省略号、间隔号、乘号不在其中。
HAN = re.compile(r"[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\u3000-\u303f\uff00-\uffef]")
# 标签结尾的省略号（菜单项“另存为…”）
ELLIPSIS = re.compile(r"(?:…|\.\.\.)\s*$")
FENCE_OPEN = re.compile(r"^ {0,3}(`{3,}|~{3,})")
# 行内代码：一串反引号开头，同样长的一串反引号收尾
INLINE_CODE = re.compile(r"(?<!`)(`+)(?!`).+?(?<!`)\1(?!`)")
HTML_COMMENT = re.compile(r"<!--.*?-->", re.S)
# 有意留着汉字的行（比如英文自述开头指向中文版的链接）：行里写 <!-- i18n: keep -->。
# 反引号紧挨着的不算：文档里讲这个标记的那句，标记是写在行内代码里的
KEEP_LINE = re.compile(r"(?<!`)<!--\s*i18n:\s*keep\s*-->")


@dataclass
class Term:
    line: int  # 在术语表里的行号
    zh: str
    en: list  # 首选写法（几种都行的都在里面）
    avoid: object  # 编译好的正则，或 None
    note: str

    def hint(self) -> str:
        who = self.zh or "规则"
        return f"{who}：{self.note}" if self.note else who


def load(path: Path = GLOSSARY) -> list:
    """读术语表。写错了（正则不合法、一个词占了两行……）当场报错，指到行。"""
    terms, seen = [], {}
    # utf-8-sig：Windows 上的编辑器（和 PowerShell 5 的 Set-Content）爱在开头加 BOM
    for number, line in enumerate(path.read_bytes().decode("utf-8-sig").splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        cols = line.split("\t")
        if len(cols) > 4:
            raise SystemExit(f"{path}:{number}：最多四列（中文、英文、避免、说明），这一行有 {len(cols)} 列")
        cols += [""] * (4 - len(cols))
        zh, en, avoid, note = (c.strip() for c in cols)
        if not zh and not avoid:
            raise SystemExit(f"{path}:{number}：中文与“避免”都是空的，这一行什么也查不了")
        if zh and zh in seen:
            raise SystemExit(f"{path}:{number}：“{zh}”已经在第 {seen[zh]} 行了，一个词只占一行")
        seen[zh] = number
        pattern = None
        if avoid:
            try:
                pattern = re.compile(avoid)
            except re.error as why:
                raise SystemExit(f"{path}:{number}：“避免”不是合法的正则：{why}")
        forms = [f.strip() for f in en.split("|") if f.strip()]
        for form in forms:
            if pattern and pattern.search(form):
                raise SystemExit(f"{path}:{number}：首选写法“{form}”自己就被“避免”的正则挡住了")
        terms.append(Term(number, zh, forms, pattern, note))
    return terms


def prose(md: str) -> str:
    """正文：去掉代码块、行内代码与 HTML 注释。行数不变，免得报出来的行号错位。"""
    md = HTML_COMMENT.sub(lambda m: "\n" * m.group(0).count("\n"), md)
    out, fence = [], None
    for line in md.splitlines():
        if fence is not None:
            bare = line.strip()
            if bare and set(bare) == {fence[0]} and len(bare) >= fence[1]:
                fence = None
            out.append("")
            continue
        opened = FENCE_OPEN.match(line)
        if opened:
            fence = (opened.group(1)[0], len(opened.group(1)))
            out.append("")
            continue
        out.append(INLINE_CODE.sub("", line))
    return "\n".join(out)


def norm_label(text: str) -> str:
    return ELLIPSIS.sub("", text).strip().casefold()


def check_entries(terms: list, rows: list, where: str) -> list:
    """语言包：`rows` 是（行号, 原文, 译文）。"""
    problems = []
    labels = {t.zh: t for t in terms if t.zh and t.en}
    for number, key, value in rows:
        if not value:
            continue
        term = labels.get(ELLIPSIS.sub("", key).strip())
        if term and norm_label(value) not in {norm_label(f) for f in term.en}:
            want = " / ".join(term.en)
            problems.append(
                f"术语：{where}:{number}：“{key}”译成了“{value}”，术语表第 {term.line} 行要求“{want}”"
            )
        for t in terms:
            hit = t.avoid.search(value) if t.avoid else None
            if hit:
                problems.append(
                    f"术语：{where}:{number}：译文里有“{hit.group(0)}”，术语表第 {t.line} 行不让这么写（{t.hint()}）"
                )
    return problems


def check_doc(terms: list, path: str, text: str, pending: bool) -> list:
    """英文文档：正文里的“避免”与残留的汉字。`pending` = 登记在 HAN_PENDING 里，汉字暂且放过。"""
    problems = []
    han = 0
    keep = {n for n, raw in enumerate(text.splitlines(), 1) if KEEP_LINE.search(raw)}
    for number, line in enumerate(prose(text).splitlines(), 1):
        for t in terms:
            hit = t.avoid.search(line) if t.avoid else None
            if hit:
                problems.append(
                    f"术语：{path}:{number}：有“{hit.group(0)}”，术语表第 {t.line} 行不让这么写（{t.hint()}）"
                )
        if HAN.search(line) and number not in keep:
            han += 1
            if not pending:
                problems.append(f"汉字：{path}:{number}：英文文档里还有汉字：{line.strip()[:60]}")
    if pending and not han:
        problems.append(f"汉字：{path} 已经没有汉字了，请从 glossary.py 的 HAN_PENDING 里删掉它")
    return problems


def english_docs() -> list:
    """（路径, 全文）。"""
    files = []
    for entry in ENGLISH_DOCS:
        p = Path(entry)
        if p.is_dir():
            files += sorted(p.rglob("*.md"))
        elif p.is_file():
            files.append(p)
    return [(f.as_posix(), f.read_text(encoding="utf-8")) for f in files]


def check_repo(rows: list, tsv_name: str) -> list:
    """整个仓库：语言包 + 英文文档。`rows` 是语言包的（行号, 原文, 译文）。"""
    terms = load()
    problems = check_entries(terms, rows, tsv_name)
    docs = english_docs()
    for path, text in docs:
        problems += check_doc(terms, path, text, path in HAN_PENDING)
    present = {path for path, _ in docs}
    for path in sorted(HAN_PENDING - present):
        problems.append(f"汉字：HAN_PENDING 里登记的 {path} 不存在了，请同步名单")
    return problems


def selftest() -> None:
    # 行内代码、代码块（反引号与波浪线、更长的围栏、带语种）与注释都不算正文，行数不变
    md = "a `x` b ``y ` z`` c\n```toml\ncode\n```\n~~~~\n```\n~~~~\nlast <!-- c\nd -->\nend\n"
    assert prose(md).splitlines() == ["a  b  c", "", "", "", "", "", "", "last ", "", "end"], prose(md).splitlines()
    assert len(prose(md).splitlines()) == len(md.splitlines())
    assert prose("```\n没收尾的围栏\n里面的汉字\n").strip() == ""

    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "glossary.tsv"
        path.write_bytes(
            (
                "\ufeff# 注释\n\n画廊\tGallery|Galleries\t(?i:grid view)\t说明\n"
                "扩展画布\tExpand canvas\t(?i:extend canvas)\n缩略图\t\t\\bthumbs?\\b\n"
                "\t\t(?<=[A-Za-z])'(?=[a-z])\t弯撇号\n"
            ).encode("utf-8")
        )
        terms = load(path)
        assert [(t.line, t.zh, t.en) for t in terms] == [
            (3, "画廊", ["Gallery", "Galleries"]),
            (4, "扩展画布", ["Expand canvas"]),
            (5, "缩略图", []),
            (6, "", []),
        ], terms
        assert terms[0].hint() == "画廊：说明" and terms[3].hint() == "规则：弯撇号" and terms[1].hint() == "扩展画布"

        def bad(text: str, word: str) -> None:
            path.write_bytes(text.encode("utf-8"))
            try:
                load(path)
            except SystemExit as err:
                assert word in str(err), (text, err)
            else:
                raise AssertionError(f"应该报错：{text!r}")

        bad("甲\t乙\t丙\t丁\t戊\n", "最多四列")
        bad("\t甲\n", "什么也查不了")
        bad("甲\tA\n甲\tB\n", "已经在第 1 行")
        bad("甲\tA\t(未闭合\n", "不是合法的正则")
        bad("甲\tExtend canvas\t(?i:extend canvas)\n", "自己就被")

    terms = [
        Term(1, "画廊", ["Gallery"], re.compile(r"(?i:grid view)"), "说明"),
        Term(2, "扩展画布", ["Expand canvas"], re.compile(r"(?i:extend(?:ed)? canvas)"), ""),
        Term(3, "", [], re.compile(r"(?<=[A-Za-z])'(?=[a-z])"), "弯撇号"),
    ]
    # 标签：不分大小写、不看省略号；换了说法、加了省略号的键也认
    rows = [
        (10, "画廊", "gallery"),
        (11, "扩展画布…", "Expand canvas…"),
        (12, "扩展画布...", "Expand canvas"),
        (13, "扩展画布", "Extend canvas"),
        (14, "画廊…", "Photo wall"),
        (15, "画廊里有很多图", "Photo wall with many images"),
        (16, "不相干", ""),
        (17, "别的", "don't do that"),
    ]
    got = check_entries(terms, rows, "en.tsv")
    assert len(got) == 4, got
    assert "en.tsv:13" in got[0] and "要求“Expand canvas”" in got[0], got
    assert "en.tsv:13" in got[1] and "“Extend canvas”" in got[1] and "第 2 行" in got[1], got
    assert "en.tsv:14" in got[2] and "第 1 行要求“Gallery”" in got[2], got
    assert "en.tsv:17" in got[3] and "“'”" in got[3] and "弯撇号" in got[3], got
    # 文档：只查正文；汉字另算（链接的目标也算）
    text = "Use the grid view.\n`grid view` in code\n```\nextend canvas\n```\nIt's [页](../usage.md#页)\n"
    got = check_doc(terms, "docs/en/x.md", text, pending=False)
    assert len(got) == 3, got
    assert "x.md:1" in got[0] and "grid view" in got[0], got
    assert "x.md:6" in got[1] and "弯撇号" in got[1], got
    assert got[2].startswith("汉字：docs/en/x.md:6"), got
    # 登记在名单里的：汉字放过，别的照查；干净了反而要报，催着删名单
    got = check_doc(terms, "docs/en/x.md", text, pending=True)
    assert len(got) == 2 and all(g.startswith("术语：") for g in got), got
    got = check_doc(terms, "docs/en/y.md", "All clean.\n", pending=True)
    assert len(got) == 1 and "HAN_PENDING" in got[0], got
    assert check_doc(terms, "docs/en/y.md", "All clean.\n", pending=False) == []
    # 行里写了 <!-- i18n: keep --> 的，汉字有意留着，别的规则照查；写在行内代码里的说明不算标记
    kept = "English | [简体中文](x.zh-CN.md) <!-- i18n: keep -->\nUse the grid view.\n"
    got = check_doc(terms, "docs/en/z.md", kept, pending=False)
    assert len(got) == 1 and "z.md:2" in got[0] and "grid view" in got[0], got
    mention = "Mark it with `<!-- i18n: keep -->`: 简体中文\n"
    got = check_doc(terms, "docs/en/z.md", mention, pending=False)
    assert len(got) == 1 and got[0].startswith("汉字：docs/en/z.md:1"), got
    # 登记在名单里、而汉字都是有意留着的：算“已经没有汉字了”
    got = check_doc(terms, "docs/en/z.md", kept.splitlines()[0] + "\n", pending=True)
    assert len(got) == 1 and "HAN_PENDING" in got[0], got
    # 汉字的范围：全角标点算，弯引号、省略号、乘号不算
    assert HAN.search("，") and HAN.search("漢") and not HAN.search("“a” … 4×4 ’ – —")
