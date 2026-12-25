"""Draws the app's icon, a tree made of treemap tiles, in every size the app needs.

    python scripts/icon.py        (needs Pillow)

Small sizes have drawings of their own, on whole pixels, so they stay sharp.
"""
import io
import pathlib
import struct

from PIL import Image, ImageDraw

ROOT = pathlib.Path(__file__).resolve().parent.parent
ICONS = ROOT / "app/src-tauri/icons"
GREEN, TEAL, CYAN, BLUE, YELLOW, TRUNK = "#4cb860", "#14ab99", "#0ea5cf", "#4a7dff", "#ffb938", "#a9826b"

# Grid size: corner radius, then the tiles as (left, top, right, bottom, colour).
DRAWINGS = {
    16: (0.8, [(5, 0, 11, 4, GREEN), (2, 5, 8, 9, TEAL), (9, 5, 14, 9, CYAN),
               (0, 10, 10, 14, BLUE), (11, 10, 16, 14, YELLOW), (6, 15, 10, 16, TRUNK)]),
    20: (1.1, [(6, 0, 14, 5, GREEN), (3, 6, 10, 11, TEAL), (11, 6, 17, 11, CYAN),
               (0, 12, 13, 17, BLUE), (14, 12, 20, 17, YELLOW), (8, 18, 12, 20, TRUNK)]),
    24: (1.4, [(8, 0, 16, 6, GREEN), (4, 7, 13, 13, TEAL), (14, 7, 20, 13, CYAN),
               (0, 14, 15, 20, BLUE), (16, 14, 24, 20, YELLOW), (9, 21, 15, 24, TRUNK)]),
    32: (1.8, [(10, 0, 22, 8, GREEN), (5, 9, 17, 17, TEAL), (18, 9, 27, 17, CYAN),
               (0, 18, 20, 26, BLUE), (21, 18, 32, 26, YELLOW), (12, 27, 20, 32, TRUNK)]),
    256: (14, [(80, 6, 176, 69, GREEN), (40, 78, 137, 141, TEAL), (146, 78, 216, 141, CYAN),
               (4, 150, 160, 213, BLUE), (169, 150, 252, 213, YELLOW), (98, 222, 158, 250, TRUNK)]),
}
# Which drawing a size is made from, when it has none of its own.
MADE_FROM = {40: 20, 48: 24}


def draw(size: int) -> Image.Image:
    grid = size if size in DRAWINGS else MADE_FROM.get(size, 256)
    radius, tiles = DRAWINGS[grid]
    fine = 8 if size <= 256 else 4
    scale = size * fine / grid
    # Fully clear pixels keep a tile's colour, so no dark fringe appears at the edges.
    colour = Image.new("RGB", (size * fine,) * 2, GREEN)
    alpha = Image.new("L", colour.size, 0)
    paint, mask = ImageDraw.Draw(colour), ImageDraw.Draw(alpha)
    half = 0.5 * scale if grid < 256 else 4.5 * scale
    for left, top, right, bottom, fill in tiles:
        box = [left * scale, top * scale, right * scale - 1, bottom * scale - 1]
        paint.rectangle([box[0] - half, box[1] - half, box[2] + half, box[3] + half], fill=fill)
        mask.rounded_rectangle(box, radius * scale, fill=255)
    image = colour.resize((size, size), Image.Resampling.BOX)
    image.putalpha(alpha.resize((size, size), Image.Resampling.BOX))
    return image


def png(size: int) -> bytes:
    out = io.BytesIO()
    draw(size).save(out, "PNG", optimize=True)
    return out.getvalue()


def ico(sizes: list[int]) -> bytes:
    images = [png(s) for s in sizes]
    at = 6 + 16 * len(sizes)
    head = struct.pack("<HHH", 0, 1, len(sizes))
    for size, image in zip(sizes, images):
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(image), at)
        at += len(image)
    return head + b"".join(images)


def svg() -> str:
    radius, tiles = DRAWINGS[256]
    rects = "".join(
        f'  <rect x="{l}" y="{t}" width="{r - l}" height="{b - t}" rx="{radius}" fill="{c}"/>\n'
        for l, t, r, b, c in tiles
    )
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">\n{rects}</svg>\n'


if __name__ == "__main__":
    for name, size in {"32x32": 32, "128x128": 128, "128x128@2x": 256, "icon": 512}.items():
        (ICONS / f"{name}.png").write_bytes(png(size))
    (ICONS / "icon.ico").write_bytes(ico([16, 20, 24, 32, 40, 48, 64, 128, 256]))
    draw(1024).save(ICONS / "icon.icns")
    (ROOT / "app/static/favicon.png").write_bytes(png(48))
    (ROOT / "docs/images/icon.svg").write_text(svg(), encoding="utf-8", newline="\n")
