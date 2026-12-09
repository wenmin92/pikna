#!/usr/bin/env python3
"""逐屏截 Pikna 的界面（只在 Windows 上跑），中英两种语言各来一遍。两个用处：

  1. 扫屏：把每一块界面都拍下来，看有没有没翻干净的残余、英文撑破了版面的地方；
  2. 重拍文档里的截图：`--docs` 只拍文档要用的那几张，英文版写进 docs/images/en/。

    python tools/shots/shots.py --exe target/release/pikna.exe                # 全部的屏，中英各一遍
    python tools/shots/shots.py --lang en --only gallery,palette --exe …      # 只拍几屏
    python tools/shots/shots.py --docs --exe …                                # 文档截图，英文版进 docs/images/en/
    python tools/shots/shots.py --docs --lang zh --docs-dir docs/images --exe …   # 重拍中文版（会覆盖 docs/images/ 里的同名图）
    python tools/shots/shots.py --list

做法：样图由 samples.py 画好，放在输出目录里（不含任何私人内容）；每一屏都用全新的配置目录（环境变量
PIKNA_CONFIG_DIR）与指定的语言（PIKNA_LANG）启动一个新进程，所以不碰真实的配置，也不会和已经开着的 pikna 搅在一起；
只截自己启动的那个进程的窗口，截完把它关掉。普通按键与文字直接 post 进窗口的消息队列（钩子、输入法、焦点都影响不到），
只有组合键里的修饰键（Ctrl、Shift、Alt）用 SendInput 真的按住——winit 的修饰键状态读的是真实键盘——
所以按下之前先等用户停手几秒，再把窗口提到前台；扫屏的时候请别碰键盘鼠标。

输出在 target/shots/（可用 --out 改）：<语言>/<屏>.png；文档用的那几张另存成 JPEG。
依赖：pip install -r tools/shots/requirements.txt（只有 Pillow）；--exe 要指向刚编译的新程序，别用旧的。
"""
from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import time
import traceback
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

from PIL import Image, ImageDraw, ImageFont

import samples
import winctl as W

ROOT = Path(__file__).resolve().parents[2]
LANGS = ("en", "zh")
DOC_SIZE = (1024, 683)  # 文档截图的标准大小：与已有的中文截图一样
DOCS_MIN_AREA = (1900, 1000)  # 拍文档截图要的工作区：1920×1080 的屏减去任务栏（缩放 100%）


