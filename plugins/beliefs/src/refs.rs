//! The things a line of text names by a stable key, read without a model: tasks (this
//! server's keys), pull requests, releases and builds. Each becomes a mention with an
//! external key for opensecond-ground's Stage 0 fast path, so the same thing named in an ask and in
//! an event lands on the same entity.

use std::cmp::Ordering;
use std::sync::LazyLock;

use opensecond_core::task::TaskId;
use regex::Regex;

/// What kind of thing a reference names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum RefKind {
    /// A task on this server.
    Task,
    /// A pull request.
    Pull,
    /// A release (a version).
    Release,
    /// A build (a build number).
    Build,
}

impl RefKind {
    /// Its external key namespace.
    pub(crate) const fn key_kind(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Pull => "pull",
            Self::Release => "release",
            Self::Build => "build",
        }
    }

    pub(crate) fn from_key_kind(kind: &str) -> Option<Self> {
        match kind {
            "task" => Some(Self::Task),
            "pull" => Some(Self::Pull),
            "release" => Some(Self::Release),
            "build" => Some(Self::Build),
            _ => None,
        }
    }

    /// The attribute an ask presumes about it, and the value it presumes: a task or pull
    /// request still open, a release not yet overtaken, a build not yet uploaded.
    pub(crate) const fn premise(self) -> (&'static str, &'static str) {
        match self {
            Self::Task | Self::Pull => ("state", "open"),
            Self::Release => ("overtaken", "no"),
            Self::Build => ("upload", "pending"),
        }
    }
}

/// One thing a text names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Ref {
    /// Its kind.
    pub(crate) kind: RefKind,
    /// Its canonical key value (lowercase): a task number, `owner/repo#12` or `#12`, a version
    /// without its `v`, a build number.
    pub(crate) value: String,
}

impl Ref {
    pub(crate) fn new(kind: RefKind, value: impl Into<String>) -> Self {
        Self {
            kind,
            value: value.into().trim().to_ascii_lowercase(),
        }
    }

    /// `kind:value`, the key the plugin indexes it by.
    pub(crate) fn key(&self) -> String {
        format!("{}:{}", self.kind.key_kind(), self.value)
    }

    /// Parses a `kind:value` key.
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        let (kind, value) = key.split_once(':')?;
        Some(Self::new(RefKind::from_key_kind(kind)?, value))
    }

    /// How a person would name it.
    pub(crate) fn label(&self) -> String {
        match self.kind {
            RefKind::Task => self
                .value
                .parse::<i64>()
                .ok()
                .filter(|n| *n > 0)
                .map_or_else(|| format!("task {}", self.value), |n| TaskId::new(n).key()),
            RefKind::Pull if self.value.starts_with('#') => format!("PR {}", self.value),
            RefKind::Pull => self.value.clone(),
            RefKind::Release => format!("v{}", self.value),
            RefKind::Build => format!("build {}", self.value),
        }
    }
}

#[expect(
    clippy::expect_used,
    reason = "constant patterns; the tests compile each"
)]
fn rx(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid constant pattern")
}

static PULL_URL: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)github\.com/([a-z0-9_.-]+)/([a-z0-9_.-]+)/pull/(\d+)"));
static PULL_QUALIFIED: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)(?:^|[^a-z0-9_./-])([a-z0-9_.-]+/[a-z0-9_.-]+)#(\d+)\b"));
static PULL_PLAIN: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)\b(?:PR|pull request)\s*#?\s*(\d+)\b"));
static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"(?i)(?:^|[^0-9a-z.])(v)?(\d+)\.(\d+)\.(\d+)(?:-([a-z]+)(?:\.(\d+))?)?(?:[^0-9a-z.]|\.(?:\s|$)|$)",
    )
});
static BUILD: LazyLock<Regex> = LazyLock::new(|| {
    rx(r"(?i)\b(?:build|testflight)\s*#?\s*(\d{2,7}(?:\.\d+)?)\b|\b(\d{4,7}(?:\.\d+)?)\s+AAB\b")
});

