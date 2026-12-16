# Research

Dated write-ups from the OpenSecond project, published at [opensecond.github.io](https://opensecond.github.io/).
Each piece is a folder here:

```
research/
  about.md                  the "About this research" page
  how-to-write.md           how to write a piece
  2026-11-template/         a template that shows every part of a piece
    index.md                the text, with its front matter (title, date, authors, abstract, method)
    references.bib          the references it cites
    analysis/               the program behind its numbers and its figures (Rust, its own Cargo project)
    data/                   the data the program writes
    figure-*.svg            the figures, with a .dark.svg for dark paper
```

Start a piece with `cargo xtask research new "<title>"`, then see
[How to write a research piece](how-to-write.md).
