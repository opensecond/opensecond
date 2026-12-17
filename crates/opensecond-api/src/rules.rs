//! The validation rules of the request types (the `validate` feature), beyond garde's own.
//!
//! garde calls a custom rule with references to the field and to the context, whatever their
//! types, hence the signatures.
#![expect(
    clippy::trivially_copy_pass_by_ref,
    clippy::ref_option,
    reason = "garde calls custom rules as fn(&field, &context)"
)]

use crate::chat::ChatFile;
use crate::ids::{ApproverId, ConfiguredAgentId};
use crate::tasks::AskKind;
use crate::theme::{
    AccentChange, Appearance, ChatStyle, ContrastMode, Density, Font, Radius, is_hex_colour,
};

/// Text that isn't empty or only whitespace: the server trims what it reads, so blank text is
/// no text.
pub(crate) fn not_blank(value: &str, _context: &()) -> garde::Result {
    if value.trim().is_empty() {
        return Err(garde::Error::new("must not be blank"));
    }
    Ok(())
}

/// Text on one line, with no control characters (no line breaks, no escapes): a header field
/// shown inside a line the server writes, which it must not be able to end or forge.
pub(crate) fn one_line(value: &str, _context: &()) -> garde::Result {
    if value
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(garde::Error::new(
            "must be one line, with no control characters",
        ));
    }
    Ok(())
}

/// An optional [`one_line`].
pub(crate) fn one_line_opt(value: &Option<String>, context: &()) -> garde::Result {
    value
        .as_deref()
        .map_or(Ok(()), |value| one_line(value, context))
}

/// A paired runner's name ([`crate::runner::pairing::is_runner_name`]).
pub(crate) fn runner_name(value: &str, _context: &()) -> garde::Result {
    if crate::runner::pairing::is_runner_name(value) {
        Ok(())
    } else {
        Err(garde::Error::new(format!(
            "1 to {} of A-Z, a-z, 0-9, - and _, and not {:?}",
            crate::runner::pairing::NAME_MAX,
            crate::runner::pairing::RESERVED_NAME
        )))
    }
}

/// A paired runner's address ([`crate::runner::pairing::is_runner_url`]).
pub(crate) fn runner_url(value: &str, _context: &()) -> garde::Result {
    if crate::runner::pairing::is_runner_url(value) {
        Ok(())
    } else {
        Err(garde::Error::new(
            "an http:// or https:// address with a host, without ? or #",
        ))
    }
}

/// A pairing runner's address: a [`runner_url`], or empty or
/// [`crate::runner::link::CONNECT_ONLY`] for a runner that only dials out.
pub(crate) fn runner_url_or_connect(value: &str, context: &()) -> garde::Result {
    if crate::runner::pairing::dials_out_only(value) {
        Ok(())
    } else {
        runner_url(value, context)
    }
}

/// An optional [`runner_url`].
pub(crate) fn runner_url_opt(value: &Option<String>, context: &()) -> garde::Result {
    value
        .as_deref()
        .map_or(Ok(()), |value| runner_url(value, context))
}

/// A Chrome profile's name: with its runs of whitespace made one space, 1 to 24 characters
/// (UTF-16 units), with a letter or digit (`a-z`, `0-9`) its short name (`work` for `Work`) is made of.
pub(crate) fn chrome_label(value: &str, _context: &()) -> garde::Result {
    let cleaned = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let length = cleaned.encode_utf16().count();
    if length == 0 || length > CHROME_LABEL_MAX {
        return Err(garde::Error::new(format!(
            "1 to {CHROME_LABEL_MAX} characters"
        )));
    }
    if !cleaned.chars().any(|c| c.is_ascii_alphanumeric()) {
        return Err(garde::Error::new("a letter or digit (a-z, 0-9)"));
    }
    Ok(())
}

/// The longest Chrome profile name the server takes.
const CHROME_LABEL_MAX: usize = 24;

/// A file's server path, when there is one, never climbs out of its folder.
pub(crate) fn no_parent_segments(path: &Option<String>, _context: &()) -> garde::Result {
    if path.as_deref().is_some_and(|path| path.contains("..")) {
        return Err(garde::Error::new("must not contain `..`"));
    }
    Ok(())
}

