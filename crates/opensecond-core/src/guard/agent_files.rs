//! Which parts of a file tool's call reach files, for an agent's worker: every field of the
//! CLI's file tools that names a path or a glob is checked through [`PathScope`], and a call the
//! gate can't be sure of is refused.
//!
//! - A path (`file_path`, `notebook_path`, a search's `path`) must satisfy [`PathScope::within`].
//! - A glob (Glob's `pattern`, Grep's `glob`) must satisfy [`PathScope::glob_within`] relative to
//!   the call's `path` (or `.` when absent).
//! - Refused when in doubt: a path or glob field that isn't text, a tool's required file field
//!   that is missing, an unknown field whose name suggests a file or glob, and any other unknown
//!   field whose text looks like an absolute path, starts at a home folder (`~`), or steps up
//!   (`..`).

use std::path::Path;

use serde_json::Value;

/// The file tools an agent's worker may be given, each of whose calls the gate checks here.
pub const FILE_TOOLS: [&str; 6] = ["Read", "Glob", "Grep", "Write", "Edit", "NotebookEdit"];

/// Filesystem-free boundary predicate supplied by the host for [`first_outside`].
pub trait PathScope {
    /// Whether `path` resolves inside the agent's allowed roots.
    fn within(&self, path: &Path) -> bool;

    /// Whether `glob`, anchored at `base`, stays inside the agent's allowed roots.
    fn glob_within(&self, glob: &str, base: &Path) -> bool;
}

/// How a field of a file tool's input reaches files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// It names a file or a folder.
    File,
    /// It is a glob, searched from the call's folder.
    Glob,
    /// It names no file (words, a regular expression, a count, a mode).
    Nothing,
}

/// The fields `tool`'s input is known to have and how each reaches files, and the field it
/// can't do without (none: it searches its working folder).
fn fields(tool: &str) -> (&'static [(&'static str, Reach)], Option<&'static str>) {
    use Reach::{File, Glob, Nothing};
    match tool {
        "Read" => (
            &[
                ("file_path", File),
                ("offset", Nothing),
                ("limit", Nothing),
                ("pages", Nothing),
            ],
            Some("file_path"),
        ),
        "Write" => (
            &[("file_path", File), ("content", Nothing)],
            Some("file_path"),
        ),
        "Edit" => (
            &[
                ("file_path", File),
                ("old_string", Nothing),
                ("new_string", Nothing),
                ("replace_all", Nothing),
            ],
            Some("file_path"),
        ),
        "NotebookEdit" => (
            &[
                ("notebook_path", File),
                ("cell_id", Nothing),
                ("new_source", Nothing),
                ("cell_type", Nothing),
                ("edit_mode", Nothing),
            ],
            Some("notebook_path"),
        ),
        "Glob" => (&[("path", File), ("pattern", Glob)], Some("pattern")),
        "Grep" => (
            &[
                ("path", File),
                ("glob", Glob),
                ("pattern", Nothing),
                ("output_mode", Nothing),
                ("type", Nothing),
                ("-A", Nothing),
                ("-B", Nothing),
                ("-C", Nothing),
                ("-n", Nothing),
                ("-i", Nothing),
                ("context", Nothing),
                ("head_limit", Nothing),
                ("offset", Nothing),
                ("multiline", Nothing),
            ],
            Some("pattern"),
        ),
        _ => (&[], None),
    }
}

/// How an input field `tool` isn't known to have reaches files, by its name: a name that says
/// it names a file or a glob is checked as one; any other is checked only by its text.
fn unknown_reach(name: &str) -> Option<Reach> {
    let name = name.to_ascii_lowercase();
    if name.contains("glob") || name.contains("pattern") {
        Some(Reach::Glob)
    } else if ["path", "file", "dir", "folder", "cwd", "root"]
        .iter()
        .any(|word| name.contains(word))
    {
        Some(Reach::File)
    } else {
        None
    }
}

/// Whether text in a field that names no file still reads as a path elsewhere: absolute, at a
/// home folder, or stepping up.
fn looks_elsewhere(text: &str) -> bool {
    text.starts_with('/')
        || text.starts_with('~')
        || text.split(['/', '\\']).any(|part| part == "..")
}