/// The things `text` names, each once, in a stable order. `own` (the task the text belongs
/// to) is left out.
pub(crate) fn refs_in(text: &str, own: Option<TaskId>) -> Vec<Ref> {
    let mut out: Vec<Ref> = Vec::new();
    let mut push = |r: Ref| {
        if !out.contains(&r) {
            out.push(r);
        }
    };
    for task in opensecond_core::task::session::task_keys(text) {
        if Some(task) != own {
            push(Ref::new(RefKind::Task, task.get().to_string()));
        }
    }
    let mut qualified_numbers: Vec<String> = Vec::new();
    for caps in PULL_URL.captures_iter(text) {
        let value = format!("{}/{}#{}", &caps[1], &caps[2], &caps[3]);
        qualified_numbers.push(caps[3].to_owned());
        push(Ref::new(RefKind::Pull, value));
    }
    for caps in PULL_QUALIFIED.captures_iter(text) {
        qualified_numbers.push(caps[2].to_owned());
        push(Ref::new(
            RefKind::Pull,
            format!("{}#{}", &caps[1], &caps[2]),
        ));
    }
    for caps in PULL_PLAIN.captures_iter(text) {
        if !qualified_numbers.iter().any(|n| n == &caps[1]) {
            push(Ref::new(RefKind::Pull, format!("#{}", &caps[1])));
        }
    }
    for caps in VERSION.captures_iter(text) {
        let pre = caps.get(5).map(|m| m.as_str());
        // A bare three-part number (an address, a date) is not a release: it needs a `v` or a
        // pre-release tag.
        if caps.get(1).is_none() && pre.is_none() {
            continue;
        }
        let mut value = format!("{}.{}.{}", &caps[2], &caps[3], &caps[4]);
        if let Some(pre) = pre {
            value.push('-');
            value.push_str(pre);
            if let Some(n) = caps.get(6) {
                value.push('.');
                value.push_str(n.as_str());
            }
        }
        push(Ref::new(RefKind::Release, value));
    }
    for caps in BUILD.captures_iter(text) {
        if let Some(n) = caps.get(1).or_else(|| caps.get(2)) {
            push(Ref::new(RefKind::Build, n.as_str()));
        }
    }
    out
}

/// Where one sentence of an ask ends (a comma does not end it, so a list stays together).
static SENTENCE: LazyLock<Regex> = LazyLock::new(|| rx(r"[;\n?!]|\.(?:\s|$)"));
/// Words that say an ask waits on a pull request it names.
static PULL_INTENT: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)\b(?:merge|merging|review|look at|approve)"));
/// Words that say an ask waits on a release or build going out.
static SHIP_INTENT: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)\b(?:upload|publish|release|roll ?out|rollout|submit|cut|tag)"));
/// Words that say an ask waits on another task.
static TASK_INTENT: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"(?i)\b(?:after|once|until|waits? (?:on|for)|waiting (?:on|for)|blocked|depends on|merge)\b",
    )
});

