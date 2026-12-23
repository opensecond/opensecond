//! Pure policy helpers for deciding a configured agent's held outward step: plain-word
//! summaries, outward target extraction from parsed shell steps, and page URL address
//! extraction for exemption checks.

use crate::agents::plain;
use crate::approvals::{ActionKind, steps as approval_steps};
use crate::guard::outward;

/// Longest a held step's summary is, in characters.
pub const SUMMARY_MAX: usize = 200;

/// A held step's summary, in plain words: the worker's `description` of it when that is plain,
/// else its kind and, when they can be told, its repositories (`target`, unless it is the
/// folder `cwd`): "A merge to owner/repo", "A deploy".
#[must_use]
pub fn plain_summary(
    kind: ActionKind,
    target: &str,
    cwd: &str,
    description: Option<&str>,
) -> String {
    if let Some(words) = description.map(str::trim).filter(|words| !words.is_empty()) {
        let words: String = words.chars().take(SUMMARY_MAX).collect();
        if plain::is_plain(&words) {
            return words;
        }
    }
    let what = match kind.as_str() {
        "other" => "An outward step".to_owned(),
        word => format!("A {}", word.replace('_', " ")),
    };
    if target != cwd && plain::is_plain(target) {
        format!("{what} to {target}")
    } else {
        what
    }
}

/// The kind of an outward command and where it goes, from already-parsed `steps`: the
/// repositories they touch, or `cwd` when none can be told.
#[must_use]
pub fn outward_target_from(steps: &[outward::Step], cwd: &str) -> (ActionKind, String) {
    let words: Vec<&str> = steps.iter().map(|step| step.what.as_str()).collect();
    let kind = approval_steps::outward(Some(&words));
    let mut repos: Vec<String> = steps
        .iter()
        .filter_map(|step| step.repos.clone())
        .flatten()
        .collect();
    repos.sort_unstable();
    repos.dedup();
    let target = if repos.is_empty() {
        cwd.to_owned()
    } else {
        repos.join(", ")
    };
    (kind, target)
}

/// Extracts the first `http://` or `https://` address from `page`, stripping its scheme, query
/// string, and fragment for approval exemption matching.
#[must_use]
pub fn extract_http_address(page: &str) -> Option<String> {
    page.split_whitespace().find_map(|word| {
        let rest = word
            .strip_prefix("https://")
            .or_else(|| word.strip_prefix("http://"))?;
        Some(rest.split(['?', '#']).next().unwrap_or(rest).to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_steps_summary_is_the_workers_plain_words() {
        assert_eq!(
            plain_summary(
                ActionKind::Deploy,
                "/srv/work/app",
                "/srv/work/app",
                Some("Redeploy staging")
            ),
            "Redeploy staging"
        );
    }

    #[test]
    fn a_summary_never_names_a_path_a_command_or_the_task() {
        let cwd = "/home/someone/live/data/work/app/platform";
        for description in [
            None,
            Some(""),
            Some("deploy from /home/someone/live/data/work/app/platform"),
            Some("curl -X POST https://api.example.com/deploy"),
        ] {
            assert_eq!(
                plain_summary(ActionKind::Deploy, cwd, cwd, description),
                "A deploy"
            );
        }
        assert_eq!(
            plain_summary(ActionKind::Merge, "owner/repo", cwd, None),
            "A merge to owner/repo"
        );
        assert_eq!(
            plain_summary(ActionKind::Other, cwd, cwd, None),
            "An outward step"
        );
    }

    #[test]
    fn outward_target_deduplicates_repos_and_falls_back_to_cwd() {
        let merge_steps = [
            outward::Step {
                what: "git push".to_owned(),
                argv: Vec::new(),
                dir: None,
                repos: Some(vec!["org/b".to_owned(), "org/a".to_owned()]),
            },
            outward::Step {
                what: "gh pr merge".to_owned(),
                argv: Vec::new(),
                dir: None,
                repos: Some(vec!["org/a".to_owned()]),
            },
        ];
        assert_eq!(
            outward_target_from(&merge_steps, "/work"),
            (ActionKind::Merge, "org/a, org/b".to_owned())
        );

        let deploy_steps = [outward::Step {
            what: "npm publish".to_owned(),
            argv: Vec::new(),
            dir: None,
            repos: None,
        }];
        assert_eq!(
            outward_target_from(&deploy_steps, "/work"),
            (ActionKind::Deploy, "/work".to_owned())
        );
    }

    #[test]
    fn extracts_first_http_address_without_scheme_query_or_fragment() {
        assert_eq!(
            extract_http_address("Settings on https://example.com/admin/keys?tab=1#top"),
            Some("example.com/admin/keys".to_owned())
        );
        assert_eq!(
            extract_http_address("http://localhost:8080/health#ok"),
            Some("localhost:8080/health".to_owned())
        );
        assert_eq!(extract_http_address("no address here"), None);
    }
}
