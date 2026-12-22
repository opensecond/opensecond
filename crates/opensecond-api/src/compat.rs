//! How a server and a client of different ages tell whether they work together.
//!
//! The state and the health check carry [`API_VERSION`] and [`MIN_CLIENT_API_VERSION`]; the
//! state also lists [`FEATURES`]. Two rules follow:
//!
//! - **A number changes only on a break.** An additive change (a field, a route, a word) changes
//!   neither number. [`API_VERSION`] rises when this contract changes in a way older clients
//!   can't read, and [`MIN_CLIENT_API_VERSION`] when the server stops serving them. A client is
//!   too old when its own version is below the server's `minApiVersion`; a server is too old when
//!   its `apiVersion` is below the lowest the client still reads.
//! - **A capability is asked for by name, never guessed from a number.** A client looks for the
//!   name in `features` and otherwise does without.
//!
//! A server from before the handshake sends none of this: it reads as version
//! [`UNSTATED_API_VERSION`] with no named features.

/// The version of this contract.
pub const API_VERSION: u32 = 1;

/// The lowest contract version a client may have been built for and still be served.
pub const MIN_CLIENT_API_VERSION: u32 = 1;

/// The version a server that doesn't state one has.
pub const UNSTATED_API_VERSION: u32 = 1;

/// Each room's row carries its roster (`agents`), and `PUT /api/rooms/{id}/agents` replaces it.
pub const FEATURE_SCOPE_ROSTERS: &str = "scope_rosters";

/// `GET` and `PUT /api/privacy/intake`: what stays local and where intake is routed.
pub const FEATURE_INTAKE_PRIVACY: &str = "intake_privacy";

/// A browser the assistant handed over and no device has taken yet says so: `browser.device`
/// is empty rather than left out ([`crate::browser::BrowserInfo::is_unclaimed`]).
pub const FEATURE_BROWSER_HANDBACK_UNCLAIMED: &str = "browser_handback_unclaimed";

/// An agent's brain has two roles, its own turns (`primary`) and the threads and task runs it
/// starts (`work`), may run event turns at low effort
/// ([`crate::compute::AgentBrainView::low_effort_events`]), and may stay locked to its selected
/// provider ([`crate::compute::AgentBrainView::strict_provider`]).
pub const FEATURE_AGENT_BRAIN_ROLES: &str = "agent_brain_roles";

/// `POST` and `DELETE /api/push/live-activity`: the server starts, updates and ends the live
/// activities on a phone's lock screen by push ([`crate::live_activity`]).
pub const FEATURE_LIVE_ACTIVITIES: &str = "live_activities";

/// Zero-open-ports cloud VM lifecycle controls (`/api/cloud/vms/*`, [`crate::cloud_vm`]).
pub const FEATURE_CLOUD_VM: &str = "cloud_vm";

/// Live-screen session lifecycle, single-use viewer tokens, and `Selkies` signaling
/// (`/api/screen/sessions/*`, [`crate::live_screen`]).
pub const FEATURE_LIVE_SCREEN: &str = "live_screen";

/// Canonical `/api/threads/*` HTTP API and converged `ThreadStatus` / `ExecutionActivity`
/// projection fields ([`crate::canonical_threads`]).
pub const FEATURE_CANONICAL_THREADS: &str = "canonical_threads";

/// Every capability this version of the server has, as the state's `features` lists them.
pub const FEATURES: &[&str] = &[
    FEATURE_SCOPE_ROSTERS,
    FEATURE_INTAKE_PRIVACY,
    FEATURE_BROWSER_HANDBACK_UNCLAIMED,
    FEATURE_AGENT_BRAIN_ROLES,
    FEATURE_LIVE_ACTIVITIES,
    FEATURE_CLOUD_VM,
    FEATURE_LIVE_SCREEN,
    FEATURE_CANONICAL_THREADS,
];

/// [`FEATURES`], as the state carries them.
#[must_use]
pub fn features() -> Vec<String> {
    FEATURES.iter().map(|&name| name.to_owned()).collect()
}

/// [`UNSTATED_API_VERSION`], for the fields an older server leaves out.
pub(crate) const fn unstated() -> u32 {
    UNSTATED_API_VERSION
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{API_VERSION, FEATURES, MIN_CLIENT_API_VERSION, UNSTATED_API_VERSION, features};

    #[test]
    fn the_versions_are_in_order() {
        const {
            assert!(UNSTATED_API_VERSION <= MIN_CLIENT_API_VERSION);
            assert!(MIN_CLIENT_API_VERSION <= API_VERSION);
        }
    }

    #[test]
    fn each_feature_is_one_snake_case_name() {
        let names: BTreeSet<&str> = FEATURES.iter().copied().collect();
        assert_eq!(names.len(), FEATURES.len(), "no name twice");
        assert!(names.iter().all(|name| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        }));
        assert_eq!(features(), FEATURES);
    }
}
