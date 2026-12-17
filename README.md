# Sweep website

This branch contains the static site for [Sweep](https://github.com/ziflex/sweep).
Open site pull requests against `website`. It has an independent history.
The product, documentation and original brand exports live on
[`main`](https://github.com/ziflex/sweep/tree/main).

## Preview the website branch

GitHub Pages can serve the root of `website` at `/sweep/` directly.
Keep both HTML documents, the first six explorer rows, the stylesheets,
scripts, images and licensed fonts usable without a build step. A branch
publication does not run `npm run build`.

Use Node.js 24.2 or newer, or Node.js 22.18+ on the 22.x line, with npm.
From a fresh checkout, run `npm run preview:source` and open
[the local page](http://127.0.0.1:3000/sweep/). This serves the site files
directly, without installing packages or reading `dist/`. Stop with Ctrl+C.

## Build and test

The optional build copies the runtime files into `dist/` for other static
hosts. It works from a single-branch checkout without Rust or product sources.

```sh
npm ci
npm run build
npm test
npm run preview
```

The browser tests use Playwright Chromium. If it is missing, run
`npx playwright install chromium` after `npm ci`. The tests also detect
`/usr/bin/chromium`, or you can set `CHROMIUM_PATH` to your Chromium executable.

Open [the local preview](http://127.0.0.1:3000/sweep/). Rebuild after editing.
Stop the preview with Ctrl+C. Set `PORT` to change the port. Both the build and
the local server use `/sweep/` by default. Use the same `BASE_PATH` for both
commands, with leading and trailing slashes. For example, to serve at the root
run the following from this directory.

```sh
BASE_PATH=/ npm run build
BASE_PATH=/ npm run preview
```

Only `dist/` is needed to serve the site. Use `404.html` for missing paths,
including nested ones. These commands make no hosting changes.

## How it works

- Edit `index.html` and `404.html` directly. The homepage uses relative URLs.
  The 404 uses absolute paths so its assets and home link work at any depth.
  The build rewrites those paths when you select a different base.
- `sample.js` supplies the simulated scan to the interactive explorer.
  A regression test compares the static HTML with the rows after Reset.
  Directory totals come from children. A marked subtree contributes once,
  even if it has other marks inside it. The unreadable directory has unknown
  size and makes its ancestors lower bounds.
- `explorer.js` handles keys inside the demo and the equivalent buttons.
  Select a row, then open it with Enter or a second tap. The demo only uses
  this fixture. It cannot scan, upload or remove files.
- A small script before the stylesheet reads the saved theme. CSS requests
  only the matching city. `site.js` handles theme selection and copying commands.
  The only stored preference is `sweep.theme`. All runtime resources are local.

## Verification

`npm test` runs the Node tests and serves the branch root at `/sweep/` on
loopback port 4173. Playwright also checks disposable builds at `/` and
`/sweep/` on ports 4174 and 4175. It checks fonts, styles, navigation,
missing pages, disabled JavaScript, theme loading, copy feedback, keyboard,
pointer and touch input, layout, focus, reduced motion and axe WCAG checks.

For a visual pass compare both themes at 1536 × 1024 with the approved designs.
Also inspect full pages at 390 × 844, a 320 px phone, a tablet, a wide display
and 200% browser zoom. Keep review images and source mockups outside the repo.
In the sample, mark `target/` and `node_modules/`, then mark `target/debug/`.
The total should stay at 12.6 GB. Check the lower bound on `.cache/`, open
`private/` for the reason, then reset.

## Product and brand sources

The copy and [brand guide](https://github.com/ziflex/sweep/blob/main/assets/brand/README.md)
were checked at `edd8180ac1b1148f01b3b7b0c3a29ee93d35e05c`.
For a refresh, review the new product README and the CLI, TUI, classification,
accounting and execution guides. Check the new brand guide before replacing
the files. In a separate read-only product checkout at the reviewed commit,
set `SITE` to the absolute path of this site checkout and run the following.

```sh
git rev-parse HEAD
cp LICENSE "$SITE/"
for surface in dark light
do
  cp "assets/brand/exports/horizontal/sweep-horizontal-on-$surface-1x.png" "$SITE/assets/brand/"
  for size in 16 48 96
  do
    cp "assets/brand/exports/icons/sweep-broom-on-$surface-${size}px.png" "$SITE/assets/brand/"
  done
done
```

Record the reviewed SHA here and rerun the site checks. The MIT notice is
in [LICENSE](LICENSE). The header uses the native 182 × 86 wordmark, switching
to the 48 px broom on narrow screens. The footer uses 48 px, the favicon
uses 16 px and the 404 illustration uses 96 px.

## Artwork and type

The two city strips come from the approved Sweep WEB.1 artwork. Each is the
bottom 1536 × 384 pixels of its 1536 × 1024 source, starting at y = 640.
This region contains only the illustration. ImageMagick strips metadata
and encodes lossless WebP. With `ART` set to the private reference directory,
regenerate from the site root and check for zero differing pixels.

```sh
for theme in Midnight Paper
do
  input="$ART/Sweep-$theme.png"
  output="assets/city/$(printf '%s' "$theme" | tr '[:upper:]' '[:lower:]').webp"
  magick "$input" -crop 1536x384+0+640 +repage -strip \
    -define webp:lossless=true -define webp:method=6 "$output"
  magick compare -metric AE "${input}[1536x384+0+640]" "$output" null:
done
```

On phones, two views of the same strip keep both the apartment and cat in
frame. The glint respects reduced motion. The sun and moon are local pixel
drawings.

The Latin variable fonts in `fonts/` come from `@fontsource-variable/montserrat`,
`@fontsource-variable/figtree` and `@fontsource-variable/noto-sans-mono`,
all at version 5.3.1. Each is licensed under SIL Open Font License 1.1.
To refresh a font, copy the package's `files/<name>-latin-wght-normal.woff2`
and `LICENSE` to `fonts/<name>.woff2` and `fonts/<name>-LICENSE.txt`.
Record the version here and check the branch preview again.
