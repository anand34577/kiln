"""Generate the Kiln application icon set.

The mark is a geometric K built from three rounded strokes: a circuit trace that
also reads as the product initial. Strokes carry a diagonal gradient from the
product indigo to its teal, on a graphite tile.

Outputs (assets/icon):
    kiln-1024.png .. kiln-16.png, kiln.ico, kiln-128.rgba, kiln-mark.svg
"""

from __future__ import annotations

import math
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter

OUT = Path(__file__).resolve().parent.parent / "assets" / "icon"
DESIGN = 1024
SS = 4  # supersampling factor
CANVAS = DESIGN * SS

INDIGO = (0xB4, 0xB8, 0xFF)
TEAL = (0x5F, 0xE0, 0xC6)
TILE_TOP = (0x1E, 0x21, 0x33)
TILE_BOTTOM = (0x0C, 0x0D, 0x15)


def diagonal_gradient(size: int, start: tuple[int, int, int], end: tuple[int, int, int]) -> Image.Image:
    small = Image.new("RGB", (96, 96))
    pixels = small.load()
    for y in range(96):
        for x in range(96):
            t = (x + y) / 190.0
            t = min(1.0, max(0.0, t))
            pixels[x, y] = (
                round(start[0] + (end[0] - start[0]) * t),
                round(start[1] + (end[1] - start[1]) * t),
                round(start[2] + (end[2] - start[2]) * t),
            )
    return small.resize((size, size), Image.LANCZOS)


def vertical_gradient(size: int, top: tuple[int, int, int], bottom: tuple[int, int, int]) -> Image.Image:
    small = Image.new("RGB", (2, 96))
    pixels = small.load()
    for y in range(96):
        t = y / 95.0
        row = (
            round(top[0] + (bottom[0] - top[0]) * t),
            round(top[1] + (bottom[1] - top[1]) * t),
            round(top[2] + (bottom[2] - top[2]) * t),
        )
        pixels[0, y] = row
        pixels[1, y] = row
    return small.resize((size, size), Image.LANCZOS)


def rounded_tile_mask(size: int, radius_ratio: float) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    draw = ImageDraw.Draw(mask)
    radius = round(size * radius_ratio)
    draw.rounded_rectangle((0, 0, size - 1, size - 1), radius=radius, fill=255)
    return mask


def stroke(mask: Image.Image, points, width: float, color: int = 255) -> None:
    """Draw a polyline with round joins and round caps into a grayscale mask."""
    draw = ImageDraw.Draw(mask)
    draw.line(points, fill=color, width=round(width), joint="curve")
    half = width / 2.0
    for x, y in points:
        draw.ellipse((x - half, y - half, x + half, y + half), fill=color)


def build_mark() -> Image.Image:
    """The K, drawn in design units scaled to the supersampled canvas."""
    mask = Image.new("L", (CANVAS, CANVAS), 0)
    unit = CANVAS / DESIGN

    stem_x = 352 * unit
    stem_w = 96 * unit
    leg_w = 92 * unit
    top = 288 * unit
    bottom = 736 * unit
    joint_y = 512 * unit
    leg_end_x = 664 * unit

    stroke(mask, [(stem_x, top), (stem_x, bottom)], stem_w)
    stroke(mask, [(stem_x + 12 * unit, joint_y), (leg_end_x, 276 * unit)], leg_w)
    stroke(mask, [(stem_x + 12 * unit, joint_y), (leg_end_x, 748 * unit)], leg_w)

    box = mask.getbbox()
    if box is None:
        return mask
    glyph = mask.crop(box)
    target = round(CANVAS * 0.56)
    scale = target / glyph.height
    glyph = glyph.resize(
        (max(1, round(glyph.width * scale)), target), Image.LANCZOS
    )
    centered = Image.new("L", (CANVAS, CANVAS), 0)
    centered.paste(
        glyph,
        (
            (CANVAS - glyph.width) // 2,
            (CANVAS - glyph.height) // 2,
        ),
    )
    return centered


def compose(size_out: int) -> Image.Image:
    tile_mask = rounded_tile_mask(CANVAS, 0.2266)
    tile = vertical_gradient(CANVAS, TILE_TOP, TILE_BOTTOM)

    # Inner rim light plus a vignette-ish floor glow so the tile is not flat.
    rim = Image.new("L", (CANVAS, CANVAS), 0)
    ImageDraw.Draw(rim).rounded_rectangle(
        (4, 4, CANVAS - 5, CANVAS - 5),
        radius=round(CANVAS * 0.2266),
        outline=255,
        width=max(2, round(CANVAS * 0.004)),
    )
    rim = rim.filter(ImageFilter.GaussianBlur(CANVAS * 0.004))
    tile = Image.composite(Image.new("RGB", tile.size, (255, 255, 255)), tile, rim.point(lambda v: v // 9))

    mark = build_mark()
    glow = mark.filter(ImageFilter.GaussianBlur(CANVAS * 0.035))
    glow = glow.point(lambda v: int(v * 0.32))
    tile = Image.composite(Image.new("RGB", tile.size, TEAL), tile, glow)

    ink = diagonal_gradient(CANVAS, INDIGO, TEAL)
    tile = Image.composite(ink, tile, mark)

    icon = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
    icon.paste(tile, (0, 0), tile_mask)
    return icon.resize((size_out, size_out), Image.LANCZOS)


SVG = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024" role="img" aria-label="Kiln">
  <defs>
    <linearGradient id="tile" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#1e2133"/>
      <stop offset="1" stop-color="#0c0d15"/>
    </linearGradient>
    <linearGradient id="mark" x1="0.1" y1="0" x2="0.9" y2="1">
      <stop offset="0" stop-color="#b4b8ff"/>
      <stop offset="1" stop-color="#5fe0c6"/>
    </linearGradient>
    <filter id="soft" x="-30%" y="-30%" width="160%" height="160%">
      <feGaussianBlur stdDeviation="18"/>
    </filter>
  </defs>
  <rect width="1024" height="1024" rx="232" fill="url(#tile)"/>
  <rect x="5" y="5" width="1014" height="1014" rx="228" fill="none" stroke="#ffffff" stroke-opacity="0.09" stroke-width="4"/>
  <g fill="none" stroke="url(#mark)" stroke-width="92" stroke-linecap="round" filter="url(#soft)" opacity="0.45">
    <path d="M352 288 V736"/>
    <path d="M364 512 L664 276"/>
    <path d="M364 512 L664 748"/>
  </g>
  <g fill="none" stroke="url(#mark)" stroke-width="92" stroke-linecap="round">
    <path d="M352 288 V736" stroke-width="96"/>
    <path d="M364 512 L664 276"/>
    <path d="M364 512 L664 748"/>
  </g>
</svg>
"""


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    master = compose(1024)
    master.save(OUT / "kiln-1024.png")
    for size in (512, 256, 128, 64, 48, 32, 24, 16):
        master.resize((size, size), Image.LANCZOS).save(OUT / f"kiln-{size}.png")
    master.save(
        OUT / "kiln.ico",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    rgba = master.resize((128, 128), Image.LANCZOS).tobytes()
    (OUT / "kiln-128.rgba").write_bytes(rgba)
    (OUT / "kiln-mark.svg").write_text(SVG, encoding="utf-8")
    print(f"wrote {len(rgba)} bytes of RGBA and {len(list(OUT.glob('*')))} files to {OUT}")


if __name__ == "__main__":
    main()
