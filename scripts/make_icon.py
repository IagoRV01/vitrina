"""Draws the Vitrina app icon (same design as the Linux SVG) into source/res/vitrina.ico."""
import sys
from pathlib import Path
from PIL import Image, ImageDraw

S = 1024
k = S / 128.0


def rr(d, box, r, fill):
    d.rounded_rectangle([v * k for v in box], radius=r * k, fill=fill)


def grad(top, bot, w, h):
    g = Image.new("RGBA", (w, h))
    for y in range(h):
        t = y / max(1, h - 1)
        c = tuple(int(top[i] + (bot[i] - top[i]) * t) for i in range(3)) + (255,)
        ImageDraw.Draw(g).line([(0, y), (w, y)], fill=c)
    return g


img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([4 * k, 4 * k, 124 * k, 124 * k], radius=28 * k, fill=255)
img.paste(grad((0x3A, 0x3A, 0x3C), (0x1C, 0x1C, 0x1E), S, S), (0, 0), mask)
d = ImageDraw.Draw(img)
# clock
rr(d, (16, 16, 60, 60), 11, (255, 255, 255, 255))
d.ellipse([22 * k, 22 * k, 54 * k, 54 * k], outline=(0x1C, 0x1C, 0x1E, 255), width=int(2.5 * k))
d.line([38 * k, 38 * k, 38 * k, 27 * k], fill=(0x1C, 0x1C, 0x1E, 255), width=int(3 * k))
d.line([38 * k, 38 * k, 46 * k, 42 * k], fill=(0x1C, 0x1C, 0x1E, 255), width=int(3 * k))
d.ellipse([35.5 * k, 35.5 * k, 40.5 * k, 40.5 * k], fill=(0xFF, 0x95, 0x00, 255))
# calendar
rr(d, (68, 16, 112, 60), 11, (255, 255, 255, 255))
d.rounded_rectangle([74 * k, 24 * k, 106 * k, 30 * k], radius=3 * k, fill=(0xFF, 0x3B, 0x30, 255))
for i in range(3):
    for j in range(3):
        d.ellipse([(76 + j * 10) * k, (36 + i * 7) * k, (80 + j * 10) * k, (40 + i * 7) * k], fill=(0x1C, 0x1C, 0x1E, 255))
# weather (wide)
m2 = Image.new("L", (S, S), 0)
ImageDraw.Draw(m2).rounded_rectangle([16 * k, 68 * k, 112 * k, 112 * k], radius=11 * k, fill=255)
img.paste(grad((0x2C, 0x7A, 0xD6), (0x6A, 0xAF, 0xEA), S, S), (0, 0), m2)
d = ImageDraw.Draw(img)
d.ellipse([28 * k, 76 * k, 48 * k, 96 * k], fill=(0xFF, 0xD6, 0x0A, 255))
d.ellipse([40 * k, 84 * k, 64 * k, 104 * k], fill=(255, 255, 255, 255))
d.ellipse([52 * k, 80 * k, 76 * k, 104 * k], fill=(255, 255, 255, 255))
d.rounded_rectangle([40 * k, 94 * k, 80 * k, 104 * k], radius=5 * k, fill=(255, 255, 255, 255))
for i, w in enumerate((26, 18)):
    d.rounded_rectangle([86 * k, (80 + i * 10) * k, (86 + w) * k, (84 + i * 10) * k], radius=2 * k, fill=(255, 255, 255, 230))

out = Path(sys.argv[1] if len(sys.argv) > 1 else "source/res/vitrina.ico")
out.parent.mkdir(parents=True, exist_ok=True)
img.save(out, sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
img.resize((256, 256), Image.LANCZOS).save(out.with_suffix(".png"))
print("ok", out)
