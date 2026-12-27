#!/usr/bin/env python3
"""生成「清痕 / ns-clean」应用图标。

输出：
  assets/icons/icon_1024.png    1024x1024 主图
  assets/icons/icon.ico         Windows 多尺寸
  assets/icons/icon.icns        macOS 图标包（需要 iconutil，仅 macOS）
  assets/icons/icon.svg         矢量源文件（与本脚本几何一致的手写 SVG）

用法： python3 tools/gen-icon.py
"""
from __future__ import annotations

import math
import shutil
import subprocess
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "assets" / "icons"

SIZE = 1024
SS = 4  # 超采样倍数
C = SIZE * SS

# 配色：清透的青绿 -> 天蓝
GRAD_STOPS = [
    (0.00, (72, 226, 190)),
    (0.50, (30, 178, 206)),
    (1.00, (20, 104, 214)),
]


def lerp(a, b, t):
    return a + (b - a) * t


def sample_gradient(t: float) -> tuple[int, int, int]:
    t = min(max(t, 0.0), 1.0)
    for i in range(len(GRAD_STOPS) - 1):
        t0, c0 = GRAD_STOPS[i]
        t1, c1 = GRAD_STOPS[i + 1]
        if t <= t1:
            k = (t - t0) / (t1 - t0) if t1 > t0 else 0.0
            return tuple(round(lerp(c0[j], c1[j], k)) for j in range(3))
    return GRAD_STOPS[-1][1]


def build_gradient(w: int, h: int) -> Image.Image:
    """低成本生成对角渐变：先小图后放大。"""
    small = 256
    g = Image.new("RGB", (small, small))
    px = g.load()
    for y in range(small):
        for x in range(small):
            px[x, y] = sample_gradient((x + y) / (2 * (small - 1)))
    return g.resize((w, h), Image.BICUBIC).convert("RGBA")


def arc_points(cx, cy, r, start_deg, end_deg, steps=720):
    pts = []
    for i in range(steps + 1):
        a = math.radians(lerp(start_deg, end_deg, i / steps))
        pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


def astroid_points(cx, cy, a, steps=720):
    pts = []
    for i in range(steps):
        t = 2 * math.pi * i / steps
        pts.append((cx + a * math.cos(t) ** 3, cy + a * math.sin(t) ** 3))
    return pts


def draw_icon() -> Image.Image:
    s = SS

    # ---------- 底板（含柔和投影） ----------
    tile_box = [100 * s, 100 * s, 924 * s, 924 * s]
    radius = 186 * s

    mask = Image.new("L", (C, C), 0)
    ImageDraw.Draw(mask).rounded_rectangle(tile_box, radius=radius, fill=255)

    shadow = Image.new("L", (C, C), 0)
    shadow.paste(mask, (0, 16 * s))
    shadow = shadow.filter(ImageFilter.GaussianBlur(26 * s))

    canvas = Image.new("RGBA", (C, C), (0, 0, 0, 0))
    canvas.paste((6, 30, 60, 70), (0, 0), shadow)

    tile = build_gradient(C, C)
    canvas.paste(tile, (0, 0), mask)

    # 左上柔光高光
    glow = Image.new("L", (C, C), 0)
    gd = ImageDraw.Draw(glow)
    gd.ellipse([120 * s, 90 * s, 660 * s, 600 * s], fill=90)
    glow = glow.filter(ImageFilter.GaussianBlur(150 * s))
    glow = Image.composite(glow, Image.new("L", (C, C), 0), mask)
    white = Image.new("RGBA", (C, C), (255, 255, 255, 255))
    canvas.paste(white, (0, 0), glow.point(lambda v: int(v * 0.55)))

    draw = ImageDraw.Draw(canvas)

    # ---------- 主体：清扫的环形轨迹 ----------
    cx, cy, r = 512 * s, 512 * s, 196 * s
    stroke = 64 * s
    start_deg, end_deg = 80, 352  # 缺口位于右下（352°~80°）

    draw.arc(
        [cx - r, cy - r, cx + r, cy + r],
        start=start_deg,
        end=end_deg,
        fill=(255, 255, 255, 255),
        width=stroke,
    )
    for a in (start_deg, end_deg):
        rad = math.radians(a)
        ex, ey = cx + r * math.cos(rad), cy + r * math.sin(rad)
        draw.ellipse(
            [ex - stroke / 2, ey - stroke / 2, ex + stroke / 2, ey + stroke / 2],
            fill=(255, 255, 255, 255),
        )

    # ---------- 缺口处逐渐消散的圆点 ----------
    for deg, rad_ratio, alpha in ((62, 0.150, 240), (45, 0.095, 190), (28, 0.052, 140)):
        rad = math.radians(deg)
        dx, dy = cx + r * math.cos(rad), cy + r * math.sin(rad)
        dr = r * rad_ratio
        draw.ellipse(
            [dx - dr, dy - dr, dx + dr, dy + dr],
            fill=(255, 255, 255, alpha),
        )

    # ---------- 星芒（清洁后的闪耀，位于轨迹中心） ----------
    draw.polygon(astroid_points(510 * s, 508 * s, 92 * s), fill=(255, 255, 255, 248))

    return canvas.resize((SIZE, SIZE), Image.LANCZOS)


