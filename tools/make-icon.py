"""生成 imago 的图标：crates/imago/resources/imago.ico（Windows 可执行文件内嵌）与 imago-256.png。

图案是一只蝴蝶——“imago”在拉丁文里指昆虫的成虫，也有“图像”的意思。全部用代码画出来，
想改外观就改这里再运行一遍：

    python tools/make-icon.py            # 写入 resources/
    python tools/make-icon.py --preview  # 另存各尺寸的预览拼图到临时目录

依赖 Pillow。ICO 由本脚本自己打包：每个尺寸都是 PNG 压缩的条目（Windows Vista 及以后都认）。
图标要进可执行文件，而成品有 4 MiB 的体积上限，所以只留外壳真正会用到的尺寸
（16 / 24 / 32 / 48 / 256；其余尺寸 Windows 会从相近的缩放）。
大图用 BOX（面积平均）缩小：Lanczos 在边缘会产生振铃，让 256 像素那张大出近一倍；
小图用 Lanczos，线条更利落。
"""
import io
import math
import struct
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw

SIZES = (16, 24, 32, 48, 256)
MASTER = 1024
SUPER = 2  # 先在 2 倍大的画布上画，缩小后边缘才平滑

# 配色：蓝到紫的底色，白色上翅，琥珀色下翅，靛蓝的身体
TOP = (59, 130, 246)
BOTTOM = (124, 58, 237)
UPPER_WING = (255, 255, 255)
LOWER_WING = (253, 224, 139)
BODY = (49, 46, 129)
# 上翅眼斑：紫色盖在白翅上的效果，直接画成不透明的颜色（带 alpha 画会在图标上挖出透明的洞）
SPOT = (178, 150, 246)


def lerp(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def ellipse(cx, cy, rx, ry, degrees, steps=160):
    """旋转后的椭圆轮廓点（单位坐标，y 向下；度数按屏幕上的顺时针算）。"""
    a = math.radians(degrees)
    pts = []
    for i in range(steps):
        t = 2 * math.pi * i / steps
        x, y = rx * math.cos(t), ry * math.sin(t)
        pts.append((cx + x * math.cos(a) - y * math.sin(a), cy + x * math.sin(a) + y * math.cos(a)))
    return pts


def mirror(points):
    return [(1 - x, y) for x, y in points]


def draw_master():
    w = MASTER * SUPER
    px = lambda pts: [(x * w, y * w) for x, y in pts]

    img = Image.new("RGBA", (w, w), (0, 0, 0, 0))

    # 圆角方块的底，纵向渐变
    grad = Image.new("RGBA", (w, w))
    gd = ImageDraw.Draw(grad)
    for y in range(w):
        gd.line([(0, y), (w, y)], fill=lerp(TOP, BOTTOM, y / (w - 1)) + (255,))
    mask = Image.new("L", (w, w), 0)
    margin = 0.035 * w
    ImageDraw.Draw(mask).rounded_rectangle(
        [margin, margin, w - margin, w - margin], radius=0.22 * w, fill=255
    )
    img.paste(grad, mask=mask)

    d = ImageDraw.Draw(img)

    # 翅膀：右边的两片，左边是镜像
    upper = ellipse(0.655, 0.385, 0.215, 0.145, -38)
    lower = ellipse(0.625, 0.640, 0.150, 0.105, 32)
    for wing, color in ((lower, LOWER_WING), (upper, UPPER_WING)):
        d.polygon(px(wing), fill=color + (255,))
        d.polygon(px(mirror(wing)), fill=color + (255,))

    # 上翅上的眼斑
    for cx in (0.69, 1 - 0.69):
        d.ellipse([(cx - 0.05) * w, (0.335 - 0.05) * w, (cx + 0.05) * w, (0.335 + 0.05) * w], fill=SPOT + (255,))
        d.ellipse([(cx - 0.022) * w, (0.335 - 0.022) * w, (cx + 0.022) * w, (0.335 + 0.022) * w], fill=UPPER_WING + (255,))

    # 身体、头与触角
    d.rounded_rectangle([0.478 * w, 0.345 * w, 0.522 * w, 0.775 * w], radius=0.022 * w, fill=BODY + (255,))
    d.ellipse([(0.5 - 0.034) * w, (0.335 - 0.034) * w, (0.5 + 0.034) * w, (0.335 + 0.034) * w], fill=BODY + (255,))
    width = round(0.013 * w)
    for sign in (-1, 1):
        feeler = [(0.5 + sign * 0.012, 0.31), (0.5 + sign * 0.04, 0.24), (0.5 + sign * 0.085, 0.185)]
        d.line(px(feeler), fill=BODY + (255,), width=width, joint="curve")
        tx, ty = feeler[-1]
        r = 0.013 * w
        d.ellipse([tx * w - r, ty * w - r, tx * w + r, ty * w + r], fill=BODY + (255,))

    return img.resize((MASTER, MASTER), Image.BOX)


def frame(master, size):
    return master.resize((size, size), Image.BOX if size >= 128 else Image.LANCZOS)


def png_bytes(img):
    out = io.BytesIO()
    img.save(out, format="PNG", optimize=True)
    return out.getvalue()


def pack_ico(images):
    """images: [(边长, PNG 字节)]，按边长从小到大。"""
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries, blobs = b"", b""
    for size, data in images:
        side = 0 if size >= 256 else size  # 0 表示 256
        entries += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(data), offset + len(blobs))
        blobs += data
    return header + entries + blobs


def main():
    root = Path(__file__).resolve().parent.parent
    out_dir = root / "crates" / "imago" / "resources"
    out_dir.mkdir(parents=True, exist_ok=True)

    master = draw_master()
    frames = {size: frame(master, size) for size in SIZES}
    blobs = [(size, png_bytes(frames[size])) for size in SIZES]

    ico = pack_ico(blobs)
    (out_dir / "imago.ico").write_bytes(ico)
    (out_dir / "imago-256.png").write_bytes(blobs[-1][1])
    print(f"imago.ico: {len(ico):,} 字节；各尺寸 PNG：", ", ".join(f"{s}px={len(b):,}" for s, b in blobs))

    if "--preview" in sys.argv:
        width = sum(s + 20 for s in SIZES) + 20
        both = Image.new("RGBA", (width, (256 + 40) * 2))
        for row, bg in enumerate(((240, 240, 240, 255), (32, 32, 36, 255))):
            sheet = Image.new("RGBA", (width, 256 + 40), bg)
            x = 20
            for size in reversed(SIZES):
                sheet.alpha_composite(frames[size], (x, 20 + (256 - size) // 2))
                x += size + 20
            both.paste(sheet, (0, row * (256 + 40)))
        path = Path(tempfile.gettempdir()) / "imago-icon-preview.png"
        both.save(path)
        print("预览：", path)


if __name__ == "__main__":
    main()
