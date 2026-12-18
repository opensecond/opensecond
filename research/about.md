---
title: About this research
description: What OpenSecond's research studies, how a piece is written and checked, and how data from real use is handled.
---

OpenSecond is a research project by Calico, built in the open. Besides making a personal
assistant people can run themselves, it exists to learn how agent harnesses behave in daily use: the programs that
wrap a language model with tools, memory, approvals and the machines it runs on. This page explains what we study,
how a piece is written, and what we will and won't publish.

## What we study

The questions come from building OpenSecond, so they are about the harness more than the model:

- **Tools and time.** Which tool calls an assistant makes, how long they take, and where an answer's time goes.
- **Memory and recall.** What is worth remembering, how recall finds it, and when it brings back the wrong thing.
- **Asking first.** How often an assistant should stop for an OK, and what people approve, change or stop.
- **Huts and runners.** Running one assistant across several machines and accounts, and what breaks when one is away.
- **The harness ecosystem.** How harnesses compare in how they drive a model, call tools and keep state.

## How a piece is written

Each piece is a folder in [`research/`](README.md) in the repository, reviewed like code in a pull request, and
published here when it merges. Every piece has:

- a title, a date, its authors and an abstract;
- a **method and data** box linking the script and the data behind its numbers, so anyone can run it again;
- its figures made by that script, and its references from a BibTeX file beside it.

A piece that changes after it's published shows an "Updated" date, and the repository keeps every earlier version.
Mistakes are corrected in the open, in the piece itself.

[A template for research pieces](2026-11-template/index.md) shows every part with made-up numbers. How to write one
is in the docs: [Writing docs and research](../docs/writing.md).

## Data from real use

Some questions can only be answered from how people really use OpenSecond. For those:

- **Only aggregates are published:** counts, rates, medians and distributions over many people and many days. Never
  one person's data, and never a number small enough to point at one person.
- **No private content, ever:** no messages, mail, files, memories, prompts, names, accounts or anything an
  assistant saw or said. A piece reports how often and how long, not what.
- **The method is public** even when the raw data isn't: the script that computed each number is in the repository,
  and the method box says what was counted and what was left out.

Your hut keeps your data on your own computer; see the [privacy page](https://opensecond.ai/privacy/). Nothing on
this page changes that.

## Following along

New pieces are listed on the [research page](https://opensecond.ai/research/), newest first, and in the
[RSS feed](https://opensecond.ai/research/rss.xml). Questions and corrections are welcome as
[GitHub issues](https://github.com/opensecond/opensecond/issues).
