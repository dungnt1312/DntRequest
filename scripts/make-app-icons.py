"""python scripts/make-app-icons.py: writes every size of the logo from crates/req-app/resources/logo-source.png (transparent).
  crates/req-app/assets/logo/*.png       header (24 px) and About (56 px), at about twice that size
  crates/req-app/resources/app-icon.ico  the icon of the exe, the window and the taskbar
Needs `pip install pillow`."""
import pathlib
from PIL import Image

APP = pathlib.Path(__file__).resolve().parents[1] / 'crates/req-app'
ICO_SIZES = (16, 24, 32, 48, 64, 256)
# Share of the picture left free on each side, so the tips are not cut when scaled.
MARGIN = 0.03


def halves(path):
    """The upper and the lower half of the mark, and the height of the gap between them as a share of the mark."""
    logo = Image.open(path).convert('RGBA')
    # Nearly invisible specks, around the mark and in its gap, are not part of it.
    logo.putalpha(logo.getchannel('A').point(lambda a: a if a > 32 else 0))
    mark = logo.crop(logo.getchannel('A').getbbox())
    middle = mark.height // 2
    upper, lower = mark.crop((0, 0, mark.width, middle)), mark.crop((0, middle, mark.width, mark.height))
    top, bottom = upper.getchannel('A').getbbox()[3], middle + lower.getchannel('A').getbbox()[1]
    return mark.crop((0, 0, mark.width, top)), mark.crop((0, bottom, mark.width, mark.height)), (bottom - top) / mark.height


def icon(source, px, grid=1):
    """The mark in the middle of a square of `px`. The gap and the edges beside it lie on whole pixels (of `grid`), else
    small sizes blur; the gap is an even number of them, so the mark is exactly centred."""
    upper, lower, gap_share = source
    cells = px // grid
    side = cells * (1 - 2 * MARGIN)
    gap = 2 * max(1, round(side * gap_share / 2))
    half = int((side - gap) / 2)
    side = 2 * half + gap
    start = (cells - side) // 2 * grid
    square = Image.new('RGBA', (px, px))
    for part, y in ((upper, 0), (lower, half + gap)):
        square.paste(part.resize((side * grid, half * grid), Image.Resampling.LANCZOS), (start, start + y * grid))
    return square


def main():
    source = halves(APP / 'resources/logo-source.png')
    (APP / 'assets/logo').mkdir(exist_ok=True)
    # Laid out for 24 px, so the header is sharp on a screen at 100% too.
    icon(source, 48, grid=2).save(APP / 'assets/logo/logo-48.png', optimize=True)
    icon(source, 128).save(APP / 'assets/logo/logo-128.png', optimize=True)
    largest, *others = [icon(source, px) for px in reversed(ICO_SIZES)]
    largest.save(APP / 'resources/app-icon.ico', sizes=[(px, px) for px in ICO_SIZES], append_images=others)


if __name__ == '__main__':
    main()
