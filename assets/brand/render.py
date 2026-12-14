#!/usr/bin/env python3
"""Render every raster export of the OpenSecond eclipse mark from its geometry.

The mark is drawn from the locked 5:3:7 construction (see README.md), never traced from a picture, so every size is
exact: each PNG is drawn 16 times larger and box-filtered down, and icons of 48 px and under snap the disc to whole
pixels so its edges and the gap stay crisp. ICO and ICNS files are packed here too, from PNGs rendered at each size.

Run from the repository root with Python 3 and Pillow:  python3 assets/brand/render.py
The output is deterministic: running it twice gives the same bytes.
"""

from __future__ import annotations

import io
import math
import struct
import sys
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parents[2]

# Colour tokens (README.md, "Colour").
INK = (6, 6, 6)  # #060606, the mark on light grounds
GROUND = (10, 10, 11)  # #0a0a0b, the obsidian tile and page ground
WHITE = (255, 255, 255)  # #ffffff, the mark on dark grounds

# Geometry in mark units: the disc and the crescent's circle both have r = 35 (5 parts of 14 = diameter 70), their
# centres sit 28 apart so they overlap by 42 (3 parts), and the whole mark spans 98 (7 parts). The crescent is the
# right circle minus a circle concentric with the disc, r = 44.82187, which passes through both circles' meeting
# points and leaves a 9.82-unit gap between disc and crescent.
R = 35.0
OFFSET = 14.0
CARVE = 44.82187
HALF_W = OFFSET + R  # 49
HALF_H = R  # 35

SS = 16  # supersampling factor


def _circle(draw: ImageDraw.ImageDraw, cx: float, cy: float, r: float, fill: int) -> None:
    draw.ellipse(((cx - r) * SS, (cy - r) * SS, (cx + r) * SS - 1, (cy + r) * SS - 1), fill=fill)


def mark_alpha(w: int, h: int, cx: float, cy: float, scale: float) -> Image.Image:
    """Coverage of the mark (0-255) on a w x h canvas, mark origin at (cx, cy), `scale` px per mark unit."""
    big = Image.new("L", (w * SS, h * SS), 0)
    d = ImageDraw.Draw(big)
    _circle(d, cx + OFFSET * scale, cy, R * scale, 255)  # the crescent's circle
    _circle(d, cx - OFFSET * scale, cy, CARVE * scale, 0)  # carve it, leaving the crescent and the gap
    _circle(d, cx - OFFSET * scale, cy, R * scale, 255)  # the disc
    return big.reduce(SS)


def placed_mark(w: int, h: int, mark_w: float, snap: bool = False, box: tuple[float, float, float, float] | None = None):
    """The mark `mark_w` px wide centred in `box` (x, y, w, h; default the canvas). Snapping puts the disc on whole pixels."""
    bx, by, bw, bh = box or (0, 0, w, h)
    scale = mark_w / (2 * HALF_W)
    if snap:
        disc = max(2, round(2 * R * scale))
        scale = disc / (2 * R)
        x0 = bx + round((bw - 2 * HALF_W * scale) / 2)
        y0 = by + round((bh - 2 * HALF_H * scale) / 2)
        cx, cy = x0 + HALF_W * scale, y0 + HALF_H * scale
    else:
        cx, cy = bx + bw / 2, by + bh / 2
    return mark_alpha(w, h, cx, cy, scale)


def rounded_alpha(w: int, h: int, box: tuple[float, float, float, float], radius: float) -> Image.Image:
    x, y, bw, bh = box
    big = Image.new("L", (w * SS, h * SS), 0)
    ImageDraw.Draw(big).rounded_rectangle((x * SS, y * SS, (x + bw) * SS - 1, (y + bh) * SS - 1), radius * SS, fill=255)
    return big.reduce(SS)


def squircle_alpha(w: int, h: int, box: tuple[float, float, float, float], n: float = 5.0) -> Image.Image:
    """A superellipse |x|^n + |y|^n = 1 filling `box`: the continuous-corner shape of a macOS app icon."""
    x, y, bw, bh = box
    cx, cy, rx, ry = (x + bw / 2) * SS, (y + bh / 2) * SS, bw / 2 * SS, bh / 2 * SS
    pts = []
    for i in range(2048):
        t = 2 * math.pi * i / 2048
        c, s = math.cos(t), math.sin(t)
        pts.append((cx + rx * math.copysign(abs(c) ** (2 / n), c), cy + ry * math.copysign(abs(s) ** (2 / n), s)))
    big = Image.new("L", (w * SS, h * SS), 0)
    ImageDraw.Draw(big).polygon(pts, fill=255)
    return big.reduce(SS)


