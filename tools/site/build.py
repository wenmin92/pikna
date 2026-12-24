#!/usr/bin/env python3
"""把 docs/ 里的 Markdown 生成成一个静态网站（放进 GitHub Pages）。

    python tools/site/build.py [--out target/site] [--base-url https://wenmin92.github.io/pikna/]
    python tools/site/build.py --selftest

做法：
  * 文档只有一份：docs/*.md（中文）与 docs/en/*.md（英文），再加仓库根的 README 与 CONTRIBUTING
    （英文是 README.md、CONTRIBUTING.md，中文是 README.zh-CN.md、CONTRIBUTING.zh-CN.md）。网站由它们生成，不另写一份，
    所以文档里的每个链接、锚点、图片在 GitHub 上和在网站上都得是通的；生成后会逐个核对，有断的就失败。
  * docs/usage.md 太长，网站上按“## N. 标题”拆成一节一页；锚点沿用 GitHub 的算法，旧链接不会断。
  * 每个中文页都得有英文页：缺了就失败，除非登记在 PENDING_EN 里（只会缩短的暂缺名单）。有英文页的，
    结构要和中文对得上（见 parity.py），译文末尾的“对照戳”过期了会提醒；
    英文版暂缺的页面，英文站的目录里指向中文页，并标上“中文”。
  * 首页（landing）是这里手写的，说法取自 README；页面不请求任何外部资源（字体、脚本、统计都没有），
    也能直接双击打开 html 看（链接都写明 .html，搜索的索引用脚本标签加载）。

依赖：markdown-it-py（pip install markdown-it-py），其余只用标准库。
输出默认在 target/site（已被 .gitignore 忽略）。
"""
from __future__ import annotations

import argparse
import html
import json
import os
import posixpath
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path
from urllib.parse import unquote

try:
    from markdown_it import MarkdownIt
    from markdown_it.token import Token
except ImportError:  # 缺依赖时给个明白话，而不是一屏堆栈
    sys.exit("缺少 markdown-it-py：先运行  python -m pip install markdown-it-py")

import parity  # 同目录：中英文档的对齐检查

ROOT = Path(__file__).resolve().parents[2]
ASSETS = Path(__file__).resolve().parent / "assets"
REPO_URL = "https://github.com/wenmin92/pikna"
BRANCH = "main"
DEFAULT_BASE_URL = "https://wenmin92.github.io/pikna/"
LANGS = ("zh", "en")
LANG_NAME = {"zh": "中文", "en": "English"}

# 每页：(页面名, 所在的组, 中文源文件, 英文源文件)。页面名就是网址里的文件名（usage 一篇另行拆页）。
DOCS = [
    ("docs", "start", "docs/README.md", "docs/en/README.md"),
    ("install", "start", "docs/install.md", "docs/en/install.md"),
    ("quickstart", "start", "docs/quickstart.md", "docs/en/quickstart.md"),
    ("howto", "start", "docs/howto.md", "docs/en/howto.md"),
    ("limitations", "reference", "docs/limitations.md", "docs/en/limitations.md"),
    ("troubleshooting", "reference", "docs/troubleshooting.md", "docs/en/troubleshooting.md"),
    ("privacy", "reference", "docs/privacy.md", "docs/en/privacy.md"),
    ("size", "reference", "docs/size.md", "docs/en/size.md"),
    ("quality", "reference", "docs/quality.md", "docs/en/quality.md"),
    ("roadmap", "project", "docs/roadmap.md", "docs/en/roadmap.md"),
    ("runner-recovery", "project", "docs/runner-recovery.md", "docs/en/runner-recovery.md"),
    ("contributing", "project", "CONTRIBUTING.zh-CN.md", "CONTRIBUTING.md"),
]
USAGE_SOURCES = {"zh": "docs/usage.md", "en": "docs/en/usage.md"}
# 不在网站目录里、但也要中英成对的文档：(名字, 中文源文件, 英文源文件)。仓库根的自述：英文是 README.md
# （GitHub 打开仓库先看到它），中文是 README.zh-CN.md；网站的首页由 landing_text 手写，说法取自它们
EXTRA_PAIRS: list[tuple[str, str, str]] = [("readme", "README.zh-CN.md", "README.md")]
# 仓库根的自述各是哪种语言：指向它们的链接，在网站里就是指向那种语言的首页
README_LANG = {"README.md": "en", "README.zh-CN.md": "zh"}
# 还没有英文版的页面（页面名；使用说明叫 usage）。每个中文页都得有英文页，除非写在这里：
# 写在这里的建站时只提醒一声；英文页一写出来就得从这里删掉（否则建站失败），
# 所以这张名单只会缩短，不会悄悄变长。
PENDING_EN: set[str] = set()
# 使用说明各节的页面名：usage-<名字>；节号变了或加了新节，就在这里补
USAGE_SLUGS = {
    1: "open", 2: "view", 3: "info", 4: "edit", 5: "save", 6: "files", 7: "keys",
    8: "cli", 9: "settings", 10: "tools", 11: "default-app", 12: "formats", 13: "memory", 14: "faq",
}
# 目录里的分组顺序与名字
GROUPS = ["start", "guide", "reference", "project"]
GROUP_NAME = {
    "zh": {"start": "开始使用", "guide": "使用手册", "reference": "参考", "project": "项目"},
    "en": {"start": "Get started", "guide": "User guide", "reference": "Reference", "project": "Project"},
}

# 界面上的字
UI = {
    "zh": {
        "skip": "跳到正文", "docs": "文档", "install": "安装", "github": "GitHub", "search": "搜索文档（按 / 键）",
        "toc": "本页目录", "prev": "上一页", "next": "下一页", "source": "在 GitHub 上查看这一页的源文件",
        "menu": "目录", "home": "Pikna 首页", "theme": "主题：点一下切换（自动、浅色、深色）", "lang": "Switch to English",
        "nav": "文档目录", "anchor": "指向这一节的链接",
        "footer": "Pikna {version}（开发中）· 许可证 MPL-2.0 · 独立项目，与 Vieas 及其作者没有关系。",
        "footer2": "文档源自仓库里的 docs/，这个网站由它们自动生成。",
        "notfound": "找不到这一页", "notfound_text": "这个地址没有页面，也许文档改过名。", "notfound_home": "回到首页",
    },
    "en": {
        "skip": "Skip to content", "docs": "Docs", "install": "Install", "github": "GitHub", "search": "Search the docs (press /)",
        "toc": "On this page", "prev": "Previous", "next": "Next", "source": "View the source of this page on GitHub",
        "menu": "Contents", "home": "Pikna home", "theme": "Theme: click to switch (auto, light, dark)", "lang": "切换到中文",
        "nav": "Documentation", "anchor": "Link to this section",
        "footer": "Pikna {version} (in development) · MPL-2.0 licensed · An independent project, unrelated to Vieas or its author.",
        "footer2": "The documentation lives in docs/ in the repository; this site is generated from it.",
        "notfound": "Page not found", "notfound_text": "There is no page at this address; the docs may have been renamed.", "notfound_home": "Back to the home page",
    },
}


# ---------------------------------------------------------------- 数据

@dataclass
class Heading:
    level: int
    text: str
    ident: str


@dataclass
class Source:
    lang: str
    rel: str  # 仓库里的相对路径，正斜杠
    text: str
    tokens: list
    headings: list[Heading] = field(default_factory=list)
    page_of_id: dict = field(default_factory=dict)  # 锚点 -> Page
    default_slug: str = ""  # 不带锚点链到这份文档时去哪一页（使用说明去总览）


@dataclass
class Page:
    lang: str
    slug: str
    group: str
    title: str
    source: Source
    tokens: list
    sub: bool = False  # 目录里缩进一级（使用说明的各节）
    desc: str = ""
    toc: list = field(default_factory=list)  # (级别, 文字, id)
    body: str = ""

    @property
    def url(self) -> str:
        return f"{self.slug}.html"


class Site:
    def __init__(self, base_url: str):
        self.base_url = base_url if base_url.endswith("/") else base_url + "/"
        self.sources: dict[tuple[str, str], Source] = {}  # (语言, 相对路径) -> 源文件
        self.pages: dict[str, dict[str, Page]] = {lang: {} for lang in LANGS}
        self.order: dict[str, list[Page]] = {lang: [] for lang in LANGS}
        self.errors: list[str] = []
        self.warnings: list[str] = []
        self.annotations: list[tuple[str, str]] = []  # (文件, 提醒)：在 GitHub Actions 里标到文件上
        self.version = read_version()
        self.commit = read_commit()
        self.md = make_markdown()

    def error(self, message: str) -> None:
        self.errors.append(message)

    def warn(self, message: str, file: str | None = None) -> None:
        self.warnings.append(message)
        if file:
            self.annotations.append((file, message))


