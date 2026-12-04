#!/usr/bin/env python3
"""把 Rust 源码里的中文字面量迁到 `crate::i18n`：看一眼、提取、回填、检查。

英文化的做法（Issue #7、#8）是“原文是中文，译文进语言包”；这个脚本是迁移与守门的工具：
  scan     只看不动：各种形态各有多少（自动能改的、要人工看的、不用翻译的）
  extract  列出要翻译的原文（语言包里已经有译文的跳过），写成 tsv，译者填第二列
  fill     把译者按编号写的译文合进语言包（`编号 TAB 译文`），并把原文与译文并排印出来复核
  apply    把字面量包上 tr() / n_() / tr_fmt!()，补上 use；改完请 cargo fmt
  check    还有没包上的汉字字面量吗？包上的都有译文吗？语言包里有没有没人用的条目？
           CI 用它守门：新写的中文提示语不包上 tr()、没有英文译文，就过不了
           另外跟着查术语表（tools/i18n/glossary.tsv，细节见 glossary.py）：英文译文与英文文档里的用词、
           拼写，以及英文文档里残留的汉字
  glossary 只查术语表那一项（快）

用法：
  python tools/i18n/migrate.py scan    [路径…]
  python tools/i18n/migrate.py extract 文件.rs… [--tsv crates/pikna/i18n/en.tsv] [-o todo.tsv [--show]]
  python tools/i18n/migrate.py fill    todo.tsv answers.txt [--tsv crates/pikna/i18n/en.tsv]
  python tools/i18n/migrate.py apply   文件.rs… [--dry-run]
  python tools/i18n/migrate.py check   [路径…] [--list 清单.txt] [--tsv crates/pikna/i18n/en.tsv]
  python tools/i18n/migrate.py glossary [--tsv crates/pikna/i18n/en.tsv]
  python tools/i18n/migrate.py selftest

`check --list` 的清单是一行一个路径（文件或目录），`#` 开头的是注释：迁移还没做完的这段时间，只检查已经
迁完的文件；迁完的文件一个也不会再退回去。没写路径也没写清单就检查整个 crates。

怎么分类（`scan` 的各个“形态”）：
  plain       最常见：包成 tr("…")，位置不变
  fmt         format! / println! 等的格式串：改成 tr_fmt!("…", 具名参数…)（隐式捕获补成显式，
              带格式的 {x:>3} 把格式挪进参数里先做好）
  const       const / static 里的：包成 n_("…") 并把类型里的 &str 换成 Msg，用到的地方编译器会逐个指出来，
              手工加 .tr()
  inmacro     WRAPPING_MACROS（现在只有 keymap 的 action_names!）的调用里的：宏的定义里自己包 tr()，
              调用处照原样写；原文要翻译，进语言包
  wrapped     已经包好了
  pattern     match 的模式、matches! 里的：不能调函数，要人工改
  logic       拿来比较、查找、切分的（contains、== 之类）：多半是在解析而不是显示，要人工看
  const-fn    const fn 里的：调不了 tr()，要人工改
  manual      concat! / include_str! 等编译期宏、write! 的格式串、混用位置与具名参数等：要人工改
  dev         panic! / assert! / expect 里的：给开发者看的，不翻译
  attr / test 属性里的、测试里的：不翻译
  keep        同一行的行尾写了 `// i18n: keep` 的：有意不翻译，比如各种语言的自称“中文”；check 不再报

已知的局限（够迁一遍代码，不是通用的 Rust 解析器）：
  - 尖括号里的逗号（`foo::<A, B>()`）与不带括号的闭包参数（`|a, b|`）会被当成参数分隔
  - 格式串里的占位符里不能有转义
"""

import argparse
import bisect
import difflib
import os
import re
import sys
import tempfile
from collections import Counter, defaultdict
from dataclasses import dataclass
from pathlib import Path

import glossary

sys.stdout.reconfigure(encoding="utf-8")
sys.stderr.reconfigure(encoding="utf-8")

# 汉字，加上中文才用的标点（、。《》「」【】全角的逗号、冒号、分号、问号、括号、波浪线）：
# 光有标点没有汉字的字面量（`format!("{a}：{b}")`）拼进英文句子里同样露馅，所以一样要翻译。
# 中文排版里的弯引号 “” 与省略号、间隔号在英文里也用，不算。
HAN = re.compile(
    r"[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff"
    r"\u3001\u3002\u3008-\u3011\u3014-\u301b\uff01\uff08\uff09\uff0c\uff1a\uff1b\uff1f\uff5e]"
)

TOKEN = re.compile(
    r"""
   (?P<ws>\s+)
 | (?P<lc>//[^\n]*)
 | (?P<bc>/\*)
 | (?P<rstr>(?:br|rb|cr|r)(?P<h>\#*)")
 | (?P<str>[bc]?")
 | (?P<chr>b?'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])')
 | (?P<life>'[A-Za-z_][A-Za-z0-9_]*)
 | (?P<ident>[A-Za-z_][A-Za-z0-9_]*)
 | (?P<num>\d[A-Za-z0-9_.]*)
 | (?P<arrow>=>)
 | (?P<punct>[(){}\[\];,!.#:<>=&|+\-*/%^~?@$])
 | (?P<other>.)
""",
    re.X | re.S,
)

ESC = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}

FMT_MACROS = {"format", "print", "println", "eprint", "eprintln"}
WRITE_MACROS = {"write", "writeln"}
DEV_MACROS = {
    "panic", "assert", "assert_eq", "assert_ne", "debug_assert", "debug_assert_eq",
    "debug_assert_ne", "unreachable", "todo", "unimplemented",
}
MANUAL_MACROS = {
    "concat", "include_str", "include_bytes", "env", "option_env", "stringify",
    "compile_error", "cfg", "thread_local", "lazy_static",
}
PATTERN_MACROS = {"matches"}
# 字符串直接放在这些宏里时，包上 tr() 是安全的：它们的参数是普通表达式
EXPR_MACROS = {"vec", "tr_fmt", "trn"}
KNOWN_MACROS = FMT_MACROS | WRITE_MACROS | DEV_MACROS | PATTERN_MACROS | EXPR_MACROS
DEV_CALLS = {"expect", "expect_err"}
LOGIC_METHODS = {
    "contains", "starts_with", "ends_with", "find", "rfind", "strip_prefix", "strip_suffix",
    "split", "splitn", "rsplit", "rsplitn", "split_once", "rsplit_once", "replace", "replacen",
    "trim_matches", "trim_start_matches", "trim_end_matches", "eq", "ne", "eq_ignore_ascii_case",
    "matches", "match_indices",
}
WRAP_CALLS = {"tr", "n_", "tr_plural"}
# 参数要求是字面量、编译期就定下来的宏：里面的字符串不是给人看的，也包不了函数调用
# （`cfg!(target_os = "macos")` 在 const 表里出现时，不能被当成表里的一项去包）
LITERAL_MACROS = {
    "cfg", "cfg_attr", "env", "option_env", "concat", "include_str", "include_bytes", "stringify",
    "compile_error",
}
KEYWORDS = {
    "if", "while", "match", "for", "in", "return", "let", "else", "fn", "loop", "as", "move",
    "mut", "ref", "break", "continue", "where", "impl", "dyn", "unsafe", "async", "await",
}

# 自己的定义里就给字面量包 tr() 的宏：调用处的字面量照原样写，不能再包（`$about:literal` 收不了函数调用）
WRAPPING_MACROS = {"action_names"}

# 随仓库带的、不依赖 pikna 因而没法自己包 tr() 的代码（vendor/ 里引进来的 crate）：它们的错误值是
# `&'static str`，由 pikna 这一侧在显示时 `tr(msg)` 查译文。所以这些文件里的汉字字面量就是语言包的键：
# check 照常要求每一条都有译文，并把它们算作“有人用”；它们不能交给 apply 去改（只用 extract 与 fill）。
EXTERNAL_KEY_FILES = ["vendor/basisu/src/texture.rs"]
EXTERNAL_KEY_KINDS = {"plain", "fmt", "const", "manual"}

# 要翻译的形态（进语言包）；其余的不进
TRANSLATED = {"plain", "fmt", "const", "inmacro"}
# 脚本能自己改的形态
AUTO = {"plain", "fmt", "const"}

PLACEHOLDER = re.compile(r"\{\{|\}\}|\{([^{}]*)\}")

# 行尾的 `// i18n: keep`：这一行里的汉字字面量有意不翻译
KEEP_MARK = re.compile(r"//\s*i18n:\s*keep\b")
# 标记能管到的形态：已经包好的、测试里的、属性里的、给开发者看的，本来就不用管。
# const / static 表里的不在其中：表的类型要换成 Msg，表里的字符串不能有的包有的不包
KEEPABLE = {"plain", "fmt", "pattern", "logic", "const-fn", "manual"}


# ───────────────────────── 词法 ─────────────────────────


