"""Prepare opaque, cell-fitted PNGs for the explorer, outside the shared brand kit."""
from base64 import b64encode
from io import BytesIO

from PIL import Image, PngImagePlugin

from export import COLORS, OUT, ROOT

TUI = ROOT.parent / 'tui'
THEMES = {'midnight': 'dark', 'paper': 'light'}


def variants(icon, canvas):
    # Each line is ready for OSC 1337. The middle line is the square icon.
    # Pad equally on opposite sides, from twice as tall to twice as wide.
    info = PngImagePlugin.PngInfo()
    info.add(b'sRGB', b'\x00')
    for pad in range(-48, 49):
        x, y = max(0, pad), max(0, -pad)
        image = Image.new('RGB', (96 + 2*x, 96 + 2*y), canvas)
        image.paste(icon, (x, y), icon)
        buf = BytesIO()
        image.quantize(16).save(buf, 'PNG', pnginfo=info, optimize=True)
        yield b64encode(buf.getvalue()) + b'\n'


if __name__ == '__main__':
    TUI.mkdir(exist_ok=True)
    for theme, surface in THEMES.items():
        with Image.open(OUT / f'icons/sweep-broom-on-{surface}-96px.png') as icon:
            (TUI / f'broom-{theme}.b64').write_bytes(b''.join(variants(icon, COLORS[theme])))
