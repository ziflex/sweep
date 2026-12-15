"""Build the brand kit from the master and the optical-size drawings."""
import argparse
import colorsys
import json
import re
import struct
import sys
import xml.etree.ElementTree as ET
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from PIL import Image, ImageColor, ImageDraw, PngImagePlugin
from reportlab.pdfgen import canvas
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont

sys.dont_write_bytecode = True
from review import FONTS, proofs

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / 'exports'
SOURCE = ROOT / 'source'
MASTER = ET.parse(SOURCE / 'sweep.svg').getroot()
COLORS = dict(re.findall(r'\.(\w+) { fill: (#[0-9A-F]{6}) }', MASTER.find('{*}style').text))
PARTS = {node.get('id'): node for node in MASTER.iter() if 'id' in node.attrib}
SURFACES = ('on-dark', 'on-light')
SIZES = {'horizontal': (182, 86), 'stacked': (117, 132),
         'broom': (82, 86), 'lettering': (117, 42)}
ICONS = (16, 24, 32, 48, 64, 96, 128, 180, 192, 256, 512, 1024)
PIXELS = dict(zip('LGHAUIMJT', 'glint gold honey amber umber ice mint jade teal'.split()))
OUTPUTS = set()


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    OUTPUTS.add(path)


def save(image, path):
    info = PngImagePlugin.PngInfo()
    info.add(b'sRGB', b'\x00')
    buf = BytesIO()
    image.save(buf, format='PNG', pnginfo=info)
    write(path, buf.getvalue())


def paths(node, color=None, x=0, y=0):
    """Expand the local e instances. Keep the master's absolute, orthogonal commands."""
    color = node.get('class', color)
    if node.tag.endswith('use'):
        ref = node.attrib['{http://www.w3.org/1999/xlink}href']
        dx, dy = map(int, re.fullmatch(r'translate\((\d+) (\d+)\)', node.get('transform')).groups())
        yield from paths(PARTS[ref[1:]], color, x + dx, y + dy)
    elif node.tag.endswith('path'):
        yield color, x, y, ' '.join(node.get('d').split())
    else:
        for child in node:
            yield from paths(child, color, x, y)


def layers(form, treatment):
    """Place the same parts on all four canvases. Coordinates are native units."""
    ink = treatment in ('black', 'white')
    light = treatment == 'on-light'

    def place(part, x, y, paint=None):
        for swatch, dx, dy, d in paths(PARTS[part]):
            yield part, paint or swatch, x + dx, y + dy, d

    if form != 'lettering':
        x = 13 if form == 'stacked' else 0
        speck = treatment if ink else 'pine' if light else 'mint'
        yield from place('dust', x, 0, speck)
        yield from place('glints', x, 0, speck)
        yield from place('spark', {'horizontal': 0, 'stacked': -60, 'broom': -77}[form], -4 if form != 'horizontal' else 0, speck)
        if ink:
            yield from place('ink', x, 0, treatment)
        else:
            if light:
                for part, color in [('shaft', 'umber'), ('roots', 'root'), ('ferrule', 'teal')]:
                    for dx, dy in ((-1, 0), (1, 0), (0, -1), (0, 1)):
                        yield from place(part, x + dx, dy, color)
            for part in ('handle', 'bristles', 'band'):
                yield from place(part, x, 0)

    if form != 'broom':
        x, y = {'horizontal': (0, 0), 'lettering': (-65, -31), 'stacked': (-65, 59)}[form]
        if not ink:
            yield from place('depth', x, y, 'spruce' if light else 'teal')
            if light:
                for dx, dy in ((-1, 0), (1, 0), (0, -1), (0, 1)):
                    yield from place('faces', x + dx, y + dy, 'pine')
        yield from place('faces', x, y, treatment if ink else 'mint')


def svg(size, title, art):
    w, h = size
    root = ET.Element('svg', xmlns='http://www.w3.org/2000/svg', width=str(w), height=str(h),
                      viewBox=f'0 0 {w} {h}', **{'shape-rendering': 'crispEdges', 'fill-rule': 'evenodd'})
    ET.SubElement(root, 'title').text = title
    last = None
    for name, color, x, y, d in art:
        if name != last:
            group = ET.SubElement(root, 'g', id=name)
            last = name
        path = ET.SubElement(group, 'path', fill=COLORS[color], d=d)
        if x or y:
            path.set('transform', f'translate({x} {y})')
    ET.indent(root)
    return ET.tostring(root, encoding='utf-8') + b'\n'