def read_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    found = re.search(r"\[workspace\.package\][^\[]*?version\s*=\s*\"([^\"]+)\"", text, re.S)
    return found.group(1) if found else "0.0.0"


def read_commit() -> str:
    try:
        out = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, capture_output=True, text=True, check=True)
        return out.stdout.strip()
    except Exception:  # 没装 git、不是检出的仓库：页脚不写提交号就是了
        return ""


# ---------------------------------------------------------------- Markdown

def is_cjk(ch: str) -> bool:
    code = ord(ch)
    return (
        0x2E80 <= code <= 0x9FFF or 0xF900 <= code <= 0xFAFF or 0xFF00 <= code <= 0xFFEF
        or 0x3000 <= code <= 0x303F or 0x20000 <= code <= 0x2FA1F
    )


def esc(text: str) -> str:
    return html.escape(text, quote=True)


def make_markdown() -> MarkdownIt:
    md = MarkdownIt("commonmark", {"html": True}).enable(["table", "strikethrough"])

    def heading_open(self, tokens, idx, options, env):
        tok = tokens[idx]
        ident = tok.attrGet("id")
        if ident:
            return f'<{tok.tag} id="{esc(str(ident))}">'
        return f"<{tok.tag}>"

    def heading_close(self, tokens, idx, options, env):
        tok = tokens[idx]
        ident = tokens[idx - 2].attrGet("id")
        anchor = ""
        if ident and tok.tag in ("h2", "h3", "h4"):
            label = env.get("anchor_label", "")
            anchor = f'<a class="anchor" href="#{esc(str(ident))}" aria-label="{esc(label)}">#</a>'
        return f"{anchor}</{tok.tag}>\n"

    def softbreak(self, tokens, idx, options, env):
        # 两个汉字之间的换行不该变成一个空格
        before = tokens[idx - 1].content[-1:] if idx > 0 else ""
        after = tokens[idx + 1].content[:1] if idx + 1 < len(tokens) else ""
        if before and after and is_cjk(before) and is_cjk(after):
            return ""
        return "\n"

    md.add_render_rule("heading_open", heading_open)
    md.add_render_rule("heading_close", heading_close)
    md.add_render_rule("softbreak", softbreak)
    return md


def plain_of(inline: Token) -> str:
    """一行行内内容的纯文字（标题的锚点与目录用）。"""
    out = []
    for child in inline.children or []:
        if child.type in ("text", "code_inline"):
            out.append(child.content)
        elif child.type in ("softbreak", "hardbreak"):
            out.append(" ")
        elif child.type == "image":
            out.append(child.content)
    return "".join(out)


def slugify(text: str) -> str:
    """GitHub 的锚点算法：小写，去掉标点（汉字、字母、数字、下划线与连字符留下），空格换成连字符。"""
    return re.sub(r"[^\w\- ]", "", text.strip().lower()).replace(" ", "-")


def collect_headings(tokens: list) -> list[Heading]:
    """给每个标题定锚点（同名的像 GitHub 一样加 -1、-2），写进 token 的 id 属性。"""
    seen: dict[str, int] = {}
    found: list[Heading] = []
    for i, tok in enumerate(tokens):
        if tok.type != "heading_open":
            continue
        text = plain_of(tokens[i + 1])
        base = slugify(text)
        n = seen.get(base, 0)
        seen[base] = n + 1
        ident = base if n == 0 else f"{base}-{n}"
        tok.attrSet("id", ident)
        found.append(Heading(int(tok.tag[1]), text, ident))
    return found


def split_usage(tokens: list) -> list[tuple[int | None, list]]:
    """把使用说明按“## N. 标题”拆开：第一段（None）是第一个编号标题之前的部分。"""
    cuts = []
    for i, tok in enumerate(tokens):
        if tok.type == "heading_open" and tok.tag == "h2" and tok.level == 0:
            found = re.match(r"\s*(\d+)\.", plain_of(tokens[i + 1]))
            if found:
                cuts.append((i, int(found.group(1))))
    parts: list[tuple[int | None, list]] = []
    first = cuts[0][0] if cuts else len(tokens)
    parts.append((None, tokens[:first]))
    for k, (start, number) in enumerate(cuts):
        end = cuts[k + 1][0] if k + 1 < len(cuts) else len(tokens)
        parts.append((number, tokens[start:end]))
    return parts


def demote(tokens: list) -> None:
    """拆出来的一节：二级标题升成页面的一级标题，下面的各级跟着升一级。"""
    for tok in tokens:
        if tok.type in ("heading_open", "heading_close"):
            tok.tag = f"h{max(1, int(tok.tag[1]) - 1)}"


def first_heading(tokens: list, level: int = 1) -> str:
    for i, tok in enumerate(tokens):
        if tok.type == "heading_open" and tok.tag == f"h{level}":
            return plain_of(tokens[i + 1])
    return ""


def describe(tokens: list) -> str:
    """页面的简介（<meta name=description>）：标题之后的第一段，截到 150 字以内。"""
    for i, tok in enumerate(tokens):
        if tok.type == "paragraph_open" and i + 1 < len(tokens):
            text = clean_markup(tokens[i + 1].content)
            if len(text) > 12:
                return text[:150] + ("…" if len(text) > 150 else "")
    return ""


def clean_markup(text: str) -> str:
    text = re.sub(r"!\[([^\]]*)\]\([^)]*\)", r"\1", text)
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    text = re.sub(r"<[^>]+>", "", text)
    text = text.replace("**", "").replace("`", "")
    return re.sub(r"\s+", " ", text).strip()


# ---------------------------------------------------------------- 装载源文件与页面

# 只给在 GitHub 上读源文件的人看的行（比如仓库根文档开头的“English | 简体中文”）：行里带 <!-- github-only -->，
# 网站里去掉它——网站的页眉里已经有切换语言的按钮，留着反而指到不合适的地方
GITHUB_ONLY = re.compile(r"^.*<!--\s*github-only\s*-->.*\n?", re.M)


def load_source(site: Site, lang: str, rel: str) -> Source | None:
    path = ROOT / rel
    if not path.is_file():
        return None
    text = GITHUB_ONLY.sub("", path.read_text(encoding="utf-8").replace("\r\n", "\n"))
    tokens = site.md.parse(text, {})
    source = Source(lang, rel, text, tokens)
    source.headings = collect_headings(tokens)
    site.sources[(lang, rel)] = source
    return source


def add_page(site: Site, page: Page) -> None:
    site.pages[page.lang][page.slug] = page
    site.order[page.lang].append(page)
    for ident in [h.ident for h in heading_list(page.tokens)]:
        page.source.page_of_id.setdefault(ident, page)


def heading_list(tokens: list) -> list[Heading]:
    out = []
    for i, tok in enumerate(tokens):
        if tok.type == "heading_open":
            out.append(Heading(int(tok.tag[1]), plain_of(tokens[i + 1]), str(tok.attrGet("id") or "")))
    return out


def load_pages(site: Site) -> None:
    for lang in LANGS:
        for slug, group, zh_rel, en_rel in DOCS:
            rel = zh_rel if lang == "zh" else en_rel
            source = load_source(site, lang, rel)
            if source is None:
                if lang == "zh":
                    site.warn(f"没有找到 {rel}，网站里不出现“{slug}”这一页")
                continue
            title = first_heading(source.tokens) or slug
            source.default_slug = slug
            add_page(site, Page(lang, slug, group, title, source, source.tokens, desc=describe(source.tokens)))
        usage = load_source(site, lang, USAGE_SOURCES[lang])
        if usage is None:
            continue
        usage.default_slug = "usage"
        for number, tokens in split_usage(usage.tokens):
            if number is None:
                title = first_heading(tokens) or "Usage"
                add_page(site, Page(lang, "usage", "guide", title, usage, tokens, desc=describe(tokens)))
                continue
            slug = "usage-" + USAGE_SLUGS.get(number, str(number))
            demote(tokens)
            title = first_heading(tokens) or slug
            add_page(site, Page(lang, slug, "guide", title, usage, tokens, sub=True, desc=describe(tokens)))