class Session:
    """一个 pikna 进程，加上驱动它的办法。窗口上的坐标都按“这个窗口的截图”来量，换算成点击用的坐标由这里负责。"""

    def __init__(self, run: "Run", scene: str, args: list[object], welcomed: bool = True, size: tuple[int, int] | None = None):
        self.run = run
        self.scene = scene
        cfg = run.out / "config" / f"{run.lang}-{scene}"
        shutil.rmtree(cfg, ignore_errors=True)
        cfg.mkdir(parents=True)
        # 不把文件交给已经开着的 pikna（比如维护者自己的那个）
        (cfg / "config.toml").write_text("single_instance = false\n", encoding="utf-8")
        if welcomed:  # 不是要拍第一次启动的操作一览，就先把它标成看过了，免得它盖住别的屏
            (cfg / "state.toml").write_text("welcomed = true\n", encoding="utf-8")
        env = dict(os.environ, PIKNA_LANG=run.lang, PIKNA_CONFIG_DIR=str(cfg))
        self.proc = subprocess.Popen([str(run.exe), *map(str, args)], env=env, creationflags=0x08000000)  # 不要控制台
        self.main = self._wait_for_window()
        if size is not None:
            self.resize(*size)
        W.park_cursor(run.park[0], run.park[1])
        time.sleep(run.settle)

    def __enter__(self) -> "Session":
        return self

    def __exit__(self, *_exc) -> None:
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(self.proc.pid)], capture_output=True)

    # ---- 窗口 ----
    def windows(self) -> list[W.Win]:
        # SysShadow 是系统给菜单垫的一层阴影，不是要截的东西
        skip = W.CONSOLE_CLASSES | {"SysShadow"}
        return [w for w in W.windows_of(self.proc.pid) if w.visible and w.cls not in skip and w.width > 40]

    def _wait_for_window(self) -> int:
        end = time.time() + 30
        while time.time() < end:
            big = [w for w in self.windows() if w.width > 200]
            if big:
                return max(big, key=lambda w: w.width * w.height).hwnd
            if self.proc.poll() is not None:
                raise RuntimeError(f"pikna 退出了（退出码 {self.proc.returncode}）")
            time.sleep(0.3)
        raise RuntimeError("30 秒内没有出现窗口")

    def popups(self) -> list[W.Win]:
        """主窗口之外的窗口（菜单、子菜单、设置窗口），大的在前。"""
        rest = [w for w in self.windows() if w.hwnd != self.main]
        return sorted(rest, key=lambda w: -w.width * w.height)

    def other(self) -> int:
        """主窗口之外最大的那个窗口。"""
        rest = self.popups()
        if not rest:
            raise RuntimeError("没有第二个窗口")
        return rest[0].hwnd

    def resize(self, width: int, height: int) -> None:
        W.set_client_size(self.main, width, height)
        time.sleep(0.8)

    def check(self, what: str) -> None:
        """进程还活着：Esc 在没有面板开着的时候会让 Pikna 退出，一屏里按错了顺序就是这样。"""
        if self.proc.poll() is not None:
            raise RuntimeError(f"{what}之后 pikna 退出了（退出码 {self.proc.returncode}）")

    # ---- 输入 ----
    def _ready(self, target: int, foreground: bool = True) -> None:
        """用户刚碰过键盘鼠标就先等一等：别把他正在打的字送进我的窗口。"""
        end = time.time() + 180
        while W.idle_seconds() < 3:
            if time.time() > end:
                raise SystemExit("用户一直在用键盘鼠标；先停下，没有动任何东西")
            time.sleep(0.5)
        if foreground:
            W.force_foreground(target)
            time.sleep(0.3)

    def press(self, *names: str, to: int | None = None, wait: float = 0.9, foreground: bool = True) -> None:
        hwnd = to or self.main
        self._ready(hwnd, foreground)  # 组合键里修饰键是真的按住的，得等用户停手；提前台是让窗口看起来像激活的
        W.press_posted(hwnd, *names)
        time.sleep(wait)
        self.check("+".join(names))

    def type(self, text: str, to: int | None = None) -> None:
        hwnd = to or self.main
        self._ready(hwnd)
        W.type_posted(hwnd, text)  # 字符直接 post 进队列，中文输入法插不上手
        time.sleep(0.8)
        self.check(f"输入“{text}”")

    def click(self, x: int, y: int, button: str = "left", to: int | None = None, wait: float = 0.9) -> None:
        hwnd = to or self.main
        dx, dy = W.client_offset(hwnd)
        W.mouse_click(hwnd, x - dx, y - dy, button)
        time.sleep(wait)
        self.check(f"点 ({x}, {y})")

    def wheel(self, x: int, y: int, notches: int, to: int | None = None) -> None:
        hwnd = to or self.main
        dx, dy = W.client_offset(hwnd)
        W.mouse_move(hwnd, x - dx, y - dy)
        W.mouse_wheel(hwnd, x - dx, y - dy, notches)
        time.sleep(0.8)

    def close_popups(self) -> None:
        """把别的窗口（设置窗口，或者 PIKNA_MENU=native 时系统的菜单）关掉。只在确实有它们开着的时候才按 Esc
        （没有的话 Esc 会退出整个程序）。窗口里自绘的菜单不是窗口，看不出它开没开，用 close_menu。"""
        for _ in range(4):
            if not self.popups():
                return
            self.press("esc", wait=0.6, foreground=False)
        raise RuntimeError("菜单关不掉")

    def close_menu(self, levels: int = 1) -> None:
        """把窗口里自绘的右键菜单关掉：每按一次 Esc 收一级，开着几级的子菜单就按几次（算上主菜单）。
        调用的人得知道菜单确实开着：多按一次，Esc 就会让程序退出（check 会发现）。"""
        for _ in range(levels):
            self.press("esc", wait=0.6, foreground=False)

    # ---- 截图 ----
    def shoot(self, name: str, doc: str | None = None, window: int | None = None, whole: bool = False) -> Image.Image:
        """截窗口。都用 PrintWindow：窗口被别的盖住也截得到它自己，桌面上别的东西（比如浮在屏幕上的小挂件）进不来。
        whole 是主窗口连同它弹出的菜单一起：每个窗口各截一张，按它们在屏幕上的相对位置拼在一起。
        doc 是文档截图的名字。"""
        self.check(f"截 {name} 之前")
        if whole:
            wins = sorted(self.windows(), key=lambda w: -w.width * w.height)  # 大的先贴，小的（子菜单）压在上面
            boxes = [W.visible_rect(w.hwnd) for w in wins]
            left, top = min(b[0] for b in boxes), min(b[1] for b in boxes)
            right, bottom = max(b[2] for b in boxes), max(b[3] for b in boxes)
            image = Image.new("RGB", (right - left, bottom - top), (0, 0, 0))
            for win, box in zip(wins, boxes):
                image.paste(W.grab_window(win.hwnd), (box[0] - left, box[1] - top))
        else:
            image = W.grab_window(window or self.main)
        image.save(self.run.shots / f"{name}.png")
        if doc and self.run.docs_dir is not None:
            self.run.docs_dir.mkdir(parents=True, exist_ok=True)
            image.convert("RGB").save(self.run.docs_dir / f"{doc}.jpg", "JPEG", quality=88, optimize=True)
        self.run.done.append(name)
        print(f"  {self.run.lang}/{name}", flush=True)
        return image


