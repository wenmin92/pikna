"""给截图用的样图：全是程序画的，不含任何私人内容，也不依赖任何别处的图片。

`write_all(root)` 在 root 下摆好截图要用的东西：
  sunset-lake.jpg   主图：夕阳、湖、松树，1024×683，带一份假的 EXIF（相机、镜头、光圈……），详细信息面板用
  album/            4 张图，编辑与转换用
  gallery/          30 张风景，混着横的、竖的、宽幅的、方的，画廊用（IMG_2031 起）
  strip/            12 张 16:9 的风景，缩略图条用
  vector/           一张 2048×2048 的矢量图（mandala.svg），放大看线条依然锐利
  broken/           打不开的几种文件（截断的、乱的、改了扩展名的文字、空的），还有一个不存在的路径，报错卡片用
都是确定的：同一份代码画出同样的图，文件的修改时间也定死，截图每次都一样。
"""
from __future__ import annotations

import math
import os
import random
import shutil
from datetime import datetime
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter
from PIL.TiffImagePlugin import IFDRational

Color = tuple[int, int, int]

# 每一种风景：天空上下两端的颜色、太阳（或月亮）的颜色与位置、各层山的颜色（由远到近）、点缀、版式。
# 版式：wide 横的 3:2，tall 竖的，pano 宽幅，square 方的。
KINDS = [
    dict(name="purple-sunset", top=(58, 30, 122), bottom=(255, 150, 92), sun=(255, 236, 176), at=(0.74, 0.5), r=0.05,
         layers=[(0.62, (168, 104, 140)), (0.72, (104, 62, 112)), (0.84, (38, 22, 62))], shape="wide", ext=".jpg"),
    dict(name="orange-sea", top=(52, 78, 168), bottom=(255, 178, 76), sun=(255, 244, 200), at=(0.56, 0.5), r=0.03,
         layers=[], sea=(206, 148, 64), shape="wide", ext=".jpg"),
    dict(name="teal-peaks", top=(12, 74, 104), bottom=(236, 206, 146), sun=(255, 240, 200), at=(0.56, 0.3), r=0.1,
         layers=[(0.58, (150, 160, 130)), (0.7, (78, 98, 96)), (0.84, (10, 36, 48))], pines=True, shape="tall", ext=".jpg"),
    dict(name="blue-hills", top=(40, 122, 230), bottom=(214, 238, 252), sun=(255, 255, 232), at=(0.4, 0.4), r=0.045,
         layers=[(0.5, (172, 196, 204)), (0.64, (122, 156, 154)), (0.78, (74, 112, 104)), (0.9, (32, 74, 62))],
         shape="wide", ext=".jpg"),
    dict(name="night", top=(8, 12, 48), bottom=(44, 54, 118), sun=(232, 236, 255), at=(0.76, 0.22), r=0.04,
         layers=[(0.62, (46, 48, 92)), (0.74, (26, 28, 58)), (0.86, (8, 10, 22))], stars=True, shape="wide", ext=".png"),
    dict(name="amber-dunes", top=(48, 60, 132), bottom=(255, 194, 82), sun=(255, 226, 150), at=(0.3, 0.6), r=0.04,
         layers=[(0.66, (246, 178, 58)), (0.76, (176, 112, 36)), (0.88, (52, 32, 22))], shape="pano", ext=".jpg"),
    dict(name="bokeh", top=(22, 36, 58), bottom=(52, 62, 86), sun=None, at=(0.5, 0.5), r=0.0, layers=[], bokeh=True,
         shape="square", ext=".jpg"),
    dict(name="lavender-sea", top=(142, 150, 232), bottom=(252, 204, 194), sun=(255, 250, 232), at=(0.62, 0.52), r=0.035,
         layers=[], sea=(160, 140, 130), shape="wide", ext=".jpg"),
    dict(name="magenta-peaks", top=(112, 22, 102), bottom=(244, 106, 122), sun=(255, 226, 214), at=(0.3, 0.34), r=0.06,
         layers=[(0.52, (218, 102, 112)), (0.68, (140, 50, 84)), (0.84, (44, 14, 56))], pines=True, shape="tall", ext=".jpg"),
    dict(name="gray-mist", top=(128, 140, 152), bottom=(218, 222, 228), sun=(255, 255, 255), at=(0.72, 0.36), r=0.05,
         layers=[(0.56, (148, 156, 164)), (0.7, (104, 112, 120)), (0.84, (60, 66, 74))], shape="wide", ext=".png"),
]