# ---------------------------------------------------------------- 中英文档对齐

def translation_pairs() -> list[tuple[str, str, str]]:
    """中英成对的文档：(名字, 中文源文件, 英文源文件)。"""
    pairs = [(slug, zh_rel, en_rel) for slug, _group, zh_rel, en_rel in DOCS]
    pairs.append(("usage", USAGE_SOURCES["zh"], USAGE_SOURCES["en"]))
    return pairs + EXTRA_PAIRS


def check_translations(site: Site) -> None:
    """缺英文页、结构对不上是错误；英文页照旧版中文译的（对照戳过期）只是提醒。"""
    pending = []
    for name, zh_rel, en_rel in translation_pairs():
        zh_path, en_path = ROOT / zh_rel, ROOT / en_rel
        if not zh_path.is_file():
            continue  # 中文都没有的，load_pages 已经提示过
        if not en_path.is_file():
            if name in PENDING_EN:
                pending.append(name)
            else:
                site.error(f"{zh_rel} 没有英文版 {en_rel}：译出来，或者暂时登记到 build.py 的 PENDING_EN 里")
            continue
        if name in PENDING_EN:
            site.error(f"{en_rel} 已经有了：把“{name}”从 build.py 的 PENDING_EN 里删掉")
        zh_text = zh_path.read_text(encoding="utf-8")
        en_text = en_path.read_text(encoding="utf-8")
        for problem in parity.compare(site.md, zh_text, en_text):
            site.error(f"{en_rel} 与 {zh_rel} 对不上：{problem}")
        stamp = parity.read_stamp(en_text)
        if stamp is None:
            site.warn(f"{en_rel} 没有对照戳：确认它与 {zh_rel} 一致之后，运行 python tools/site/build.py --stamp", en_rel)
        elif stamp != parity.fingerprint(zh_text):
            site.warn(f"{zh_rel} 改过了，而 {en_rel} 还是照旧版译的：对着改好英文，再运行 python tools/site/build.py --stamp", en_rel)
    if pending:
        site.warn(f"还没有英文版（登记在 PENDING_EN 里，英文站的目录里指向中文页）：{'、'.join(pending)}")


def stamp_translations(only: set[str]) -> int:
    """给结构对得上的英文页盖上对照戳（表示：我对着现在的中文看过它了）。结构对不上的不盖。"""
    md = make_markdown()
    status = 0
    for name, zh_rel, en_rel in translation_pairs():
        if only and name not in only:
            continue
        zh_path, en_path = ROOT / zh_rel, ROOT / en_rel
        if not (zh_path.is_file() and en_path.is_file()):
            continue
        zh_text = zh_path.read_text(encoding="utf-8")
        raw = en_path.read_bytes().decode("utf-8")
        problems = parity.compare(md, zh_text, raw)
        if problems:
            print(f"没盖 {en_rel}：结构还对不上，先改好：")
            for problem in problems:
                print(f"  {problem}")
            status = 1
            continue
        digest = parity.fingerprint(zh_text)
        if parity.read_stamp(raw) == digest:
            continue
        stamped = parity.with_stamp(raw, digest)
        if "\r\n" in raw:  # 这份文件原来是 CRLF，别把整份的换行都改了
            stamped = stamped.replace("\n", "\r\n")
        en_path.write_bytes(stamped.encode("utf-8"))
        print(f"已盖戳：{en_rel}")
    return status


# ---------------------------------------------------------------- 链接

SCHEME = re.compile(r"^[a-zA-Z][a-zA-Z0-9+.\-]*:")


def asset_href(name: str) -> str:
    return f"../assets/{name}"


def page_target(site: Site, lang: str, rel: str) -> tuple[Source, str] | None:
    """链接指向的是网站收录的哪份源文件。英文文档链到还没有英文版的文档，退到中文那份。"""
    if (lang, rel) in site.sources:
        return site.sources[(lang, rel)], lang
    if lang != "zh":
        zh_rel = re.sub(r"^docs/en/", "docs/", rel)
        if ("zh", zh_rel) in site.sources:
            return site.sources[("zh", zh_rel)], "zh"
    return None


def resolve(site: Site, url: str, source: Source, page: Page, attrs: dict | None = None) -> str:
    """把文档里的链接改成网站里的地址。attrs 里可以要求给 <a> 加类（只有中文的页面）。"""
    if SCHEME.match(url) or url.startswith("//"):
        return url
    path, _, fragment = url.partition("#")
    where = f"{source.rel} 里的 {url}"
    if not path:  # 本文档里的锚点
        target = source.page_of_id.get(unquote(fragment))
        if target is None:
            site.error(f"{where}：找不到这个锚点")
            return url
        return f"#{fragment}" if target is page else f"{target.url}#{fragment}"
    rel = posixpath.normpath(posixpath.join(posixpath.dirname(source.rel), unquote(path)))
    if rel.startswith(".."):
        site.error(f"{where}：指到了仓库之外")
        return url
    if rel in README_LANG:  # 仓库的自述就是各自语言的首页
        home_lang = README_LANG[rel]
        home = "index.html" if home_lang == source.lang else f"../{home_lang}/index.html"
        return home + (f"#{fragment}" if fragment else "")
    found = page_target(site, source.lang, rel)
    if found is not None:
        target_source, target_lang = found
        slug = target_source.default_slug
        if fragment:
            target = target_source.page_of_id.get(unquote(fragment))
            if target is None:
                site.error(f"{where}：{target_source.rel} 里没有这个锚点")
                return url
            slug = target.slug
        href = f"{slug}.html" if target_lang == source.lang else f"../{target_lang}/{slug}.html"
        if target_lang != source.lang and attrs is not None:
            attrs["class"] = "zh-only"
            attrs["hreflang"] = target_lang
        return href + (f"#{fragment}" if fragment else "")
    file = ROOT / rel
    if rel.startswith("docs/images/") and file.is_file():
        return asset_href("images/" + rel[len("docs/images/"):])
    if file.is_dir():
        return f"{REPO_URL}/tree/{BRANCH}/{rel}"
    if file.is_file():
        return f"{REPO_URL}/blob/{BRANCH}/{rel}"
    site.error(f"{where}：仓库里没有这个文件")
    return url


HTML_URL = re.compile(r"""(?P<attr>href|src)=(?P<q>["'])(?P<url>[^"']*)(?P=q)""")


def fix_html(site: Site, text: str, source: Source, page: Page) -> str:
    def repl(m: re.Match) -> str:
        return f'{m.group("attr")}={m.group("q")}{resolve(site, m.group("url"), source, page)}{m.group("q")}'

    return HTML_URL.sub(repl, text)


CHINESE_TAG = re.compile(r"\s*[（(]Chinese[)）]$")


def drop_chinese_tag(kids: list, start: int) -> None:
    """链接文字末尾的“(Chinese)”是写给在 GitHub 上读源文件的人看的；网站上这类链接已经带着“中文”的小标，
    就不再说第二遍。start 是 link_open 在 kids 里的位置。"""
    end = next((j for j in range(start + 1, len(kids)) if kids[j].type == "link_close"), None)
    if end is None or end == start + 1 or kids[end - 1].type != "text":
        return
    shorter = CHINESE_TAG.sub("", kids[end - 1].content)
    if shorter:
        kids[end - 1].content = shorter


def rewrite_links(site: Site, page: Page) -> None:
    source = page.source
    for tok in page.tokens:
        if tok.type == "html_block":
            tok.content = fix_html(site, tok.content, source, page)
        elif tok.type == "inline":
            kids = tok.children or []
            for i, child in enumerate(kids):
                if child.type == "link_open":
                    attrs: dict = {}
                    child.attrSet("href", resolve(site, str(child.attrGet("href") or ""), source, page, attrs))
                    for key, value in attrs.items():
                        child.attrSet(key, value)
                    if attrs.get("class") == "zh-only":
                        drop_chinese_tag(kids, i)
                elif child.type == "image":
                    child.attrSet("src", resolve(site, str(child.attrGet("src") or ""), source, page))
                elif child.type == "html_inline":
                    child.content = fix_html(site, child.content, source, page)


def wrap_tables(tokens: list) -> list:
    """表格外面包一层可横向滚动的盒子（宽表格在窄屏上不撑破页面）。"""
    out = []
    for tok in tokens:
        if tok.type == "table_open":
            box = Token("html_block", "", 0)
            box.content = '<div class="table-wrap">\n'
            out.append(box)
        out.append(tok)
        if tok.type == "table_close":
            box = Token("html_block", "", 0)
            box.content = "</div>\n"
            out.append(box)
    return out