SVG = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#48E2BE"/>
      <stop offset="0.5" stop-color="#1EB2CE"/>
      <stop offset="1" stop-color="#1468D6"/>
    </linearGradient>
    <radialGradient id="glow" cx="0.32" cy="0.26" r="0.55">
      <stop offset="0" stop-color="#FFFFFF" stop-opacity="0.34"/>
      <stop offset="1" stop-color="#FFFFFF" stop-opacity="0"/>
    </radialGradient>
    <filter id="shadow" x="-20%" y="-20%" width="140%" height="150%">
      <feDropShadow dx="0" dy="16" stdDeviation="18" flood-color="#061E3C" flood-opacity="0.28"/>
    </filter>
    <clipPath id="clip"><rect x="100" y="100" width="824" height="824" rx="186"/></clipPath>
  </defs>

  <g filter="url(#shadow)">
    <rect x="100" y="100" width="824" height="824" rx="186" fill="url(#bg)"/>
    <rect x="100" y="100" width="824" height="824" rx="186" fill="url(#glow)"/>
  </g>

  <g clip-path="url(#clip)">
    <!-- 清扫的环形轨迹：右下留出缺口 -->
    <path d="M 546 705 A 196 196 0 1 1 706 485"
          fill="none" stroke="#FFFFFF" stroke-width="64" stroke-linecap="round"/>
    <!-- 消散中的圆点 -->
    <circle cx="604" cy="685.1" r="29.4" fill="#FFFFFF" fill-opacity="0.94"/>
    <circle cx="650.6" cy="650.6" r="18.6" fill="#FFFFFF" fill-opacity="0.75"/>
    <circle cx="685.1" cy="604"   r="10.2" fill="#FFFFFF" fill-opacity="0.55"/>
    <!-- 星芒 -->
    <path d="M 510 416 C 523.8 474.2 543.8 494.2 602 508 C 543.8 521.8 523.8 541.8 510 600
             C 496.2 541.8 476.2 521.8 418 508 C 476.2 494.2 496.2 474.2 510 416 Z"
          fill="#FFFFFF" fill-opacity="0.97"/>
  </g>
</svg>
"""


def write_icns(png: Path, icns: Path) -> bool:
    iconutil = shutil.which("iconutil")
    if not iconutil:
        print("! 未找到 iconutil，跳过 .icns（仅在 macOS 上生成）")
        return False
    iconset = OUT / "icon.iconset"
    if iconset.exists():
        shutil.rmtree(iconset)
    iconset.mkdir(parents=True)
    img = Image.open(png)
    for base in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            px = base * scale
            name = f"icon_{base}x{base}{'@2x' if scale == 2 else ''}.png"
            img.resize((px, px), Image.LANCZOS).save(iconset / name)
    subprocess.run([iconutil, "-c", "icns", str(iconset), "-o", str(icns)], check=True)
    shutil.rmtree(iconset)
    return True


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    img = draw_icon()
    png = OUT / "icon_1024.png"
    img.save(png)
    print("写入", png.relative_to(ROOT))

    ico = OUT / "icon.ico"
    img.save(ico, formats=["ICO"], sizes=[(16, 16), (24, 24), (32, 32), (48, 48),
                                          (64, 64), (128, 128), (256, 256)])
    print("写入", ico.relative_to(ROOT))

    svg = OUT / "icon.svg"
    svg.write_text(SVG, encoding="utf-8")
    print("写入", svg.relative_to(ROOT))

    icns = OUT / "icon.icns"
    if write_icns(png, icns):
        print("写入", icns.relative_to(ROOT))
    return 0


if __name__ == "__main__":
    sys.exit(main())