/// Whether any text in `value` (itself, or in a list or an object it holds) is `found`.
fn any_text(value: &Value, found: fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => found(text),
        Value::Array(items) => items.iter().any(|item| any_text(item, found)),
        Value::Object(fields) => fields.values().any(|item| any_text(item, found)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

/// The first part of `tool`'s call with `input` that may reach a file outside `scope`, as the
/// worker is told it; none when every part stays within `scope`.
#[must_use]
pub fn first_outside(tool: &str, input: &Value, scope: &impl PathScope) -> Option<String> {
    let (known, needed) = fields(tool);
    let Some(input) = input.as_object() else {
        return Some(format!("{tool}'s input"));
    };
    if let Some(needed) = needed
        && !input.contains_key(needed)
    {
        return Some(format!("{tool} with no {needed}"));
    }
    let base = match input.get("path") {
        None | Some(Value::Null) => Path::new("."),
        Some(Value::String(path)) => Path::new(path.as_str()),
        Some(_) => return Some(format!("{tool}'s path")),
    };
    for (name, value) in input {
        let reach = known
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, reach)| *reach)
            .or_else(|| unknown_reach(name));
        let outside = match (reach, value) {
            (Some(Reach::Nothing), _) | (None, Value::Null) => false,
            (None, other) => any_text(other, looks_elsewhere),
            (Some(_), Value::Null) if Some(name.as_str()) != needed => false,
            (Some(Reach::File), Value::String(path)) => !scope.within(Path::new(path)),
            (Some(Reach::Glob), Value::String(glob)) => !scope.glob_within(glob, base),
            (Some(_), _) => true,
        };
        if outside {
            return Some(match value {
                Value::String(text) => text.clone(),
                _ => format!("{tool}'s {name}"),
            });
        }
    }
    let searched = known.iter().any(|(field, _)| *field == "path");
    (searched && !scope.within(base)).then(|| base.display().to_string())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::*;

    /// Pure lexical scope rooted at `/allowed` with zero filesystem access.
    struct LexicalScope;

    impl LexicalScope {
        fn ok_path(path: &Path) -> bool {
            let text = path.to_string_lossy();
            !text.contains("..")
                && !text.starts_with('~')
                && (!path.is_absolute() || text.starts_with("/allowed"))
        }
    }

    impl PathScope for LexicalScope {
        fn within(&self, path: &Path) -> bool {
            Self::ok_path(path)
        }

        fn glob_within(&self, glob: &str, base: &Path) -> bool {
            Self::ok_path(base)
                && !glob.contains("..")
                && !glob.starts_with('~')
                && (!glob.starts_with('/') || glob.starts_with("/allowed"))
        }
    }

    #[test]
    fn allows_in_scope_calls_across_all_file_tools() {
        let cases = [
            ("Read", json!({ "file_path": "/allowed/a.md", "offset": 2 })),
            (
                "Write",
                json!({ "file_path": "draft.md", "content": "/etc/passwd" }),
            ),
            (
                "Edit",
                json!({ "file_path": "a.md", "old_string": "..", "new_string": "/x" }),
            ),
            ("NotebookEdit", json!({ "notebook_path": "nb.ipynb" })),
            ("Glob", json!({ "pattern": "**/*.md" })),
            ("Glob", json!({ "pattern": "*.md", "path": "notes" })),
            (
                "Grep",
                json!({ "pattern": "/etc/passwd|\\.\\./", "glob": "*.rs", "path": "src" }),
            ),
        ];
        for (tool, input) in cases {
            assert_eq!(
                first_outside(tool, &input, &LexicalScope),
                None,
                "{tool} {input}"
            );
        }
    }

    #[test]
    fn rejects_missing_required_wrong_types_and_suspicious_unknown_fields() {
        let held = [
            ("Read", json!("brief.md")),
            ("Read", json!({ "offset": 1 })),
            ("Read", json!({ "file_path": 7 })),
            (
                "Read",
                json!({ "file_path": "a.md", "other_file": "/etc/passwd" }),
            ),
            (
                "Read",
                json!({ "file_path": "a.md", "extra": { "nested": ["~/secret"] } }),
            ),
            ("Edit", json!({ "file_path": "../../owner.txt" })),
            ("NotebookEdit", json!({ "notebook_path": "/etc/n.ipynb" })),
            ("Glob", json!({})),
            ("Glob", json!({ "pattern": "/etc/*" })),
            ("Glob", json!({ "pattern": "*.md", "path": 123 })),
            ("Grep", json!({ "pattern": "fee", "glob": "../*" })),
            (
                "Grep",
                json!({ "pattern": "fee", "search_root": "x/../.." }),
            ),
        ];
        for (tool, input) in held {
            assert!(
                first_outside(tool, &input, &LexicalScope).is_some(),
                "{tool} {input}"
            );
        }
    }

    #[test]
    fn rejects_search_when_base_path_is_outside_scope() {
        assert_eq!(
            first_outside("Grep", &json!({ "pattern": "fee" }), &OutsideBase),
            Some(".".to_owned())
        );
    }

    struct OutsideBase;

    impl PathScope for OutsideBase {
        fn within(&self, _: &Path) -> bool {
            false
        }

        fn glob_within(&self, _: &str, _: &Path) -> bool {
            true
        }
    }
}
