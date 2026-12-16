# website

Builds [opensecond.ai](https://opensecond.ai): the hand-written pages in [`site/`](../site/README.md), published as
they are, with the docs and the research built around them in the same monochrome system. It's
[Astro](https://astro.build) with [Starlight](https://starlight.astro.build) for the docs.

| Source | Published at | Built by |
| --- | --- | --- |
| `site/` | `/`, `/download/`, `/privacy/`, … | copied as it is (Astro's `publicDir`) |
| `docs/**/*.md`, `CONTRIBUTING.md` | `/docs/…` | Starlight; `sidebar.mjs` is the sidebar |
| `research/<piece>/index.md` | `/research/<piece>/` | `src/pages/research/` |
| `research/about.md` | `/research/about/` | `src/pages/research/about.astro` |
| GitHub Releases | `/releases/v1/...` | `src/lib/releases.mjs` (in `astro:build:done`) |

How to write a page or a piece: [Writing docs and research](../docs/writing.md).

## Commands

Node 22.23.4 or newer, and pnpm. The website is its own pnpm workspace, so its tools stay out of the apps' install.

```sh
pnpm --dir website install
pnpm --dir website exec playwright install chromium   # once: draws the Mermaid diagrams
pnpm --dir website test                               # unit tests for release feeds, downloads & site
pnpm --dir website build                              # dist/, the whole site + /releases/v1/
```

## How it fits together

- `src/content.config.ts` reads the Markdown where it lives. A doc needs no front matter: its first heading is its
  title (`src/plugins/remark-opensecond.mjs` takes it out of the body), so a file reads the same on GitHub.
- `src/plugins/remark-opensecond.mjs` turns relative links between files into links to their pages, or to GitHub for
  anything that isn't a page, and fails the build on a link to a file that doesn't exist.
- `src/plugins/rehype-opensecond.mjs`: numbered figures, Mermaid diagrams for dark and light modes, and citations from
  a piece's BibTeX file. Math is KaTeX (`remark-math`, `rehype-katex`); diagrams are drawn at build time by
  `rehype-mermaid`, so the pages carry pictures, not a diagram library.
- `src/components/` replaces a few of Starlight's parts with the site's: the header, the footer, the title and the
  theme switch (`shared/theme.js`: dark by default unless a visitor picks light).
- `src/styles/paper.css` maps the site's colours and type (from `site/site.css`, linked on every page at the same
  `?v=` version as the home page) onto Starlight's, and styles the research.
- `src/lib/releases.mjs`: fetches published GitHub Releases (authenticated with `GITHUB_TOKEN` in CI) and their
  signed desktop release feed assets, validates the schemas and download URLs without modifying the signed entries,
  and writes `dist/releases/v1/index.json` (for `site/shared/download.js`) and
  `dist/releases/v1/<platform>/<channel>.json` (for desktop updates). Set `OPENSECOND_RELEASES_SKIP=1` for empty feeds
  offline, or `OPENSECOND_RELEASES_REQUIRED=1` to fail the build if fetching fails.
- `src/plugins/site.mjs`, after the build: leaves `site/README.md` out, runs the release feed generator, checks that
  every link and asset on every built page lands (a broken one fails the build), and writes the docs' and the research's
  Content-Security-Policy into `_headers`. No `'unsafe-inline'` for scripts.
