//! Thin kernel adapter delegating file-tool path checks to [`opensecond_core::guard::agent_files`]
//! backed by [`crate::services::agents::scope`].

use std::path::{Path, PathBuf};

use opensecond_core::guard::agent_files::{self as rules, PathScope};
use serde_json::Value;

use crate::services::agents::scope;

/// The file tools an agent's worker may be given, each of whose calls the gate checks here.
pub(super) const FILE_TOOLS: [&str; 6] = rules::FILE_TOOLS;

struct KernelPathScope<'a> {
    cwd: &'a Path,
    roots: &'a [PathBuf],
}

impl PathScope for KernelPathScope<'_> {
    fn within(&self, path: &Path) -> bool {
        scope::within(path, self.cwd, self.roots)
    }

    fn glob_within(&self, glob: &str, base: &Path) -> bool {
        scope::glob_within(glob, base, self.cwd, self.roots)
    }
}

/// The first part of `tool`'s call with `input` (run in `cwd`) that may reach a file outside
/// `roots`, as the worker is told it; none when every part stays in them.
pub(super) fn first_outside(
    tool: &str,
    input: &Value,
    cwd: &Path,
    roots: &[PathBuf],
) -> Option<String> {
    rules::first_outside(tool, input, &KernelPathScope { cwd, roots })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A root with a file in it, the folder above it, and the roots.
    fn setup() -> (tempfile::TempDir, PathBuf, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("agents").join("client-a");
        std::fs::create_dir_all(root.join("notes")).unwrap();
        std::fs::write(root.join("brief.md"), b"x").unwrap();
        let roots = vec![root.clone()];
        (dir, root, roots)
    }

    #[test]
    fn every_file_field_of_every_file_tool_is_checked() {
        let (dir, root, roots) = setup();
        let mine = root.join("brief.md").display().to_string();
        let theirs = dir.path().display().to_string();
        let through = [
            ("Read", json!({ "file_path": mine, "offset": 2 })),
            (
                "Write",
                json!({ "file_path": "draft.md", "content": "/etc/passwd" }),
            ),
            (
                "Edit",
                json!({ "file_path": "brief.md", "old_string": "..", "new_string": "/x" }),
            ),
            ("Glob", json!({ "pattern": "**/*.md" })),
            ("Glob", json!({ "pattern": "*.md", "path": "notes" })),
            (
                "Grep",
                json!({ "pattern": "fee", "glob": "*.md", "path": "notes" }),
            ),
            (
                "Grep",
                json!({ "pattern": "/etc/passwd|\\.\\./", "-i": true }),
            ),
        ];
        for (tool, input) in through {
            assert_eq!(
                first_outside(tool, &input, &root, &roots),
                None,
                "{tool} {input}"
            );
        }
        // Its own folder named absolutely: through on Unix; held on Windows, whose paths hold
        // backslashes, which a glob never may.
        let absolute = json!({ "pattern": format!("{}/**", root.display()) });
        assert_eq!(
            first_outside("Glob", &absolute, &root, &roots).is_none(),
            cfg!(unix),
            "{absolute}"
        );
        let held = [
            (
                "Read",
                json!({ "file_path": format!("{theirs}/owner.txt") }),
            ),
            ("Read", json!({ "offset": 1 })),
            ("Read", json!({ "file_path": 7 })),
            (
                "Read",
                json!({ "file_path": mine, "other_file": "/etc/passwd" }),
            ),
            (
                "Read",
                json!({ "file_path": mine, "extra": "../../owner.txt" }),
            ),
            (
                "Read",
                json!({ "file_path": mine, "extra": { "at": ["/etc/passwd"] } }),
            ),
            ("Edit", json!({ "file_path": "../../owner.txt" })),
            ("NotebookEdit", json!({ "notebook_path": "/etc/n.ipynb" })),
            ("Glob", json!({ "pattern": "/etc/*" })),
            ("Glob", json!({ "pattern": "../../**" })),
            ("Glob", json!({ "pattern": format!("{theirs}/**/*.pdf") })),
            ("Glob", json!({ "pattern": "*.md", "path": theirs })),
            ("Glob", json!({ "pattern": "*.md", "path": ["notes"] })),
            ("Glob", json!({})),
            ("Grep", json!({ "pattern": "fee", "path": "/" })),
            ("Grep", json!({ "pattern": "fee", "glob": "/etc/*" })),
            ("Grep", json!({ "pattern": "fee", "glob": "../*" })),
            ("Grep", json!({ "pattern": "fee", "glob": 3 })),
            (
                "Grep",
                json!({ "pattern": "fee", "search_root": "x/../.." }),
            ),
        ];
        for (tool, input) in held {
            assert!(
                first_outside(tool, &input, &root, &roots).is_some(),
                "{tool} {input}"
            );
        }
        assert!(
            first_outside("Grep", &json!({ "pattern": "fee" }), Path::new("/"), &roots).is_some(),
            "searching a working folder outside the roots"
        );
        assert!(first_outside("Read", &json!("brief.md"), &root, &roots).is_some());
    }
}
