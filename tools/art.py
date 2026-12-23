#!/usr/bin/env python3
"""Paints the launcher's icon, and the covers of the first games from their own artwork.

    tools/art.py icon                 needs Pillow
    tools/art.py covers <directory>   the directory holds checkouts of the games

The results are committed; this is only needed to change them. A new game does not need any of this,
just a picture in assets/covers (see the README).
"""
import json
import math
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageEnhance, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
COVERS = ROOT / "assets/covers"


def petal(size, base, angle, length, width, bottom, top, edge):
    """A pointed petal growing from `base`, shaded from its foot to its tip."""
    def at(t, side):
        w = width * math.sin(math.pi * t ** 0.8) ** 0.85 * side
        x, y = w, -length * t
        c, s = math.cos(angle), math.sin(angle)
        return base[0] + x * c - y * s, base[1] + x * s + y * c

    steps = [i / 40 for i in range(41)]
    outline = [at(t, 1) for t in steps] + [at(t, -1) for t in reversed(steps)]
    mask = Image.new("L", size)
    ImageDraw.Draw(mask).polygon(outline, fill=255)
    layer = Image.new("RGBA", size)
    draw = ImageDraw.Draw(layer)
    for t in steps:
        a, b = at(t, 1.2), at(t, -1.2)
        color = tuple(round(p + (q - p) * t) for p, q in zip(bottom, top))
        draw.line([a, b], fill=color + (255,), width=round(length / 40 * 2.6))
    out = Image.new("RGBA", size)
    out.paste(layer, mask=mask)
    ImageDraw.Draw(out).line(outline + outline[:1], fill=edge + (255,), width=round(size[0] / 150), joint="curve")
    return out


def flower(n):
    """The lily on its pad, on a transparent square."""
    size, img = (n, n), Image.new("RGBA", (n, n))
    d = ImageDraw.Draw(img)
    # The pad: a flat ellipse with the notch all lily pads have.
    box = [n * 0.07, n * 0.56, n * 0.93, n * 0.90]
    d.pieslice([box[0], box[1] + n * 0.025, box[2], box[3] + n * 0.025], 68, 392, fill=(18, 74, 58, 255))
    d.pieslice(box, 68, 392, fill=(67, 150, 102, 255))
    cx, cy = n * 0.5, n * 0.73
    for deg in (95, 130, 165, 200, 235, 270, 305, 340, 375):
        a = math.radians(deg)
        d.line([cx, cy, cx + math.cos(a) * n * 0.36, cy + math.sin(a) * n * 0.14], fill=(98, 178, 124, 255), width=round(n / 110))
    base = (n * 0.5, n * 0.745)
    edge = (176, 62, 104)
    rows = [
        # angles, length, width, colours at foot and tip
        ((-62, -38, 38, 62), 0.45, 0.092, (214, 92, 134), (238, 130, 164)),
        ((-20, 20), 0.54, 0.100, (226, 104, 144), (246, 152, 180)),
        ((0,), 0.58, 0.104, (240, 134, 166), (252, 188, 204)),
        ((-78, 78), 0.40, 0.080, (232, 118, 152), (250, 176, 196)),
        ((-49, 49), 0.42, 0.092, (240, 142, 170), (254, 204, 214)),
        ((-24, 24), 0.42, 0.094, (246, 164, 186), (255, 224, 226)),
        ((0,), 0.40, 0.094, (250, 186, 200), (255, 242, 234)),
    ]
    for angles, length, width, bottom, top in rows:
        for a in angles:
            img.alpha_composite(petal(size, base, math.radians(a), n * length, n * width, bottom, top, edge))
    return img


