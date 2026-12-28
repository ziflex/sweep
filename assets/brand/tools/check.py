"""Check the local kit without requiring a browser or writing files."""
import json
import re
import sys
import xml.etree.ElementTree as ET
from base64 import b64decode
from io import BytesIO

from PIL import Image, ImageChops, ImageColor, ImageDraw

sys.dont_write_bytecode = True
from export import COLORS, ICONS, OUT, ROOT, SIZES, SURFACES, icon, layers, raster
from inline_broom import THEMES, TUI

palette = {ImageColor.getrgb(color) for color in COLORS.values()}
guide = (ROOT / 'README.md').read_text()
swatches = json.loads((OUT / 'sweep-srgb.json').read_text())
assert {k: v['hex'] for k, v in swatches['colors'].items()} == COLORS
for name, color in COLORS.items():
    assert f'| {name} | `{color}` |' in guide
for link in re.findall(r'\]\(([^)]+)\)', guide):
    assert (ROOT / link).is_file(), link
for link in re.findall(r'src(?:set)?="([^"]+)"', guide):
    assert (ROOT.parents[1] / link).is_file(), link


def check_png(file, expected):
    with Image.open(file) as im:
        assert im.mode == 'RGBA' and im.size == expected.size, file
        assert im.tobytes() == expected.tobytes(), file
        assert set(im.getchannel('A').get_flattened_data()) == {0, 255}, file
        x, y, right, bottom = im.getbbox()
        assert x > 0 and y > 0 and right < im.width and bottom < im.height, file


for form, size in SIZES.items():
    for treatment in (*SURFACES, 'black', 'white'):
        base = OUT / form / f'sweep-{form}-{treatment}'
        svg = ET.parse(base.with_suffix('.svg')).getroot()
        assert (int(svg.get('width')), int(svg.get('height'))) == size
        assert svg.get('viewBox') == f'0 0 {size[0]} {size[1]}'
        assert svg.get('shape-rendering') == 'crispEdges' and svg.findtext('{*}title')
        for node in svg.iter():
            assert node.tag.split('}')[-1] in ('svg', 'title', 'g', 'path')
            if node.tag.endswith('path'):
                assert node.get('fill') in COLORS.values()
                assert re.fullmatch(r'[MHVZ0-9 ]+', node.get('d'))
                assert re.fullmatch(r'translate\(-?\d+ -?\d+\)', node.get('transform', 'translate(0 0)'))
                if treatment not in SURFACES:
                    assert node.get('fill') == COLORS[treatment]
        native = raster(size, layers(form, treatment))
        if form == 'lettering':
            assert native.crop((51, 3, 69, 29)).tobytes() == native.crop((71, 3, 89, 29)).tobytes()
            for x in (59, 79, 101):
                assert native.getpixel((x, 11))[3] == 0
            assert native.getpixel((94, 34))[3] == 255
        if treatment in SURFACES:
            for k in ((1, 2, 4) if form == 'horizontal' else (1, 2)):
                expected = native.resize((size[0]*k, size[1]*k), Image.Resampling.NEAREST)
                check_png(f'{base}-{k}x.png', expected)

def silhouette(mark):
    # All four optical grids should read as one connected broom, without loose dust.
    alpha = mark.getchannel('A')
    rest = alpha.copy()
    ImageDraw.floodfill(rest, (mark.width // 2, mark.height // 2), 0)
    assert rest.getbbox() is None, mark.size
    return alpha.resize((96, 96), Image.Resampling.NEAREST)


for surface in SURFACES:
    for n in ICONS:
        check_png(OUT / f'icons/sweep-broom-{surface}-{n}px.png', icon(n, surface))

    # At a common integer scale, allow more rounding in the two smallest grids.
    anchor = silhouette(icon(32, surface))
    for n, minimum in ((16, 0.80), (24, 0.80), (48, 0.90)):
        candidate = silhouette(icon(n, surface))
        intersection = ImageChops.darker(anchor, candidate).histogram()[255]
        union = ImageChops.lighter(anchor, candidate).histogram()[255]
        assert intersection / union >= minimum, (surface, n, 'check silhouette against 32 px')

# Compare the full decoded canvas, including the gaps in the broom and all
# extra rows or columns, against the explorer's actual palette.
palettes = (ROOT.parents[1] / 'src/tui/views/theme.rs').read_text()
for theme, surface in THEMES.items():
    rgb = re.search(rf'const {theme.upper()}: Palette = Palette \{{\s*canvas: Rgb\(([^)]+)\)', palettes)
    assert rgb, f'missing {theme} canvas'
    canvas = tuple(map(int, rgb[1].split(',')))
    assert canvas == ImageColor.getrgb(COLORS[theme]), f'{theme} canvas differs from brand color'
    source = icon(96, f'on-{surface}')
    lines = (TUI / f'broom-{theme}.b64').read_bytes().splitlines()
    for pad, line in zip(range(-48, 49), lines, strict=True):
        size = (96 + 2*max(pad, 0), 96 + 2*max(-pad, 0))
        expected = Image.new('RGBA', size, canvas)
        expected.alpha_composite(source, ((size[0]-96)//2, (size[1]-96)//2))
        with Image.open(BytesIO(b64decode(line, validate=True))) as actual:
            assert actual.format == 'PNG' and actual.size == size and actual.info['srgb'] == 0
            assert actual.convert('RGBA').tobytes() == expected.tobytes(), (theme, pad)

with Image.open(OUT / 'icons/favicon.ico') as ico:
    assert ico.ico.sizes() == {(16, 16), (32, 32), (48, 48)}
    for size in ico.ico.sizes():
        assert ico.ico.getimage(size).tobytes() == icon(size[0], 'on-light').tobytes()

for name, w, h in [('avatar', 1024, 1024), ('touch', 180, 180), ('social', 1280, 640)]:
    with Image.open(OUT / f'sharing/sweep-{name}-midnight-{w}x{h}.png') as im:
        assert im.mode == 'RGB' and im.size == (w, h)
        if name == 'avatar':
            field = ImageColor.getrgb(COLORS['midnight'])
            for y in range(h):
                for x in range(w):
                    if (x-512)**2 + (y-512)**2 > 480**2:
                        assert im.getpixel((x, y)) == field

for file in OUT.rglob('*.png'):
    with Image.open(file) as im:
        assert im.info['srgb'] == 0
        for _, pixel in im.getcolors(256):
            assert pixel[3:] == (0,) or pixel[:3] in palette, file

pdf = (OUT / 'print/sweep-horizontal-print.pdf').read_bytes()
assert pdf.startswith(b'%PDF-') and pdf.rstrip().endswith(b'%%EOF')
assert pdf.count(b'/Type /Page\n') == 4 and b'/Subtype /Image' not in pdf
assert len(list(OUT.rglob('*.svg'))) == 16
assert len(list(OUT.rglob('*.png'))) == 45
print('OK · marks, glyphs, icons, sharing, palette, PDF structure and guide links')
