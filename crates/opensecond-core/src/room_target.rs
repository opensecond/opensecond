//! Where a room's turns run (ADR 0038): target resolution, pinnability rules, offline
//! status, waiting banners, and session handover prompts.
//!
//! `auto` uses the project's default hut (when the project names one), else the server's own
//! machine; a pinned target names a runner machine, a working folder on it, and optionally a git
//! worktree of the room's own. Main requires an explicit pin and never inherits a default.
//! A hut-pinned room never silently falls back to the server when that hut is
//! offline.

use jiff::{SignedDuration, Timestamp};

/// A hut is offline when it has neither a live connection nor a reachable address, and its
/// last sample is older than this (one minute).
pub const OFFLINE_AFTER: SignedDuration = SignedDuration::from_mins(1);

/// After waiting this long on an offline hut, Main gets one event listing which rooms wait on
/// which huts.
pub const UNATTENDED_NOTIFY_AFTER: SignedDuration = SignedDuration::from_hours(1);

/// How many recent messages a handover prompt carries when starting the room's first session
/// on another target.
pub const HANDOVER_MESSAGES: usize = 20;

/// A pinned hut target: machine, working folder, and whether to give the room its own git
/// worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pinned {
    /// The runner machine.
    pub machine: String,
    /// The folder on it (`~/` is the user's home folder there).
    pub cwd: String,
    /// Whether to make a worktree from `cwd`.
    pub worktree: bool,
}

/// A room's saved target choice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Target {
    /// The project's default hut, else the server's own machine.
    #[default]
    Auto,
    /// Pinned to a runner hut and folder.
    Pinned(Pinned),
}

/// What kind of room this is, for target pinning rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomKind {
    /// `RoomId::MAIN`: the supervisor, local unless explicitly pinned.
    Main,
    /// An owner's room (project or general), pinnable.
    Normal,
    /// A configured agent's room, always on the server.
    Agent,
    /// A family member's room, always on the server.
    Family,
}

/// What the server knows about one hut's reachability right now.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each boolean tracks an independent connectivity or capability signal"
)]
pub struct HutStatus {
    /// Its runner machine name.
    pub machine: String,
    /// Its human-readable label.
    pub label: String,
    /// Whether the runner currently has a live WebSocket connection to the server.
    pub connected: bool,
    /// Whether the runner has a configured direct address.
    pub has_address: bool,
    /// Whether the direct address was reachable (or had no recent look failure).
    pub address_reachable: bool,
    /// When the server last heard from this hut (a machine sample or health ping).
    pub last_sample_at: Option<Timestamp>,
    /// Whether the runner has an ACP engine.
    pub acp: bool,
}

impl HutStatus {
    /// Whether this hut counts as online at `now`.
    ///
    /// A hut is offline when it has neither a live connection nor a reachable address, and its
    /// last sample is absent or older than [`OFFLINE_AFTER`].
    #[must_use]
    pub fn is_online(&self, now: Timestamp) -> bool {
        if self.connected || (self.has_address && self.address_reachable) {
            return true;
        }
        self.last_sample_at
            .is_some_and(|at| now.duration_since(at) <= OFFLINE_AFTER)
    }
}

/// What a room's target resolves to right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedTarget {
    /// The server's own machine.
    Server,
    /// A runner hut.
    Hut {
        /// The hut and folder.
        pinned: Pinned,
        /// The hut's label for people.
        hut_label: String,
        /// The chip's label (`hut · folder`).
        badge_label: String,
        /// Whether the hut is online now.
        online: bool,
        /// Whether the room itself chose this target (`false` for `auto` via project default).
        own: bool,
    },
}

impl ResolvedTarget {
    /// The pinned hut target, when resolved to a hut.
    #[must_use]
    pub const fn pinned(&self) -> Option<&Pinned> {
        match self {
            Self::Server => None,
            Self::Hut { pinned, .. } => Some(pinned),
        }
    }

    /// Whether the resolved target is online now (the server always is).
    #[must_use]
    pub const fn is_online(&self) -> bool {
        match self {
            Self::Server => true,
            Self::Hut { online, .. } => *online,
        }
    }

    /// Whether this resolved to a hut that is currently offline.
    #[must_use]
    pub const fn is_offline_hut(&self) -> bool {
        matches!(self, Self::Hut { online: false, .. })
    }
}