@dataclass
class Run:
    lang: str
    exe: Path
    out: Path
    docs_dir: Path | None
    pics: dict[str, Path]
    settle: float = 2.2
    park: tuple[int, int] = (1890, 1050)  # 指针停在这里，不碰到任何要截的窗口
    done: list[str] = field(default_factory=list)

    @property
    def shots(self) -> Path:
        path = self.out / self.lang
        path.mkdir(parents=True, exist_ok=True)
        return path

    def session(self, scene: str, args: list[object], **kw) -> Session:
        return Session(self, scene, args, **kw)


# ---- 各屏 -------------------------------------------------------------------------------------------------------------
Scene = Callable[[Run], None]
SCENES: dict[str, Scene] = {}
DOCS: dict[str, str] = {}  # 文档截图的名字 -> 由哪一屏拍出来


def scene(name: str, docs: tuple[str, ...] = ()) -> Callable[[Scene], Scene]:
    def register(fn: Scene) -> Scene:
        SCENES[name] = fn
        for doc in docs:
            DOCS[doc] = name
        return fn

    return register


@scene("welcome", docs=())
def welcome(r: Run) -> None:
    """不带文件启动：空窗口里的提示。"""
    with r.session("welcome", [], welcomed=False) as s:
        s.shoot("welcome")


@scene("viewer", docs=("guide", "info", "palette"))
def viewer(r: Run) -> None:
    """看一张图：第一次启动的操作一览、帮助、信息条、详细信息、命令面板。
    窗口随图走（图 × 缩放），主图是 1024×683，打开出来的窗口就是文档截图要的大小。"""
    with r.session("viewer", [r.pics["sunset"]], welcomed=False) as s:
        s.shoot("firstrun", doc="guide")  # 第一次带着图启动，会自动弹出操作一览
        s.press("esc")
        s.shoot("view")
        s.press("f1")
        s.shoot("help")
        s.press("esc")
        s.press("i")
        s.shoot("info-bar")
        s.press("i")
        s.press("e")
        s.shoot("details", doc="info")
        s.press("e")
        s.press("ctrl", "shift", "p")
        s.shoot("palette-open")
        s.type("rot")
        s.shoot("palette", doc="palette")
        s.press("esc")


