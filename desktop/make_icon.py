"""Generate the desktop icon set. Requires Pillow: pip install pillow."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent
SIZE = 1024


def build_icon() -> Image.Image:
    image = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))

    gradient = Image.new("RGB", (1, SIZE))
    top = (37, 99, 235)
    bottom = (30, 58, 138)
    for y in range(SIZE):
        ratio = y / (SIZE - 1)
        gradient.putpixel(
            (0, y),
            tuple(round(top[index] + (bottom[index] - top[index]) * ratio) for index in range(3)),
        )
    background = gradient.resize((SIZE, SIZE))
    mask = Image.new("L", (SIZE, SIZE), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, SIZE - 1, SIZE - 1], radius=224, fill=255)
    image.paste(background, (0, 0), mask)

    draw = ImageDraw.Draw(image)
    body = [190, 300, 834, 730]
    draw.rounded_rectangle(body, radius=56, fill=(255, 255, 255, 255))
    draw.polygon([(190, 320), (512, 555), (834, 320)], fill=(191, 219, 254, 255))
    outline = (30, 64, 175, 255)
    draw.rounded_rectangle(body, radius=56, outline=outline, width=18)
    draw.line([(200, 320), (512, 555), (824, 320)], fill=outline, width=18, joint="curve")
    draw.ellipse([694, 614, 802, 722], fill=(245, 158, 11, 255), outline=(255, 255, 255, 255), width=12)
    return image


def main() -> None:
    icon = build_icon()
    icon.save(ROOT / "icon.png")

    iconset = ROOT / "icon.iconset"
    if iconset.exists():
        shutil.rmtree(iconset)
    iconset.mkdir()
    for size in (16, 32, 128, 256, 512):
        icon.resize((size, size), Image.Resampling.LANCZOS).save(iconset / f"icon_{size}x{size}.png")
        icon.resize((size * 2, size * 2), Image.Resampling.LANCZOS).save(
            iconset / f"icon_{size}x{size}@2x.png"
        )
    if shutil.which("iconutil"):
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(ROOT / "icon.icns")], check=True)
        shutil.rmtree(iconset)

    icon.save(
        ROOT / "icon.ico",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    print("wrote icon.png, icon.icns, icon.ico")


if __name__ == "__main__":
    main()