def render_page(site: Site, page: Page) -> None:
    rewrite_links(site, page)
    env = {"anchor_label": UI[page.lang]["anchor"]}
    page.body = site.md.renderer.render(wrap_tables(page.tokens), site.md.options, env)
    page.toc = [(h.level, h.text, h.ident) for h in heading_list(page.tokens) if h.level in (2, 3)]


# ---------------------------------------------------------------- 搜索索引

def search_entries(page: Page) -> list[list[str]]:
    """每一节一条：[标题, 地址, 正文]，正文截到 700 字。"""
    entries: list[list[str]] = []
    title, url, buf = page.title, page.url, []

    def flush() -> None:
        text = re.sub(r"\s+", " ", " ".join(buf)).strip()
        if text or title != page.title:
            entries.append([title, url, text[:700]])

    tokens = page.tokens
    for i, tok in enumerate(tokens):
        if tok.type == "heading_open" and tok.tag in ("h1", "h2", "h3"):
            flush()
            heading = plain_of(tokens[i + 1])
            ident = str(tok.attrGet("id") or "")
            if tok.tag == "h1":
                title, url = page.title, page.url
            else:
                title, url = f"{page.title} › {heading}", f"{page.url}#{ident}"
            buf = []
        elif tok.type == "inline" and (i == 0 or tokens[i - 1].type != "heading_open"):
            buf.append(clean_markup(tok.content))
        elif tok.type in ("fence", "code_block"):
            buf.append(tok.content)
    flush()
    return entries


# ---------------------------------------------------------------- 页面外壳

def relative_root(lang: str | None) -> str:
    return "../" if lang else ""


def head_html(site: Site, lang: str, title: str, desc: str, path: str, alternates: dict[str, str]) -> str:
    base = site.base_url
    full = f"{title} · Pikna" if title != "Pikna" else "Pikna"
    links = "".join(f'<link rel="alternate" hreflang="{code}" href="{esc(base + target)}">\n' for code, target in alternates.items())
    return (
        '<meta charset="utf-8">\n'
        '<meta name="viewport" content="width=device-width, initial-scale=1">\n'
        f"<title>{esc(full)}</title>\n"
        f'<meta name="description" content="{esc(desc)}">\n'
        '<meta name="color-scheme" content="light dark">\n'
        f'<link rel="canonical" href="{esc(base + path)}">\n{links}'
        f'<meta property="og:type" content="website">\n<meta property="og:title" content="{esc(full)}">\n'
        f'<meta property="og:description" content="{esc(desc)}">\n'
        f'<meta property="og:image" content="{esc(base)}assets/images/viewer.jpg">\n'
        '<link rel="icon" type="image/svg+xml" href="../assets/logo.svg">\n'
        '<link rel="stylesheet" href="../assets/site.css">\n'
        "<script>(function(){try{var t=localStorage.getItem('pikna-theme');if(t)document.documentElement.dataset.theme=t}catch(e){}})()</script>\n"
    )


CURRENT = ' aria-current="page"'


def href_of(site: Site, lang: str, slug: str) -> tuple[str, bool]:
    """页面在 lang 这一站里的相对地址；这一语言还没有这一页时指向中文页（第二项为 True）。"""
    if slug in site.pages[lang]:
        return f"{slug}.html", False
    if slug in site.pages["zh"]:
        return f"../zh/{slug}.html", True
    site.error(f"没有这个页面：{slug}")
    return f"{slug}.html", False


def link_html(site: Site, lang: str, slug: str, label: str, cls: str = "") -> str:
    href, fallback = href_of(site, lang, slug)
    classes = " ".join(c for c in (cls, "zh-only" if fallback else "") if c)
    attrs = (f' class="{classes}"' if classes else "") + (' hreflang="zh"' if fallback else "")
    return f'<a href="{esc(href)}"{attrs}>{esc(label)}</a>'


def header_html(site: Site, lang: str, current: str, other_url: str) -> str:
    ui = UI[lang]
    other = "en" if lang == "zh" else "zh"
    links = "".join(
        f'<a href="{esc(href_of(site, lang, slug)[0])}"{CURRENT if current == slug else ""}>{esc(ui[key])}</a>'
        for slug, key in (("docs", "docs"), ("install", "install"))
    ) + f'<a href="{REPO_URL}">{esc(ui["github"])}</a>'
    return (
        '<header class="top">\n'
        f'<button class="pill menu-btn" id="menu" type="button" aria-expanded="false" aria-controls="side">{esc(ui["menu"])}</button>\n'
        f'<a class="brand" href="index.html" title="{esc(ui["home"])}"><img src="../assets/logo.svg" alt=""><span>Pikna</span></a>\n'
        f'<nav class="main" aria-label="{esc(ui["nav"])}">{links}</nav>\n<span class="spacer"></span>\n'
        f'<div class="search"><input id="q" type="search" autocomplete="off" placeholder="{esc(ui["search"])}" aria-label="{esc(ui["search"])}">'
        '<div class="results" id="results" role="listbox"></div></div>\n'
        f'<button class="pill" id="theme" type="button" title="{esc(ui["theme"])}"></button>\n'
        f'<a class="pill" data-lang="{other}" href="{esc(other_url)}" lang="{other}" hreflang="{other}" title="{esc(ui["lang"])}">{LANG_NAME[other]}</a>\n'
        "</header>\n"
    )


def footer_html(site: Site, lang: str) -> str:
    ui = UI[lang]
    commit = f" · {site.commit}" if site.commit else ""
    return (
        '<footer class="foot">\n'
        f'<div>{esc(ui["footer"].format(version=site.version))}</div>\n'
        f'<div>{esc(ui["footer2"])} <a href="{REPO_URL}">GitHub</a>{esc(commit)}</div>\n'
        "</footer>\n"
    )


def catalog() -> list[tuple[str, str]]:
    """目录里的顺序：(页面名, 组)。各组按 DOCS 的顺序，“使用手册”一组是使用说明的总览加各节。"""
    entries = [(slug, group) for slug, group, _, _ in DOCS]
    entries.append(("usage", "guide"))
    entries += [(f"usage-{USAGE_SLUGS[n]}", "guide") for n in sorted(USAGE_SLUGS)]
    return [(slug, group) for g in GROUPS for slug, group in entries if group == g]


def nav_html(site: Site, lang: str, current: Page) -> str:
    ui = UI[lang]
    out = [f'<nav class="side" id="side" aria-label="{esc(ui["nav"])}">\n']
    for group in GROUPS:
        entries = []
        for slug, g in catalog():
            if g != group:
                continue
            own = site.pages[lang].get(slug)
            page = own or site.pages["zh"].get(slug)
            if page is None:
                continue
            href, fallback = href_of(site, lang, slug)
            attrs = (CURRENT if own is current else "") + (' class="zh-only" hreflang="zh"' if fallback else "")
            item = ' class="sub"' if page.sub else ""
            entries.append(f'<li{item}><a href="{esc(href)}"{attrs}>{esc(page.title)}</a></li>')
        if entries:
            out.append(f"<h3>{esc(GROUP_NAME[lang][group])}</h3>\n<ul>{''.join(entries)}</ul>\n")
    out.append("</nav>\n")
    return "".join(out)


def toc_html(lang: str, page: Page) -> str:
    items = [(lvl, text, ident) for lvl, text, ident in page.toc]
    if len(items) < 2:
        return '<aside class="toc"></aside>\n'
    rows = "".join(
        f'<li class="l{lvl}"><a href="#{esc(ident)}">{esc(text)}</a></li>' for lvl, text, ident in items
    )
    return f'<aside class="toc"><h2>{esc(UI[lang]["toc"])}</h2><ul>{rows}</ul></aside>\n'


def ordered_pages(site: Site, lang: str) -> list[Page]:
    """这一语言已有的页面，按目录的顺序（翻页、站点地图都按它）。"""
    return [site.pages[lang][slug] for slug, _ in catalog() if slug in site.pages[lang]]


