---
description: How to add a page to the docs or a piece to the research, preview it, and get it published.
---

# Writing docs and research

The docs and the research are Markdown files in this repository. A pull request that adds or changes a doc gets a
preview link; merging it to `main` puts it on [opensecond.ai](https://opensecond.ai) a few minutes later. You never
touch the website's code to write. The research is published on its own site, [opensecond.github.io](https://opensecond.github.io/), and
`opensecond.ai/research/` redirects there.

| You write | It appears at |
| --- | --- |
| `docs/getting-started.md` | `opensecond.ai/docs/getting-started/` |
| `docs/adr/0001-workspace-and-quality-bar.md` | `opensecond.ai/docs/adr/0001-workspace-and-quality-bar/` |
| `docs/README.md` | `opensecond.ai/docs/` |

## Add a doc

1. Make a file in `docs/`, named in lowercase words with dashes: `docs/sharing-an-agent.md`.
2. Start it with an optional description, then the title as the first heading:

   ```markdown
   ---
   description: One line on what the page is for. Search and link previews show it.
   ---

   # Sharing an agent

   One paragraph on what this page covers and who it's for.

   ## The first section
   ```

3. Put it in the sidebar: add a line to `website/sidebar.mjs`, in the group it belongs to.

   ```js
   page("sharing-an-agent", "Sharing an agent"),
   ```

   A page left out of the sidebar still builds, and search finds it.

That's all. The first `# Heading` is the page's title, so don't repeat it. The page reads the same on GitHub as on the
site.

### Front matter for docs

All of it is optional.

| Key | What it does |
| --- | --- |
| `description` | One line for search results and link previews. |
| `title` | The title, when it should differ from the first heading. |
| `draft: true` | Shows in `dev` only: left out of previews and the live site. |
| `tableOfContents: false` | Hides "On this page". |

### Linking

Link to another file the way GitHub does, by its path relative to the file you're writing. The site turns each link
into the right page:

```markdown
See [Memory](memory.md) and [ADR 0016](adr/0016-memory-and-recall.md#recall).
The server's settings are in [config.rs](../crates/opensecond-server/src/config.rs).
```

A link to a doc goes to its page on the site, a link to the research folder goes to the research site, and a link to
anything else in the repository goes to that file on GitHub. A link to a file that doesn't exist, or to a heading that isn't there, fails the build, so a
broken link never goes live.

### Writing well here

- Write what the code does today. Something that isn't built yet is "planned" or "coming soon", or it's left out.
- Short sentences, "you" for the reader, one idea per paragraph. Lists for steps, tables for options.
- A page about how something works links its decision record in `docs/adr/`.
- The repository is public: describe the project and its technical reasons only (see
  [Writing for a public repository](../CONTRIBUTING.md#writing-for-a-public-repository)).

## Add a research piece

[How to write a research piece](../research/how-to-write.md) has it all: starting one with
`cargo xtask research new "<title>"`, the folder, the front matter, figures for light and dark paper, math,
diagrams and citations. Published pieces are on [opensecond.github.io](https://opensecond.github.io/). Math, Mermaid diagrams, figures and
footnotes work the same in the docs.

## Preview

Every pull request that touches `docs/`, `site/`, `website/` or `CONTRIBUTING.md` gets a comment with a preview link, built
from the pull request's own commits, and the link updates on each push. Check the page there: the text, the sidebar,
the figures in light and dark paper (the footer's "Dark paper" button), and on a phone.

To preview on your own computer (Node 22.23.4 or newer, and pnpm):

```sh
pnpm --dir website install
pnpm --dir website exec playwright install chromium   # once: Mermaid diagrams are drawn with it
pnpm --dir website dev                                # http://localhost:4321/docs/
```

`pnpm --dir website build` builds the whole site into `website/dist/` and fails on a broken link, as the pull
request's check does.

## Publish

Merge the pull request. Every push to `main` that touches the site builds it and publishes it to opensecond.ai, docs,
release feeds, search and all.

## See also

- [Contributing](../CONTRIBUTING.md): the rest of how changes land.
- [About this research](../research/about.md): what the research studies and how it handles data.
- [The template piece](../research/2026-11-template/index.md) and [its source](https://github.com/opensecond/opensecond/tree/main/research/2026-11-template).
