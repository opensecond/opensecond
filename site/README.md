# site

The public website's hand-written pages, served at [opensecond.ai](https://opensecond.ai): the marketing pages (home, features,
security, pricing, download), the apps page, the privacy/terms/trademarks pages, the pairing page, the OAuth callback handoff, and the 404 page. The docs
(`/docs/`, from `docs/`) are built around these pages by `website/`, which publishes this folder beside them; see
[website/README.md](../website/README.md). The research is its own site, [opensecond.github.io](https://opensecond.github.io/):
`/research/` redirects there (`_redirects`).

It's hand-written HTML and CSS with a few small ES modules, no build step and no third-party scripts: fonts,
images, scripts and release metadata all load from this site, and nothing tracks visitors.

```
index.html              the home page
features/ security/ pricing/  what it does, privacy & security, pricing & hosting
apps/                   every app and tool OpenSecond works with, searchable (shared/plugins.js)
privacy/ terms/         one index.html each; trademarks/ holds third-party trademark notices
download/               the download page: platforms, phone testing, checksum and signature checks
pair/                   for a pairing link opened in a browser: shows the code after "#", which never reaches a server
oauth/callback/         hands a desktop sign-in callback on to the desktop app
404.html                served for any unknown path
plugins/catalog.json    search/filter catalog for built-in connections and MCP plugins
site.css                the hand-written inner pages' own styles
shared/
  cbase.css, cta.css    base styles and primary action buttons
  orb.css, orb.js       Direction 4 Companion Presence Orb and status pill
  web.css               the marketing pages' tokens and components, from the Doop canvas's "Website" page
  screens/              app screens shown on the marketing pages, exported from the canvas: re-export when the app changes
  app.css               example-card styles, still linked by the inner pages
  plugins.js            the apps page's catalog: renderer, search and tab filter
  copy.js               copy buttons
  doc.js, pair.js       inner page script and pairing code parser
  oauth.js              passes desktop sign-in OAuth params back to the app
  download.js           picks this visitor's installer from `/releases/v1/index.json`
  fonts/                Inter (marketing pages), Instrument Serif and Instrument Sans (Latin subsets), with licences
  brand/                the OpenSecond eclipse mark and lockup (white and ink), favicon, Presence Orb, Apple touch icon
  logos/                third-party service logos, unaltered from each brand's published files
  theme.js              dark by default; an optional light switch kept in localStorage
_headers                response headers: strict CSP (scripts and connections to this site only), HSTS, caching
_redirects              redirects: moved docs pages, and /research/ and everything under it to the research site
favicon.svg, favicon.ico, apple-touch-icon.png, og.png, robots.txt, sitemap.xml
```

## What the pages may say

The marketing pages are built from the Doop canvas's "Website" page: each page keeps the canvas's markup, with its
layout styles inline, and the shared tokens and components are in `shared/web.css`. Change the canvas first, then the
page.

Every claim describes what the code does today. Something designed but not shipped says "Coming soon" (Calico cloud,
sharing a room or an agent). OpenSecond is in alpha (MIT or Apache-2.0).

## Caching

Pages link every stylesheet and script with `?v=<version>`, one uniform hex hash for the whole site, and modules import
each other with the same `?v=`. Those files are cached for a year, so after changing any CSS or JS, update `?v=`
across every HTML and JS file in `site/`.

## Motion and accessibility

All motion is CSS and stops under `prefers-reduced-motion`. The site is monochrome: black, white and neutral grays,
with no tinted accent. It defaults to dark mode (`html[data-theme="dark"]`, a black canvas); visitors can switch to light
mode (a white canvas) via the header icon or footer button, kept in `localStorage`.
