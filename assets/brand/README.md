# The OpenSecond mark

The mark is an eclipse: a solid disc on the left and, beside it, a crescent cut from a second disc of the same size. It
is drawn in one flat colour, white on dark grounds and near-black on light ones, with nothing else in it: no gradient,
no outline, no shadow.

## Geometry (locked 5:3:7)

Measured in parts, where one part is a fifth of a disc's diameter:

| Measure | Parts | Units (viewBox) |
| --- | --- | --- |
| Each disc's diameter | 5 | 70 (r = 35) |
| Overlap of the two discs (the lens between them) | 3 | 42 |
| Width of the whole mark | 7 | 98 |
| Distance between the two centres | 2 | 28 |
| Height of the whole mark | 5 | 70 |

The left disc is centred at x = −14 and the right one at x = +14. The crescent is the right disc minus a circle
concentric with the left disc, r = 44.82187: that circle passes exactly through the two points where the discs meet,
which leaves a gap 9.82 units wide between disc and crescent at the centre line. In SVG:

```svg
<circle cx="-14" r="35"/><path d="M14 -35A35 35 0 0 1 14 35A44.82187 44.82187 0 0 0 14 -35Z"/>
```

The canonical files use the viewBox `-54 -54 108 108`: the 98 × 70 mark with 5 units of margin on each side.

## Clear space and sizes

- Keep clear space of at least one part (14 units, a fifth of a disc) on every side of the mark or the lockup; the
  files' own 5-unit margin is less than that, so leave the rest around them.
- In the lockup the wordmark starts 22 units after the crescent (about 1.6 parts) and its capitals stand about 65
  units tall beside the 70-unit disc. Use the lockup files as they are rather than setting the wordmark again.
- The smallest size is 16 px wide for the mark alone; below 48 px, renders snap the disc to whole pixels (see
  `render.py`) so its edges and the gap stay crisp.
- Don't recolour (beyond the three colours below), stretch, rotate, outline or add effects to it, and don't change the
  ratios.

## Colour

| Token | Value | Use |
| --- | --- | --- |
| Ink | `#060606` | The mark and wordmark on light grounds. |
| Obsidian | `#0a0a0b` | The ground of every tile, app icon and dark page. |
| White | `#ffffff` | The mark and wordmark on dark grounds. |

## Files

| File | Use |
| --- | --- |
| `opensecond-mark.svg` | The mark in white, for dark grounds. |
| `opensecond-mark-on-light.svg` | The mark in ink, for light grounds. |
| `opensecond-lockup-on-dark.svg`, `opensecond-lockup-on-light.svg` | The mark beside the wordmark (as outlines). |
| `opensecond-avatar.png` | The white mark on obsidian, 1024 px: avatars and profile pictures. |
| `opensecond-orb.png` | The presence orb: an obsidian sphere holding the white mark, on transparency, 512 px. |
| `social-preview.png` | The repository's social preview, 1280 × 640: the lockup and one line. |
| `render.py` | Draws every raster export below from the geometry. |

## Exports

`render.py` (Python 3 and Pillow, run from the repository root: `python3 assets/brand/render.py`) writes, from the
geometry and nothing else, the same bytes every time:

- Desktop, `apps/desktop/build/`: `AppIcon-1024.png` and `icon.png` (the macOS squircle on Apple's 824-of-1024 grid),
  `AppIcon.ico` (16 to 256 px, each size drawn on its own), `face.png` (the tray on Windows and Linux) and
  `trayTemplate.png` with its `@2x` (the macOS menu bar's template image).
- Mobile, `apps/mobile/assets/`: `icon.png` (full bleed; iOS rounds it), `icon-dark.png` (on transparency for iOS's
  dark icons), `icon-tinted.png` (greyscale for tinted icons), the Android adaptive layers `adaptive-foreground.png`,
  `adaptive-background.png` and `adaptive-monochrome.png` (the mark inside the 66 dp safe zone), and
  `notification-icon.png` (a white silhouette).
- The Chrome extension, `apps/extension/icons/`: 16, 32, 48 and 128 px tiles, legible on light and dark toolbars.
- The Mac helper, `apps/hands/assets/AppIcon.icns`: PNG entries `icp4`, `icp5`, `ic07`–`ic14`.
- opensecond.ai, `site/`: `favicon.ico`, `apple-touch-icon.png`, `shared/brand/apple-touch-icon.png` and
  `shared/brand/orb.png`. The site's SVGs (`favicon.svg`, `shared/brand/mark.svg`, `mark-light.svg`, `lockup.svg`,
  `lockup-light.svg`, `orb.svg`) are the canonical files above or written from the same path.

`social-preview.png` and `site/og.png` set the lockup above a line of Instrument Sans (`site/shared/fonts/`) on
obsidian.

## The orb's tints

The assistant's own picture can still take the tint a person picks (Settings › Your ember › Look): Amber, Coral and
Blue beside the default, Ember (`TINTS` in `crates/opensecond-core/src/theme.rs`). Those tinted pictures are
`apps/desktop/build/face-<tint>.png` and `apps/mobile/assets/opensecond-face*.png`; the brand mark itself is never
tinted.
