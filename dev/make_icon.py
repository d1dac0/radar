"""Draws Radar's app icon and writes it in the formats each system wants.

Usage: python dev/make_icon.py     (needs Pillow)
Writes assets/app/radar.png, radar.ico and radar.icns.
"""

from pathlib import Path

from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent.parent / "assets" / "app"
SIZE = 1024
SCALE = 4  # Draw larger, then shrink, for smooth edges.

TOP = (36, 24, 56)
BOTTOM = (22, 12, 30)
RING = (157, 143, 255)
DOT = (53, 214, 164)


def draw() -> Image.Image:
    side = SIZE * SCALE
    # Background: a rounded square with a soft top-to-bottom gradient.
    gradient = Image.new("RGB", (1, side))
    for y in range(side):
        t = y / (side - 1)
        gradient.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(TOP, BOTTOM)))
    background = gradient.resize((side, side))
    mask = Image.new("L", (side, side), 0)
    margin = side * 0.06
    ImageDraw.Draw(mask).rounded_rectangle(
        (margin, margin, side - margin, side - margin), radius=side * 0.2, fill=255
    )
    icon = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    icon.paste(background, (0, 0), mask)

    # The mark from the app: two rings and a dot, as in the sidebar logo.
    layer = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    pen = ImageDraw.Draw(layer)
    centre = side / 2

    def ring(radius: float, width: float, alpha: int) -> None:
        r = side * radius
        pen.ellipse(
            (centre - r, centre - r, centre + r, centre + r),
            outline=RING + (alpha,),
            width=round(side * width),
        )

    ring(0.31, 0.022, 150)
    ring(0.19, 0.026, 235)
    r = side * 0.075
    pen.ellipse((centre - r, centre - r, centre + r, centre + r), fill=DOT + (255,))
    icon = Image.alpha_composite(icon, layer)
    return icon.resize((SIZE, SIZE), Image.LANCZOS)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    icon = draw()
    icon.resize((512, 512), Image.LANCZOS).save(OUT / "radar.png")
    icon.save(OUT / "radar.ico", sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
    icon.save(OUT / "radar.icns")
    print("Wrote", ", ".join(p.name for p in sorted(OUT.glob("radar.*"))))


if __name__ == "__main__":
    main()
