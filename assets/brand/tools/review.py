"""Proof layouts use only the exported marks. Captions are separate from the art."""
import os
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

FONTS = Path(os.environ.get('DEJAVU_DIR', '/usr/share/fonts/truetype/dejavu'))


def label(im, xy, text, color, size=20, bold=False, mono=False):
    name = 'DejaVuSans' + ('Mono' if mono else '') + ('-Bold' if bold else '')
    font = ImageFont.truetype(str(FONTS / (name+'.ttf')), size)
    ImageDraw.Draw(im).text(xy, text, color, font=font, anchor='lt')


def put(im, mark, center, scale=1):
    if scale != 1:
        mark = mark.resize((mark.width*scale, mark.height*scale), Image.Resampling.NEAREST)
    x, y = center
    im.paste(mark, (x - mark.width//2, y - mark.height//2), mark if mark.mode == 'RGBA' else None)


def proofs(out, review, c, mono, save):
    night, paper, mint, gold, pine = (c[k] for k in ('midnight', 'paper', 'mint', 'gold', 'pine'))

    def png(form, treatment='on-dark', scale=1):
        return Image.open(out / form / f'sweep-{form}-{treatment}-{scale}x.png')

    def icon(n, surface):
        return Image.open(out / f'icons/sweep-broom-{surface}-{n}px.png')

    small = Image.new('RGB', (800, 320), night)
    small.paste(c['white'], (0, 160, 800, 320))
    for i, surface in enumerate(('on-dark', 'on-light')):
        y = i*160
        ink = pine if i else mint
        for j, n in enumerate((16, 24, 32, 48)):
            put(small, icon(n, surface), (64+j*96, y+64))
            label(small, (51+j*96, y+112), str(n), ink, 17, mono=True)
        for j, n in enumerate((16, 24, 32, 48)):
            put(small, icon(n, surface), (435+j*100, y+80), 96//n)
    save(small, review / 'small-sizes.png')

    sheet = Image.new('RGB', (1600, 2000), night)
    sheet.paste(paper, (800, 128, 1600, 1080))
    sheet.paste(c['white'], (0, 580, 800, 1080))
    sheet.paste(c['teal'], (800, 580, 1600, 1080))
    label(sheet, (44, 43), 'Sweep', mint, 46, True)
    label(sheet, (255, 61), 'PIXEL IDENTITY     /     CONTACT SHEET', c['ice'], 21, mono=True)
    label(sheet, (1394, 61), 'BRAND.1', gold, 22, True, True)
    for i, (surface, text) in enumerate([('on-dark', 'MIDNIGHT'), ('on-light', 'WARM PAPER')]):
        x = i*800
        label(sheet, (x+44, 162), f'0{i+1}    {text}    /    4×', pine if i else mint, 20, True, True)
        put(sheet, png('horizontal', surface, 4), (x+400, 374))
    label(sheet, (44, 624), '03    ALTERNATES    /    2×', pine, 20, True, True)
    put(sheet, png('stacked', 'on-light', 2), (198, 844))
    put(sheet, png('broom', 'on-light', 2), (558, 790))
    put(sheet, png('lettering', 'on-light', 2), (558, 960))
    label(sheet, (844, 624), '04    SINGLE INK    /    2×', mint, 20, True, True)
    # Actual solid SVG renders are passed in via a transient in-memory raster.
    put(sheet, mono['white'], (1200, 772), 2)
    sheet.paste(c['white'], (800, 882, 1600, 1080))
    put(sheet, mono['black'], (1200, 979), 2)
    label(sheet, (44, 1132), '05    ICONS    /    1× THEN ENLARGED', mint, 20, True, True)
    label(sheet, (844, 1132), '06    COUNTERS + DESCENDER    /    8×', mint, 20, True, True)
    sheet.paste(small, (0, 1190))
    put(sheet, png('lettering').crop((51, 0, 117, 42)), (1200, 1350), 8)
    sheet.paste(paper, (0, 1546, 1600, 2000))
    label(sheet, (44, 1590), '07    CIRCLE CROP', pine, 20, True, True)
    avatar = Image.open(out / 'sharing/sweep-avatar-midnight-1024x1024.png')
    avatar = avatar.resize((256, 256), Image.Resampling.NEAREST)
    mask = Image.new('L', avatar.size)
    ImageDraw.Draw(mask).ellipse((0, 0, 255, 255), fill=255)
    sheet.paste(avatar, (102, 1670), mask)
    label(sheet, (506, 1590), '08    README    /    320 PX', pine, 20, True, True)
    box = Image.new('RGB', (320, 270), c['github'])
    label(box, (16, 16), 'README.md', c['white'], 14, True)
    ImageDraw.Draw(box).line((0, 44, 319, 44), fill='#3D444D')
    put(box, png('horizontal'), (160, 112))
    label(box, (16, 174), 'A storage analyzer for developer', c['white'], 15)
    label(box, (16, 196), 'machines.', c['white'], 15)
    label(box, (16, 232), 'Install', c['white'], 20, True)
    sheet.paste(box, (510, 1664))
    label(sheet, (954, 1590), '09    FLAGSHIP PALETTE', pine, 20, True, True)
    for i, name in enumerate(('midnight', 'mint', 'teal', 'gold', 'amber', 'umber')):
        x, y = 954+(i%3)*200, 1670+(i//3)*146
        sheet.paste(c[name], (x, y, x+174, y+82))
        label(sheet, (x, y+96), c[name], night, 20, mono=True)
    save(sheet, review / 'contact-sheet.png')

    guide = Image.new('RGB', (1200, 288), paper)
    guide.paste(night, (0, 0, 480, 288))
    label(guide, (24, 24), 'CLEAR SPACE   /   1 STROKE', mint, 17, True, True)
    draw = ImageDraw.Draw(guide)
    draw.rectangle((46, 77, 433, 272), outline=c['patina'], width=1)
    draw.rectangle((58, 89, 421, 260), outline=c['teal'], width=1)
    draw.rectangle((46, 77, 57, 88), fill=gold)
    put(guide, png('horizontal', scale=2), (240, 175))
    label(guide, (512, 24), 'AVOID', c['umber'], 17, True, True)
    put(guide, png('horizontal').resize((230, 66), Image.Resampling.NEAREST), (640, 146))
    put(guide, png('broom'), (902, 146))
    put(guide, png('horizontal').resize((32, 15), Image.Resampling.NEAREST), (1100, 146))
    for x, text in [(546, 'Unequal scaling'), (813, 'Wrong surface'), (1018, 'Tiny lockup')]:
        label(guide, (x, 226), text, night, 18, True)
    save(guide, review / 'spacing-and-misuse.png')