/// Whether `kind` may be pinned to a hut; when not, returns why in one plain line.
///
/// # Errors
///
/// Returns the reason a configured agent or family room cannot be pinned.
pub const fn can_pin(kind: RoomKind) -> Result<(), &'static str> {
    match kind {
        RoomKind::Normal | RoomKind::Main => Ok(()),
        RoomKind::Agent => Err("An agent's room stays on the server's machine"),
        RoomKind::Family => Err("A family member's room stays on the server's machine"),
    }
}

/// Resolves a room's effective target from its `kind`, its saved `target`, optional
/// `project_default` (for `auto`), and the known `huts` at `now`.
///
/// Non-pinnable rooms always resolve to [`ResolvedTarget::Server`]. A pinned hut never silently
/// falls back to [`ResolvedTarget::Server`] even when unknown or offline.
#[must_use]
pub fn resolve(
    kind: RoomKind,
    target: &Target,
    project_default: Option<&Pinned>,
    huts: &[HutStatus],
    now: Timestamp,
) -> ResolvedTarget {
    resolve_with_space_default(kind, target, project_default, None, huts, now)
}

/// Resolves a room's effective target from its `kind`, its saved `target`, optional parent/project
/// default, optional Space default runner target, and the known `huts` at `now`.
///
/// `Main` only honors explicit pins. `Family` stays on the server. `Normal` rooms honor
/// their own pin, then `parent_default`, then `space_default`. `Agent` rooms remain unpinnable
/// manually via [`can_pin`], while inheriting `parent_default` or `space_default` when `target` is
/// [`Target::Auto`] so specialist tasks run on the right runner target.
#[must_use]
pub fn resolve_with_space_default(
    kind: RoomKind,
    target: &Target,
    parent_default: Option<&Pinned>,
    space_default: Option<&Pinned>,
    huts: &[HutStatus],
    now: Timestamp,
) -> ResolvedTarget {
    let inherited = parent_default.or(space_default);
    let (pinned, own) = match (kind, target) {
        (RoomKind::Normal | RoomKind::Main, Target::Pinned(pinned)) => (pinned, true),
        (RoomKind::Agent, _) | (RoomKind::Normal, Target::Auto) => match inherited {
            Some(default) => (default, false),
            None => return ResolvedTarget::Server,
        },
        (RoomKind::Main | RoomKind::Family, _) => return ResolvedTarget::Server,
    };
    let known = huts.iter().find(|hut| hut.machine == pinned.machine);
    let hut_label = known.map_or_else(|| pinned.machine.clone(), |hut| hut.label.clone());
    let online = known.is_some_and(|hut| hut.is_online(now));
    let badge_label = badge_label(&hut_label, &pinned.cwd);
    ResolvedTarget::Hut {
        pinned: pinned.clone(),
        hut_label,
        badge_label,
        online,
        own,
    }
}

/// The last path component of `cwd` (`~/src/api` -> `api`).
#[must_use]
pub fn folder_last_part(cwd: &str) -> &str {
    let trimmed = cwd.trim().trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or("")
}

/// The target chip's label for `hut_name` in `cwd` (`workstation · api`).
#[must_use]
pub fn badge_label(hut_name: &str, cwd: &str) -> String {
    let folder = folder_last_part(cwd);
    if folder.is_empty() {
        hut_name.to_owned()
    } else {
        format!("{hut_name} \u{b7} {folder}")
    }
}

/// The chat event line when a room's target changes to `resolved`.
#[must_use]
pub fn changed_line(resolved: &ResolvedTarget) -> String {
    match resolved {
        ResolvedTarget::Server => "Now running on the server.".to_owned(),
        ResolvedTarget::Hut {
            pinned, hut_label, ..
        } => {
            let folder = folder_last_part(&pinned.cwd);
            if folder.is_empty() {
                format!("Now running on {hut_label}.")
            } else {
                format!("Now running on {hut_label}, in {folder}.")
            }
        }
    }
}

/// The room status banner when messages wait on an offline hut.
#[must_use]
pub fn waiting_banner(hut_label: &str) -> String {
    format!("Waiting for {hut_label} to come online")
}

/// The event line posted when a hut drops off mid-turn.
#[must_use]
pub fn dropped_mid_turn_line(hut_label: &str) -> String {
    format!("{hut_label} dropped off; its turn carries on there")
}