fn check_known(known: bool, words: &[&str]) -> garde::Result {
    if !known {
        return Err(garde::Error::new(format!("one of {}", words.join(", "))));
    }
    Ok(())
}

/// An appearance, when given, is one this contract knows.
pub(crate) fn known_appearance(appearance: &Option<Appearance>, _context: &()) -> garde::Result {
    appearance
        .as_ref()
        .map_or(Ok(()), |v| check_known(v.is_known(), Appearance::KNOWN))
}

/// A density, when given, is one this contract knows.
pub(crate) fn known_density(density: &Option<Density>, _context: &()) -> garde::Result {
    density
        .as_ref()
        .map_or(Ok(()), |v| check_known(v.is_known(), Density::KNOWN))
}

/// A radius, when given, is one this contract knows.
pub(crate) fn known_radius(radius: &Option<Radius>, _context: &()) -> garde::Result {
    radius
        .as_ref()
        .map_or(Ok(()), |v| check_known(v.is_known(), Radius::KNOWN))
}

/// A font, when given, is one this contract knows.
pub(crate) fn known_font(font: &Option<Font>, _context: &()) -> garde::Result {
    font.as_ref()
        .map_or(Ok(()), |v| check_known(v.is_known(), Font::KNOWN))
}

/// A contrast mode, when given, is one this contract knows.
pub(crate) fn known_contrast_mode(contrast: &Option<ContrastMode>, _context: &()) -> garde::Result {
    contrast
        .as_ref()
        .map_or(Ok(()), |v| check_known(v.is_known(), ContrastMode::KNOWN))
}

/// A chat style, when given, is one this contract knows.
pub(crate) fn known_chat_style(chat_style: &Option<ChatStyle>, _context: &()) -> garde::Result {
    chat_style
        .as_ref()
        .map_or(Ok(()), |v| check_known(v.is_known(), ChatStyle::KNOWN))
}

/// An ask's kind, when given, is one this contract knows.
pub(crate) fn known_ask_kind(kind: &Option<AskKind>, _context: &()) -> garde::Result {
    if kind.as_ref().is_some_and(|kind| !kind.is_known()) {
        return Err(garde::Error::new(format!(
            "one of {}",
            AskKind::KNOWN.join(", ")
        )));
    }
    Ok(())
}

/// An ask's brief, when given: a few short bullets
/// ([`crate::task_ask::BRIEF_MAX`] of [`crate::task_ask::BRIEF_LINE_MAX`] characters at most).
pub(crate) fn ask_brief(brief: &Option<Vec<String>>, _context: &()) -> garde::Result {
    use crate::task_ask::{BRIEF_LINE_MAX, BRIEF_MAX};
    let Some(lines) = brief else { return Ok(()) };
    if lines.len() > BRIEF_MAX {
        return Err(garde::Error::new(format!("at most {BRIEF_MAX} bullets")));
    }
    if lines
        .iter()
        .any(|line| line.chars().count() > BRIEF_LINE_MAX)
    {
        return Err(garde::Error::new(format!(
            "a bullet is at most {BRIEF_LINE_MAX} characters"
        )));
    }
    Ok(())
}

/// A custom accent, when set, is a hex colour.
pub(crate) fn accent_change(accent: &AccentChange, _context: &()) -> garde::Result {
    match accent {
        AccentChange::Set(colour) if !is_hex_colour(colour) => Err(garde::Error::new(
            "a hex colour like #3366FF, or null for the preset's own",
        )),
        _ => Ok(()),
    }
}

/// Text that isn't blank, unless files come with it.
pub(crate) fn text_or_files(files: &[ChatFile]) -> impl FnOnce(&str, &()) -> garde::Result + '_ {
    move |text, &()| {
        if text.trim().is_empty() && files.is_empty() {
            return Err(garde::Error::new("say something or attach a file"));
        }
        Ok(())
    }
}

/// Text that isn't blank, unless files come with it or one of its quotes carries a comment.
pub(crate) fn text_files_or_comments<'a>(
    files: &'a [ChatFile],
    quotes: &'a [crate::talk::QuoteInput],
) -> impl FnOnce(&str, &()) -> garde::Result + 'a {
    move |text, &()| {
        let commented = quotes.iter().any(|quote| {
            quote
                .comment
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty())
        });
        if commented {
            return Ok(());
        }
        text_or_files(files)(text, &())
    }
}