# 图（长边）多少像素；画廊里每格都是缩略图，不必大
GALLERY_LONG = 640

SHAPES = {"wide": (3, 2), "tall": (2, 3), "pano": (5, 2), "square": (1, 1), "film": (16, 9)}


def mix(a: Color, b: Color, t: float) -> Color:
    return (int(a[0] + (b[0] - a[0]) * t), int(a[1] + (b[1] - a[1]) * t), int(a[2] + (b[2] - a[2]) * t))


def gradient(size: tuple[int, int], top: Color, bottom: Color) -> Image.Image:
    w, h = size
    img = Image.new("RGB", size)
    pen = ImageDraw.Draw(img)
    for y in range(h):
        pen.line([(0, y), (w, y)], fill=mix(top, bottom, y / max(1, h - 1)))
    return img


def glow(img: Image.Image, center: tuple[float, float], radius: float, color: Color) -> Image.Image:
    layer = Image.new("RGB", img.size, (0, 0, 0))
    cx, cy = center
    ImageDraw.Draw(layer).ellipse([cx - radius * 2.4, cy - radius * 2.4, cx + radius * 2.4, cy + radius * 2.4], fill=mix((0, 0, 0), color, 0.55))
    layer = layer.filter(ImageFilter.GaussianBlur(radius * 1.2))
    return ImageChops.screen(img, layer)


def pine(pen: ImageDraw.ImageDraw, x: float, base: float, height: float, color: Color) -> None:
    """一棵松树：几层越往上越窄的三角形。"""
    tiers = 5
    for i in range(tiers):
        top = base - height * (i + 1) / tiers
        bottom = base - height * i / tiers * 0.86
        half = height * 0.2 * (1 - i / (tiers + 1))
        pen.polygon([(x, top), (x - half, bottom), (x + half, bottom)], fill=color)


def ridge_points(rng: random.Random, w: int, base: float, amp: float) -> list[tuple[float, float]]:
    waves = [(rng.uniform(0.004, 0.012), rng.uniform(0, 6.3), 1.0), (rng.uniform(0.012, 0.03), rng.uniform(0, 6.3), 0.5),
             (rng.uniform(0.03, 0.07), rng.uniform(0, 6.3), 0.2)]
    return [(x, base + amp * sum(k * math.sin(x * f + p) for f, p, k in waves)) for x in range(0, w + 3, 3)]