/// What an ask waits on: the things it names in a sentence that says it waits on them (a
/// pull request to merge or review, a release or build to go out, a task it is blocked on),
/// each once. A thing named only for context ("together with", "same as", a title) is not a
/// premise, so its fate never takes the ask down.
pub(crate) fn premises_in(text: &str, own: Option<TaskId>) -> Vec<Ref> {
    let mut out: Vec<Ref> = Vec::new();
    for sentence in SENTENCE.split(text) {
        for r in refs_in(sentence, own) {
            let says = match r.kind {
                RefKind::Pull => PULL_INTENT.is_match(sentence),
                RefKind::Release | RefKind::Build => SHIP_INTENT.is_match(sentence),
                RefKind::Task => TASK_INTENT.is_match(sentence),
            };
            if says && !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

/// A parsed release version, ordered within its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<(String, u64)>,
}

impl Version {
    /// Parses a release ref value (`0.1.0-alpha.16`, `1.2.3`).
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let (core, pre) = match value.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (value, None),
        };
        let mut parts = core.split('.').map(str::parse::<u64>);
        let (major, minor, patch) = (
            parts.next()?.ok()?,
            parts.next()?.ok()?,
            parts.next()?.ok()?,
        );
        if parts.next().is_some() {
            return None;
        }
        let pre = match pre {
            None => None,
            Some(pre) => {
                let (tag, n) = pre.split_once('.').unwrap_or((pre, "0"));
                Some((tag.to_ascii_lowercase(), n.parse().ok()?))
            }
        };
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    /// Whether publishing `self` overtakes `older`: the same pre-release line (`0.1.0-alpha`)
    /// further on, or a final release at or past a pre-release's version, or a final release
    /// further on in the same major line.
    pub(crate) fn overtakes(&self, older: &Self) -> bool {
        let core = |v: &Self| (v.major, v.minor, v.patch);
        match (&self.pre, &older.pre) {
            (Some((tag, n)), Some((old_tag, old_n))) => {
                core(self) == core(older) && tag == old_tag && n > old_n
            }
            (None, Some(_)) => core(self) >= core(older) && self.major == older.major,
            (None, None) => {
                self.major == older.major && core(self).cmp(&core(older)) == Ordering::Greater
            }
            (Some(_), None) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<String> {
        refs_in(text, None).iter().map(Ref::key).collect()
    }

    #[test]
    fn pulls_are_read_from_links_qualified_names_and_plain_numbers() {
        assert_eq!(
            keys("See https://github.com/acme/app/pull/699 and acme/site#12, then PR #7."),
            ["pull:acme/app#699", "pull:acme/site#12", "pull:#7"]
        );
        assert_eq!(
            keys("Merge PR 1011 (acme/app#1011)"),
            ["pull:acme/app#1011"]
        );
        assert_eq!(keys("issue #12 and 3 PRs"), Vec::<String>::new());
    }

    #[test]
    fn releases_need_a_v_or_a_pre_release_tag() {
        assert_eq!(
            keys("Cut v0.1.0-alpha.16, not 0.1.0-alpha.14."),
            ["release:0.1.0-alpha.16", "release:0.1.0-alpha.14"]
        );
        assert_eq!(keys("Ship v2.3.1 now"), ["release:2.3.1"]);
        assert_eq!(
            keys("open http://192.168.1.10:4334/ on 1.2.3"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn builds_are_read_by_their_word() {
        assert_eq!(
            keys("Upload build 10016 and the 10011 AAB; TestFlight 23"),
            ["build:10016", "build:10011", "build:23"]
        );
        assert_eq!(keys("10011 users"), Vec::<String>::new());
    }

    #[test]
    fn a_text_leaves_its_own_task_out() {
        let own = TaskId::new(5);
        let key = own.key();
        let other = TaskId::new(6).key();
        let refs = refs_in(&format!("{key} waits on {other}"), Some(own));
        assert_eq!(refs, [Ref::new(RefKind::Task, "6")]);
        assert_eq!(refs[0].label(), other);
        assert_eq!(Ref::from_key(&refs[0].key()), Some(refs[0].clone()));
    }

    #[test]
    fn only_what_an_ask_says_it_waits_on_is_a_premise() {
        let other = TaskId::new(6).key();
        let premises =
            |text: &str| -> Vec<String> { premises_in(text, None).iter().map(Ref::key).collect() };
        assert_eq!(premises("Look at PR #7 and say merge it"), ["pull:#7"]);
        assert_eq!(
            premises("Upload the 10011 AAB to internal testing"),
            ["build:10011"]
        );
        assert_eq!(
            premises(&format!("Merge it once {other} lands")),
            ["task:6"]
        );
        assert_eq!(
            premises("Check the new picker on TestFlight 10014"),
            Vec::<String>::new()
        );
        assert_eq!(
            premises(&format!("Approve the fix (together with {other})")),
            Vec::<String>::new()
        );
        assert_eq!(
            premises("Merge PR #1, PR #2 and PR #3"),
            ["pull:#1", "pull:#2", "pull:#3"]
        );
        assert_eq!(
            premises("Ship v0.1.0-alpha.11? Not yet."),
            Vec::<String>::new()
        );
        assert_eq!(
            premises("Publish v0.1.0-alpha.11 now"),
            ["release:0.1.0-alpha.11"]
        );
    }

    #[test]
    fn versions_overtake_within_their_line() {
        let v = |s: &str| Version::parse(s).unwrap();
        assert!(v("0.1.0-alpha.16").overtakes(&v("0.1.0-alpha.14")));
        assert!(!v("0.1.0-alpha.14").overtakes(&v("0.1.0-alpha.16")));
        assert!(!v("0.1.0-beta.1").overtakes(&v("0.1.0-alpha.16")));
        assert!(v("0.1.0").overtakes(&v("0.1.0-alpha.16")));
        assert!(v("1.4.0").overtakes(&v("1.3.9")));
        assert!(!v("2.0.0").overtakes(&v("1.3.9")));
        assert!(!v("0.1.0-alpha.3").overtakes(&v("0.1.0")));
    }
}