def contours(d, dx, dy):
    """Only the integer M H V Z subset used in the master is supported."""
    assert re.fullmatch(r'(M\d+ \d+( [HV]\d+)+ Z ?)+', d), d
    for loop in d.split('Z')[:-1]:
        start, *steps = loop.strip().split(' ')
        x, y = int(start[1:]) + dx, int(steps.pop(0)) + dy
        points = [(x, y)]
        for step in steps:
            if step[0] == 'H':
                x = int(step[1:]) + dx
            else:
                y = int(step[1:]) + dy
            points.append((x, y))
        assert x == points[0][0] or y == points[0][1], loop
        yield points + [points[0]]


def raster(size, art):
    """Fill between pairs of vertical crossings at each pixel center (even-odd)."""
    im = Image.new('RGBA', size)
    draw = ImageDraw.Draw(im)
    for _, color, dx, dy, d in art:
        rows = {}
        for points in contours(d, dx, dy):
            for (x, y), (_, end) in zip(points, points[1:]):
                assert 0 <= x <= size[0] and 0 <= y <= size[1]
                for row in range(min(y, end), max(y, end)):
                    rows.setdefault(row, []).append(x)
        for y, edges in rows.items():
            edges.sort()
            for a, b in zip(edges[::2], edges[1::2], strict=True):
                if b > a:
                    draw.line((a, y, b - 1, y), fill=COLORS[color])
    return im


def print_marks():
    w, h = SIZES['horizontal']
    margin = 6
    buf = BytesIO()
    # A lazy initial font prevents ReportLab adding a Helvetica resource to a path-only PDF.
    pdfmetrics.registerFont(TTFont('Proof', str(FONTS / 'DejaVuSans.ttf')))
    pdf = canvas.Canvas(buf, pagesize=((w + 2*margin)*3, (h + 2*margin)*3),
                        invariant=True, pageCompression=True, initialFontName='Proof')
    pdf.setTitle('Sweep | midnight, light, black, reversed')
    pdf.setAuthor('Sweep')
    for treatment in (*SURFACES, 'black', 'white'):
        pdf.scale(3, 3)
        if treatment in ('on-dark', 'white'):
            if treatment == 'white':
                pdf.setFillColorCMYK(0, 0, 0, 1)
            else:
                pdf.setFillColor(COLORS['midnight'])
            pdf.rect(0, 0, w + 2*margin, h + 2*margin, fill=1, stroke=0)
        for _, color, dx, dy, d in layers('horizontal', treatment):
            if color in ('black', 'white'):
                pdf.setFillColorCMYK(0, 0, 0, int(color == 'black'))
            else:
                pdf.setFillColor(COLORS[color])
            path = pdf.beginPath()
            for points in contours(d, dx, dy):
                path.moveTo(margin + points[0][0], margin + h - points[0][1])
                for x, y in points[1:]:
                    path.lineTo(margin + x, margin + h - y)
                path.close()
            pdf.drawPath(path, fill=1, stroke=0, fillMode=0)
        pdf.showPage()
    pdf.save()
    assert buf.getvalue().startswith(b'%PDF-')
    write(OUT / 'print/sweep-horizontal-print.pdf', buf.getvalue())


def fit(image, size, scale, bg=None):
    w, h = size
    im = Image.new('RGB', size, COLORS[bg]) if bg else Image.new('RGBA', size)
    mark = image.resize((image.width * scale, image.height * scale), Image.Resampling.NEAREST)
    x, y = (w - mark.width)//2, (h - mark.height)//2
    assert x >= 0 and y >= 0
    im.paste(mark, (x, y), mark)
    return im