# 右键菜单里有小箭头（子菜单）的几项：名字、按几下下键才走到它。菜单是窗口里自绘的，键盘的上下键会跳过
# 灰着的项与分隔线，所以只数能选的；样图所在的文件夹里只有这一张，“上一张”“下一张”是灰的，不算。
# 用键盘而不用鼠标：这样不必去量每一项的位置，菜单的版式一变也不用改这里。
MENU_ITEMS = [("navigation", 2), ("file", 5), ("edit", 6), ("view", 7), ("image", 8), ("tools", 9), ("more", 11)]


@scene("menus")
def menus(r: Run) -> None:
    """右键菜单与它的各个子菜单。"""
    with r.session("menus", [r.pics["sunset"]]) as s:
        for name, downs in [("main", 0), *MENU_ITEMS]:
            s.click(300, 200, button="right", wait=1.2)
            for _ in range(downs):
                s.press("down", wait=0.25, foreground=False)  # 菜单开着，焦点在菜单上，别把主窗口提到前面
            if downs:
                s.press("right", wait=0.8, foreground=False)
            s.shoot(f"menu-{name}")  # 菜单就在主窗口里，不必再拼别的窗口
            s.close_menu(2 if downs else 1)


# 设置窗口左边的导航：每一项在窗口截图上的纵坐标（横坐标取 70）
SETTINGS_NAV = [
    ("general", 81), ("window", 101), ("viewing", 121), ("browsing", 141), ("file", 161), ("edit", 181), ("slideshow", 201),
    ("ocr", 221), ("pin", 241), ("keys", 261), ("keys-nav", 281), ("keys-zoom", 301), ("keys-anim", 321), ("keys-edit", 341),
    ("keys-filters", 361), ("keys-file", 381), ("keys-app", 401), ("tools", 421), ("default-app", 441),
]


@scene("settings", docs=("settings",))
def settings(r: Run) -> None:
    """设置窗口：每一页，再搜 ctrl（文档里那张：停在“快捷键”页）。"""
    with r.session("settings", [r.pics["sunset"]]) as s:
        s.press("ctrl", "comma", wait=1.5)
        win = s.other()
        W.set_window_size(win, *DOC_SIZE)
        time.sleep(0.8)
        for name, y in SETTINGS_NAV:
            s.click(70, y, to=win, wait=0.7)
            s.shoot(f"settings-{name}", window=win)
        s.click(70, SETTINGS_NAV[0][1], to=win, wait=0.5)
        s.click(500, 53, to=win, wait=0.5)  # 搜索框
        s.type("ctrl", to=win)
        s.click(70, 261, to=win, wait=0.8)  # 搜到的东西分在各页里：停在“快捷键”那页
        s.shoot("settings-search", doc="settings", window=win)


@scene("gallery", docs=("gallery",))
def gallery(r: Run) -> None:
    with r.session("gallery", ["--gallery", r.pics["gallery"] / "IMG_2038.jpg"], size=DOC_SIZE) as s:
        s.shoot("gallery", doc="gallery")
        s.press("ctrl", "a")
        s.shoot("gallery-all")
        s.click(200, 150, button="right", wait=1.2)
        s.shoot("gallery-menu")
        s.close_menu()


@scene("strip", docs=("strip",))
def strip(r: Run) -> None:
    with r.session("strip", [r.pics["strip"] / "IMG_2034.jpg"]) as s:
        s.press("shift", "t")
        s.press("i")
        s.shoot("strip", doc="strip")


# 编辑视图工具栏上各个按钮的横坐标（1024 宽的窗口里，在窗口截图上量的），纵坐标都是 19。
# 两种语言的字宽不同，按钮的位置也不同，所以各量一份
BUTTON_X = {
    "en": {"rotate": 190, "crop": 262, "canvas": 395, "color": 467, "filters": 550},
    "zh": {"rotate": 147, "crop": 205, "canvas": 301, "color": 352, "filters": 416},
}
# 其中带小箭头（会弹出菜单）的几个
EDIT_MENUS = ["rotate", "color", "filters"]