def pager_html(site: Site, lang: str, page: Page) -> str:
    ordered = ordered_pages(site, lang)
    if page not in ordered:
        return ""
    i = ordered.index(page)
    ui = UI[lang]
    parts = ['<div class="pager">']
    if i > 0:
        prev = ordered[i - 1]
        parts.append(f'<a class="prev" href="{esc(prev.url)}" rel="prev"><small>{esc(ui["prev"])}</small>{esc(prev.title)}</a>')
    if i + 1 < len(ordered):
        nxt = ordered[i + 1]
        parts.append(f'<a class="next" href="{esc(nxt.url)}" rel="next"><small>{esc(ui["next"])}</small>{esc(nxt.title)}</a>')
    parts.append("</div>\n")
    return "".join(parts)


def doc_page_html(site: Site, page: Page) -> str:
    lang = page.lang
    other = "en" if lang == "zh" else "zh"
    other_page = site.pages[other].get(page.slug)
    other_url = f"../{other}/{page.url}" if other_page else f"../{other}/index.html"
    alternates = {code: f"{code}/{page.url}" for code in LANGS if page.slug in site.pages[code]}
    source_url = f"{REPO_URL}/blob/{BRANCH}/{page.source.rel}"
    ui = UI[lang]
    return (
        f'<!doctype html>\n<html lang="{lang}" data-theme="auto">\n<head>\n'
        + head_html(site, lang, page.title, page.desc or page.title, f"{lang}/{page.url}", alternates)
        + "</head>\n<body>\n"
        + f'<a class="skip" href="#main">{esc(ui["skip"])}</a>\n'
        + header_html(site, lang, page.slug, other_url)
        + '<div class="layout">\n'
        + nav_html(site, lang, page)
        + f'<main id="main">\n<article class="doc">\n{page.body}</article>\n'
        + pager_html(site, lang, page)
        + f'<p class="source"><a href="{esc(source_url)}">{esc(ui["source"])}</a></p>\n</main>\n'
        + toc_html(lang, page)
        + "</div>\n"
        + footer_html(site, lang)
        + '<script src="../assets/site.js" defer></script>\n</body>\n</html>\n'
    )


# ---------------------------------------------------------------- 首页

IMG = "../assets/images/"


def landing_image(lang: str, name: str) -> str:
    """首页上的截图。非中文页优先用 docs/images/<语言>/ 里同名的那张（界面是那种语言的），没有就用通用的。"""
    if lang != "zh" and (ROOT / "docs" / "images" / lang / name).is_file():
        return f"{IMG}{lang}/{name}"
    return f"{IMG}{name}"


def landing_text(lang: str) -> dict:
    if lang == "zh":
        return {
            "title": "Pikna",
            "desc": "小巧、快、不挡路的看图软件，也是格式转换器。Windows、Linux、macOS，一个可执行文件，免安装。",
            "tag": "小巧、快、不挡路的看图软件，也是格式转换器。",
            "badges": ["Windows · Linux · macOS", "一个可执行文件，免安装", "MPL-2.0 开源", "0.0.1 开发中"],
            "start": "五分钟上手", "install": "安装", "docs": "阅读文档",
            "shot_alt": "Pikna 正在看一张风景照：整个窗口都是画面，没有标题栏，也没有常驻的工具栏",
            "why_h": "看图，本来可以很简单",
            "why_p": "双击，图就出来；整个窗口都是画面，没有标题栏，也没有占地方的工具栏。右键、滚轮、拖动，就能做完大多数事。",
            "why": [
                ("小", "一个可执行文件，Windows 版约 11 MiB，不需要装任何运行库；按需裁掉不用的格式，最小只有 2 MiB 多。", "size.html", "体积的来龙去脉"),
                ("快", "解码全在后台线程，翻页时先留着旧图、新图好了再换；相邻的图提前解码。矢量图放大时按眼前的倍数重新渲染，始终清晰。", "quality.html", "质量与稳健性"),
                ("顺手", "滚轮缩放，右键拖动滚动图像，左键拖动移动窗口；每个按键、鼠标动作都能重新绑定。不知道怎么操作，按 F1；想不起命令在哪，按 Ctrl+Shift+P。", "usage-keys.html", "按键与鼠标"),
                ("稳", "打开的常常是来路不明的文件，所以做了模糊测试、隔离进程、内存预估；整个程序不联网，也没有统计。", "privacy.html", "隐私与安全"),
            ],
            "tour_h": "一眼看全",
            "tour_p": "下面每一张都是真实的截图。",
            "tour": [
                ("gallery.jpg", "挑图：缩略图条与画廊", "Shift+T 在窗口底部排出一条缩略图条；Shift+G 把整个窗口铺成一面缩略图墙，方向键挪、回车打开，Delete 把选中的那一格放进回收站，边看边清掉不要的。", "quickstart.html", "五分钟上手"),
                ("edit-view.jpg", "编辑：不盖在图上的工具栏", "按 Tab 进编辑视图：旋转、裁剪、透视校正、调色、滤镜都有，带撤销；工具栏、状态栏、参数面板都不盖在图上，D 随时对比原图。JPEG 的旋转与翻转直接改压缩数据，画质零损失。", "usage-edit.html", "编辑"),
                ("convert.jpg", "转换：整个文件夹一次转完", "保存成 PNG、JPEG、WebP、GIF、TIFF、BMP；T 批量转换，命令行里同样能做；动图还能把每一帧各存成一个文件。", "usage-save.html", "保存与转换"),
                ("vector.jpg", "矢量图放大不糊", "SVG、PDF、AI 放大时按眼前的倍数重新渲染：左边是缩到 38%，右边是放大到 612%，线条依然锐利。", "usage-formats.html", "支持的格式"),
                ("palette.jpg", "命令面板：想不起来就键入几个字", "Ctrl+Shift+P 打开命令面板，键入 rot，只剩旋转相关的命令，右边是各自的快捷键；回车执行。", "usage-keys.html", "按键与鼠标"),
            ],
            "feat_h": "它还能做什么",
            "feats": [
                ("看细节", "K 取色（HEX、RGB、HSL、HSV、CMYK 随你选，点一下复制）；X 只看红、绿、蓝中的一个通道；Shift+D 定一张参照图，一路翻着对比，还能看逐点相减的差异。", "usage-info.html"),
                ("整理文件", "Shift+F2 批量重命名（模板、序号、查找替换，先预览再改，能撤销）；能按拍摄日期排序；剪切、复制文件，设为壁纸，打印。", "usage-files.html"),
                ("识别文字", "Ctrl+Shift+T 把图里的字认出来，在图上框出每一行，逐字拖选，复制或存成文本；在本机做，不自带模型。", "usage-save.html"),
                ("贴图", "F3 把图钉在屏幕最上层，拖到哪儿留在哪儿，能缩放、调不透明度；Shift+F3 贴剪贴板里的截图。", "usage-files.html"),
                ("命令行", "pikna convert、rename、ocr、pin、frames……批量、脚本、流水线都能用同一个程序。", "usage-cli.html"),
                ("外部工具与默认程序", "最多 8 个外部工具，从右键菜单或快捷键启动；一键登记为默认看图软件。", "usage-tools.html"),
            ],
            "feat_more": "详细说明",
            "fmt_h": "四十多类，一百六十多种扩展名",
            "fmt_p": "PNG、JPEG、WebP、HEIC、AVIF、JPEG XL、PSD、相机原片、SVG、PDF……压缩包（ZIP、TAR、RAR、7z……）里的图也能直接翻着看。",
            "fmt_link": "完整的格式列表",
            "state_h": "现状：说实话",
            "state": [
                "版本 0.0.1，还在开发，没有发布正式版本。想现在就用，可以从构建产物下载或自己编译，见安装指南。",
                "Windows 是日常在用、验证得最多的平台。macOS 与 Linux 的图形界面至今没有人在真实的桌面上完整用过，我们不会假装验证过了。",
                "已知的限制都写在文档里，没有藏着掖着。",
            ],
            "state_link": ("limitations.html", "已知的限制"),
            "go_h": "接下来读什么",
            "go": [
                ("五分钟上手", "第一次用，从这里开始。", "quickstart.html"),
                ("使用说明", "每一项功能、每个按键、每个设置。", "usage.html"),
                ("常用场景", "按“我想做某件事”来找办法。", "howto.html"),
                ("疑难解答", "打不开？不灵了？先看这里。", "troubleshooting.html"),
                ("隐私与安全", "Pikna 会碰什么、不会碰什么。", "privacy.html"),
                ("参与贡献", "报告问题、改进文档、写代码。", "contributing.html"),
            ],
        }
    return {
        "title": "Pikna",
        "desc": "A small, fast image viewer that stays out of your way, and a format converter too. Windows, Linux and macOS; a single executable, no installer.",
        "tag": "A small, fast image viewer that stays out of your way, and a format converter too.",
        "badges": ["Windows · Linux · macOS", "One executable, no installer", "Open source (MPL-2.0)", "0.0.1, in development"],
        "start": "Five-minute tour", "install": "Install", "docs": "Read the docs",
        "shot_alt": "Pikna showing a landscape photo: the whole window is the picture, with no title bar and no permanent toolbar",
        "why_h": "Looking at a picture should be simple",
        "why_p": "Double-click, and the picture appears. The whole window is the picture: no title bar, no toolbar taking up room. Right-click, wheel and drag do most of what you need.",
        "why": [
            ("Small", "One executable, about 11 MiB on Windows, with no runtime to install; trim the formats you do not use and it shrinks to just over 2 MiB.", "size.html", "Where the size comes from"),
            ("Fast", "Decoding runs on background threads: the old picture stays up until the new one is ready, and neighboring pictures are decoded ahead. Vector images are re-rendered at the zoom you are looking at, so they stay sharp.", "quality.html", "Quality and robustness"),
            ("Handy", "Zoom with the wheel, pan by dragging with the right button, move the window by dragging with the left. Every key and mouse action can be rebound. Not sure what to press? F1. Cannot remember a command? Ctrl+Shift+P.", "usage-keys.html", "Keys and mouse"),
            ("Careful", "The files you open are often of unknown origin, so there is fuzzing, process isolation and memory estimation. The program does not use the network and has no telemetry.", "privacy.html", "Privacy and security"),
        ],
        "tour_h": "See it at a glance",
        "tour_p": "Every picture below is a real screenshot.",
        "tour": [
            ("gallery.jpg", "Choosing: thumbnail strip and gallery", "Shift+T lays a strip of thumbnails along the bottom of the window; Shift+G turns the whole window into a wall of them. Move with the arrow keys, open with Enter, and send the selected one to the Recycle Bin with Delete, clearing out the pictures you do not want as you look.", "quickstart.html", "Five-minute tour"),
            ("edit-view.jpg", "Editing: toolbars that do not cover the picture", "Press Tab for the edit view: rotate, crop, perspective correction, color adjustments and filters, all with undo. The toolbar, status bar and parameter panel stay out of the picture, and D compares with the original at any time. Rotating and flipping a JPEG rewrites the compressed data directly, so there is no quality loss.", "usage-edit.html", "Editing"),
            ("convert.jpg", "Converting: a whole folder in one go", "Save as PNG, JPEG, WebP, GIF, TIFF or BMP; T converts in batch, and so does the command line; an animation can be saved with every frame as its own file.", "usage-save.html", "Saving and converting"),
            ("vector.jpg", "Vector images that stay sharp", "SVG, PDF and AI files are re-rendered at the zoom you are looking at: the left side is scaled down to 38%, the right is zoomed to 612%, and the lines stay crisp.", "usage-formats.html", "Supported formats"),
            ("palette.jpg", "Command palette: type a few letters", "Ctrl+Shift+P opens the command palette. Type rot and only the rotation commands remain, each with its shortcut on the right; press Enter to run one.", "usage-keys.html", "Keys and mouse"),
        ],
        "feat_h": "And more",
        "feats": [
            ("Looking closely", "K picks a color (HEX, RGB, HSL, HSV or CMYK, click to copy); X shows a single red, green or blue channel; Shift+D sets a reference picture to compare as you flip through, with a point-by-point difference view.", "usage-info.html"),
            ("Tidying files", "Shift+F2 renames in batch (templates, numbering, find and replace; preview first, and it can be undone); sort by the date a photo was taken; cut and copy files, set a wallpaper, print.", "usage-files.html"),
            ("Recognizing text", "Ctrl+Shift+T reads the text in a picture, boxes each line on the picture, lets you select character by character, and copies it or saves it as text. It runs on your machine and ships no model.", "usage-save.html"),
            ("Pinning", "F3 pins a picture above all other windows; it stays where you drag it and can be scaled and made translucent. Shift+F3 pins the screenshot on the clipboard.", "usage-files.html"),
            ("Command line", "pikna convert, rename, ocr, pin, frames… the same program for batches, scripts and pipelines.", "usage-cli.html"),
            ("External tools and default app", "Up to eight external tools, launched from the right-click menu or a key; one click registers Pikna as the default image viewer.", "usage-tools.html"),
        ],
        "feat_more": "Details",
        "fmt_h": "Over forty kinds, more than 160 extensions",
        "fmt_p": "PNG, JPEG, WebP, HEIC, AVIF, JPEG XL, PSD, camera RAW, SVG, PDF… Pictures inside archives (ZIP, TAR, RAR, 7z…) can be flipped through directly, too.",
        "fmt_link": "The full list of formats",
        "state_h": "Where things stand, honestly",
        "state": [
            "Version 0.0.1, still in development; there is no release yet. To try it now, download a build artifact or compile it yourself (see the installation guide).",
            "Windows is the platform used daily and verified most. Nobody has yet used the macOS and Linux graphical interface fully on a real desktop, and we will not pretend otherwise.",
            "Known limitations are written down in the documentation, not hidden.",
        ],
        "state_link": ("limitations.html", "Known limitations"),
        "go_h": "What to read next",
        "go": [
            ("Five-minute tour", "Using it for the first time? Start here.", "quickstart.html"),
            ("User guide", "Every feature, every key, every setting.", "usage.html"),
            ("How-to recipes", "Find a way by what you want to do.", "howto.html"),
            ("Troubleshooting", "Will not open? Not behaving? Look here first.", "troubleshooting.html"),
            ("Privacy and security", "What Pikna touches, and what it does not.", "privacy.html"),
            ("Contributing", "Report a problem, improve the docs, write code.", "contributing.html"),
        ],
    }