def read_str(src: str, i: int):
    """i 指向开头引号之后；返回（内容，终止引号之后的位置）。"""
    out = []
    n = len(src)
    while i < n:
        c = src[i]
        if c == '"':
            return "".join(out), i + 1
        if c == "\\":
            d = src[i + 1]
            if d in ESC:
                out.append(ESC[d])
                i += 2
            elif d == "x":
                out.append(chr(int(src[i + 2 : i + 4], 16)))
                i += 4
            elif d == "u":
                j = src.index("}", i)
                out.append(chr(int(src[i + 3 : j].replace("_", ""), 16)))
                i = j + 1
            elif d in "\r\n":
                i += 2
                while i < n and src[i] in " \t\r\n":
                    i += 1
            else:
                out.append(d)
                i += 2
        else:
            out.append(c)
            i += 1
    return "".join(out), n


def read_raw(src: str, i: int, hashes: str):
    end = '"' + hashes
    j = src.find(end, i)
    if j < 0:
        return src[i:], len(src)
    return src[i:j], j + len(end)


def skip_block_comment(src: str, i: int) -> int:
    depth = 1
    n = len(src)
    while i < n and depth:
        a = src.find("/*", i)
        b = src.find("*/", i)
        if b < 0:
            return n
        if 0 <= a < b:
            depth += 1
            i = a + 2
        else:
            depth -= 1
            i = b + 2
    return i


@dataclass
class Tok:
    kind: str  # str ident punct life chr num arrow other
    text: str  # 源码里的原样
    start: int
    end: int
    value: str = ""  # 字符串的内容（转义已还原）
    is_text: bool = False  # 是不是普通的（非字节、非 C）字符串


def tokenize(src: str) -> list:
    toks = []
    pos, n = 0, len(src)
    while pos < n:
        m = TOKEN.match(src, pos)
        kind = m.lastgroup
        if kind == "h":
            kind = "rstr"
        start = pos
        pos = m.end()
        if kind in ("ws", "lc"):
            continue
        if kind == "bc":
            pos = skip_block_comment(src, pos)
            continue
        if kind in ("str", "rstr"):
            if kind == "rstr":
                value, pos = read_raw(src, pos, m.group("h"))
            else:
                value, pos = read_str(src, pos)
            prefix = src[start : m.end()]
            toks.append(
                Tok("str", src[start:pos], start, pos, value, not prefix.startswith(("b", "c")))
            )
            continue
        toks.append(Tok(kind, m.group(), start, pos))
    return toks


# ───────────────────────── 结构 ─────────────────────────


@dataclass
class MacroCall:
    name: str
    name_tok: int
    open: int
    close: int


@dataclass
class ConstItem:
    name: str
    type_start: int  # token 下标（含）
    type_end: int  # 不含（就是 `=`）
    init_start: int
    init_end: int  # 不含（就是 `;`）


def is_open(t: Tok) -> bool:
    return t.kind == "punct" and t.text in "([{"


def is_close(t: Tok) -> bool:
    return t.kind == "punct" and t.text in ")]}"


def split_top(args: str) -> list:
    """按最外层的逗号切开：`windows, any(a, b)` → [`windows`, `any(a, b)`]。"""
    out, depth, cur = [], 0, []
    for ch in args:
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        if ch == "," and depth == 0:
            out.append("".join(cur).strip())
            cur = []
        else:
            cur.append(ch)
    tail = "".join(cur).strip()
    if tail:
        out.append(tail)
    return out


def requires_test(pred: str) -> bool:
    """`cfg(…)` 里的条件是不是一定要 test 才成立：只有测试构建里才有这段代码。
    `any(windows, test)` 在正式版里也有（Windows 上），所以不算。"""
    pred = pred.strip()
    if pred == "test":
        return True
    m = re.fullmatch(r"all\s*\((.*)\)", pred, re.S)
    return bool(m) and any(requires_test(arg) for arg in split_top(m.group(1)))


def attr_is_test(text: str) -> bool:
    """方括号里的内容是 `test`，或 `cfg(<一定要 test 的条件>)`。"""
    text = text.strip()
    if text == "test":
        return True
    m = re.fullmatch(r"cfg\s*\((.*)\)", text, re.S)
    return bool(m) and requires_test(m.group(1))


class Analysis:
    def __init__(self, src: str, path: str, whole_file_is_test: bool = False):
        self.src = src
        self.path = path
        self.toks = tokenize(src)
        self.newlines = [i for i, c in enumerate(src) if c == "\n"]
        n = len(self.toks)
        self.close = {}
        self.parent = [-1] * n
        stack = []
        for i, t in enumerate(self.toks):
            self.parent[i] = stack[-1] if stack else -1
            if is_open(t):
                stack.append(i)
            elif is_close(t) and stack:
                self.close[stack.pop()] = i
                self.parent[i] = stack[-1] if stack else -1
        self.open_of = {c: o for o, c in self.close.items()}
        self.in_attr = [False] * n
        self.in_test = [whole_file_is_test] * n
        self._mark_attrs_and_tests()
        self._find_consts()
        self._find_calls()

    def line_of(self, offset: int) -> int:
        return bisect.bisect_left(self.newlines, offset) + 1

    # —— 属性与测试区域 ——

    def _item_end(self, i: int) -> int:
        """从 token i 起的这一项到哪里结束：第一个 `;`，或第一个 `{…}` 的收尾。"""
        toks, n = self.toks, len(self.toks)
        p = self.parent[i]
        j = i
        while j < n:
            if self.parent[j] != p:
                return j - 1
            t = toks[j]
            if is_open(t):
                if t.text == "{":
                    return self.close.get(j, n - 1)
                j = self.close.get(j, n - 1) + 1
                continue
            if t.kind == "punct" and t.text == ";":
                return j
            j += 1
        return n - 1

    def _mark_attrs_and_tests(self):
        toks, n = self.toks, len(self.toks)
        pending = False
        i = 0
        while i < n:
            t = toks[i]
            if t.kind == "punct" and t.text == "#":
                j = i + 1
                inner = j < n and toks[j].text == "!"
                if inner:
                    j += 1
                if j < n and toks[j].text == "[":
                    k = self.close.get(j, n - 1)
                    text = "".join(x.text for x in toks[j + 1 : k])
                    for x in range(i, k + 1):
                        self.in_attr[x] = True
                    if attr_is_test(text):
                        if inner:
                            self.in_test = [True] * n
                        else:
                            pending = True
                    i = k + 1
                    continue
            if pending:
                end = self._item_end(i)
                for x in range(i, end + 1):
                    self.in_test[x] = True
                pending = False
                i = end + 1
                continue
            i += 1

    # —— const / static 项，const fn ——

    def _find_consts(self):
        toks, n = self.toks, len(self.toks)
        self.consts = []
        self.const_fn_bodies = []
        for i, t in enumerate(toks):
            if t.kind != "ident" or t.text not in ("const", "static"):
                continue
            prev = toks[i - 1] if i else None
            if prev is not None and not (
                prev.text in (";", "{", "}", "]", ")") or prev.text in ("pub", "unsafe", "default")
            ):
                continue  # `<const N: usize>` 之类
            j = i + 1
            k = j
            while k < n and (
                (toks[k].kind == "ident" and toks[k].text in ("unsafe", "async", "extern"))
                or toks[k].kind == "str"
            ):
                k += 1
            if k < n and toks[k].text == "fn":
                m = k
                while m < n and not (toks[m].text == "{" and self.parent[m] == self.parent[i]):
                    if toks[m].text == ";" and self.parent[m] == self.parent[i]:
                        m = n
                        break
                    m += 1
                if m < n:
                    self.const_fn_bodies.append((m, self.close.get(m, n - 1)))
                continue
            if t.text == "static" and j < n and toks[j].text == "mut":
                j += 1
            if not (j + 1 < n and toks[j].kind == "ident" and toks[j + 1].text == ":"):
                continue
            eq = j + 2
            while eq < n:
                if is_open(toks[eq]):
                    eq = self.close.get(eq, n - 1) + 1
                    continue
                if toks[eq].text == ";" and self.parent[eq] == self.parent[i]:
                    eq = n
                    break
                if toks[eq].text == "=" and toks[eq].kind == "punct":
                    break
                eq += 1
            if eq >= n:
                continue
            end = eq + 1
            while end < n:
                if is_open(toks[end]):
                    end = self.close.get(end, n - 1) + 1
                    continue
                if toks[end].text == ";" and self.parent[end] == self.parent[i]:
                    break
                end += 1
            self.consts.append(ConstItem(toks[j].text, j + 2, eq, eq + 1, min(end, n)))

    def const_of(self, i: int):
        for c in self.consts:
            if c.init_start <= i < c.init_end:
                return c
        return None

    def in_const_fn(self, i: int) -> bool:
        return any(a < i < b for a, b in self.const_fn_bodies)

    # —— 宏与函数调用 ——

    def _find_calls(self):
        toks = self.toks
        self.macro_at = {}
        self.callee_at = {}
        for i, t in enumerate(toks):
            if not is_open(t) or i < 1:
                continue
            p = toks[i - 1]
            if p.kind == "punct" and p.text == "!" and i >= 2 and toks[i - 2].kind == "ident":
                if toks[i - 2].text not in KEYWORDS:
                    self.macro_at[i] = MacroCall(toks[i - 2].text, i - 2, i, self.close.get(i, i))
            elif p.kind == "ident" and t.text == "(" and p.text not in KEYWORDS:
                self.callee_at[i] = p.text

    def args_of(self, open_idx: int) -> list:
        """括号里各个参数的（首 token，末 token）下标。"""
        close = self.close[open_idx]
        out, start, j = [], open_idx + 1, open_idx + 1
        while j < close:
            t = self.toks[j]
            if is_open(t):
                j = self.close.get(j, close) + 1
                continue
            if t.kind == "punct" and t.text == ",":
                out.append((start, j - 1))
                start = j + 1
            j += 1
        if start < close:
            out.append((start, close - 1))
        return out

    def text_of(self, first: int, last: int) -> str:
        return self.src[self.toks[first].start : self.toks[last].end]


