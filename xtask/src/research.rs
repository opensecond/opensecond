//! `cargo xtask research new "<title>"`: start a research piece (docs/writing.md, research/README.md).
//!
//! It copies the template piece, `research/2026-11-template`, to `research/<YYYY-MM>-<slug>/`,
//! writes a fresh `index.md` with the title, today's date and the author filled in, marked as a
//! draft, and opens it in the editor.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail, ensure};
use clap::{Args, Subcommand};

use crate::say;
use crate::workspace::Workspace;

/// The template every new piece starts from.
const TEMPLATE: &str = "research/2026-11-template";

/// `cargo xtask research <command>`.
#[derive(Debug, Args)]
pub(crate) struct ResearchArgs {
    /// The command.
    #[command(subcommand)]
    command: ResearchCommand,
}

#[derive(Debug, Subcommand)]
enum ResearchCommand {
    /// Start a piece: copy the template to `research/<YYYY-MM>-<slug>/`, fill in its front matter
    /// (title, today's date, you as the author, `draft: true`) and open its index.md.
    New(NewArgs),
}

#[derive(Debug, Args)]
struct NewArgs {
    /// The piece's title, in quotes.
    title: String,
    /// The folder name after the year and month; made from the title when left out.
    #[arg(long)]
    slug: Option<String>,
    /// The author's name; `git config user.name` when left out.
    #[arg(long)]
    author: Option<String>,
    /// The publication date, YYYY-MM-DD; today when left out.
    #[arg(long)]
    date: Option<jiff::civil::Date>,
    /// Don't open index.md afterwards.
    #[arg(long)]
    no_open: bool,
}

/// Runs `cargo xtask research`.
pub(crate) fn run(args: &ResearchArgs) -> anyhow::Result<()> {
    match &args.command {
        ResearchCommand::New(new) => start(new),
    }
}

fn start(args: &NewArgs) -> anyhow::Result<()> {
    let root = Workspace::root_dir();
    let title = args.title.trim();
    ensure!(!title.is_empty(), "the piece needs a title");
    let date = match args.date {
        Some(d) => d,
        // Today in UTC: a piece's date is a day, and the site shows it as one.
        None => jiff::tz::Offset::UTC
            .to_datetime(jiff::Timestamp::now())
            .date(),
    };
    let slug = slugify(args.slug.as_deref().unwrap_or(title));
    ensure!(
        !slug.is_empty(),
        "no letters or digits to make a folder name from; give one with --slug"
    );
    let folder = folder_for(&root, date, &slug);
    if folder.exists() {
        bail!(
            "{} already exists; pick another title or --slug",
            folder.display()
        );
    }
    let author = args
        .author
        .clone()
        .or_else(git_user_name)
        .unwrap_or_else(|| "Your Name".to_owned());

    copy_dir(&root.join(TEMPLATE), &folder).with_context(|| format!("copying {TEMPLATE}"))?;
    let index = folder.join("index.md");
    fs::write(&index, index_md(title, date, &author))
        .with_context(|| format!("writing {}", index.display()))?;
    say(&format!(
        "started {}",
        folder.strip_prefix(&root).unwrap_or(&folder).display()
    ));
    say(
        "it's a draft: delete `draft: true` when it's ready, then open a pull request",
    );

    if !args.no_open {
        open(&index);
    }
    Ok(())
}