FORMAT_CHIPS = [
    "png", "jpg", "webp", "gif", "tiff", "bmp", "heic", "avif", "jxl", "psd", "svg", "pdf", "ico", "tga",
    "cr2", "nef", "arw", "dng", "zip", "tar", "rar", "7z",
]


def landing_html(site: Site, lang: str) -> str:
    t = landing_text(lang)
    ui = UI[lang]
    other = "en" if lang == "zh" else "zh"
    path = f"{lang}/index.html"
    chips = "".join(f"<span>{esc(c)}</span>" for c in FORMAT_CHIPS)

    def to(href: str, label: str, cls: str = "") -> str:
        return link_html(site, lang, href.removesuffix(".html"), f"{label} →", cls)

    why = "".join(
        f'<div class="card"><h3>{esc(h)}</h3><p>{esc(p)}</p>{to(href, label, "more")}</div>'
        for h, p, href, label in t["why"]
    )
    tour = "".join(
        f'<div class="row"><div class="pic"><img src="{esc(landing_image(lang, img))}" alt="{esc(h)}" loading="lazy"></div>'
        f"<div><h3>{esc(h)}</h3><p>{esc(p)}</p>{to(href, label)}</div></div>"
        for img, h, p, href, label in t["tour"]
    )
    feats = "".join(
        f'<div class="card"><h3>{esc(h)}</h3><p>{esc(p)}</p>{to(href, t["feat_more"], "more")}</div>'
        for h, p, href in t["feats"]
    )
    cards = []
    for h, p, href in t["go"]:
        target, fallback = href_of(site, lang, href.removesuffix(".html"))
        shown = h + (" · 中文" if fallback else "")
        cards.append(
            f'<a class="card" style="text-decoration:none;color:inherit" href="{esc(target)}"><h3>{esc(shown)}</h3><p>{esc(p)}</p></a>'
        )
    go = "".join(cards)
    state = "".join(f"<li>{esc(line)}</li>" for line in t["state"])
    badges = "".join(f"<span>{esc(b)}</span>" for b in t["badges"])
    start, install, docs = (href_of(site, lang, s)[0] for s in ("quickstart", "install", "docs"))
    return (
        f'<!doctype html>\n<html lang="{lang}" data-theme="auto">\n<head>\n'
        + head_html(site, lang, t["title"], t["desc"], path, {code: f"{code}/index.html" for code in LANGS})
        + "</head>\n<body>\n"
        + f'<a class="skip" href="#main">{esc(ui["skip"])}</a>\n'
        + header_html(site, lang, "", f"../{other}/index.html")
        + '<main id="main">\n'
        + '<section class="hero"><div class="wrap">'
        + '<img class="logo" src="../assets/logo.svg" alt="">'
        + f'<h1>Pikna</h1><p class="tag">{esc(t["tag"])}</p>'
        + f'<div class="btns"><a class="btn primary" href="{esc(start)}">{esc(t["start"])}</a>'
        + f'<a class="btn" href="{esc(install)}">{esc(t["install"])}</a>'
        + f'<a class="btn" href="{esc(docs)}">{esc(t["docs"])}</a>'
        + f'<a class="btn" href="{REPO_URL}">GitHub</a></div>'
        + f'<div class="badges">{badges}</div>'
        + f'<div class="frame"><img src="{IMG}viewer.jpg" alt="{esc(t["shot_alt"])}" width="1920" height="1080"></div>'
        + "</div></section>\n"
        + f'<section class="band"><div class="wrap"><h2>{esc(t["why_h"])}</h2><p class="lead">{esc(t["why_p"])}</p><div class="cards">{why}</div></div></section>\n'
        + f'<section class="band soft"><div class="wrap"><h2>{esc(t["tour_h"])}</h2><p class="lead">{esc(t["tour_p"])}</p><div class="tour">{tour}</div></div></section>\n'
        + f'<section class="band"><div class="wrap"><h2>{esc(t["feat_h"])}</h2><div class="cards" style="margin-top:28px">{feats}</div></div></section>\n'
        + f'<section class="band soft"><div class="wrap"><h2>{esc(t["fmt_h"])}</h2><p class="lead">{esc(t["fmt_p"])}</p>'
        + f'<div class="chips">{chips}</div><p class="lead" style="margin-top:22px">{to("usage-formats", t["fmt_link"])}</p></div></section>\n'
        + f'<section class="band"><div class="wrap"><div class="status"><h3>{esc(t["state_h"])}</h3><ul>{state}</ul>'
        + f'<p style="margin:10px 0 0">{to(t["state_link"][0], t["state_link"][1])}</p></div></div></section>\n'
        + f'<section class="band soft"><div class="wrap"><h2>{esc(t["go_h"])}</h2><div class="cards" style="margin-top:28px">{go}</div></div></section>\n'
        + "</main>\n"
        + footer_html(site, lang)
        + '<script src="../assets/site.js" defer></script>\n</body>\n</html>\n'
    )