# ───────────────────────── 分类 ─────────────────────────


@dataclass
class Lit:
    path: str
    line: int
    kind: str
    tok: int
    start: int
    end: int
    value: str
    key: str  # 进语言包的原文（格式串里去掉了格式）
    macro: MacroCall = None
    const: ConstItem = None
    note: str = ""


def norm_key(value: str) -> str:
    """格式串当语言包的原文时，占位符里的格式（`{x:>3}`）去掉：格式挪到参数里先做好。"""

    def fix(m):
        if m.group(1) is None:
            return m.group()
        return "{" + m.group(1).partition(":")[0] + "}"

    return PLACEHOLDER.sub(fix, value)


def wrapped_key(a: Analysis, i: int, p: int):
    """字面量 i（在括号 p 里）已经包好了吗：包好了返回包它的东西的名字。"""
    toks = a.toks
    callee = a.callee_at.get(p)
    nxt = toks[i + 1] if i + 1 < len(toks) else None
    if callee in WRAP_CALLS and i == p + 1 and nxt is not None and (
        nxt.text == ")" or nxt.text == ","
    ):
        return callee
    m = a.macro_at.get(p)
    if m and m.name == "tr_fmt" and i == p + 1 and nxt is not None and nxt.text in (",", ")"):
        return "tr_fmt"
    if m and m.name == "trn":
        args = a.args_of(p)
        if len(args) >= 2 and args[1] == (i, i):
            return "trn"
    return None


def in_literal_macro(a: Analysis, i: int) -> bool:
    """token i 在不是给人看的、只收字面量的宏里（不管多深）吗。"""
    q = a.parent[i]
    while q >= 0:
        m = a.macro_at.get(q)
        if m and m.name in LITERAL_MACROS:
            return True
        q = a.parent[q]
    return False


def classify(a: Analysis, i: int):
    """（形态，外层的宏或 None，const 项或 None，备注）"""
    toks = a.toks
    if a.in_attr[i]:
        return "attr", None, None, ""
    if a.in_test[i]:
        return "test", None, None, ""
    p = a.parent[i]
    if p >= 0:
        w = wrapped_key(a, i, p)
        if w:
            return "wrapped", a.macro_at.get(p), a.const_of(i), w
    # 落在 WRAPPING_MACROS 的调用里（不管多深）：宏自己包，这里不动，但原文要进语言包
    q = p
    while q >= 0:
        outer = a.macro_at.get(q)
        if outer and outer.name in WRAPPING_MACROS:
            return "inmacro", outer, None, outer.name + "!"
        q = a.parent[q]
    macro = a.macro_at.get(p) if p >= 0 else None
    if macro and macro.name in MANUAL_MACROS:
        return "manual", macro, None, macro.name + "!"
    if macro and macro.name not in KNOWN_MACROS:
        # 不认识的宏（如 windows 的 w!、s!）多半要求字面量，包上 tr() 会编译不过：交给人
        return "manual", macro, None, macro.name + "!"
    if macro and macro.name in DEV_MACROS:
        # `const _: () = assert!(…, "给开发者的")` 虽在 const 项里，说的话也是给开发者的
        return "dev", macro, None, macro.name
    c = a.const_of(i)
    if c:
        return "const", None, c, c.name
    if a.in_const_fn(i):
        return "const-fn", None, None, ""
    if macro:
        name = macro.name
        if name in DEV_MACROS:
            return "dev", macro, None, name
        if name in PATTERN_MACROS and i != p + 1:
            return "pattern", macro, None, name + "!"
        if name in FMT_MACROS and i == p + 1 and toks[i + 1].text in (",", ")"):
            return "fmt", macro, None, name + "!"
        if name in WRITE_MACROS:
            # write!(写到哪里, "格式串", …)：格式串是第二个参数
            args = a.args_of(p)
            if len(args) >= 2 and args[1] == (i, i) and toks[i + 1].text in (",", ")"):
                return "fmt", macro, None, name + "!"
    callee = a.callee_at.get(p) if p >= 0 else None
    if callee in DEV_CALLS:
        return "dev", None, None, callee
    if callee in LOGIC_METHODS:
        return "logic", None, None, callee
    # match 的模式：`"…" =>`、`"…" | "…" =>`、`"…" if`
    j = i + 1
    while j + 1 < len(toks) and toks[j].text == "|" and toks[j + 1].kind == "str":
        j += 2
    if j < len(toks) and (toks[j].kind == "arrow" or (toks[j].kind == "ident" and toks[j].text == "if")):
        return "pattern", None, None, "match 的模式"
    # 比较：`== "…"`、`"…" ==`、`!=`
    def is_cmp(k):
        return (
            0 <= k < len(toks) - 1
            and toks[k].text in ("=", "!")
            and toks[k + 1].text == "="
            and toks[k].end == toks[k + 1].start
        )

    if is_cmp(i - 2) or is_cmp(i + 1):
        return "logic", None, None, "=="
    return "plain", None, None, ""


def keep_lines(src: str) -> set:
    """行尾写了 `// i18n: keep` 的行号（从 1 数；和 Analysis.line_of 一样只按 \\n 分行）。"""
    return {n for n, line in enumerate(src.split("\n"), 1) if KEEP_MARK.search(line)}


def analyze(path: Path, text: str = None, test_file: bool = False):
    src = text if text is not None else path.read_bytes().decode("utf-8")
    a = Analysis(src, str(path), test_file)
    keep = keep_lines(src)
    lits = []
    for i, t in enumerate(a.toks):
        if t.kind != "str" or not t.is_text or not HAN.search(t.value):
            continue
        kind, macro, const, note = classify(a, i)
        if kind in KEEPABLE and (a.line_of(t.start) in keep or a.line_of(t.end - 1) in keep):
            kind, note = "keep", ""
        key = norm_key(t.value) if kind in ("fmt", "wrapped") and (
            kind == "fmt" or note in ("tr_fmt", "trn")
        ) else t.value
        lit = Lit(str(path), a.line_of(t.start), kind, i, t.start, t.end, t.value, key, macro, const, note)
        if kind == "fmt":
            renamed = renamed_key(a, lit)
            if renamed is not None:
                lit.key = renamed
        lits.append(lit)
    return a, lits


def renamed_key(a: Analysis, lit: Lit):
    """apply 改写这条 format! 之后进语言包的键；和 `norm_key(value)` 一样就返回 None。
    位置参数（`{}`）与行内捕获（`{key}`）混用时，apply 会把位置参数改成按表达式起的名字，
    extract 给出的键也得是改后的，不然 fill 写进语言包的键对不上，check 才发现缺译文。"""
    edit, _ = rewrite_fmt(a, lit)
    if edit is None:
        return None
    text = edit[2]
    at = text.find("tr_fmt!(")
    if at < 0:
        return None
    toks = tokenize(text[at + len("tr_fmt!(") :])
    if not toks or toks[0].kind != "str" or not toks[0].is_text:
        return None
    key = norm_key(toks[0].value)
    return None if key == lit.key else key


def is_test_path(rel: str) -> bool:
    parts = rel.replace("\\", "/").split("/")
    name = parts[-1]
    return (
        name == "tests.rs"
        or name.endswith("_tests.rs")
        or "tests" in parts[:-1]
        or "benches" in parts
        or "fuzz" in parts[:-1]
    )


# `#[cfg(test)] mod x;`：声明的那个文件整个只在测试构建里存在（中间可以夹别的属性）
CFG_TEST_MOD = re.compile(
    r"#\[cfg\(test\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;"
)
_test_only = None


def test_only_files() -> list:
    """被 `#[cfg(test)] mod x;` 声明的文件（的绝对路径），连同它们名下的子目录：里面的字符串是给测试看的。"""
    global _test_only
    if _test_only is None:
        found = []
        for f in collect(["crates"]):
            src = f.read_bytes().decode("utf-8")
            for m in CFG_TEST_MOD.finditer(src):
                name = m.group(1)
                base = f.parent if f.name in ("mod.rs", "main.rs", "lib.rs") else f.parent / f.stem
                for cand in (base / f"{name}.rs", base / name / "mod.rs"):
                    if cand.exists():
                        found.append(cand.resolve())
        _test_only = found
    return _test_only


def is_under(path: Path, folder: Path) -> bool:
    try:
        path.relative_to(folder)
    except ValueError:
        return False
    return True


def is_test_only_module(f: Path) -> bool:
    here = f.resolve()
    for t in test_only_files():
        # x.rs 的子模块放在 x/ 里；x/mod.rs 的放在同一层
        folder = t.parent if t.name == "mod.rs" else t.with_suffix("")
        if here == t or is_under(here, folder):
            return True
    return False