@scene("edit", docs=("edit-view", "edit-compare"))
def edit(r: Run) -> None:
    """编辑视图：调色面板（文档里那张）、对比（文档里那张）、工具栏上的菜单。

    pikna 的窗口随图走：窗口 = 图 × 缩放 + 工具栏、状态栏与参数面板。想要文档里那样小一点的窗口，
    就在打开参数面板之前把图缩小几格（每格 ×1/1.1）。"""
    album = r.pics["album"] / "sunset-lake.jpg"
    with r.session("edit-view", ["--edit", album]) as s:
        s.shoot("edit")
        for _ in range(5):
            s.press("minus", wait=0.4)  # 缩到 62%：加上右边的参数面板，窗口宽约 1000
        s.press("a")
        s.press("tab")  # 焦点从“亮度”挪到“对比度”：方向键与翻页键改的是当前滑块
        s.press("pageup", wait=0.3)
        s.press("pageup", wait=0.3)  # +20
        s.press("tab", wait=0.3)
        s.press("tab", wait=0.3)  # 饱和度
        for _ in range(3):
            s.press("pageup", wait=0.3)
        s.press("right", wait=0.5)  # +31
        s.shoot("edit-adjust", doc="edit-view")
    with r.session("edit-compare", ["--edit", album]) as s:
        s.press("ctrl", "shift", "p")
        # 打命令名而不是界面上的名字：命令名在中英文界面里都搜得到（打 black 只在英文界面里对得上 “Black and white”，
        # 中文界面里“没有对得上的命令”，后面按的 d 还会落进搜索框）
        s.type("grayscale")
        s.press("enter", wait=0.6)  # “黑白”：图改成黑白的，撤销历史里有了一步
        time.sleep(4)  # 等“已转为黑白”的提示消失
        s.press("d", wait=0.5)  # 对比按一下是原图，再按一下才是左右分屏
        s.shoot("edit-compare-original")
        s.press("d", wait=0.7)
        s.shoot("edit-compare", doc="edit-compare")
        s.press("d", wait=0.7)  # 再按是差异图
        s.shoot("edit-compare-diff")
    with r.session("edit-menus", ["--edit", album]) as s:
        for name in EDIT_MENUS:
            s.click(BUTTON_X[r.lang][name], 19, wait=1.0)
            s.shoot(f"edit-menu-{name}")
            s.close_menu()


# 编辑视图里会打开参数面板的菜单项：菜单、名字、从上往下数是第几项（分隔线不算；键盘会跳过灰着的项，
# 这几个菜单里目标之前都没有灰的，所以灰不灰数法一样）
EDIT_TOOLS = [
    ("rotate", "perspective", 6),
    ("color", "levels", 2), ("color", "shadows", 3), ("color", "balance", 4), ("color", "filter", 5),
    ("color", "replace", 6),
    ("filters", "denoise", 3), ("filters", "mosaic", 6), ("filters", "posterize", 7),
    ("filters", "oil", 8), ("filters", "diffuse", 9), ("filters", "soft", 10),
]


@scene("edit-tools")
def edit_tools(r: Run) -> None:
    """编辑视图里各个参数面板，外加“画布”“裁剪”“缩放”按钮开的那几个。"""
    with r.session("edit-tools", ["--edit", r.pics["album"] / "sunset-lake.jpg"]) as s:
        for menu, name, downs in EDIT_TOOLS:
            s.click(BUTTON_X[r.lang][menu], 19, wait=0.9)
            for _ in range(downs):
                s.press("down", wait=0.2, foreground=False)
            s.press("enter", wait=1.2, foreground=False)
            s.shoot(f"edit-tool-{name}")
            s.press("esc", wait=0.8)  # 面板的“取消”：回到编辑视图
        for name in ("canvas", "crop"):
            s.click(BUTTON_X[r.lang][name], 19, wait=1.2)
            s.shoot(f"edit-tool-{name}")
            s.press("esc", wait=0.8)


@scene("convert", docs=("convert",))
def convert(r: Run) -> None:
    with r.session("convert", [r.pics["album"] / "sunset-lake.jpg"]) as s:
        s.press("t")
        s.shoot("convert", doc="convert")