def chooser_html() -> str:
    """网址根目录的入口页：按读者的浏览器语言（或上次的选择）转到 zh/ 或 en/。"""
    return """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Pikna</title>
<link rel="icon" type="image/svg+xml" href="assets/logo.svg">
<style>
body{margin:0;min-height:100vh;display:grid;place-items:center;font:16px/1.7 -apple-system,"Segoe UI","PingFang SC","Microsoft YaHei",system-ui,sans-serif;background:#f5f6fb;color:#1d2136}
main{text-align:center;padding:24px}
img{width:88px;height:88px}
h1{margin:8px 0 2px}
p{margin:0 0 18px;color:#474d6b}
a{display:inline-block;margin:6px;padding:10px 24px;border-radius:10px;background:#4f46e5;color:#fff;text-decoration:none;font-weight:600}
a:hover{background:#7c3aed}
@media (prefers-color-scheme:dark){body{background:#0f1220;color:#e7e9f6}p{color:#b6bad6}}
</style>
<script>
(function () {
  var saved = null;
  try { saved = localStorage.getItem("pikna-lang"); } catch (e) {}
  var langs = navigator.languages && navigator.languages.length ? navigator.languages : [navigator.language || "en"];
  var zh = /^zh/i.test(langs[0] || "");
  var to = saved === "zh" || saved === "en" ? saved : (zh ? "zh" : "en");
  location.replace(to + "/index.html");
})();
</script>
<noscript><meta http-equiv="refresh" content="6; url=en/index.html"></noscript>
</head>
<body>
<main>
<img src="assets/logo.svg" alt="">
<h1>Pikna</h1>
<p>A small, fast image viewer. · 小巧、快、不挡路的看图软件。</p>
<a href="en/index.html">English</a><a href="zh/index.html">中文</a>
</main>
</body>
</html>
"""


