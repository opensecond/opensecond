# site

The public website's hand-written pages, served at [opensecond.ai](https://opensecond.ai): the home page, the download
page, the apps page, the privacy/terms/trademarks pages, the pairing page, the OAuth callback handoff, and the 404 page. The docs
(`/docs/`, from `docs/`) and the research (`/research/`, from `research/`) are built around these pages by
`website/`, which publishes this folder beside them; see [website/README.md](../website/README.md).

It's hand-written HTML and CSS with a few small ES modules, no build step and no third-party scripts: fonts,
images, scripts and release metadata all load from this site, and nothing tracks visitors.

```
index.html              the home page
apps/                   every app and tool OpenSecond works with, searchable (shared/plugins.js)
privacy/ terms/         one index.html each; trademarks/ holds third-party trademark notices
download/               the download page: platform card, provider expectations, mobile testing, checksum verification
pair/                   for a pairing link opened in a browser: shows the code after "#", which never reaches a server
oauth/callback/         hands a desktop sign-in callback on to the desktop app
404.html                served for any unknown path
plugins/catalog.json    search/filter catalog for built-in connections and MCP plugins
site.css, site.js       the pages' own styles and the home page's script
shared/
  cbase.css, cta.css    base styles and primary action buttons
  orb.css, orb.js       Direction 4 Companion Presence Orb and status pill
  app.css, demo.js      the home page's example card: one request, one reply, what it remembered, one OK
  features.css, features.js  the home page's feature showcase: five tabs, one stage, one short CSS story each
  plugins.js            the apps page's catalog: renderer, search and tab filter
  reveal.js, copy.js    scroll-in reveal and copy buttons
  doc.js, pair.js       inner page script and pairing code parser
  oauth.js              passes desktop sign-in OAuth params back to the app
  download.js           picks this visitor's installer from `/releases/v1/index.json`
  fonts/                Instrument Serif and Instrument Sans (Latin subsets) with licences
  brand/                the OpenSecond eclipse mark and lockup (white and ink), favicon, Presence Orb, Apple touch icon
  logos/                third-party service logos, unaltered from each brand's published files
  theme.js              dark by default; an optional light switch kept in localStorage
_headers                response headers: strict CSP (scripts and connections to this site only), HSTS, caching
favicon.svg, favicon.ico, apple-touch-icon.png, og.png, robots.txt, sitemap.xml
```

## What the page may say

The home page is written for someone who has never set up an assistant and gives it five seconds: a short headline,
one line under it, one download button, one example, a showcase of five features in plain words, and the everyday
apps. Licences, files,
tools and model choice live in the docs, the research and on GitHub, all linked from the footer, and the full list of
apps and tools is on /apps/.

Every claim on the home page describes what the code does today. OpenSecond is in alpha (MIT or Apache-2.0): local-first
engine on your own computer, channels/tasks/approvals, unified AI providers (Claude Code, Codex, OpenCode, or API keys
with failover) plus built-in Lite setup mode, Bunyan memory and cognitive plugins, and companion desktop/mobile apps.

## Caching

Pages link every stylesheet and script with `?v=<version>`, one uniform hex hash for the whole site, and modules import
each other with the same `?v=`. Those files are cached for a year, so after changing any CSS or JS, update `?v=`
across every HTML and JS file in `site/`.

## Motion and accessibility

All motion is CSS and stops under `prefers-reduced-motion`. The site is monochrome: black, white and neutral grays,
with no tinted accent. It defaults to dark mode (`html[data-theme="dark"]`, a black canvas); visitors can switch to light
mode (a white canvas) via the header icon or footer button, kept in `localStorage`.