def collect(paths) -> list:
    out = []
    for raw in paths:
        p = Path(raw)
        if p.is_file():
            out.append(p)
            continue
        for root, dirs, files in os.walk(p):
            dirs[:] = sorted(d for d in dirs if d not in ("target", "vendor", ".git", "node_modules"))
            for f in sorted(files):
                if f.endswith(".rs"):
                    out.append(Path(root) / f)
    return out


# ───────────────────────── 语言包 tsv ─────────────────────────


def esc(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\n", "\\n").replace("\t", "\\t")


def esc_key(text: str) -> str:
    """一行开头的原文：自己以 `#` 开头的，写成 `\\#`，不然这一行会被当成注释。"""
    out = esc(text)
    return "\\" + out if out.startswith("#") else out


def unesc(text: str) -> str:
    out, i = [], 0
    while i < len(text):
        c = text[i]
        if c != "\\":
            out.append(c)
            i += 1
            continue
        d = text[i + 1 : i + 2]
        if d not in ("\\", "n", "t", "#"):
            raise ValueError(f"不认识的转义 \\{d}")
        out.append({"\\": "\\", "n": "\n", "t": "\t", "#": "#"}[d])
        i += 2
    return "".join(out)


def read_tsv_rows(path: Path) -> list:
    """（行号, 原文, 译文）；译文是空的也列出来。"""
    rows = []
    if not path.exists():
        return rows
    for number, line in enumerate(path.read_bytes().decode("utf-8").splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        cols = line.split("\t")
        try:
            key = unesc(cols[0])
            value = unesc(cols[1]) if len(cols) > 1 else ""
        except ValueError as why:
            raise SystemExit(f"{path}:{number}：{why}")
        rows.append((number, key, value))
    return rows


def read_tsv(path: Path) -> dict:
    """原文 → 译文（译文是空的不算）。"""
    return {key: value for _, key, value in read_tsv_rows(path) if value}


def fnv1a(text: str) -> int:
    h = 0x811C9DC5
    for b in text.encode("utf-8"):
        h = ((h ^ b) * 0x01000193) & 0xFFFFFFFF
    return h


def placeholders(text: str) -> list:
    """占位符（去重排序）：`{}` 按顺序记成 #0、#1……，`{0}` 记成 #0，`{名字}` 就是名字。"""
    found, nxt = set(), 0
    for m in PLACEHOLDER.finditer(text):
        name = m.group(1)
        if name is None:
            continue
        name = name.partition(":")[0]
        if name == "":
            found.add(f"#{nxt}")
            nxt += 1
        elif name.isdigit():
            found.add(f"#{name}")
        else:
            found.add(name)
    return sorted(found)


# ───────────────────────── 改写 ─────────────────────────


# 给位置参数起名时不当名字用的词：关键字，以及表达式里常见却不说明“这是什么”的
NAME_SKIP = KEYWORDS | {
    "self", "Self", "crate", "super", "true", "false", "format", "type", "use", "pub", "struct",
    "enum", "trait", "mod", "const", "static",
}


def arg_name(expr: str, taken: set, index: int) -> str:
    """位置参数起个名字：表达式里第一个像变量名的标识符（`self.files.len()` 取 files，
    `human(bytes)` 取 bytes）；撞了名、找不到，就叫 argN（N 是它在位置参数里的序号）。"""
    expr = expr.strip()
    call = re.match(r"^[A-Za-z_][A-Za-z0-9_:]*\((.*)\)$", expr, re.S)
    if call:
        expr = call.group(1)
    for ident in re.findall(r"[A-Za-z_][A-Za-z0-9_]*", expr):
        if ident in NAME_SKIP or ident[0].isupper():
            continue
        if ident not in taken:
            return ident
        break
    return f"arg{index}"


def rewrite_fmt(a: Analysis, lit: Lit):
    """把 format! / println! 等的格式串改成 tr_fmt!。返回（起，止，新文本），或（None, 原因）。"""
    call = lit.macro
    toks = a.toks
    args = a.args_of(call.open)
    # write!(写到哪里, "格式串", …) 的格式串是第二个参数，其余的宏是第一个
    writer = a.text_of(*args[0]) if call.name in WRITE_MACROS else None
    rest = args[2:] if writer is not None else args[1:]
    parsed = []  # （"named"/"pos", 名字, 表达式）
    named, pos = {}, []
    for k, (first, last) in enumerate(rest):
        t = toks[first]
        if (
            t.kind == "ident"
            and last > first
            and toks[first + 1].text == "="
            and not (first + 2 <= last and toks[first + 2].text == "=")
        ):
            named[t.text] = k
            parsed.append(("named", t.text, a.text_of(first + 2, last)))
        else:
            pos.append(k)
            parsed.append(("pos", None, a.text_of(first, last)))

    literal = a.src[lit.start : lit.end]
    q0, q1 = literal.index('"'), literal.rindex('"')
    head, inner, tail = literal[: q0 + 1], literal[q0 + 1 : q1], literal[q1:]

    # 位置参数（`{}`）与具名参数、隐式捕获（`{key}`）混着用：tr_fmt! 只认一种，位置参数改成具名的。
    # 名字取自参数表达式，译者看到 {count} 比 {} 好懂
    capture_names = []
    for m in PLACEHOLDER.finditer(inner):
        if m.group(1) is None:
            continue
        arg = m.group(1).partition(":")[0]
        if arg and not arg.isdigit() and arg not in named and arg not in capture_names:
            capture_names.append(arg)
    pos_names = {}
    if pos and (named or capture_names):
        taken = set(named) | set(capture_names)
        for n, k in enumerate(pos):
            pos_names[k] = arg_name(parsed[k][2], taken, n)
            taken.add(pos_names[k])

    out, last_end, nxt = [], 0, 0
    wraps = defaultdict(set)
    captures = []
    issues = []
    for m in PLACEHOLDER.finditer(inner):
        if m.group(1) is None:
            continue
        arg, _, spec = m.group(1).partition(":")
        if "$" in spec or "*" in spec:
            issues.append("宽度或精度来自参数")
            continue
        if arg == "":
            if nxt >= len(pos):
                issues.append("占位符比位置参数多")
                continue
            target = ("rest", pos[nxt])
            nxt += 1
        elif arg.isdigit():
            if int(arg) >= len(rest):
                issues.append("序号越界")
                continue
            target = ("rest", int(arg))
        elif arg in named:
            target = ("rest", named[arg])
        else:
            target = ("capture", arg)
            if arg not in captures:
                captures.append(arg)
        out.append(inner[last_end : m.start()])
        out.append("{" + pos_names.get(target[1], arg) + "}" if target[0] == "rest" else "{" + arg + "}")
        last_end = m.end()
        if spec:
            wraps[target].add(spec)
    out.append(inner[last_end:])
    new_inner = "".join(out)
    for target, specs in wraps.items():
        if len(specs) > 1:
            issues.append("同一个参数用了不同的格式")
    if issues:
        return None, "；".join(sorted(set(issues)))

    def with_spec(expr, target):
        specs = wraps.get(target)
        if not specs:
            return expr
        return 'format!("{:%s}", %s)' % (next(iter(specs)), expr)

    new_args = []
    for k, (kind, name, expr) in enumerate(parsed):
        expr = with_spec(expr, ("rest", k))
        if kind == "named":
            new_args.append(f"{name} = {expr}")
        elif k in pos_names:
            new_args.append(f"{pos_names[k]} = {expr}")
        else:
            new_args.append(expr)
    for name in captures:
        new_args.append(f"{name} = {with_spec(name, ('capture', name))}")

    key_literal = head + new_inner + tail
    plain_text = not new_args and "{" not in new_inner and "}" not in new_inner
    if plain_text:
        shown = f"tr({literal})"
    else:
        shown = "tr_fmt!(" + key_literal + "".join(", " + x for x in new_args) + ")"
    name = call.name
    if name == "format":
        text = shown + (".to_string()" if plain_text else "")
    elif writer is not None:
        text = f'{name}!({writer}, "{{}}", {shown})'
    else:
        text = f'{name}!("{{}}", {shown})'
    return (toks[call.name_tok].start, toks[call.close].end, text), ""


def plan_edits(a: Analysis, lits: list):
    """要做的改动：[(起, 止, 新文本)]、用到的名字、要人工处理的 [(Lit, 原因)]。"""
    edits, names, manual = [], set(), []
    const_done = set()
    for lit in lits:
        if lit.kind == "plain":
            text = a.src[lit.start : lit.end]
            if text == '"、"':
                # 顿号是并列项之间的标点：各语言的写法不同（英文是逗号加空格，译文又不许以空白结尾），
                # 不进语言包，交给 i18n::list_sep()
                edits.append((lit.start, lit.end, "list_sep()"))
                names.add("list_sep")
            else:
                edits.append((lit.start, lit.end, f"tr({text})"))
                names.add("tr")
        elif lit.kind == "fmt":
            edit, why = rewrite_fmt(a, lit)
            if edit is None:
                manual.append((lit, why))
            else:
                edits.append(edit)
                names.add("tr_fmt" if "tr_fmt!(" in edit[2] else "tr")
        elif lit.kind == "const":
            c = lit.const
            if id(c) in const_done:
                continue
            const_done.add(id(c))
            # 表里所有的字符串都包成 n_()：类型换成 Msg 以后，没包的 &str 对不上
            for i in range(c.init_start, c.init_end):
                t = a.toks[i]
                if (
                    t.kind == "str" and t.is_text and wrapped_key(a, i, a.parent[i]) is None
                    and not in_literal_macro(a, i)
                ):
                    edits.append((t.start, t.end, f"n_({t.text})"))
            for i in range(c.type_start, c.type_end):
                t = a.toks[i]
                if t.text == "&" and i + 1 < c.type_end:
                    j = i + 1
                    if a.toks[j].kind == "life":
                        j += 1
                    if j < c.type_end and a.toks[j].kind == "ident" and a.toks[j].text == "str":
                        edits.append((t.start, a.toks[j].end, "Msg"))
            names.update(("n_", "Msg"))
        elif lit.kind in ("pattern", "logic", "const-fn", "manual"):
            manual.append((lit, lit.note))
    return edits, names, manual


def module_blocks(a: Analysis) -> list:
    """内联的 `mod 名字 { … }`（测试模块除外）：[(大括号下标, 收尾下标)]。
    外层的 use 管不到里面，要各用各的。"""
    toks = a.toks
    out = []
    for i, t in enumerate(toks):
        if (
            t.kind == "punct" and t.text == "{" and i >= 2 and not a.in_test[i]
            and toks[i - 1].kind == "ident" and toks[i - 2].kind == "ident" and toks[i - 2].text == "mod"
        ):
            out.append((i, a.close.get(i, i)))
    return out


def scope_of(blocks: list, i: int) -> int:
    """token i 所在的最里层内联模块（大括号下标）；在文件顶层就是 -1。"""
    scope = -1
    for opened, closed in blocks:
        if opened < i < closed and opened > scope:
            scope = opened
    return scope


def statement_cfgs(a: Analysis, idx: int) -> list:
    """包含 token idx 的这条语句或这一项，开头那些 `#[cfg(…)]` 的条件（都要同时成立）。"""
    toks = a.toks
    p = a.parent[idx]
    k = idx - 1
    while k > p:  # p 是外层的开括号；在顶层时是 -1
        t = toks[k]
        if t.kind == "punct" and t.text in ")]" and a.parent[k] == p:
            k = a.open_of.get(k, k) - 1  # 整组括号跳过去
            continue
        if t.kind == "punct" and t.text in (";", "}") and a.parent[k] == p:
            break
        k -= 1
    preds = []
    s = k + 1
    while s + 1 < len(toks) and toks[s].text == "#" and toks[s + 1].text == "[":
        e = a.close.get(s + 1)
        if e is None:
            break
        inner = a.src[toks[s + 2].start : toks[e].start].strip() if s + 2 < e else ""
        m = re.fullmatch(r"cfg\s*\((.*)\)", inner, re.S)
        if m:
            preds.append(" ".join(m.group(1).split()))
        s = e + 1
    return preds


def guard_of(a: Analysis, i: int, scope: int):
    """token i 在 `scope` 这一层里被哪些 `cfg` 条件管着：没有就是 None，多个就是 `all(…)`。
    名字只在条件成立的构建里用到，`use` 就得带同样的条件，否则别的构建会报“未使用的导入”。"""
    preds = list(statement_cfgs(a, i))
    p = a.parent[i]
    while p != scope and p != -1:
        preds += statement_cfgs(a, p)
        p = a.parent[p]
    uniq = list(dict.fromkeys(preds))
    if not uniq:
        return None
    return uniq[0] if len(uniq) == 1 else "all(" + ", ".join(uniq) + ")"


def import_edit(a: Analysis, groups: list, scope: int = -1):
    """在这一层最后一条 use 之后补 `use crate::i18n::{…};`（每组名字一条，条件相同的放一起，
    有条件的前面带 `#[cfg(…)]`）。这一层没有 use 时：内联模块里放在 `{` 之后；
    文件顶层放在开头的 `//!` 与 `#![…]` 之后。groups 是 [(条件或 None, 名字集合)]。"""
    toks = a.toks
    last_end = None
    for i, t in enumerate(toks):
        if t.kind == "ident" and t.text == "use" and a.parent[i] == scope and not a.in_test[i]:
            j = i
            while j < len(toks) and not (toks[j].text == ";" and a.parent[j] == scope):
                j += 1
            if j < len(toks):
                last_end = toks[j].end
    eol = "\r\n" if "\r\n" in a.src else "\n"
    lines = []
    for cond, names in sorted(groups, key=lambda g: (g[0] is not None, g[0] or "")):
        listed = ", ".join(sorted(names, key=lambda n: (n[0].isupper(), n)))
        if cond:
            lines.append(f"#[cfg({cond})]")
        lines.append(f"use crate::i18n::{{{listed}}};")
    line = eol.join(lines)
    if last_end is not None:
        return (last_end, last_end, eol + line)
    if scope >= 0:
        at = toks[scope].end
        return (at, at, eol + line)
    pos, i = 0, 0
    while i + 2 < len(toks) and toks[i].text == "#" and toks[i + 1].text == "!" and toks[i + 2].text == "[":
        i = a.close.get(i + 2, i + 2)
        pos = toks[i].end
        i += 1
    limit = toks[i].start if i < len(toks) else len(a.src)
    for m in re.finditer(r"^[ \t]*//![^\r\n]*", a.src[:limit], re.M):
        pos = max(pos, m.end())
    if pos == 0:
        return (0, 0, line + eol + eol)
    return (pos, pos, eol + eol + line)


def import_edits(a: Analysis, names: set) -> list:
    """每个用到这些名字的层（文件顶层、内联模块）各补 use；名字只在 `cfg` 条件下用的，use 也带条件。"""
    blocks = module_blocks(a)
    need = defaultdict(lambda: defaultdict(set))  # 层 → 名字 → {条件或 None}
    for i, t in enumerate(a.toks):
        if t.kind != "ident" or t.text not in names or a.in_test[i] or a.in_attr[i]:
            continue
        if i and a.toks[i - 1].text in (".", "::"):
            continue
        scope = scope_of(blocks, i)
        need[scope][t.text].add(guard_of(a, i, scope))
    edits = []
    for scope, by_name in sorted(need.items()):
        grouped = defaultdict(set)  # 条件 → 名字
        for name, conds in by_name.items():
            if None in conds:
                cond = None
            else:
                ordered = sorted(conds)
                cond = ordered[0] if len(ordered) == 1 else "any(" + ", ".join(ordered) + ")"
            grouped[cond].add(name)
        edits.append(import_edit(a, list(grouped.items()), scope))
    return edits


def apply_edits(src: str, edits: list) -> str:
    for start, end, text in sorted(edits, key=lambda e: (e[0], e[1]), reverse=True):
        src = src[:start] + text + src[end:]
    return src


def drop_nested(edits: list) -> list:
    """外层的改动（整个 format! 改写）盖住的里层改动先不做：下一遍重新分析后再改。"""
    out = []
    for edit in sorted(edits, key=lambda e: (e[0], -e[1])):
        if out and edit[0] >= out[-1][0] and edit[1] <= out[-1][1]:
            continue
        out.append(edit)
    return out


I18N_USE = re.compile(r"^use crate::i18n::(?:\{([^}]*)\}|(\w+));[ \t]*$", re.M)


def merge_i18n_import(text: str, names: set):
    """文件顶层已经有一条没带条件的 `use crate::i18n::…;` 时，把缺的名字并进去。
    返回（新内容，有没有处理妥当）；有好几条、带 `#[cfg]`、缩进在里层的，不动，交给人。"""
    found = [m for m in I18N_USE.finditer(text) if not re.search(r"#\[[^\n]*\]\s*$", text[: m.start()])]
    if len(found) != 1 or len(I18N_USE.findall(text)) != 1:
        return text, False
    m = found[0]
    have = [p.strip() for p in (m.group(1) if m.group(1) is not None else m.group(2)).split(",") if p.strip()]
    if not names - set(have):
        return text, True
    merged = sorted(set(have) | names, key=lambda n: (n != "self", n[0].isupper(), n))
    return text[: m.start()] + "use crate::i18n::{" + ", ".join(merged) + "};" + text[m.end() :], True


def migrate_text(path: Path, src: str):
    """把一个文件的内容迁完：返回（新内容，用到的名字，还要人工处理的 [(Lit, 原因)]，改动处数，提示）。
    分几遍：格式串的参数里还有字面量（`menu = "操作一览"`）时，外层改完才轮到里层。"""
    text, names_all, total, manual = src, set(), 0, []
    for _ in range(4):
        a, lits = analyze(path, text, False)
        edits, names, manual = plan_edits(a, lits)
        edits = drop_nested(edits)
        if not edits:
            break
        text = apply_edits(text, edits)
        names_all |= names
        total += len(edits)
    note = ""
    if names_all:
        a, _ = analyze(path, text, False)
        if "use crate::i18n::" in text:
            text, merged = merge_i18n_import(text, names_all)
            if not merged:
                note = "已经有 `use crate::i18n::…`，请手工核对名字：" + ", ".join(sorted(names_all))
        else:
            text = apply_edits(text, import_edits(a, names_all))
    return text, names_all, manual, total, note


# ───────────────────────── 命令 ─────────────────────────


def cmd_scan(args):
    kinds = Counter()
    keys = defaultdict(set)
    detail = Counter()
    files = set()
    const_items = set()
    for f, test_file in iter_files(args.paths):
        a, lits = analyze(f, test_file=test_file)
        for lit in lits:
            kinds[lit.kind] += 1
            keys[lit.kind].add(lit.key)
            if lit.kind in TRANSLATED or lit.kind in ("pattern", "logic", "manual", "const-fn"):
                files.add(lit.path)
            if lit.kind == "fmt":
                edit, why = rewrite_fmt(a, lit)
                if edit is None:
                    detail["fmt（要人工：" + why + "）"] += 1
                elif "format!(\"{:" in edit[2]:
                    detail["fmt（带格式，挪进参数）"] += 1
                elif "tr_fmt!(" in edit[2]:
                    detail["fmt（可直接改）"] += 1
                else:
                    detail["fmt（没有占位符，改成 tr()）"] += 1
            if lit.kind == "const":
                const_items.add((lit.path, lit.const.name, lit.const.init_start))
    order = [
        "plain", "fmt", "const", "inmacro", "wrapped", "pattern", "logic", "const-fn", "manual", "keep",
        "dev", "attr", "test",
    ]
    total = sum(kinds.values())
    print(f"含汉字的字符串字面量共 {total} 个（{len(files)} 个文件里有要处理的）")
    print(f"{'形态':10} {'条数':>6} {'不重复':>6}  处理")
    how = {
        "plain": "自动：tr(\"…\")",
        "fmt": "自动：tr_fmt!(…)，少数要人工",
        "const": "自动：n_(\"…\") + Msg，用到的地方手工 .tr()",
        "inmacro": "宏的调用里的：宏的定义里包 tr()，调用处不动，原文照样进语言包",
        "wrapped": "已经包好",
        "pattern": "人工：模式里不能调函数",
        "logic": "人工：多半在解析，不是在显示",
        "const-fn": "人工：const fn 里调不了 tr()",
        "manual": "人工",
        "keep": "不翻译（行尾有 // i18n: keep）",
        "dev": "不翻译（给开发者看的）",
        "attr": "不翻译（属性）",
        "test": "不翻译（测试）",
    }
    for k in order:
        if kinds[k]:
            print(f"{k:10} {kinds[k]:6d} {len(keys[k]):6d}  {how[k]}")
    translated = set()
    for k in TRANSLATED:
        translated |= keys[k]
    print(f"\n要翻译的原文：{len(translated)} 条不重复，UTF-8 共 {sum(len(t.encode()) for t in translated):,} 字节")
    for k, v in sorted(detail.items()):
        if v:
            print(f"  {k}：{v}")
    print(f"  含汉字的 const / static 项：{len(const_items)} 个")


def iter_files(paths):
    for f in collect(paths):
        test_file = is_test_path(f.as_posix()) or is_test_only_module(f)
        yield f, test_file


def cmd_extract(args):
    have = read_tsv(Path(args.tsv))
    todo = {}
    sites = defaultdict(list)  # 原文 → 它出现的各处：同一句中文在不同地方意思可能不同（同形异义），要逐处核对
    for f, test_file in iter_files(args.files):
        a, lits = analyze(f, test_file=test_file)
        for lit in lits:
            # 顿号是并列项之间的标点：apply 换成 list_sep()，不进语言包
            if lit.kind == "plain" and lit.value == "、":
                continue
            # 已经包好的（apply 过的）也要译：先 apply 再 extract 是平常的顺序
            if (lit.kind in TRANSLATED or lit.kind == "wrapped") and lit.key not in have:
                where = f"{Path(lit.path).name}:{lit.line}"
                if lit.key not in todo:
                    todo[lit.key] = f"{where} {lit.kind}"
                sites[lit.key].append(where)
    lines = [f"{esc_key(k)}\t\t{where}" for k, where in todo.items()]
    text = "\n".join(lines) + ("\n" if lines else "")
    if args.out:
        Path(args.out).write_bytes(text.encode("utf-8"))
        print(f"待翻译 {len(todo)} 条（语言包里已有 {len(have)} 条）-> {args.out}")
        if args.show:
            # 带编号印出来：译者按编号写 answers（fill 认的就是这个编号）
            for number, (k, where) in enumerate(todo.items(), 1):
                more = sites[k][1:]
                extra = f"  另有 {len(more)} 处：" + " ".join(more[:6]) + (" …" if len(more) > 6 else "") if more else ""
                print(f"{number}\t{esc(k)}\t{where}{extra}")
    else:
        sys.stdout.write(text)


def cmd_fill(args):
    todo_path, answers_path = Path(args.todo), Path(args.answers)
    keys = [unesc(l.split("\t")[0]) for l in todo_path.read_bytes().decode("utf-8").splitlines() if l]
    answers, remarks = {}, {}
    for number, line in enumerate(answers_path.read_bytes().decode("utf-8").splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        n, _, rest = line.partition("\t")
        if not n.strip().isdigit():
            raise SystemExit(f"{answers_path}:{number}：行首要是编号")
        # 编号 TAB 译文 [TAB 备注]：备注原样写进语言包的第三列（译文里的制表符写成 \t，不会混进来）
        text, _, remark = rest.partition("\t")
        answers[int(n)] = unesc(text)
        if remark.strip():
            remarks[int(n)] = remark.strip()
    missing = [i for i in range(1, len(keys) + 1) if i not in answers]
    extra = [i for i in answers if not 1 <= i <= len(keys)]
    if missing or extra:
        raise SystemExit(f"编号对不上：缺 {missing[:10]}，多 {extra[:10]}（待翻译共 {len(keys)} 条）")
    tsv = Path(args.tsv)
    existing = tsv.read_bytes().decode("utf-8") if tsv.exists() else ""
    if existing and not existing.endswith("\n"):
        existing += "\n"
    have = read_tsv(tsv) if tsv.exists() else {}
    add = []
    for i, key in enumerate(keys, 1):
        if key in have:
            # 同一份 answers 跑两遍不该写出重复的条目（构建时同一个键出现两次会报错）
            print(f"{i:4d}  {key!r}\n      语言包里已经有了，跳过")
            continue
        bad = placeholders(key) != placeholders(answers[i].split("|")[0]) if answers[i] else False
        mark = "  ← 占位符对不上！" if bad else ""
        print(f"{i:4d}  {key!r}\n      {answers[i]!r}{mark}")
        add.append(f"{esc_key(key)}\t{esc(answers[i])}" + (f"\t{remarks[i]}" if i in remarks else ""))
    tsv.write_bytes((existing + "\n".join(add) + "\n").encode("utf-8"))
    print(f"\n已写入 {len(add)} 条 -> {tsv}")


def cmd_apply(args):
    for f, test_file in iter_files(args.files):
        if test_file:
            print(f"跳过测试文件：{f}")
            continue
        src = Path(f).read_bytes().decode("utf-8")
        new, names, manual, total, note = migrate_text(Path(f), src)
        if total == 0:
            print(f"{f}：没有要改的")
        else:
            if args.dry_run:
                diff = difflib.unified_diff(
                    src.splitlines(), new.splitlines(), str(f), str(f) + "（改后）", lineterm="", n=0
                )
                print("\n".join(diff))
            else:
                Path(f).write_bytes(new.encode("utf-8"))
            print(f"{f}：改了 {total} 处" + ("" if args.dry_run else "；请跑 cargo fmt"))
        if note:
            print(f"  {note}")
        for lit, why in manual:
            print(f"  需要人工：{Path(lit.path).name}:{lit.line}  [{lit.kind}] {why}  {lit.value[:40]!r}")
    return 0


def read_list(path: str) -> list:
    """清单文件：一行一个路径，空行与 # 开头的行不算。路径要真的存在：迁完的文件改了名或删了，
    清单没跟着改，就该当场报错，而不是悄悄少检查一个文件。"""
    out = []
    # utf-8-sig：Windows 上的编辑器（和 PowerShell 5 的 Set-Content）爱在开头加 BOM
    for number, line in enumerate(Path(path).read_bytes().decode("utf-8-sig").splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if not Path(line).exists():
            raise SystemExit(f"{path}:{number}：{line} 不存在（文件改了名或删了？请同步清单）")
        out.append(line)
    return out


def check_paths(args) -> list:
    paths = list(args.paths)
    if args.list:
        paths += read_list(args.list)
    return paths or ["crates"]


def unused_entries(have, used, whole: bool) -> list:
    """语言包里没人用的条目。只有查了整个 crates（`whole`）才算数：只查一部分文件的时候，
    条目可能是别处在用。原文改了字，旧条目就成了孤儿：算问题，逼着在同一个提交里删掉，
    免得语言包里越积越多（每条都占成品的体积）。"""
    return [key for key in have if key not in used] if whole else []


def cmd_check(args):
    have = read_tsv(Path(args.tsv))
    problems = 0
    used = set()
    unwrapped = []
    missing = []
    seen_hash = {}
    for f, test_file in iter_files(check_paths(args)):
        if test_file:
            continue
        a, lits = analyze(f, test_file=False)
        for lit in lits:
            if lit.kind in ("wrapped", "inmacro"):
                used.add(lit.key)
                if lit.key not in have:
                    missing.append(lit)
            elif lit.kind == "const":
                used.add(lit.key)
                unwrapped.append(lit)
            elif lit.kind in ("plain", "fmt", "pattern", "logic", "const-fn", "manual"):
                unwrapped.append(lit)
    # 不用包的、当键用的外部文件（见 EXTERNAL_KEY_FILES）：只要求有译文
    for f in EXTERNAL_KEY_FILES:
        _, lits = analyze(Path(f), test_file=False)
        for lit in lits:
            if lit.kind in EXTERNAL_KEY_KINDS:
                used.add(lit.key)
                if lit.key not in have:
                    missing.append(lit)
    for lit in unwrapped:
        problems += 1
        print(f"没包上：{Path(lit.path).as_posix()}:{lit.line}  [{lit.kind}] {lit.value[:40]!r}")
    for lit in missing:
        problems += 1
        print(f"缺译文：{Path(lit.path).as_posix()}:{lit.line}  {lit.key[:40]!r}")
    for key, value in have.items():
        h = fnv1a(key)
        if h in seen_hash and seen_hash[h] != key:
            problems += 1
            print(f"哈希相同：{key[:30]!r} 与 {seen_hash[h][:30]!r}")
        seen_hash[h] = key
        want = placeholders(key)
        for form in value.split("|"):
            if placeholders(form) != want:
                problems += 1
                print(f"占位符对不上：{key[:30]!r} → {value[:30]!r}")
                break
        if HAN.search(value):
            problems += 1
            print(f"译文里有汉字：{key[:30]!r} → {value[:30]!r}")
    whole = not args.paths and not args.list
    stale = unused_entries(have, used, whole)
    for key in stale:
        problems += 1
        print(f"没人用：{key[:40]!r}")
    unused = f"没人用 {len(stale)}" if whole else "没人用的条目这次不查（只查了部分路径）"
    # 术语表查的是译文与英文文档，跟查了哪些 Rust 文件无关；但只查部分路径时是局部的活，不去凑热闹
    words = ""
    if whole:
        found = glossary_problems(args.tsv)
        for line in found:
            problems += 1
            print(line)
        words = f"，术语 {len(found)}"
    print(
        f"\n语言包 {len(have)} 条；这次查到用了 {len(used)} 条；"
        f"没包上 {len(unwrapped)}，缺译文 {len(missing)}，{unused}{words}"
    )
    return 1 if problems else 0


def glossary_problems(tsv: str) -> list:
    return glossary.check_repo(read_tsv_rows(Path(tsv)), Path(tsv).as_posix())


def cmd_glossary(args):
    found = glossary_problems(args.tsv)
    for line in found:
        print(line)
    print(f"\n术语表 {len(glossary.load())} 条；问题 {len(found)} 处")
    return 1 if found else 0


# ───────────────────────── 自测 ─────────────────────────

SELFTEST_SRC = r'''use std::fmt;

// 注释里的 "引号" 与 中文
/* 块注释 /* 嵌套 */ "还在注释里" */
const TITLE: &str = "常量";
const TABLE: &[(&str, &[u8])] = &[("标题", &[1, 2]), ("plain", &[3])];
static ONE: &'static str = "静态";
const LABEL: &str = if cfg!(target_os = "macos") { "显示简介" } else { "属性…" };
const fn f() -> &'static str { "常函数" }
const _: () = assert!(true, "常量里的断言");
action_names! {
    Prev => ("prev", "上一张"),
}

fn show(n: usize, key: &str, ratio: f64) -> String {
    let a = "普通";
    let b = format!("共 {} 张", n);
    let c = format!("按 {key}，关闭");
    let d = format!("{n:>3}% 的 {key:?}");
    let m = format!("{} 与 {key}", n);
    let m2 = format!("{} 有 {user}", human(bytes));
    let m3 = format!("{key} 与 {}", key.len());
    let q = format!("找“{menu}”", menu = "菜单名");
    let e = format!("纯文字");
    println!("提示：{key}");
    println!("没有占位符");
    let g = format!("{ratio:.1} 倍", ratio = ratio);
    let h = format!("{name}与{n}", name = key, n = n);
    match key {
        "模式" => "臂里的",
        _ => "别的",
    };
    if key == "比较" || key.contains("查找") { panic!("给开发者的"); }
    let r = r#"原始 "字符串""#;
    write!(f, "写 {}", n).ok();
    let s = concat!("编译", "期");
    assert!(n > 0, "断言信息");
    let t = w!("宽字符串");
    let l = vec!["表项", "表项二"];
    let k = "中文"; // i18n: keep
    let z = format!("保留 {n}"); // i18n: keep
    let w = tr("已经包好");
    let v = tr_fmt!("已包 {x}", x = n);
    a.to_string()
}

mod sys {
    fn title() -> String { "子模块".to_string() }
}

#[cfg(any(windows, test))]
fn shared() -> &'static str { "正式版也用" }

#[cfg(all(test, unix))]
fn only_tests() -> &'static str { "只有测试用" }

#[cfg(test)]
mod tests {
    #[test] fn t() { assert_eq!(show(1), "测试里的"); }
}
'''


def selftest() -> int:
    a, lits = analyze(Path("<selftest>"), SELFTEST_SRC)
    got = [(l.value, l.kind) for l in lits]
    expect = [
        ("常量", "const"), ("标题", "const"), ("静态", "const"), ("显示简介", "const"), ("属性…", "const"),
        ("常函数", "const-fn"),
        ("常量里的断言", "dev"), ("上一张", "inmacro"),
        ("普通", "plain"), ("共 {} 张", "fmt"), ("按 {key}，关闭", "fmt"), ("{n:>3}% 的 {key:?}", "fmt"),
        ("{} 与 {key}", "fmt"), ("{} 有 {user}", "fmt"), ("{key} 与 {}", "fmt"), ("找“{menu}”", "fmt"), ("菜单名", "plain"), ("纯文字", "fmt"), ("提示：{key}", "fmt"), ("没有占位符", "fmt"), ("{ratio:.1} 倍", "fmt"),
        ("{name}与{n}", "fmt"), ("模式", "pattern"), ("臂里的", "plain"), ("别的", "plain"),
        ("比较", "logic"), ("查找", "logic"), ("给开发者的", "dev"), ('原始 "字符串"', "plain"),
        ("写 {}", "fmt"), ("编译", "manual"), ("期", "manual"), ("断言信息", "dev"),
        ("宽字符串", "manual"), ("表项", "plain"), ("表项二", "plain"),
        ("中文", "keep"), ("保留 {n}", "keep"),
        ("已经包好", "wrapped"), ("已包 {x}", "wrapped"), ("子模块", "plain"),
        ("正式版也用", "plain"), ("只有测试用", "test"), ("测试里的", "test"),
    ]
    ok = got == expect
    if not ok:
        for g, e in zip(got, expect):
            print(("  ok  " if g == e else "  差  "), g, "期望", e)
        print("  条数", len(got), "期望", len(expect))
        return 1
    # extract 给出的键与 apply 改写后的键一致：位置参数与行内捕获混用时，位置参数按表达式改名
    keys = {l.value: l.key for l in lits if l.kind == "fmt"}
    assert keys["{} 与 {key}"] == "{n} 与 {key}", keys
    assert keys["{} 有 {user}"] == "{bytes} 有 {user}", keys
    assert keys["{key} 与 {}"] == "{key} 与 {arg0}", keys
    assert keys["共 {} 张"] == "共 {} 张", keys
    new, names, manual, total, note = migrate_text(Path("<selftest>"), SELFTEST_SRC)
    assert not note, note
    must = [
        'const TITLE: Msg = n_("常量");',
        'const TABLE: &[(Msg, &[u8])] = &[(n_("标题"), &[1, 2]), (n_("plain"), &[3])];',
        "static ONE: Msg = n_(\"静态\");",
        # cfg! 里的 "macos" 不是给人看的，不能包
        'const LABEL: Msg = if cfg!(target_os = "macos") { n_("显示简介") } else { n_("属性…") };',
        'let a = tr("普通");',
        'let b = tr_fmt!("共 {} 张", n);',
        'let c = tr_fmt!("按 {key}，关闭", key = key);',
        'let d = tr_fmt!("{n}% 的 {key}", n = format!("{:>3}", n), key = format!("{:?}", key));',
        # 位置参数与具名参数混用：位置参数改成具名的，名字取自表达式；撞了名就叫 argN
        'let m = tr_fmt!("{n} 与 {key}", n = n, key = key);',
        'let m2 = tr_fmt!("{bytes} 有 {user}", bytes = human(bytes), user = user);',
        'let m3 = tr_fmt!("{key} 与 {arg0}", arg0 = key.len(), key = key);',
        'let q = tr_fmt!("找“{menu}”", menu = tr("菜单名"));',
        'let e = tr("纯文字").to_string();',
        'println!("{}", tr_fmt!("提示：{key}", key = key));',
        'println!("{}", tr("没有占位符"));',
        'let g = tr_fmt!("{ratio} 倍", ratio = format!("{:.1}", ratio));',
        'let h = tr_fmt!("{name}与{n}", name = key, n = n);',
        '"模式" => tr("臂里的"),',
        '_ => tr("别的"),',
        'let r = tr(r#"原始 "字符串""#);',
        'write!(f, "{}", tr_fmt!("写 {}", n))',
        'concat!("编译", "期")',
        'w!("宽字符串")',
        'vec![tr("表项"), tr("表项二")]',
        # WRAPPING_MACROS 的调用里的原样不动（宏自己包）
        'Prev => ("prev", "上一张"),',
        # 行尾有 // i18n: keep 的原样不动
        'let k = "中文"; // i18n: keep',
        'let z = format!("保留 {n}"); // i18n: keep',
        'panic!("给开发者的")',
        "use crate::i18n::{n_, tr, tr_fmt, Msg};",
        'const fn f() -> &\'static str { "常函数" }',
        '"比较"',
        'let w = tr("已经包好");',
        # 内联模块里的字符串：外层的 use 管不到，模块自己补一条
        'mod sys {\nuse crate::i18n::{tr};',
        'tr("子模块").to_string()',
        # `any(windows, test)` 在正式版里也有，不算测试专用
        'fn shared() -> &\'static str { tr("正式版也用") }',
        '"只有测试用"',
    ]
    bad = [m for m in must if m not in new]
    if bad:
        print("改后的文本里缺：")
        for m in bad:
            print("  ", m)
        print("----- 改后 -----")
        print(new)
        return 1
    # 测试模块里的原样不动
    assert '"测试里的"' in new and 'tr("测试里的")' not in new
    # 人工项都报出来了
    hand = sorted(["pattern", "logic", "logic", "const-fn", "manual", "manual", "manual"])
    kinds = sorted(l.kind for l, _ in manual)
    assert kinds == hand, kinds
    # 再检查一遍：没包上的只剩人工项
    a2, lits2 = analyze(Path("<selftest>"), new)
    left = sorted(
        l.kind for l in lits2 if l.kind not in ("wrapped", "inmacro", "keep", "dev", "test", "attr")
    )
    assert left == hand, left
    # 整个文件里没有 use：补在开头的 //! 与 #![…] 之后，没有这些就补在最前面
    bare = "//! 说明\n#![allow(dead_code)]\n\nfn a() -> &'static str {\n    \"没有 use\"\n}\n"
    got_bare = migrate_text(Path("<bare>"), bare)[0]
    want_bare = "//! 说明\n#![allow(dead_code)]\n\nuse crate::i18n::{tr};\n\nfn a()"
    assert got_bare.startswith(want_bare), got_bare
    bare = "fn a() -> &'static str {\n    \"什么也没有\"\n}\n"
    got_bare = migrate_text(Path("<bare>"), bare)[0]
    assert got_bare.startswith("use crate::i18n::{tr};\n\nfn a()"), got_bare
    # 名字只在 cfg 条件下用：use 带同样的条件；模块里的用处不算模块外层的条件
    gated = (
        '#[cfg(feature = "isolated")]\n'
        "fn a() -> &'static str { \"只在特性开启时\" }\n\n"
        '#[cfg(feature = "pdf")]\n'
        "fn b() -> &'static str { \"也只在特性开启时\" }\n\n"
        '#[cfg(feature = "svg")]\n'
        'const T: &[&str] = &["表项"];\n\n'
        "#[cfg(windows)]\n"
        "mod sys {\n"
        "    pub fn c() -> String { \"只在 Windows\".to_string() }\n"
        "}\n"
    )
    got_gated = migrate_text(Path("<gated>"), gated)[0]
    want = [
        '#[cfg(any(feature = "isolated", feature = "pdf"))]\nuse crate::i18n::{tr};',
        '#[cfg(feature = "svg")]\nuse crate::i18n::{n_, Msg};',
        "mod sys {\nuse crate::i18n::{tr};",
    ]
    for piece in want:
        assert piece in got_gated, (piece, got_gated)
    assert got_gated.count("use crate::i18n::") == 3, got_gated
    # 顿号做并列项的分隔：换成 list_sep()，不进语言包
    sep = "fn a(v: &[&str]) -> String {\n    v.join(\"、\")\n}\n"
    got_sep, names_sep, _, _, _ = migrate_text(Path("<sep>"), sep)
    assert "v.join(list_sep())" in got_sep and names_sep == {"list_sep"}, got_sep
    assert "use crate::i18n::{list_sep};" in got_sep, got_sep
    # extract 不收顿号（它不进语言包）
    with tempfile.TemporaryDirectory() as tmp:
        src_file, out_file, tsv_file = (Path(tmp) / n for n in ("sep.rs", "todo.tsv", "en.tsv"))
        src_file.write_bytes(sep.encode("utf-8"))
        tsv_file.write_bytes(b"")
        cmd_extract(argparse.Namespace(files=[str(src_file)], tsv=str(tsv_file), out=str(out_file), show=False))
        assert out_file.read_bytes() == b"", out_file.read_bytes()
    # 已经有一条 `use crate::i18n::…;`：把缺的名字并进去，别的不动
    have = "use crate::i18n::{self, tr_fmt};\n\nfn a() -> &'static str {\n    \"没有导入\"\n}\n"
    got_have, _, _, _, note_have = migrate_text(Path("<have>"), have)
    assert "use crate::i18n::{self, tr, tr_fmt};" in got_have and not note_have, (got_have, note_have)
    have = "use crate::i18n::n_;\n\nconst T: &[Msg] = &[n_(\"表项\")];\nfn a() -> &'static str { \"文字\" }\n"
    got_have, _, _, _, note_have = migrate_text(Path("<have>"), have)
    assert "use crate::i18n::{n_, tr};" in got_have and not note_have, (got_have, note_have)
    # 占位符、哈希、转义
    assert placeholders("{a} {} {0} {{x}}") == ["#0", "a"]
    assert norm_key("{x:>3} {{y:?}} {:?}") == "{x} {{y:?}} {}"
    assert fnv1a("") == 0x811C9DC5 and fnv1a("a") == 0xE40C292C and fnv1a("foobar") == 0xBF9CF968
    assert unesc(esc("a\tb\nc\\d")) == "a\tb\nc\\d"
    # 以 # 开头的原文：行首写成 \#，不然整行成了注释
    assert esc_key("# 注释？") == "\\# 注释？" and unesc(esc_key("# 注释？")) == "# 注释？"
    assert esc_key("a # b") == "a # b"
    # 清单：空行与注释不算；写了不存在的路径要当场报错，不能悄悄少检查一个文件
    with tempfile.TemporaryDirectory() as tmp:
        listing = Path(tmp) / "list.txt"
        here = Path(__file__).as_posix()
        listing.write_bytes(f"# 注释\n\n{here}\n".encode("utf-8"))
        assert read_list(str(listing)) == [here]
        listing.write_bytes(f"{here}\n{Path(tmp).as_posix()}/不存在.rs\n".encode("utf-8"))
        try:
            read_list(str(listing))
        except SystemExit as err:
            assert "不存在" in str(err), err
        else:
            raise AssertionError("清单里有不存在的路径，应该报错")
    # 没人用的条目：查整个 crates 时才算（只查一部分文件时，条目可能是别处在用）
    assert unused_entries({"甲": "a", "乙": "b"}, {"甲"}, True) == ["乙"]
    assert unused_entries({"甲": "a", "乙": "b"}, {"甲"}, False) == []
    # 语言包按行读：行号对得上（术语表的报错要指到行）；空译文也列出来，read_tsv 才把它们滤掉
    with tempfile.TemporaryDirectory() as tmp:
        pack = Path(tmp) / "en.tsv"
        pack.write_bytes("# 注释\n\n甲\tA\n乙\t\n\\#丙\tC\\nD\n".encode("utf-8"))
        assert read_tsv_rows(pack) == [(3, "甲", "A"), (4, "乙", ""), (5, "#丙", "C\nD")], read_tsv_rows(pack)
        assert read_tsv(pack) == {"甲": "A", "#丙": "C\nD"}
    glossary.selftest()
    print("自测通过")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("scan")
    p.add_argument("paths", nargs="*", default=["crates"])
    p.set_defaults(fn=cmd_scan)
    p = sub.add_parser("extract")
    p.add_argument("files", nargs="+")
    p.add_argument("--tsv", default="crates/pikna/i18n/en.tsv")
    p.add_argument("-o", "--out")
    p.add_argument("--show", action="store_true", help="写了 -o 时，再把待译的条目带编号印出来")
    p.set_defaults(fn=cmd_extract)
    p = sub.add_parser("fill")
    p.add_argument("todo")
    p.add_argument("answers")
    p.add_argument("--tsv", default="crates/pikna/i18n/en.tsv")
    p.set_defaults(fn=cmd_fill)
    p = sub.add_parser("apply")
    p.add_argument("files", nargs="+")
    p.add_argument("--dry-run", action="store_true")
    p.set_defaults(fn=cmd_apply)
    p = sub.add_parser("check")
    p.add_argument("paths", nargs="*", default=[])
    p.add_argument("--list", help="清单文件：一行一个要检查的路径（# 开头的是注释）")
    p.add_argument("--tsv", default="crates/pikna/i18n/en.tsv")
    p.set_defaults(fn=cmd_check)
    p = sub.add_parser("glossary")
    p.add_argument("--tsv", default="crates/pikna/i18n/en.tsv")
    p.set_defaults(fn=cmd_glossary)
    p = sub.add_parser("selftest")
    p.set_defaults(fn=lambda args: selftest())
    args = ap.parse_args()
    return args.fn(args) or 0


if __name__ == "__main__":
    raise SystemExit(main())