/// The event line sent to Main when rooms have unattended events waiting over an hour on an
/// offline hut; `None` when `waiting` is empty.
#[must_use]
pub fn unattended_waiting_event(waiting: &[(String, String)]) -> Option<String> {
    if waiting.is_empty() {
        return None;
    }
    let items: Vec<String> = waiting
        .iter()
        .map(|(room, hut)| format!("{room} (on {hut})"))
        .collect();
    Some(format!(
        "These rooms have updates waiting for an offline hut: {}.",
        items.join(", ")
    ))
}

/// Builds the handover prompt for starting a room's session on another target from up to the
/// latest [`HANDOVER_MESSAGES`] `(speaker, text)` pairs (oldest first).
#[must_use]
pub fn handover_prompt(recent: &[(String, String)]) -> String {
    let start = recent.len().saturating_sub(HANDOVER_MESSAGES);
    let slice = &recent[start..];
    if slice.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "(Continuing this room's conversation on a different machine. Here are the latest messages before this turn:)\n\n",
    );
    for (who, text) in slice {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push_str(who);
        out.push_str(": ");
        out.push_str(trimmed);
        out.push('\n');
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;

    use super::*;

    fn ts(seconds_offset: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + seconds_offset).unwrap_or(Timestamp::UNIX_EPOCH)
    }

    fn hut(machine: &str, label: &str, connected: bool, sample: Option<Timestamp>) -> HutStatus {
        HutStatus {
            machine: machine.to_owned(),
            label: label.to_owned(),
            connected,
            has_address: false,
            address_reachable: false,
            last_sample_at: sample,
            acp: false,
        }
    }

    #[test]
    fn normal_rooms_and_main_can_be_pinned() {
        assert!(can_pin(RoomKind::Normal).is_ok());
        assert!(can_pin(RoomKind::Main).is_ok());
        assert!(can_pin(RoomKind::Agent).is_err());
        assert!(can_pin(RoomKind::Family).is_err());
    }

    #[test]
    fn offline_rule_uses_connection_address_and_one_minute_sample() {
        let now = ts(120);
        assert!(hut("w", "W", true, None).is_online(now));
        assert!(
            HutStatus {
                has_address: true,
                address_reachable: true,
                ..hut("w", "W", false, None)
            }
            .is_online(now)
        );
        // Sample 59s old -> online.
        assert!(hut("w", "W", false, Some(ts(61))).is_online(now));
        // Sample 60s old -> online (boundary `<= 1 minute`).
        assert!(hut("w", "W", false, Some(ts(60))).is_online(now));
        // Sample 61s old with no live connection or reachable address -> offline.
        assert!(!hut("w", "W", false, Some(ts(59))).is_online(now));
        // Never sampled and disconnected -> offline.
        assert!(!hut("w", "W", false, None).is_online(now));
    }

    #[test]
    fn pinned_hut_never_falls_back_to_server_when_offline_or_unknown() {
        let now = ts(200);
        let pinned = Pinned {
            machine: "workstation".to_owned(),
            cwd: "~/src/api".to_owned(),
            worktree: false,
        };
        let offline_hut = hut("workstation", "Workstation", false, Some(ts(0)));
        let resolved = resolve(
            RoomKind::Normal,
            &Target::Pinned(pinned.clone()),
            None,
            &[offline_hut],
            now,
        );
        assert_eq!(
            resolved,
            ResolvedTarget::Hut {
                pinned: pinned.clone(),
                hut_label: "Workstation".to_owned(),
                badge_label: "Workstation \u{b7} api".to_owned(),
                online: false,
                own: true,
            }
        );
        assert!(resolved.is_offline_hut());

        // Even an unknown machine stays pinned and offline rather than falling back to Server.
        let unknown = resolve(RoomKind::Normal, &Target::Pinned(pinned), None, &[], now);
        assert!(unknown.is_offline_hut());
    }

    #[test]
    fn auto_uses_project_default_when_present_else_server_and_non_pinnable_stays_server() {
        let now = ts(200);
        let project_hut = Pinned {
            machine: "workstation".to_owned(),
            cwd: "/repos/app/".to_owned(),
            worktree: true,
        };
        let online_hut = hut("workstation", "workstation", true, Some(now));
        let auto_with_project = resolve(
            RoomKind::Normal,
            &Target::Auto,
            Some(&project_hut),
            std::slice::from_ref(&online_hut),
            now,
        );
        assert_eq!(
            auto_with_project,
            ResolvedTarget::Hut {
                pinned: project_hut.clone(),
                hut_label: "workstation".to_owned(),
                badge_label: "workstation \u{b7} app".to_owned(),
                online: true,
                own: false,
            }
        );
        assert_eq!(
            resolve(
                RoomKind::Normal,
                &Target::Auto,
                None,
                std::slice::from_ref(&online_hut),
                now
            ),
            ResolvedTarget::Server
        );
        // Main only leaves the server with an explicit pin.
        assert_eq!(
            resolve_with_space_default(
                RoomKind::Main,
                &Target::Auto,
                Some(&project_hut),
                Some(&project_hut),
                std::slice::from_ref(&online_hut),
                now,
            ),
            ResolvedTarget::Server
        );
        assert!(matches!(
            resolve(
                RoomKind::Main,
                &Target::Pinned(project_hut.clone()),
                None,
                std::slice::from_ref(&online_hut),
                now
            ),
            ResolvedTarget::Hut {
                own: true,
                online: true,
                ..
            }
        ));
        {
            let kind = RoomKind::Family;
            assert_eq!(
                resolve(
                    kind,
                    &Target::Pinned(project_hut.clone()),
                    Some(&project_hut),
                    std::slice::from_ref(&online_hut),
                    now,
                ),
                ResolvedTarget::Server
            );
        }
        // Agent rooms ignore manual pins, yet inherit parent/Space runner defaults cleanly.
        assert_eq!(
            resolve_with_space_default(
                RoomKind::Agent,
                &Target::Pinned(project_hut.clone()),
                None,
                None,
                std::slice::from_ref(&online_hut),
                now,
            ),
            ResolvedTarget::Server
        );
        assert_eq!(
            resolve_with_space_default(
                RoomKind::Agent,
                &Target::Auto,
                None,
                Some(&project_hut),
                std::slice::from_ref(&online_hut),
                now,
            ),
            ResolvedTarget::Hut {
                pinned: project_hut,
                hut_label: "workstation".to_owned(),
                badge_label: "workstation \u{b7} app".to_owned(),
                online: true,
                own: false,
            }
        );
    }

    #[test]
    fn labels_lines_and_handover_keep_latest_twenty_messages() {
        assert_eq!(folder_last_part("~/src/api/"), "api");
        assert_eq!(folder_last_part("C:\\repos\\web\\"), "web");
        assert_eq!(folder_last_part("/"), "");
        assert_eq!(
            badge_label("workstation", "~/src/api"),
            "workstation \u{b7} api"
        );
        assert_eq!(badge_label("workstation", "/"), "workstation");
        assert_eq!(
            changed_line(&ResolvedTarget::Server),
            "Now running on the server."
        );
        assert_eq!(
            changed_line(&ResolvedTarget::Hut {
                pinned: Pinned {
                    machine: "workstation".to_owned(),
                    cwd: "~/src/api".to_owned(),
                    worktree: false,
                },
                hut_label: "workstation".to_owned(),
                badge_label: "workstation \u{b7} api".to_owned(),
                online: true,
                own: true,
            }),
            "Now running on workstation, in api."
        );
        assert_eq!(
            waiting_banner("Workstation"),
            "Waiting for Workstation to come online"
        );
        assert_eq!(
            dropped_mid_turn_line("Workstation"),
            "Workstation dropped off; its turn carries on there"
        );
        assert_eq!(unattended_waiting_event(&[]), None);
        assert_eq!(
            unattended_waiting_event(&[("api".to_owned(), "Workstation".to_owned())]).as_deref(),
            Some("These rooms have updates waiting for an offline hut: api (on Workstation).")
        );

        let msgs: Vec<(String, String)> = (1..=25)
            .map(|i| ("User".to_owned(), format!("msg {i}")))
            .collect();
        let handover = handover_prompt(&msgs);
        assert!(!handover.contains("msg 5\n"));
        assert!(handover.contains("User: msg 6\n"));
        assert!(handover.contains("User: msg 25\n"));
        let _ = SignedDuration::ZERO;
    }
}