/// A folder name from a title: lowercase ASCII letters and digits, words joined by dashes, at most
/// eight words and 60 characters.
fn slugify(title: &str) -> String {
    let words: Vec<String> = title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .take(8)
        .collect();
    let mut slug = String::new();
    for w in words {
        if !slug.is_empty() && slug.len() + 1 + w.len() > 60 {
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(&w);
    }
    slug
}

/// A YAML string in double quotes.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The new piece's index.md: its front matter, and the sections a piece usually has, with notes.
fn index_md(title: &str, date: jiff::civil::Date, author: &str) -> String {
    format!(
        r#"---
title: {title}
date: {date}
authors:
  - name: {author}
abstract: >-
  One paragraph: the question, what you did, and what came out of it.
bibliography: references.bib
draft: true
method:
  summary: >-
    What the program in `analysis/` counts, from what data, and what it leaves out. Run
    `cargo run --release --manifest-path analysis/Cargo.toml` in this folder to make the numbers and the figures
    again.
  code: ./analysis/src/main.rs
  data: ./data/tool-calls.csv
tags: []
---

<!--
  The page shows the title, date, authors, abstract and the "Method and data" box from the front matter above, so
  start with the text. These notes don't show on the site; delete them as you go. How to write a piece, with every
  feature: https://github.com/opensecond/opensecond/blob/main/research/how-to-write.md
-->

## The question

<!-- What you wanted to know, and why it matters to people who run an assistant. -->

## What we did

<!-- How you measured it. Math inline is $t_i$; on its own lines, between $$ and $$. A diagram is a ```mermaid block. -->

## What we found

<!-- Replace the template's figure, data and program with yours: the figure's title in quotes becomes its caption. -->

![What the figure shows, for screen readers.](./figure-tool-calls.svg "The caption under the figure.")

<!-- A citation is [@key] for an entry in references.bib, like [@efron1979bootstrap]. A footnote is [^1] here and
     "[^1]: The note." at the end. -->

## What it means

## Limits
"#,
        title = quoted(title),
        author = quoted(author),
    )
}

fn git_user_name() -> Option<String> {
    let out = Command::new("git")
        .args(["config", "user.name"])
        .output()
        .ok()?;
    let name = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (out.status.success() && !name.is_empty()).then_some(name)
}

/// Copies a folder, leaving out what a piece's own build makes (`analysis/target`) and the
/// template's text (`index.md`, written fresh).
fn copy_dir(from: &Path, to: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let target = to.join(&name);
        if entry.file_type()?.is_dir() {
            if name == "target" {
                continue;
            }
            copy_dir(&entry.path(), &target)?;
        } else if name != "index.md" {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Opens the file in `$VISUAL` or `$EDITOR`, or else the system's default app for it. A failure
/// only prints where the file is.
fn open(file: &Path) {
    let editor = std::env::var("VISUAL")
        .ok()
        .or_else(|| std::env::var("EDITOR").ok())
        .filter(|e| !e.trim().is_empty());
    let mut command = match editor {
        Some(editor) if cfg!(windows) => {
            let mut c = Command::new("cmd");
            c.args(["/C", &editor]).arg(file);
            c
        }
        // The editor setting may carry arguments ("code --wait"), so the shell splits it.
        Some(editor) => {
            let mut c = Command::new("sh");
            c.arg("-c")
                .arg(format!("{editor} \"$1\""))
                .arg("sh")
                .arg(file);
            c
        }
        None if cfg!(target_os = "macos") => {
            let mut c = Command::new("open");
            c.arg(file);
            c
        }
        None if cfg!(windows) => {
            let mut c = Command::new("cmd");
            c.args(["/C", "start", ""]).arg(file);
            c
        }
        None => {
            let mut c = Command::new("xdg-open");
            c.arg(file);
            c
        }
    };
    let opened = command.status().is_ok_and(|s| s.success());
    if !opened {
        say(&format!("open {} to write it", file.display()));
    }
}

/// A piece's folder: `research/<YYYY-MM>-<slug>`.
fn folder_for(root: &Path, date: jiff::civil::Date, slug: &str) -> PathBuf {
    root.join("research")
        .join(format!("{}-{slug}", date.strftime("%Y-%m")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_becomes_a_folder_name() {
        assert_eq!(
            slugify("Waking with context: what an assistant spends its turns on"),
            "waking-with-context-what-an-assistant-spends-its"
        );
        assert_eq!(
            slugify("  Recall's misses, week by week!  "),
            "recall-s-misses-week-by-week"
        );
        assert_eq!(slugify("ÉtÉ"), "t");
        assert_eq!(slugify("—"), "");
    }

    #[test]
    fn the_folder_starts_with_the_year_and_month() {
        let date = jiff::civil::date(2027, 1, 14);
        assert_eq!(
            folder_for(Path::new("/r"), date, &slugify("Tool calls")),
            Path::new("/r/research/2027-01-tool-calls")
        );
    }

    #[test]
    fn the_front_matter_has_the_title_date_author_and_draft() {
        let md = index_md("A \"quoted\" title", jiff::civil::date(2027, 1, 14), "Ada");
        assert!(md.starts_with("---\ntitle: \"A \\\"quoted\\\" title\"\ndate: 2027-01-14\n"));
        assert!(md.contains("  - name: \"Ada\"\n"));
        assert!(md.contains("\ndraft: true\n"));
    }

    #[test]
    fn the_template_is_copied_without_its_text_or_build() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        fs::create_dir_all(from.join("analysis/target/release")).unwrap();
        fs::create_dir_all(from.join("data")).unwrap();
        fs::write(from.join("index.md"), "old").unwrap();
        fs::write(from.join("references.bib"), "@misc{a}").unwrap();
        fs::write(from.join("data/x.csv"), "a,b").unwrap();
        fs::write(from.join("analysis/target/release/analysis"), "bin").unwrap();
        let to = dir.path().join("to");
        copy_dir(&from, &to).unwrap();
        assert!(to.join("references.bib").exists());
        assert!(to.join("data/x.csv").exists());
        assert!(!to.join("index.md").exists());
        assert!(!to.join("analysis/target").exists());
    }

    #[test]
    fn the_template_exists() {
        assert!(
            Workspace::root_dir()
                .join(TEMPLATE)
                .join("index.md")
                .is_file()
        );
    }
}