def scene(kind: dict, size: tuple[int, int], seed: int) -> Image.Image:
    """画一张风景插画。"""
    rng = random.Random(seed)
    w, h = size
    img = gradient(size, kind["top"], kind["bottom"])
    if kind.get("bokeh"):
        base = img.convert("RGBA")
        palette = [(244, 160, 190), (150, 200, 230), (250, 220, 150), (170, 150, 230), (140, 220, 190)]
        for _ in range(46):
            r = rng.uniform(0.02, 0.1) * w
            x, y = rng.uniform(0, w), rng.uniform(0, h)
            dot = Image.new("RGBA", size, (0, 0, 0, 0))
            ImageDraw.Draw(dot).ellipse([x - r, y - r, x + r, y + r], fill=rng.choice(palette) + (rng.randint(60, 130),))
            base = Image.alpha_composite(base, dot.filter(ImageFilter.GaussianBlur(1.2)))
        return base.convert("RGB")
    if kind.get("stars"):
        pen = ImageDraw.Draw(img)
        for _ in range(int(w * h / 900)):
            x, y = rng.uniform(0, w), rng.uniform(0, h * 0.6)
            pen.point((x, y), fill=mix(kind["bottom"], (255, 255, 255), rng.uniform(0.4, 1.0)))
    sun, (ax, ay), r = kind["sun"], kind["at"], kind["r"] * w
    center = (w * ax, h * ay)
    img = glow(img, center, r, sun)
    ImageDraw.Draw(img).ellipse([center[0] - r, center[1] - r, center[0] + r, center[1] + r], fill=sun)
    horizon = h * 0.52
    if "sea" in kind:  # 海面：与天空相反的渐变，加几道反光
        sea = gradient((w, int(h - horizon)), mix(kind["sea"], kind["bottom"], 0.35), mix(kind["sea"], (0, 0, 0), 0.35))
        img.paste(sea, (0, int(horizon)))
        pen = ImageDraw.Draw(img)
        for _ in range(int(w / 12)):
            y = rng.uniform(horizon + 4, h - 2)
            x = center[0] + rng.gauss(0, w * 0.1)
            length = rng.uniform(w * 0.01, w * 0.05) * (0.5 + (y - horizon) / h)
            pen.line([(x - length, y), (x + length, y)], fill=mix(kind["sea"], sun, 0.7))
    pen = ImageDraw.Draw(img)
    layers = kind["layers"]
    for i, (base, color) in enumerate(layers):
        haze = mix(color, kind["bottom"], 0.5 - 0.15 * i)
        points = ridge_points(rng, w, h * base, h * 0.05)
        pen.polygon([(0, h)] + points + [(w, h)], fill=haze)
        if kind.get("pines") and i == len(layers) - 1:
            for _ in range(int(w / 40)):
                x = rng.uniform(0, w)
                near = min(points, key=lambda p: abs(p[0] - x))
                pine(pen, x, near[1] + 6, rng.uniform(0.1, 0.2) * h, color)
    return img


def size_for(kind: dict, long_side: int = GALLERY_LONG) -> tuple[int, int]:
    a, b = SHAPES[kind["shape"]]
    scale = long_side / max(a, b)
    return (round(a * scale), round(b * scale))


def save(img: Image.Image, path: Path, when: datetime) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.suffix == ".jpg":
        img.save(path, "JPEG", quality=88, subsampling=0)
    else:
        img.save(path)
    stamp = when.timestamp()
    os.utime(path, (stamp, stamp))


def main_picture(src: Path, dest: Path) -> None:
    """主图：仓库里自带的那张夕阳（docs/images/viewer.jpg），加上一份假的 EXIF。
    大小原样 1024×683：pikna 的窗口随图走，这样打开出来的窗口正好是文档截图要的大小，不必再调。"""
    img = Image.open(src).convert("RGB")
    exif = Image.Exif()
    exif[0x010F] = "Pikna"
    exif[0x0110] = "Pikna Sample Synthetic Landscape"
    exif[0x0131] = "Pikna sample"
    exif[0x0132] = "2026:11:20 18:42:07"
    inner = exif.get_ifd(0x8769)
    inner[0x829A] = IFDRational(1, 250)  # 曝光时间（元组会被当成两个值，所以用分数对象）
    inner[0x829D] = IFDRational(28, 10)  # 光圈 f/2.8
    inner[0x8827] = 100  # ISO
    inner[0x9003] = "2026:11:20 18:42:07"
    inner[0x920A] = IFDRational(35, 1)  # 焦距
    inner[0xA434] = "Sample 35mm f/2.8"  # 镜头
    dest.parent.mkdir(parents=True, exist_ok=True)
    img.save(dest, "JPEG", quality=92, exif=exif)
    stamp = datetime(2026, 11, 20, 18, 42, 7).timestamp()
    os.utime(dest, (stamp, stamp))