def solid(w: int, h: int, rgb: tuple[int, int, int], alpha: Image.Image | None = None) -> Image.Image:
    img = Image.new("RGBA", (w, h), rgb + (255,))
    if alpha is not None:
        img.putalpha(alpha)
    return img


def over(base: Image.Image, rgb: tuple[int, int, int], alpha: Image.Image) -> Image.Image:
    base.alpha_composite(solid(base.width, base.height, rgb, alpha))
    return base


def scale_alpha(alpha: Image.Image, factor: float) -> Image.Image:
    return alpha.point(lambda v: round(v * factor))


# ---- the icon recipes -------------------------------------------------------------------------------------------


def mac_icon(size: int) -> Image.Image:
    """A macOS app icon: the obsidian squircle on Apple's grid (824 of 1024) with a soft shadow, the mark in white."""
    body = size * 824 / 1024
    off = (size - body) / 2
    box = (off, off - size * 6 / 1024 * (size >= 64), body, body)
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    shape = squircle_alpha(size, size, box)
    if size >= 64:
        shadow = shape.transform(shape.size, Image.AFFINE, (1, 0, 0, 0, 1, -size * 12 / 1024))
        shadow = scale_alpha(shadow.filter(ImageFilter.GaussianBlur(size * 14 / 1024)), 0.42)
        img = over(img, (0, 0, 0), shadow)
    img = over(img, GROUND, shape)
    if size >= 64:
        # A hairline just inside the edge, so the tile still reads on a black dock or desktop.
        inset = size * 3 / 1024
        inner = squircle_alpha(size, size, (box[0] + inset, box[1] + inset, body - 2 * inset, body - 2 * inset))
        img = over(img, (255, 255, 255), scale_alpha(ImageChops.subtract(shape, inner), 0.10))
    # Up to 32 px the mark takes more of the tile so the gap between disc and crescent survives.
    mark = placed_mark(size, size, body * (0.70 if size <= 32 else 0.60), snap=size <= 48, box=box)
    return over(img, WHITE, mark)


def tile_icon(size: int, margin: float = 0.0, radius: float = 0.22, ratio: float = 0.70) -> Image.Image:
    """The obsidian rounded tile with the white mark: favicons, toolbar and taskbar sizes."""
    box = (margin, margin, size - 2 * margin, size - 2 * margin)
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    img = over(img, GROUND, rounded_alpha(size, size, box, box[2] * radius))
    return over(img, WHITE, placed_mark(size, size, box[2] * ratio, snap=size <= 48, box=box))


def full_bleed(size: int, ratio: float, bg=GROUND, fg=WHITE) -> Image.Image:
    img = solid(size, size, bg)
    return over(img, fg, placed_mark(size, size, size * ratio, snap=size <= 48))


def silhouette(size: int, mark_w: float, rgb=WHITE) -> Image.Image:
    return solid(size, size, rgb, placed_mark(size, size, mark_w, snap=size <= 48))


def orb(size: int) -> Image.Image:
    """The presence orb in Quiet Monochrome: an obsidian sphere, lit softly from the top left, holding the mark."""
    disc = rounded_alpha(size, size, (0, 0, size, size), size / 2)
    grad = Image.radial_gradient("L").resize((size * 2, size * 2), Image.BICUBIC)
    x0, y0 = int(size * 0.66), int(size * 0.72)
    light = grad.crop((x0, y0, x0 + size, y0 + size))
    sphere = Image.merge("RGB", [light.point(lambda v, a=a, b=b: round(a + (b - a) * min(1, v / 200))) for a, b in zip((44, 44, 48), GROUND)])
    img = sphere.convert("RGBA")
    img.putalpha(disc)
    inset = max(1.0, size / 256)
    inner = rounded_alpha(size, size, (inset, inset, size - 2 * inset, size - 2 * inset), size / 2 - inset)
    img = over(img, (255, 255, 255), scale_alpha(ImageChops.subtract(disc, inner), 0.16))
    return over(img, WHITE, scale_alpha(placed_mark(size, size, size * 0.52), 0.96))


# ---- packers ----------------------------------------------------------------------------------------------------


def png_bytes(img: Image.Image) -> bytes:
    buf = io.BytesIO()
    img.save(buf, "PNG", optimize=True)
    return buf.getvalue()


def write_png(path: str, img: Image.Image, mode: str | None = None) -> None:
    out = ROOT / path
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(png_bytes(img.convert(mode) if mode else img))
    print(f"wrote {path} {img.size[0]}x{img.size[1]}")


