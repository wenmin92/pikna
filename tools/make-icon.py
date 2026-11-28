"""生成 pikna 的图标：crates/pikna/resources/pikna.ico（Windows 可执行文件内嵌）与 pikna-256.png，
以及给 README 用的矢量版 docs/images/logo.svg。

图案是一只蝴蝶，全部用代码画出来，想改外观就改这里再运行一遍：

    python tools/make-icon.py            # 写入 resources/ 与 docs/images/
    python tools/make-icon.py --svg      # 只写矢量版（不碰 ico 与 png）
    python tools/make-icon.py --preview  # 另存各尺寸的预览拼图到临时目录

依赖 Pillow。ICO 由本脚本自己打包：每个尺寸都是 PNG 压缩的条目（Windows Vista 及以后都认）。
图标要进可执行文件，每个字节都算在成品体积里，所以只留外壳真正会用到的尺寸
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

# 形状（单位坐标：边长为 1，y 向下）。位图与矢量两个版本共用这些数字，改一处两边一起变
TILE_MARGIN = 0.035  # 圆角方块离画布边缘的距离
TILE_RADIUS = 0.22  # 圆角半径
# 右边的翅膀：中心 x、y，两个半轴，旋转度数（顺时针）；左边是镜像
UPPER_WING_SHAPE = (0.655, 0.385, 0.215, 0.145, -38)
LOWER_WING_SHAPE = (0.625, 0.640, 0.150, 0.105, 32)
SPOT_AT = (0.69, 0.335)  # 右边眼斑的中心；左边是镜像
SPOT_RADIUS = 0.05
SPOT_CORE_RADIUS = 0.022
BODY_BOX = (0.478, 0.345, 0.522, 0.775)
BODY_RADIUS = 0.022
HEAD_AT = (0.5, 0.335)
HEAD_RADIUS = 0.034
# 右边触角的折线：相对中线的横向偏移与纵坐标；左边是镜像
FEELER = ((0.012, 0.31), (0.04, 0.24), (0.085, 0.185))
FEELER_STROKE = 0.013
FEELER_TIP_RADIUS = 0.013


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


def feeler_points(sign):
    """一根触角的折线（单位坐标）；sign 为 1 是右边，-1 是左边。"""
    return [(0.5 + sign * dx, y) for dx, y in FEELER]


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
    margin = TILE_MARGIN * w
    ImageDraw.Draw(mask).rounded_rectangle(
        [margin, margin, w - margin, w - margin], radius=TILE_RADIUS * w, fill=255
    )
    img.paste(grad, mask=mask)

    d = ImageDraw.Draw(img)

    # 翅膀：右边的两片，左边是镜像
    upper = ellipse(*UPPER_WING_SHAPE)
    lower = ellipse(*LOWER_WING_SHAPE)
    for wing, color in ((lower, LOWER_WING), (upper, UPPER_WING)):
        d.polygon(px(wing), fill=color + (255,))
        d.polygon(px(mirror(wing)), fill=color + (255,))

    # 上翅上的眼斑
    sx, sy = SPOT_AT
    for cx in (sx, 1 - sx):
        d.ellipse([(cx - SPOT_RADIUS) * w, (sy - SPOT_RADIUS) * w, (cx + SPOT_RADIUS) * w, (sy + SPOT_RADIUS) * w], fill=SPOT + (255,))
        d.ellipse([(cx - SPOT_CORE_RADIUS) * w, (sy - SPOT_CORE_RADIUS) * w, (cx + SPOT_CORE_RADIUS) * w, (sy + SPOT_CORE_RADIUS) * w], fill=UPPER_WING + (255,))

    # 身体、头与触角
    x0, y0, x1, y1 = BODY_BOX
    d.rounded_rectangle([x0 * w, y0 * w, x1 * w, y1 * w], radius=BODY_RADIUS * w, fill=BODY + (255,))
    hx, hy = HEAD_AT
    d.ellipse([(hx - HEAD_RADIUS) * w, (hy - HEAD_RADIUS) * w, (hx + HEAD_RADIUS) * w, (hy + HEAD_RADIUS) * w], fill=BODY + (255,))
    width = round(FEELER_STROKE * w)
    for sign in (-1, 1):
        feeler = feeler_points(sign)
        d.line(px(feeler), fill=BODY + (255,), width=width, joint="curve")
        tx, ty = feeler[-1]
        r = FEELER_TIP_RADIUS * w
        d.ellipse([tx * w - r, ty * w - r, tx * w + r, ty * w + r], fill=BODY + (255,))

    return img.resize((MASTER, MASTER), Image.BOX)


def hex_color(rgb):
    return "#%02x%02x%02x" % rgb


def svg_logo():
    """同一只蝴蝶的矢量版：形状与配色都取自上面的常量，任意放大都清晰。"""
    n = lambda v: f"{v * MASTER:.2f}".rstrip("0").rstrip(".")
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {MASTER} {MASTER}" role="img" aria-label="Pikna">',
        "  <defs>",
        '    <linearGradient id="tile" x1="0" y1="0" x2="0" y2="1">',
        f'      <stop offset="0" stop-color="{hex_color(TOP)}"/>',
        f'      <stop offset="1" stop-color="{hex_color(BOTTOM)}"/>',
        "    </linearGradient>",
        "  </defs>",
        f'  <rect x="{n(TILE_MARGIN)}" y="{n(TILE_MARGIN)}" width="{n(1 - 2 * TILE_MARGIN)}" '
        f'height="{n(1 - 2 * TILE_MARGIN)}" rx="{n(TILE_RADIUS)}" fill="url(#tile)"/>',
    ]

    def wing(shape, color, flip):
        cx, cy, rx, ry, degrees = shape
        if flip:  # 镜像：中心横坐标取 1-x，旋转反向
            cx, degrees = 1 - cx, -degrees
        at = f"{n(cx)} {n(cy)}"
        return (
            f'  <ellipse cx="{n(cx)}" cy="{n(cy)}" rx="{n(rx)}" ry="{n(ry)}" '
            f'transform="rotate({degrees} {at})" fill="{hex_color(color)}"/>'
        )

    # 先下翅后上翅，与位图的叠放顺序一致
    for shape, color in ((LOWER_WING_SHAPE, LOWER_WING), (UPPER_WING_SHAPE, UPPER_WING)):
        parts += [wing(shape, color, False), wing(shape, color, True)]

    sx, sy = SPOT_AT
    for cx in (sx, 1 - sx):
        parts.append(f'  <circle cx="{n(cx)}" cy="{n(sy)}" r="{n(SPOT_RADIUS)}" fill="{hex_color(SPOT)}"/>')
        parts.append(f'  <circle cx="{n(cx)}" cy="{n(sy)}" r="{n(SPOT_CORE_RADIUS)}" fill="{hex_color(UPPER_WING)}"/>')

    x0, y0, x1, y1 = BODY_BOX
    parts.append(
        f'  <rect x="{n(x0)}" y="{n(y0)}" width="{n(x1 - x0)}" height="{n(y1 - y0)}" '
        f'rx="{n(BODY_RADIUS)}" fill="{hex_color(BODY)}"/>'
    )
    hx, hy = HEAD_AT
    parts.append(f'  <circle cx="{n(hx)}" cy="{n(hy)}" r="{n(HEAD_RADIUS)}" fill="{hex_color(BODY)}"/>')
    for sign in (-1, 1):
        feeler = feeler_points(sign)
        points = " ".join(f"{n(x)},{n(y)}" for x, y in feeler)
        parts.append(
            f'  <polyline points="{points}" fill="none" stroke="{hex_color(BODY)}" '
            f'stroke-width="{n(FEELER_STROKE)}" stroke-linecap="round" stroke-linejoin="round"/>'
        )
        tx, ty = feeler[-1]
        parts.append(f'  <circle cx="{n(tx)}" cy="{n(ty)}" r="{n(FEELER_TIP_RADIUS)}" fill="{hex_color(BODY)}"/>')

    parts.append("</svg>")
    return "\n".join(parts) + "\n"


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


def write_svg(root):
    path = root / "docs" / "images" / "logo.svg"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(svg_logo(), encoding="utf-8", newline="\n")
    print(f"logo.svg：{path.stat().st_size:,} 字节")


def main():
    root = Path(__file__).resolve().parent.parent
    if "--svg" in sys.argv:
        write_svg(root)
        return

    out_dir = root / "crates" / "pikna" / "resources"
    out_dir.mkdir(parents=True, exist_ok=True)

    master = draw_master()
    frames = {size: frame(master, size) for size in SIZES}
    blobs = [(size, png_bytes(frames[size])) for size in SIZES]

    ico = pack_ico(blobs)
    (out_dir / "pikna.ico").write_bytes(ico)
    (out_dir / "pikna-256.png").write_bytes(blobs[-1][1])
    print(f"pikna.ico: {len(ico):,} 字节；各尺寸 PNG：", ", ".join(f"{s}px={len(b):,}" for s, b in blobs))
    write_svg(root)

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
        path = Path(tempfile.gettempdir()) / "pikna-icon-preview.png"
        both.save(path)
        print("预览：", path)


if __name__ == "__main__":
    main()
