"""Draws the program's icon: a bridge that carries a sheet of paper."""
import sys
from PIL import Image, ImageDraw

def draw(n, background=True):
    s = n * 4
    im = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    u = s / 64
    r = lambda *b, **k: d.rounded_rectangle([v * u for v in b[:4]], b[4] * u, **k)
    if background:
        r(2, 2, 62, 62, 14, fill=(13, 110, 115, 255))
    white, pale = (255, 255, 255, 255), (170, 224, 222, 255)
    # paper
    r(23, 9, 41, 31, 2.5, fill=white)
    for y in (15, 20, 25):
        d.line([27 * u, y * u, 37 * u, y * u], fill=(13, 110, 115, 255), width=round(2 * u))
    # deck and arch
    r(9, 33, 55, 39, 2, fill=white)
    d.arc([14 * u, 38 * u, 50 * u, 72 * u], 180, 360, fill=pale, width=round(4.5 * u))
    r(9, 38, 14, 53, 1.5, fill=white)
    r(50, 38, 55, 53, 1.5, fill=white)
    return im.resize((n, n), Image.LANCZOS)

if __name__ == "__main__":
    out = sys.argv[1]
    draw(256).save(f"{out}/icon.png")
    draw(256).save(f"{out}/icon.ico", sizes=[(k, k) for k in (16, 24, 32, 48, 64, 128, 256)])
