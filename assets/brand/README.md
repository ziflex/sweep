# Sweep · pixel identity

![Sweep in mint and gold on midnight and warm paper, followed by alternates, one-ink marks, small icons, glyph details, a circular crop and a narrow README](review/contact-sheet.png)

## Pick a file

**On-dark** means transparent art for a dark surface. Midnight is the flagship. On white or warm stock use **on-light** for a pine edge, darker depth and brown edging around the gold. Use a solid variant when the process allows only one ink.

| Form | Minimum screen size at 1× | Dark surface | Light surface | Single ink |
|---|---:|---|---|---|
| Horizontal · README, banner | 182 × 86 | [SVG](exports/horizontal/sweep-horizontal-on-dark.svg) | [SVG](exports/horizontal/sweep-horizontal-on-light.svg) | [Black](exports/horizontal/sweep-horizontal-black.svg) · [White](exports/horizontal/sweep-horizontal-white.svg) |
| Stacked · narrow cover | 117 × 132 | [SVG](exports/stacked/sweep-stacked-on-dark.svg) | [SVG](exports/stacked/sweep-stacked-on-light.svg) | [Black](exports/stacked/sweep-stacked-black.svg) · [White](exports/stacked/sweep-stacked-white.svg) |
| Broom · standalone symbol | 82 × 86 | [SVG](exports/broom/sweep-broom-on-dark.svg) | [SVG](exports/broom/sweep-broom-on-light.svg) | [Black](exports/broom/sweep-broom-black.svg) · [White](exports/broom/sweep-broom-white.svg) |
| Lettering · named navigation | 117 × 42 | [SVG](exports/lettering/sweep-lettering-on-dark.svg) | [SVG](exports/lettering/sweep-lettering-on-light.svg) | [Black](exports/lettering/sweep-lettering-black.svg) · [White](exports/lettering/sweep-lettering-white.svg) |

The neighboring color PNGs use the same filenames with `-1x.png` or `-2x.png`. Horizontal also comes at 4× (728 × 344). Use integer multiples at whole-pixel positions. For raster resizing, choose nearest neighbor.

- **Browser tab** · [favicon.ico](exports/icons/favicon.ico) uses independent 16, 32 and 48 px frames with the stronger light-surface colors. For theme-aware sites use [dark](exports/icons/sweep-broom-on-dark-16px.png) and [light](exports/icons/sweep-broom-on-light-16px.png) PNGs.
- **Project profile** · [1024 px avatar](exports/sharing/sweep-avatar-midnight-1024x1024.png) keeps the dust and handle inside a circular crop. Center it and leave the margins intact.
- **Home screen and sharing** · [180 px opaque touch icon](exports/sharing/sweep-touch-midnight-180x180.png) and [1280 × 640 social card](exports/sharing/sweep-social-midnight-1280x640.png) include their midnight fields.
- **Sticker** · [Four-page vector PDF](exports/print/sweep-horizontal-print.pdf) with clear space. See print notes below.

## README

Use **364 × 172** at 2× in a normal column. Choose 182 × 86 in a narrow column such as the 320 px example above. Copy this into a repository-root README. The light PNG doubles as the fallback.

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/exports/horizontal/sweep-horizontal-on-dark-2x.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/brand/exports/horizontal/sweep-horizontal-on-light-2x.png">
  <img src="assets/brand/exports/horizontal/sweep-horizontal-on-light-2x.png" width="364" height="172" alt="Sweep">