def icon(n, surface):
    if n >= 180:
        mark = raster(SIZES['broom'], layers('broom', surface))
        return fit(mark.crop((1, 1, 81, 85)), (n, n), n // 84)
    grid = {64: 32, 96: 48, 128: 32}.get(n, n)
    rows = (SOURCE / f'broom-{grid}.txt').read_text().splitlines()
    assert len(rows) == grid and all(len(row) == grid for row in rows)
    palette = PIXELS.copy()
    if surface == 'on-light':
        palette.update(L='gold', G='honey', H='amber', A='umber', U='root',
                       M='jade', J='pine', T='spruce', I='mint')
    mark = Image.new('RGBA', (grid, grid))
    for y, row in enumerate(rows):
        for x, letter in enumerate(row):
            if letter != '.':
                mark.putpixel((x, y), ImageColor.getrgb(COLORS[palette[letter]]))
    return fit(mark, (n, n), n // grid)


def icons():
    for surface in SURFACES:
        for n in ICONS:
            save(icon(n, surface), OUT / f'icons/sweep-broom-{surface}-{n}px.png')
    # Wrap the exact optical PNGs. Standard ICO encoders may resample the largest frame.
    header = struct.pack('<HHH', 0, 1, 3)
    data = b''
    for n in (16, 32, 48):
        frame = (OUT / f'icons/sweep-broom-on-light-{n}px.png').read_bytes()
        header += struct.pack('<BBBBHHII', n, n, 0, 0, 1, 32, len(frame), 54 + len(data))
        data += frame
    write(OUT / 'icons/favicon.ico', header + data)


def swatches():
    palette = {}
    for name, value in COLORS.items():
        rgb = ImageColor.getrgb(value)
        h, l, s = colorsys.rgb_to_hls(*(v / 255 for v in rgb))
        palette[name] = dict(hex=value, rgb=rgb, hsl=[round(h*360), round(s*100), round(l*100)])
    write(OUT / 'sweep-srgb.json', (json.dumps(dict(space='sRGB', colors=palette), indent=2)+'\n').encode())


def archive(target):
    files = {p.relative_to(ROOT).as_posix(): p.read_bytes() for p in OUTPUTS}
    files['README.md'] = (ROOT / 'README.md').read_bytes()
    files['LICENSE'] = (ROOT.parents[1] / 'LICENSE').read_bytes()
    files['INDEX.txt'] = ''.join(f'{sha256(files[k]).hexdigest()}  {k}\n' for k in sorted(files)).encode()
    with ZipFile(target, 'w') as z:
        for name in sorted(files):
            entry = ZipInfo(name)
            entry.external_attr = 0o100644 << 16
            z.writestr(entry, files[name], compress_type=ZIP_DEFLATED)
    with ZipFile(target) as z:
        assert set(z.namelist()) == set(files) and all(z.read(k) == v for k, v in files.items())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('archive', nargs='?', type=Path, help='optional production ZIP path')
    args = parser.parse_args()
    if args.archive and args.archive.suffix.lower() != '.zip':
        parser.error('use a .zip file for the handoff archive')

    for form, size in SIZES.items():
        for treatment in (*SURFACES, 'black', 'white'):
            art = list(layers(form, treatment))
            base = OUT / form / f'sweep-{form}-{treatment}'
            write(base.with_suffix('.svg'), svg(size, f'Sweep {form} · {treatment.replace("-", " ")}', art))
            if treatment in SURFACES:
                image = raster(size, art)
                for k in ((1, 2, 4) if form == 'horizontal' else (1, 2)):
                    save(fit(image, (size[0]*k, size[1]*k), k), Path(f'{base}-{k}x.png'))
    icons()
    for kind, form, w, h, k in [('avatar', 'broom', 1024, 1024, 8),
                                ('touch', 'broom', 180, 180, 2),
                                ('social', 'horizontal', 1280, 640, 6)]:
        mark = raster(SIZES[form], layers(form, 'on-dark'))
        save(fit(mark, (w, h), k, 'midnight'), OUT / f'sharing/sweep-{kind}-midnight-{w}x{h}.png')
    print_marks()
    swatches()
    mono = {t: raster(SIZES['horizontal'], layers('horizontal', t)) for t in ('white', 'black')}
    proofs(OUT, ROOT / 'review', COLORS, mono, save)
    if args.archive:
        archive(args.archive)
    print(f'Wrote {len(OUTPUTS)} brand files.')


if __name__ == '__main__':
    main()