def mandala(dest: Path) -> None:
    """一张矢量的曼陀罗：一圈圈的星形多边形，由外向内从蓝到粉到橙；放大了看，线条依然锐利。"""
    size, cx = 2048, 1024
    rings = []
    for i in range(18):
        t = i / 17
        radius = 980 - i * 52
        points = 120 - i * 3
        color = mix((92, 132, 250), (240, 104, 196), min(1.0, t * 2)) if t < 0.5 else mix((240, 104, 196), (252, 134, 92), (t - 0.5) * 2)
        step = 7 + i % 5
        width = 1.2 + t * 4.5
        chords = []
        for j in range(points):
            a = 2 * math.pi * j / points
            b = 2 * math.pi * (j + step) / points
            chords.append(f"M{cx + radius * math.cos(a):.1f} {cx + radius * math.sin(a):.1f}L{cx + radius * math.cos(b):.1f} {cx + radius * math.sin(b):.1f}")
        rings.append(f'<path d="{"".join(chords)}" stroke="rgb{color}" stroke-width="{width:.1f}" fill="none" stroke-linecap="round"/>')
    svg = (f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">'
           f'<rect width="{size}" height="{size}" fill="rgb(16,20,58)"/>' + "".join(rings) + "</svg>\n")
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(svg, encoding="utf-8")


def write_all(root: Path, repo: Path) -> dict[str, Path]:
    """摆好所有样图，返回各处要用的路径。"""
    if root.exists():
        shutil.rmtree(root)
    sunset = root / "sunset-lake.jpg"
    main_picture(repo / "docs" / "images" / "viewer.jpg", sunset)

    first = datetime(2026, 12, 1, 6, 17)
    gallery = root / "gallery"
    for index in range(30):
        kind = KINDS[index % len(KINDS)]
        when = first.replace(minute=17 + index % 40, hour=6 + index // 40)
        save(scene(kind, size_for(kind), 2031 + index), gallery / f"IMG_{2031 + index}{kind['ext']}", when)

    strip = root / "strip"
    for index in range(12):
        kind = dict(KINDS[index % len(KINDS)], shape="film", ext=".jpg")
        save(scene(kind, size_for(kind, 1024), 2031 + index), strip / f"IMG_{2031 + index}.jpg", first)

    # 相册：编辑、转换与要整个文件夹的面板用。每张都是 1024×683，打开出来的窗口一样大；
    # 要编辑的那张排在最后（状态栏里是“4/4”），不带 EXIF
    album = root / "album"
    save(Image.open(repo / "docs" / "images" / "viewer.jpg").convert("RGB"), album / "sunset-lake.jpg", first)
    wide = [kind for kind in KINDS if kind["shape"] == "wide" and kind["ext"] == ".jpg"]
    for index, kind in enumerate(wide[1:4], 1):
        save(scene(kind, (1024, 683), 100 + index), album / f"photo-{index}.jpg", first)

    svg = root / "vector" / "mandala.svg"  # 自己一个文件夹：左右翻页时不会翻到别的文件
    mandala(svg)
    return {"sunset": sunset, "gallery": gallery, "strip": strip, "album": album, "mandala": svg, **broken_files(root / "broken", gallery)}


def broken_files(root: Path, gallery: Path) -> dict[str, Path]:
    """打不开的文件：报错卡片用。每个文件单放一个文件夹，免得打开一个、翻到另一个。"""
    root.mkdir(parents=True)
    good = (gallery / "IMG_2031.jpg").read_bytes()
    paths = {}
    for key, name, data in [
        ("truncated", "truncated.jpg", good[: len(good) // 5]),  # 一张好图只留开头的五分之一
        ("garbled", "garbled.png", b"\x89PNG\r\n\x1a\n" + bytes(random.Random(7).randrange(256) for _ in range(900))),  # 文件头对，内容是乱的
        ("fake", "report.jpg", "这不是图片，只是改了扩展名的文字。\nThis is text, not a picture.\n".encode("utf-8")),
        ("empty", "empty.bmp", b""),
    ]:
        paths[key] = root / key / name
        paths[key].parent.mkdir()
        paths[key].write_bytes(data)
    paths["missing"] = root / "missing" / "gone.png"  # 不存在的文件：只有路径
    return paths