</picture>
```

Use “Sweep” for the logo, “Sweep home” for a link to the homepage and empty alt text for decoration beside an accessible name. Set the project name as **Sweep** in prose using the host UI’s typeface. The lowercase outlines belong together. Never retype them or extend them into a font.

## Space and small sizes

![One stem of breathing room, followed by examples of stretching, low contrast and an unreadably small full logo](review/spacing-and-misuse.png)

Leave at least **one p stem** outside the canvas on each side, 6 native units or 12 px at 2×. The gold square shows this distance. Align to the canvas center, including the dust. Keep the original bristle-to-descender alignment. The stacked drawing centers the broom’s visual weight above the word with a separate gap. Fixed square files already include their own padding.

![Brooms at 16, 24, 32 and 48 actual pixels, then all four enlarged to 96 pixels, on midnight and white](review/small-sizes.png)

If the full form cannot fit at 1×, switch to a square broom. Minimum **16 × 16**. The 16, 24, 32 and 48 px drawings share a handle angle, band position and four sweeping tips. At 32 and 48 px the silhouette fills the same proportion of the square, with 2 and 3 px margins respectively. The 16 and 24 px grids simplify the shading. Icons through 128 px omit dust and glints. The full illustration returns at 180 px. Use the exact files in `exports/icons/` at 16, 24, 32, 48, 64, 96, 128, 180, 192, 256, 512 or 1024 px. Both surface sets have transparent corners.

## Color and print

[Named sRGB swatches](exports/sweep-srgb.json) · RGB channels are 0–255. HSL is rounded to degrees and percentages.

| Swatch | HEX | RGB | HSL | Role or approved pairing |
|---|---|---|---|---|
| midnight | `#0B0928` | 11, 9, 40 | 244°, 63%, 10% | Flagship field · on-dark or white |
| github | `#0D1117` | 13, 17, 23 | 216°, 28%, 7% | GitHub dark · on-dark or white |
| paper | `#FFF9EF` | 255, 249, 239 | 37°, 100%, 97% | Warm paper · on-light or black |
| white | `#FFFFFF` | 255, 255, 255 | 0°, 0%, 100% | White stock · on-light or black. Reverse ink on dark |
| black | `#000000` | 0, 0, 0 | 0°, 0%, 0% | Solid ink on white or paper |
| mint | `#87FCB2` | 135, 252, 178 | 142°, 95%, 76% | Letter faces, dark-surface dust and glints |
| teal | `#01584F` | 1, 88, 79 | 174°, 98%, 17% | Flagship depth and band seam. White can reverse on teal |
| ice | `#DBFFE1` | 219, 255, 225 | 130°, 100%, 93% | Metal reflection |
| jade | `#31D99A` | 49, 217, 154 | 158°, 69%, 52% | Ferrule and small light-surface band |
| patina | `#048477` | 4, 132, 119 | 174°, 94%, 27% | Metal shade |
| pine | `#006B56` | 0, 107, 86 | 168°, 100%, 21% | Light-surface outline and particles |
| spruce | `#003D3A` | 0, 61, 58 | 177°, 100%, 12% | Light-surface depth |
| glint | `#FFF2A0` | 255, 242, 160 | 52°, 100%, 81% | Straw and handle highlights |
| gold | `#FDD418` | 253, 212, 24 | 49°, 98%, 54% | Sunlit gold |
| honey | `#FFAA08` | 255, 170, 8 | 39°, 100%, 52% | Mid gold and small light-surface face |
| amber | `#D87400` | 216, 116, 0 | 32°, 100%, 42% | Amber shade |
| umber | `#A24E00` | 162, 78, 0 | 29°, 100%, 32% | Dark straw and light-surface edge |
| root | `#552710` | 85, 39, 16 | 20°, 68%, 20% | Deep bristle separation |

The PDF pages are (1) flagship on midnight, (2) color for light stock, (3) solid process black and (4) reversed paper knockout in a black field. Pages 3–4 use K only. For white ink on colored stock, supply the white SVG as the printer’s spot plate. Keep cuts outside the clear space. Check the smallest gap at finished size with the printer.

Treat color pages as sRGB. Ask the printer to convert to the press and stock profile, e.g. **PSO Coated v3 (FOGRA51)** for compatible coated stock. Bright mint may lose saturation and gold may dull. Color conversions and physical stock are unproofed. Request a hard proof or discuss a spot mint before ordering.

## Source and regeneration

Hand-drawn from the supplied Sweep concept B, upper right. A working unit is about four reference pixels. The redraw regularizes steps, consolidates near-duplicate colors and preserves the angle and scale. Both e faces share one six-unit square counter drawing. The two glints, square dust and short stepped depth are part of the color mark. One-ink art trades depth for open gaps through the collar and between tufts.

In `ziflex/sweep` under `assets/brand/source/`, edit `sweep.svg` at native scale. Its style block owns the named colors. Edit the first e and its depth once. The second instances use local references. The hidden ink group supplies the solid broom. Keep the named groups, solid classes and absolute integer M, H, V, Z commands (one command per coordinate step). Avoid editor optimizations that rename groups or convert steps to curves.

The four `broom-<size>.txt` masters use one character per pixel. A dot is transparent. L/G/H/A/U are glint, gold, honey, amber and umber. I/M/J/T are ice, mint, jade and teal. The exporter remaps these on light surfaces. Check the four silhouettes at 96 px side by side after editing. The 64 and 128 px icons use the 32 px drawing. The 96 px icon uses the 48 px drawing.

From the repository root, use Python 3.12.14 with Pillow 13.0.0, ReportLab 4.4.9 and DejaVu Sans + Sans Mono 2.37 (regular and bold). Set `DEJAVU_DIR` if the fonts are outside `/usr/share/fonts/truetype/dejavu`.

```sh
python3 assets/brand/tools/export.py
```

Append an output path outside the checkout for a deterministic production ZIP with the guide, proofs, license and SHA-256 index. Run `python3 assets/brand/tools/check.py` for local checks. Compare source diffs and the regenerated contact sheet together. Keep the original sheet and comparison outside the repository.

The lettering and illustrations are custom. No third-party logo or font is embedded in the marks. DejaVu is used for raster proof captions only under the Bitstream Vera / DejaVu terms. The repository’s MIT notice remains intact. The owner retains decisions about trademark use and any separate artwork licensing.