@scene("convert-run")
def convert_run(r: Run) -> None:
    """批量转换跑起来之后：选 PNG（格式选项的第二项），回车开始，等它转完，看结果的提示。"""
    with r.session("convert-run", [r.pics["album"] / "sunset-lake.jpg"]) as s:
        s.press("t")
        s.press("right", wait=0.6)
        s.shoot("convert-png")
        s.press("enter", wait=4)
        s.shoot("convert-done")


@scene("vector", docs=("vector",))
def vector(r: Run) -> None:
    """矢量图：整张缩到 38% 与放大到 612%，两张并排成一张图（标题是脚本写上去的）。

    窗口随图走：打开时窗口是 2048 × 适应屏幕的缩放（约 51%）；缩小三格（每格 ×1/1.1）就是 38%，窗口 781 见方。
    放大到 612% 时窗口会长到工作区那么大，拍之前再调回 781 见方，两张才能并排。"""
    with r.session("vector", [r.pics["mandala"]]) as s:
        for _ in range(3):
            s.press("minus", wait=0.5)
        s.press("i")
        fit = s.shoot("vector-fit")
        s.press("1")  # 实际大小（100%）
        s.wheel(700, 420, 19)  # 滚轮每格放大 10%：19 格是 612%；以指针处为不动点，落在几圈交叉的线条上
        s.resize(*fit.size)
        zoomed = s.shoot("vector-zoomed")
    if r.docs_dir is not None:
        compose_vector(r, fit, zoomed)


CAPTIONS = {
    "en": ("Fit to window: the whole picture at 38%", "Zoomed to 612%: the lines stay sharp"),
    "zh": ("适应窗口：整张图缩到 38%", "放大到 612%：线条依然锐利"),
}


def font(lang: str, size: int) -> ImageFont.FreeTypeFont:
    names = ["msyh.ttc", "segoeui.ttf"] if lang == "zh" else ["segoeui.ttf", "arial.ttf"]
    for name in names:
        try:
            return ImageFont.truetype(name, size)
        except OSError:
            continue
    return ImageFont.load_default()


def compose_vector(r: Run, fit: Image.Image, zoomed: Image.Image) -> None:
    """vector.jpg：左右两栏，各有一行标题与一条下划线，下面是缩到 476 像素见方的截图。"""
    pad, panel, top = 24, 476, 64
    canvas = Image.new("RGB", (pad * 3 + panel * 2, top + panel + pad), (18, 21, 28))
    pen = ImageDraw.Draw(canvas)
    for i, (shot, caption) in enumerate(zip((fit, zoomed), CAPTIONS[r.lang])):
        x = pad + i * (panel + pad)
        pen.text((x, 12), caption, font=font(r.lang, 27), fill=(236, 238, 244))
        pen.rectangle([x, 52, x + panel, 55], fill=(104, 118, 232))
        canvas.paste(shot.convert("RGB").resize((panel, panel), Image.LANCZOS), (x, top))
    r.docs_dir.mkdir(parents=True, exist_ok=True)
    canvas.save(r.docs_dir / "vector.jpg", "JPEG", quality=88, optimize=True)


# 只按几个键就到的屏：名字、用哪张图、按什么键。每一屏单独起一个进程，一屏出了岔子不连累别的
PANELS = [
    ("rotate-any", "sunset", [("shift", "r")]),
    ("pick-color", "sunset", [("k",)]),
    ("crop", "sunset", [("c",)]),
    ("resize", "sunset", [("ctrl", "r")]),
    ("blur", "sunset", [("b",)]),
    ("sharpen", "sunset", [("s",)]),
    ("adjust", "sunset", [("a",)]),
    ("ocr", "sunset", [("ctrl", "shift", "t")]),
    ("rename", "album", [("f2",)]),
    ("batch-rename", "album", [("shift", "f2")]),
    ("file-list", "album", [("g",)]),
    ("channel", "sunset", [("x",)]),
    ("flip-toast", "sunset", [("h",)]),
    ("slideshow", "album", [("f5",)]),
]