def not_found_html(site: Site) -> str:
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>404 · Pikna</title>
<link rel="icon" type="image/svg+xml" href="/{site.base_url.split('/', 3)[-1]}assets/logo.svg">
<style>
body{{margin:0;min-height:100vh;display:grid;place-items:center;font:16px/1.7 -apple-system,"Segoe UI","PingFang SC","Microsoft YaHei",system-ui,sans-serif;background:#f5f6fb;color:#1d2136;text-align:center}}
a{{color:#3b3fd0}}
@media (prefers-color-scheme:dark){{body{{background:#0f1220;color:#e7e9f6}}a{{color:#a9b1ff}}}}
</style>
</head>
<body>
<main>
<h1>404</h1>
<p>{esc(UI['en']['notfound'])} · {esc(UI['zh']['notfound'])}</p>
<p>{esc(UI['en']['notfound_text'])}<br>{esc(UI['zh']['notfound_text'])}</p>
<p><a href="{esc(site.base_url)}en/index.html">{esc(UI['en']['notfound_home'])}</a> · <a href="{esc(site.base_url)}zh/index.html">{esc(UI['zh']['notfound_home'])}</a></p>
</main>
</body>
</html>
"""


# ---------------------------------------------------------------- 写出与核对

def sitemap_xml(site: Site) -> str:
    urls = []
    for lang in LANGS:
        urls.append(f"{site.base_url}{lang}/index.html")
        for page in ordered_pages(site, lang):
            urls.append(f"{site.base_url}{lang}/{page.url}")
    rows = "\n".join(f"  <url><loc>{esc(u)}</loc></url>" for u in urls)
    return f'<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n{rows}\n</urlset>\n'


def write_site(site: Site, out: Path) -> None:
    where = out.resolve()
    if where == ROOT or where in ROOT.parents or (where / ".git").exists() or where.parent == where:
        sys.exit(f"拒绝清空 {where}：输出目录不能是仓库、仓库的上级或某个仓库的根目录")
    if out.exists():
        shutil.rmtree(out)
    (out / "assets" / "images").mkdir(parents=True)
    for name in ("site.css", "site.js"):
        shutil.copy2(ASSETS / name, out / "assets" / name)
    shutil.copy2(ROOT / "docs" / "images" / "logo.svg", out / "assets" / "logo.svg")
    images = ROOT / "docs" / "images"
    for image in sorted(images.rglob("*")):  # 含 en/：英文界面的截图在子文件夹里
        if image.suffix.lower() in (".jpg", ".jpeg", ".png", ".gif", ".webp"):
            target = out / "assets" / "images" / image.relative_to(images)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(image, target)
    for lang in LANGS:
        (out / lang).mkdir()
        (out / lang / "index.html").write_text(landing_html(site, lang), encoding="utf-8")
        entries = []
        for page in ordered_pages(site, lang):
            (out / lang / page.url).write_text(doc_page_html(site, page), encoding="utf-8")
            entries.extend(search_entries(page))
        data = json.dumps(entries, ensure_ascii=False, separators=(",", ":"))
        (out / "assets" / f"search-{lang}.js").write_text(f"window.PIKNA_SEARCH={data};\n", encoding="utf-8")
    (out / "index.html").write_text(chooser_html(), encoding="utf-8")
    (out / "404.html").write_text(not_found_html(site), encoding="utf-8")
    (out / "sitemap.xml").write_text(sitemap_xml(site), encoding="utf-8")
    (out / "robots.txt").write_text(f"User-agent: *\nAllow: /\nSitemap: {site.base_url}sitemap.xml\n", encoding="utf-8")
    (out / ".nojekyll").write_text("", encoding="utf-8")


ATTR = re.compile(r"""(?:href|src)=["']([^"']*)["']""")
ID = re.compile(r"""\b(?:id|name)=["']([^"']+)["']""")


def check_output(site: Site, out: Path) -> None:
    """生成出来的每个页面：站内链接要指到存在的文件，带锚点的要指到存在的锚点，图片要在。"""
    ids: dict[Path, set[str]] = {}
    pages = sorted(out.rglob("*.html"))
    for page in pages:
        ids[page.resolve()] = set(ID.findall(page.read_text(encoding="utf-8")))
    for page in pages:
        text = page.read_text(encoding="utf-8")
        for url in ATTR.findall(text):
            if not url or url.startswith(("http:", "https:", "mailto:", "tel:", "data:", "javascript:", "//")):
                continue
            path, _, fragment = url.partition("#")
            if url.startswith("/"):  # 404.html 里写的是带站点前缀的绝对路径
                continue
            target = page if not path else (page.parent / unquote(path)).resolve()
            if target.is_dir():
                target = target / "index.html"
            shown = page.relative_to(out).as_posix()
            if not target.exists():
                site.error(f"{shown}：{url} 指向的文件不存在")
            elif fragment and target.suffix == ".html" and unquote(fragment) not in ids.get(target.resolve(), set()):
                site.error(f"{shown}：{url} 的锚点不存在")


def build(out: Path, base_url: str) -> Site:
    site = Site(base_url)
    load_pages(site)
    check_translations(site)
    for lang in LANGS:
        for page in site.order[lang]:
            render_page(site, page)
    for lang in LANGS:
        if not site.pages[lang]:
            site.warn(f"{lang} 一页也没有")
    write_site(site, out)
    check_output(site, out)
    return site


# ---------------------------------------------------------------- 自检

def selftest() -> int:
    failures = []

    def check(name: str, got, want) -> None:
        if got != want:
            failures.append(f"{name}：得到 {got!r}，应为 {want!r}")

    # 锚点与 GitHub 的算法一致（文档里现成的链接就是这样写的）
    check("slug 1", slugify("1. 打开图像、文件夹与压缩包"), "1-打开图像文件夹与压缩包")
    check("slug 2", slugify("取色（K）"), "取色k")
    check("slug 3", slugify("另存为（Ctrl+S）"), "另存为ctrls")
    check("slug 4", slugify("Opening images, folders and archives"), "opening-images-folders-and-archives")
    check("slug 5", slugify("A  B"), "a--b")

    md = make_markdown()
    tokens = md.parse("# T\n\n## 1. 一\n\n正文\n\n### 小\n\n## 2. 二\n\n```text\n## 不是标题\n```\n\n## 附录\n\n## 3. 三\n", {})
    parts = split_usage(tokens)
    check("拆节的编号", [n for n, _ in parts], [None, 1, 2, 3])
    check("代码块里的 ## 不拆", len([t for t in parts[2][1] if t.type == "fence"]), 1)
    check("非编号的二级标题留在前一节", "附录" in "".join(plain_of(t) for t in parts[2][1] if t.type == "inline"), True)

    same = make_markdown().parse("## 同名\n\n## 同名\n", {})
    check("同名标题", [h.ident for h in collect_headings(same)], ["同名", "同名-1"])

    # 两个汉字之间的换行不留空格，中英之间留
    check("软换行", make_markdown().render("你好\n世界\n\nabc\n中文"), "<p>你好世界</p>\n<p>abc\n中文</p>\n")

    # 只给 GitHub 上的读者看的行，网站里去掉；别的行（含别的注释）不动
    check("只在 GitHub 上显示的行", GITHUB_ONLY.sub("", "a <!-- github-only -->\nb <!-- x -->\n"), "b <!-- x -->\n")
    check("没有换行的最后一行", GITHUB_ONLY.sub("", "b\n<!-- github-only -->"), "b\n")

    # 链接改写：在一份小小的假站点上走一遍
    site = Site(DEFAULT_BASE_URL)
    src = Source("zh", "docs/usage.md", "", [])
    other = Source("zh", "docs/install.md", "", [])
    site.sources[("zh", "docs/usage.md")] = src
    site.sources[("zh", "docs/install.md")] = other
    page_a = Page("zh", "usage-open", "guide", "一", src, [])
    page_b = Page("zh", "usage-view", "guide", "二", src, [])
    page_i = Page("zh", "install", "start", "安装", other, [])
    src.page_of_id.update({"a": page_a, "b": page_b})
    other.page_of_id.update({"mac": page_i})
    check("同页锚点", resolve(site, "#a", src, page_a), "#a")
    check("别页锚点", resolve(site, "#b", src, page_a), "usage-view.html#b")
    check("别的文档", resolve(site, "install.md#mac", src, page_a), "install.html#mac")
    check("外链", resolve(site, "https://example.com/x", src, page_a), "https://example.com/x")
    check("图片", resolve(site, "images/viewer.jpg", src, page_a), "../assets/images/viewer.jpg")
    check("英文截图在子文件夹里", resolve(site, "images/en/guide.jpg", src, page_a), "../assets/images/en/guide.jpg")
    check("首页的英文截图", landing_image("en", "guide.jpg"), f"{IMG}en/guide.jpg")
    check("首页没有英文版的截图就用通用的", landing_image("en", "viewer.jpg"), f"{IMG}viewer.jpg")
    check("中文首页不找子文件夹", landing_image("zh", "guide.jpg"), f"{IMG}guide.jpg")
    check("首页", resolve(site, "../README.zh-CN.md", src, page_a), "index.html")
    check("另一种语言的首页", resolve(site, "../README.md", src, page_a), "../en/index.html")
    check("源码文件", resolve(site, "../LICENSE", src, page_a), f"{REPO_URL}/blob/{BRANCH}/LICENSE")
    check("没有的锚点会记错误", (resolve(site, "#nope", src, page_a), len(site.errors)), ("#nope", 1))

    # 英文文档链到还没有英文版的文档：退到中文页，并要求加“中文”的小标
    en_src = Source("en", "docs/en/howto.md", "", [])
    site.sources[("en", "docs/en/howto.md")] = en_src
    page_en = Page("en", "howto", "start", "How to", en_src, [])
    marks: dict = {}
    check("英文退到中文", resolve(site, "../usage.md#a", en_src, page_en, marks), "../zh/usage-open.html#a")
    check("退到中文要加小标", marks, {"class": "zh-only", "hreflang": "zh"})
    en_install = Source("en", "docs/en/install.md", "", [])
    en_install.default_slug = "install"
    site.sources[("en", "docs/en/install.md")] = en_install
    marks = {}
    check("英文自己有的页面不退", (resolve(site, "install.md", en_src, page_en, marks), marks), ("install.html", {}))
    check("英文页的首页", resolve(site, "../../README.md", en_src, page_en), "index.html")
    check("英文页指向中文的自述", resolve(site, "../../README.zh-CN.md", en_src, page_en), "../zh/index.html")

    # 链接文字末尾的 (Chinese) 去掉，只剩这一个词的不动
    kids = make_markdown().parse("[Usage (Chinese)](x) and [(Chinese)](y)", {})[1].children
    drop_chinese_tag(kids, 0)
    check("去掉 (Chinese)", "".join(k.content for k in kids if k.type == "text"), "Usage and (Chinese)")
    drop_chinese_tag(kids, next(i for i, k in enumerate(kids) if k.type == "link_open" and i > 0))
    check("只剩 (Chinese) 的不动", "".join(k.content for k in kids if k.type == "text"), "Usage and (Chinese)")

    failures += parity.selftest(make_markdown())

    if failures:
        print("\n".join(failures))
        return 1
    print("selftest ok")
    return 0


# ---------------------------------------------------------------- 入口

def main() -> int:
    parser = argparse.ArgumentParser(description="把 docs/ 生成成静态网站")
    parser.add_argument("--out", default=str(ROOT / "target" / "site"), help="输出目录（会先清空），默认 target/site")
    parser.add_argument("--base-url", default=DEFAULT_BASE_URL, help="网站的根网址（写进 canonical 与 sitemap），默认项目页的地址")
    parser.add_argument("--selftest", action="store_true", help="自检")
    parser.add_argument(
        "--stamp", nargs="*", metavar="名字",
        help="给英文页盖对照戳（表示已经对着现在的中文看过它了）；可以只写几个页面名，不写就是全部。结构对不上的不盖",
    )
    args = parser.parse_args()
    if args.selftest:
        return selftest()
    if args.stamp is not None:
        return stamp_translations(set(args.stamp))
    site = build(Path(args.out), args.base_url)
    for line in site.warnings:
        print(f"提示：{line}")
    for line in site.errors:
        print(f"错误：{line}")
    if os.environ.get("GITHUB_ACTIONS"):  # 在 Actions 的运行页上把提醒标到文件上
        for file, message in site.annotations:
            print(f"::warning file={file}::{message}")
    pages = sum(len(site.pages[lang]) for lang in LANGS)
    print(f"生成了 {pages} 个文档页（中文 {len(site.pages['zh'])}，英文 {len(site.pages['en'])}），输出在 {args.out}")
    return 1 if site.errors else 0


if __name__ == "__main__":
    sys.exit(main())
