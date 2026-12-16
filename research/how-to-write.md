---
title: How to write a research piece
description: Start a piece in one step, what goes in its folder, figures, math and citations, and how it goes live.
---

A research piece is a folder in [`research/`](README.md) with an `index.md` in it. You write Markdown; the site adds
the title block, the abstract, the "Method and data" box, numbered figures, the references and the feed. Merging the
pull request puts it on this page.

## Start a piece

Pick whichever suits you.

- **Ask your ember.** Tell it the topic and your notes, and ask it to start a coding session that drafts the piece
  in this format and opens a pull request. You edit the draft in the pull request, or locally.
- **One command.** In a clone of the repository:

  ```sh
  cargo xtask research new "When recall brings back the wrong thing"
  ```

  It makes `research/<year>-<month>-<title-in-words>/` from the template, fills in the title, today's date and
  your name, marks it `draft: true`, and opens `index.md` in your editor. `--slug`, `--author`, `--date` and
  `--no-open` change those.
- **On GitHub.** [Propose a research piece](https://github.com/opensecond/opensecond/new/main/research?filename=YYYY-MM-your-topic/index.md)
  opens a new `index.md` in the browser; when you commit it, GitHub offers to open the pull request.

## What's in the folder

```
research/2027-01-recall-misses/
  index.md                 the text, with its front matter
  references.bib           the references it cites, in BibTeX
  analysis/                the program behind its numbers and figures (Rust, its own small Cargo project)
  data/                    the data the program reads or writes
  figure-misses.svg        a figure, and figure-misses.dark.svg for dark paper if you like
```

The folder's name is the piece's name, dated: `2027-01-recall-misses`. The
[template](2026-11-template/index.md) shows every part with made-up numbers; its
[folder](https://github.com/opensecond/opensecond/tree/main/research/2026-11-template) is what `research new` copies.

## The front matter

```yaml
---
title: "When recall brings back the wrong thing"
date: 2027-01-14
authors:
  - name: Your Name
    url: https://github.com/your-name
abstract: >-
  One paragraph: the question, what you did, what came out.
bibliography: references.bib
draft: true
method:
  summary: >-
    What the program counts, from what, and what it leaves out.
  code: ./analysis/src/main.rs
  data: ./data/misses.csv
tags: [memory]
---
```

| Key | Needed | What it does |
| --- | --- | --- |
| `title`, `date`, `authors`, `abstract` | yes | The title block. The abstract also shows on the research page and in the RSS feed; pieces are listed newest first by `date`. |
| `bibliography` | no | The BibTeX file beside `index.md`, for citations. |
| `method` | no | The "Method and data" box: a `summary`, and `code`, `data` and `links` (each a `label` and an `href`). Paths are relative to the folder and link to GitHub. |
| `draft: true` | no | Shows only when you preview locally. Delete it when the piece is ready. |
| `updated` | no | The day it last changed in a way a reader should know about. |
| `template: true` | no | A template's banner: its numbers prove nothing. |
| `tags` | no | A few words, for the feed. |

## Writing it

**Figures.** An image alone in its paragraph, with a caption in quotes, becomes a numbered figure:

```markdown
![What it shows, for screen readers.](./figure-misses.svg "Recall misses by week, with 95% intervals.")
```

Make figures with the piece's program, as SVG where you can (PNG is fine). A figure is shown as a light print on
dark paper too; to give it a dark version, put `figure-misses.dark.svg` beside it and the page shows the one that
matches the reader's theme. The template's program draws both.

**Math** is LaTeX between `$…$` inline and `$$…$$` on its own lines. **Diagrams** are a code block marked
`mermaid`, drawn for light and dark paper (GitHub draws them too).

**Citations** are `[@key]` for an entry in `references.bib`, or several, `[@yao2023react; @schick2023toolformer]`:
numbered in order and listed under References. **Footnotes** are `[^name]` in the text and `[^name]: The note.` at
the end.

**Data from real use** is published only in aggregate, never one person's data and nothing an assistant saw or said;
[About this research](about.md) says exactly what that means.

## Publish

1. Open a pull request with the piece, so it can be read and discussed there.
2. When it's ready, delete `draft: true`.
3. Merge. Published pieces are on [opensecond.github.io](https://opensecond.github.io/).

The docs are written the same way; [Writing docs and research](../docs/writing.md) covers the docs' side.