def icon():
    n = 1024
    big = flower(n * 2).resize((n, n), Image.LANCZOS)
    big.resize((256, 256), Image.LANCZOS).save(ROOT / "assets/lily.png", optimize=True)

    tile = Image.new("RGBA", (n, n))
    for y in range(n):
        t = y / n
        tile.paste((round(24 - 14 * t), round(84 - 44 * t), round(74 - 34 * t), 255), (0, y, n, y + 1))
    d = ImageDraw.Draw(tile)
    for r in (0.40, 0.30):  # ripples
        d.ellipse([n * (0.5 - r), n * (0.72 - r * 0.42), n * (0.5 + r), n * (0.72 + r * 0.42)], outline=(58, 128, 108, 255), width=8)
    tile.alpha_composite(big.resize((860, 860), Image.LANCZOS), (82, 60))
    mask = Image.new("L", (n * 2, n * 2))
    ImageDraw.Draw(mask).rounded_rectangle([90, 90, n * 2 - 90, n * 2 - 90], 400, fill=255)
    out = Image.new("RGBA", (n, n))
    out.paste(tile, mask=mask.resize((n, n), Image.LANCZOS))
    out.resize((256, 256), Image.LANCZOS).save(ROOT / "assets/icon.png", optimize=True)
    out.save(ROOT / "assets/icon.ico", sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
    out.save(ROOT / "assets/icon.icns")


def paste(img, sprite, x, y):
    img.alpha_composite(sprite, (round(x), round(y)))


def covers(games):
    def load(path):
        return Image.open(games / path).convert("RGBA")

    def atlas(folder, name):
        sheet, frames = load(f"{folder}.png"), json.loads((games / f"{folder}.json").read_text())["frames"]
        f = frames[name]
        return sheet.crop((f["x"], f["y"], f["x"] + f["w"], f["y"] + f["h"])), f

    def save(img, name):
        # Pixel art stays at its own resolution, one pixel per pixel; the launcher enlarges it.
        img.convert("RGB").quantize(255, dither=Image.Dither.NONE).save(COVERS / f"{name}.png", optimize=True)

    coop = "coop-action-rpg/godot/assets"
    img = load(f"{coop}/backgrounds/crystal_bg_far.png")
    for layer in ("mid", "near"):
        img.alpha_composite(load(f"{coop}/backgrounds/crystal_bg_{layer}.png"))
    logo = load(f"{coop}/ui/title_logo.png")
    logo = logo.resize((logo.width * 2, logo.height * 2), Image.NEAREST)
    glow = Image.new("RGBA", img.size)
    ImageDraw.Draw(glow).ellipse([200, 120, 440, 330], fill=(255, 170, 80, 70))
    img.alpha_composite(glow.filter(ImageFilter.GaussianBlur(45)))
    paste(img, logo, (640 - logo.width) / 2, 92)
    save(img, "coop-action-rpg")

    hearth = "hearthmoor/game/assets/atlas"
    img = atlas(f"{hearth}/title", "title/sky")[0]
    for layer in ("mountains", "hills", "town", "foreground"):
        img.alpha_composite(atlas(f"{hearth}/title", f"title/{layer}")[0])
    fire, f = atlas(f"{hearth}/title", "title/campfire")
    paste(img, fire, *f["at"])
    logo = atlas(f"{hearth}/ui", "logo")[0]
    logo = logo.resize((logo.width // 2, logo.height // 2), Image.NEAREST)
    paste(img, logo, (480 - logo.width) / 2, 34)
    save(img, "hearthmoor")

    dassie = "dassie-bay/game/assets"
    img = load(f"{dassie}/title/sky.png")
    paste(img, load(f"{dassie}/title/clouds.png"), 170, 120)
    for layer in ("sea", "land", "beach"):
        img.alpha_composite(load(f"{dassie}/title/{layer}.png"))
    paste(img, load(f"{dassie}/title/palm.png"), 150, 215)
    img = img.crop((144, 110, 624, 380))
    logo = atlas(f"{dassie}/atlas/ui", "logo")[0]
    paste(img, logo, (480 - logo.width) / 2, 50)
    save(img, "dassie-bay")

    img = load("tusk-and-tide/godot/assets/bg/title.png").crop((0, 6, 560, 321))
    paste(img, load("tusk-and-tide/godot/assets/ui/logo.png"), 14, 40)
    save(img, "tusk-and-tide")

    img = load("tumblefire/docs/screenshots/hot-crossing.jpg").crop((160, 130, 1040, 625)).filter(ImageFilter.GaussianBlur(5))
    img = ImageEnhance.Brightness(img).enhance(0.75).resize((960, 540), Image.LANCZOS)
    splash = load("tumblefire/godot/assets/brand/splash.png")
    splash = splash.crop((0, 40, 1280, 540)).resize((896, 350), Image.LANCZOS)
    paste(img, splash, 32, 80)
    img.convert("RGB").save(COVERS / "tumblefire.jpg", quality=86, optimize=True)


if __name__ == "__main__":
    if sys.argv[1:] == ["icon"]:
        icon()
    elif len(sys.argv) == 3 and sys.argv[1] == "covers":
        covers(Path(sys.argv[2]))
    else:
        sys.exit(__doc__)