def panel_scene(name: str, pic: str, keys: list[tuple[str, ...]]) -> Scene:
    def play(r: Run) -> None:
        # 图是目录的话（相册），pikna 打开里面的第一张，并且认得出同一个文件夹里还有别的
        with r.session(name, [r.pics[pic]]) as s:
            for combo in keys:
                s.press(*combo, wait=1.2)
            s.shoot(name)

    return play


SCENES.update({name: panel_scene(name, pic, keys) for name, pic, keys in PANELS})


@scene("errors")
def errors(r: Run) -> None:
    """打不开的文件：报错卡片（#48 里的那几种原文）。"""
    for key in ("truncated", "garbled", "fake", "empty", "missing"):
        with r.session(f"error-{key}", [r.pics[key]]) as s:
            time.sleep(1.0)
            s.shoot(f"error-{key}")


# ---- 入口 -------------------------------------------------------------------------------------------------------------
def main() -> int:
    parser = argparse.ArgumentParser(description="逐屏截 Pikna 的界面（Windows）")
    parser.add_argument("--exe", type=Path, default=ROOT / "target" / "release" / "pikna.exe", help="pikna.exe（要是刚编译的）")
    parser.add_argument("--lang", choices=[*LANGS, "both"], default="both")
    parser.add_argument("--only", help="只拍这几屏，逗号隔开（--list 看有哪些）")
    parser.add_argument("--docs", action="store_true", help="只拍文档截图；英文版写进 docs/images/en/")
    parser.add_argument("--docs-dir", type=Path, help="文档截图写到哪里（默认：英文 docs/images/en/，中文不写）")
    parser.add_argument("--out", type=Path, default=ROOT / "target" / "shots")
    parser.add_argument("--small-screen", action="store_true", help="屏幕不够大也硬拍文档截图（拍出来的多半被截掉一块，别提交）")
    parser.add_argument("--list", action="store_true")
    args = parser.parse_args()

    if args.list:
        for name in SCENES:
            docs = [d for d, scene_name in DOCS.items() if scene_name == name]
            print(f"{name:14} {', '.join(docs)}")
        return 0
    if not args.exe.exists():
        parser.error(f"找不到 {args.exe}：先编译，或用 --exe 指一个")
    only = set(args.only.split(",")) if args.only else None
    if args.docs:
        # 窗口随图走、设置窗口与画廊撑到工作区那么大：屏幕小了，窗口伸出屏幕的那一块在截图里是纯黑，缩放也不是文档里写的那个数。
        # 远程桌面（ToDesk 之类）没接显示器时只有 1024×768，吃过这个亏
        area = W.work_area()
        if (area[0] < DOCS_MIN_AREA[0] or area[1] < DOCS_MIN_AREA[1]) and not args.small_screen:
            parser.error(
                f"主屏的工作区只有 {area[0]}×{area[1]}，文档截图要在至少 {DOCS_MIN_AREA[0]}×{DOCS_MIN_AREA[1]} 的屏幕上拍"
                "（1920×1080 减去任务栏）；换一块屏，或者加 --small-screen 硬拍（拍出来的多半被截掉一块，别提交）"
            )
        only = {scene_name for scene_name in set(DOCS.values()) if only is None or scene_name in only}
    unknown = (only or set()) - set(SCENES)
    if unknown:
        parser.error(f"没有这些屏：{', '.join(sorted(unknown))}")

    pics = samples.write_all(args.out / "samples", ROOT)
    print(f"{args.exe}（{time.strftime('%Y-%m-%d %H:%M', time.localtime(args.exe.stat().st_mtime))} 编译）", flush=True)
    failures = 0
    for lang in LANGS if args.lang == "both" else (args.lang,):
        docs_dir = args.docs_dir or (ROOT / "docs" / "images" / "en" if lang == "en" and args.docs else None)
        run = Run(lang, args.exe, args.out, docs_dir, pics)
        for name, fn in SCENES.items():
            if only is not None and name not in only:
                continue
            print(f"[{lang}] {name}", flush=True)
            try:
                fn(run)
            except SystemExit:
                raise
            except Exception:  # 一屏出了岔子，别的屏接着拍
                failures += 1
                traceback.print_exc()
    print(f"完成，{failures} 屏出了岔子；输出在 {args.out}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