/// The longest event kind.
const MAX_KIND: usize = 32;

/// An event's kind, when given: at most 32 of `a-z`, `0-9` and `_`. The kind is written into
/// the wake's `- [kind] text` lines, so a bracket or a line break would forge another event.
pub(crate) fn event_kind(kind: &Option<String>, _context: &()) -> garde::Result {
    let Some(kind) = kind else {
        return Ok(());
    };
    if kind.chars().count() > MAX_KIND
        || !kind
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        return Err(garde::Error::new(format!(
            "at most {MAX_KIND} of a-z, 0-9 and _"
        )));
    }
    Ok(())
}

/// The longest agent or approver id.
const SLUG_MAX: usize = 40;

/// Whether `text` is a slug: 1 to 40 of `a-z`, `0-9` and `-`, not starting with `-`.
fn is_slug(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && text.len() <= SLUG_MAX
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// An agent's id: a slug.
pub(crate) fn agent_id(id: &ConfiguredAgentId, _context: &()) -> garde::Result {
    if is_slug(id.as_str()) {
        Ok(())
    } else {
        Err(garde::Error::new(
            "1 to 40 of a-z, 0-9 and '-', not starting with '-'",
        ))
    }
}

/// An approver's id: a slug, and not `owner` or `none`, which name the other approvers.
pub(crate) fn approver_id(id: &ApproverId, _context: &()) -> garde::Result {
    if is_slug(id.as_str()) && !matches!(id.as_str(), "owner" | "none") {
        Ok(())
    } else {
        Err(garde::Error::new(
            "1 to 40 of a-z, 0-9 and '-', not starting with '-', and not 'owner' or 'none'",
        ))
    }
}

/// A currency code: three capital letters.
pub(crate) fn currency(code: &str, _context: &()) -> garde::Result {
    if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) {
        Ok(())
    } else {
        Err(garde::Error::new("three capital letters, such as EUR"))
    }
}

/// A SHA-256 written as 64 hex digits.
pub(crate) fn sha256_hex(hex: &str, _context: &()) -> garde::Result {
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(garde::Error::new("64 hex digits"))
    }
}

/// An optional short name: empty (clears it), or 1 to 40 of `a-z`, `0-9` and `-`, starting with
/// a letter or a digit.
pub(crate) fn slug_opt(value: &Option<String>, _context: &()) -> garde::Result {
    let Some(slug) = value.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let first_ok = slug
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if slug.len() <= 40
        && first_ok
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        Ok(())
    } else {
        Err(garde::Error::new(
            "1 to 40 of a-z, 0-9 and -, starting with a letter or a digit",
        ))
    }
}

/// An optional colour: empty (clears it), or `#rrggbb`.
pub(crate) fn accent_opt(value: &Option<String>, _context: &()) -> garde::Result {
    let Some(accent) = value.as_deref().filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let hex = accent.strip_prefix('#').unwrap_or_default();
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(garde::Error::new("a colour as #rrggbb"))
    }
}

/// An optional `https://` address with a host, up to 500 characters, on one line.
pub(crate) fn https_url_opt(value: &Option<String>, _context: &()) -> garde::Result {
    let Some(value) = value.as_deref() else {
        return Ok(());
    };
    let rest = value.trim().strip_prefix("https://").unwrap_or_default();
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if value.chars().count() > 500
        || host.is_empty()
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(garde::Error::new(
            "an https:// address with a host, up to 500 characters",
        ));
    }
    Ok(())
}

/// An optional catalog category ([`crate::connection_catalog::CATEGORIES`]).
pub(crate) fn catalog_category_opt(value: &Option<String>, _context: &()) -> garde::Result {
    match value.as_deref() {
        Some(category) if !crate::connection_catalog::CATEGORIES.contains(&category) => {
            Err(garde::Error::new(format!(
                "one of {}",
                crate::connection_catalog::CATEGORIES.join(", ")
            )))
        }
        _ => Ok(()),
    }
}
