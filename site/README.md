# site

The public website's hand-written pages, served at [opensecond.ai](https://opensecond.ai): the marketing pages (home, features,
use cases, security, pricing, download), the apps page, the privacy/terms/trademarks pages, the pairing page, the OAuth callback handoff, and the 404 page. The docs
(`/docs/`, from `docs/`) are built around these pages by `website/`, which publishes this folder beside them; see
[website/README.md](../website/README.md). The research is its own site, [opensecond.github.io](https://opensecond.github.io/):
`/research/` redirects there (`_redirects`).

It's hand-written HTML and CSS with a few small ES modules, no build step and no third-party scripts: fonts,
images, scripts and release metadata all load from this site, and nothing tracks visitors.

```
index.html              the home page
features/ security/ pricing/  what it does, privacy & security, pricing & hosting
use-cases/              ready-made teammates by category, with search and an import link for each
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
  warm.css              every page's colours in Morning and Evening, type, header and footer, the scenes, the characters
  cast.js               draws the characters ([data-face]) and moves their eyes
  home.css, home.js     the home page's layout, and the team in its hero: pick someone and they come to the card
  use-cases.css, .js    the teammates directory: cards, filter and search, the details and import windows
  web.css               the marketing pages' shared components
  screens/              app screens shown on the marketing pages, exported from the canvas: re-export when the app changes
  app.css               example-card styles, still linked by the inner pages
  plugins.js            the apps page's catalog: renderer, search and tab filter
  copy.js               copy buttons
  doc.js, pair.js       inner page script and pairing code parser
  oauth.js              passes desktop sign-in OAuth params back to the app
  download.js           picks this visitor's installer from `/releases/v1/index.json`
  fonts/                Inter (marketing pages), Instrument Serif and Instrument Sans (Latin subsets), with licences
  brand/                the OpenSecond eclipse mark and lockup (white and ink), favicon, orb, Apple touch icon
  logos/                third-party service logos, unaltered from each brand's published files
  theme.js              Morning or Evening: the visitor's own light or dark setting, or their choice, kept in localStorage
_headers                response headers: strict CSP (scripts and connections to this site only), HSTS, caching
_redirects              redirects: moved docs pages, and /research/ and everything under it to the research site
favicon.svg, favicon.ico, apple-touch-icon.png, og.png, robots.txt, sitemap.xml
```

## What the pages may say

Friendly means clear and on the visitor's side: short sentences about somebody's Tuesday, real numbers, no jokes. Examples
are set in the US and Canada, with prices in dollars. Headings have no small label above them.

Every claim describes what the code does today. Something designed but not shipped says "Coming soon" (Calico cloud,
sharing a room or an agent). OpenSecond is in alpha (MIT or Apache-2.0).

## Teammates

A card on `/use-cases/` shows a name, when it works, the headache it takes off your plate in one sentence, one result
from its Tuesday, its apps and Import. Clicking the card opens "See how it works": when it wakes up, what it looks
after, what it may do in each app, what it asks before, and a Tuesday chat with it. Keep each category at six (or
another multiple of six) so the rows stay full three across on a desktop and two on a tablet. Write the cards and chats
the way you'd text a friend, with no business or engineering jargon; the test keeps a list. A teammate's recipe stays
in the app and never goes on the website, in the page, a script or a comment: an import link
(`opensecond://import/teammate/<slug>`) and an import code (`opensecond:teammate/<slug>`) carry the teammate's name and
nothing else. `website/test/use-cases.test.mjs` checks this.

## Caching

Pages link every stylesheet and script with `?v=<version>`, one uniform hex hash for the whole site, and modules import
each other with the same `?v=`. Those files are cached for a year, so after changing any CSS or JS, update `?v=`
across every HTML and JS file in `site/`.

## Morning and Evening

A page opens in the visitor's own light or dark setting. The switch in the header (and the button in the footer) changes
it, and `localStorage` keeps that choice. `data-theme` stays `light` or `dark`; people read "Morning" and "Evening".

Cheer stays at the edges and the middle stays calm:

- **One place.** The home page opens and ends in a small neighbourhood, and a strip of it closes every other page. The
  drawings are inline SVG coloured by the `--p-*` and `--sky-*` variables in `warm.css`, so one drawing has both lights.
  Nothing anyone has to read sits on a scene.
- **One family of characters.** Each is the disc and crescent of the OpenSecond mark with two eyes. Add one with
  `<span data-face="sun" data-state="waiting" aria-hidden="true"></span>`; `cast.js` lists the faces and states. A face
  only repeats what the words beside it say, and faces stay away from prices, security details and errors.
- **A team at work.** In the home page's hero each teammate has a spot, something to work with and a pill that says what
  they're on. Pick one and they come to the card; their spot stays empty until you pick someone else. The card is as tall
  as the longest of the four, so keep their words about the same length.
- **One sun colour**, for "yes" and "this needs you", and nothing else.

## Motion and accessibility

Things move because something happened: the eyes follow the pointer, a character hops when you reach it, the light
changes when you use the switch. What runs on its own is slow and small (clouds, breathing, blinks). All of it stops
under `prefers-reduced-motion`. The switch is a real `role="switch"`, and the pages read and work without the characters.