def write_ico(path: str, images: list[Image.Image]) -> None:
    """A Windows ICO with one PNG entry per size (Vista and later read PNG entries at every size)."""
    blobs = [png_bytes(im) for im in images]
    head = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = b""
    for im, blob in zip(images, blobs):
        w = im.width if im.width < 256 else 0
        entries += struct.pack("<BBBBHHII", w, w, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    (ROOT / path).write_bytes(head + entries + b"".join(blobs))
    print(f"wrote {path} {[im.width for im in images]}")


# Every PNG-capable ICNS type: icp4/icp5 for 16/32, ic11-ic14 for the @2x sizes, ic07-ic10 for 128-1024.
ICNS_TYPES = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic07", 128),
    (b"ic13", 256),
    (b"ic08", 256),
    (b"ic14", 512),
    (b"ic09", 512),
    (b"ic10", 1024),
]


def write_icns(path: str, render) -> None:
    cache: dict[int, bytes] = {}
    body = b""
    for kind, px in ICNS_TYPES:
        blob = cache.setdefault(px, png_bytes(render(px)))
        body += kind + struct.pack(">I", 8 + len(blob)) + blob
    (ROOT / path).write_bytes(b"icns" + struct.pack(">I", 8 + len(body)) + body)
    print(f"wrote {path} {[k.decode() for k, _ in ICNS_TYPES]}")


# ---- outputs ----------------------------------------------------------------------------------------------------


def main() -> int:
    # The brand folder.
    write_png("assets/brand/opensecond-avatar.png", full_bleed(1024, 0.56), "RGB")
    write_png("assets/brand/opensecond-orb.png", orb(512))

    # Desktop: the macOS/Linux app icon, the Windows ICO, the tray.
    mac1024 = mac_icon(1024)
    write_png("apps/desktop/build/AppIcon-1024.png", mac1024)
    write_png("apps/desktop/build/icon.png", mac1024)
    write_ico(
        "apps/desktop/build/AppIcon.ico",
        [tile_icon(s, margin=0 if s <= 32 else s / 32, ratio=0.70 if s <= 32 else 0.62) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)],
    )
    write_png("apps/desktop/build/face.png", tile_icon(128, ratio=0.66))
    # macOS menu bar: a template image (only its alpha counts), 18 pt with its @2x.
    write_png("apps/desktop/build/trayTemplate.png", silhouette(18, 16, INK))
    write_png("apps/desktop/build/trayTemplate@2x.png", silhouette(36, 32, INK))

    # Mobile (Expo): iOS light/dark/tinted, Android adaptive layers, the notification silhouette.
    write_png("apps/mobile/assets/icon.png", full_bleed(1024, 0.56), "RGB")
    write_png("apps/mobile/assets/icon-dark.png", silhouette(1024, 1024 * 0.56))
    tinted = full_bleed(1024, 0.56, bg=(0, 0, 0), fg=WHITE).convert("L").convert("RGB")
    write_png("apps/mobile/assets/icon-tinted.png", tinted)
    write_png("apps/mobile/assets/adaptive-background.png", solid(1024, 1024, GROUND), "RGB")
    write_png("apps/mobile/assets/adaptive-foreground.png", silhouette(1024, 450))
    write_png("apps/mobile/assets/adaptive-monochrome.png", silhouette(1024, 450))
    write_png("apps/mobile/assets/notification-icon.png", silhouette(96, 88))

    # Chrome extension: full tiles for the toolbar sizes, the store's 96-in-128 for the largest.
    write_png("apps/extension/icons/opensecond-16.png", tile_icon(16, ratio=0.76))
    write_png("apps/extension/icons/opensecond-32.png", tile_icon(32, ratio=0.72))
    write_png("apps/extension/icons/opensecond-48.png", tile_icon(48, margin=2, ratio=0.68))
    write_png("apps/extension/icons/opensecond-128.png", tile_icon(128, margin=16, ratio=0.66))

    # The Mac helper.
    write_icns("apps/hands/assets/AppIcon.icns", mac_icon)

    # opensecond.ai.
    write_ico("site/favicon.ico", [tile_icon(s, ratio=0.74) for s in (16, 32, 48)])
    write_png("site/apple-touch-icon.png", full_bleed(180, 0.58), "RGB")
    write_png("site/shared/brand/apple-touch-icon.png", full_bleed(180, 0.58), "RGB")
    write_png("site/shared/brand/orb.png", orb(256))
    return 0


if __name__ == "__main__":
    sys.exit(main())
