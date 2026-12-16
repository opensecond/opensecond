//! Guided engine setup: a device that can't run a model yet (the Antigravity CLI, Claude Code or
//! the Codex CLI missing, or not signed in) gets it installed, configured, checked and signed in
//! from the apps, with no terminal. A Space selected before signing in binds the new account to it
//! once it is ready. `POST /api/runners/{machine}/setup-engine` starts a job,
//! `GET /api/runners/{machine}/setup-engine/{jobId}` follows its steps.
//!
//! The apps also forward their sign-in for Ember Lite, which guided setup and Focus ask:
//! `PUT /api/account/lite-token` (held in memory on the server, never saved).

use serde::{Deserialize, Serialize};

use crate::ids::MachineId;
use crate::time::Timestamp;

/// The engine a model needs on a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum SetupEngine {
    /// The older name of [`SetupEngine::Antigravity`]: the same `agy` command line, kept so
    /// apps that send `acp` keep working.
    Acp,
    /// Claude Code (`claude`).
    Claude,
    /// The Codex command line (`codex`), signed in with `codex login`. The command-line engine
    /// only: no chat app account is set up here.
    Codex,
    /// The Antigravity command line (`agy`), which runs Gemini's models over the Agent Client
    /// Protocol.
    Antigravity,
}

impl SetupEngine {
    /// The engine as people know it (`Gemini`, `Claude`, `Codex`, `Antigravity`).
    #[must_use]
    pub const fn product(self) -> &'static str {
        match self {
            Self::Acp => "Gemini",
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
        }
    }

    /// What gets installed (`Gemini CLI`, `Claude Code`, `Codex CLI`, `Antigravity CLI (agy)`).
    #[must_use]
    pub const fn tool(self) -> &'static str {
        match self {
            Self::Acp => "Gemini CLI",
            Self::Claude => "Claude Code",
            Self::Codex => "Codex CLI",
            Self::Antigravity => "Antigravity CLI (agy)",
        }
    }

    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Acp => "acp",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    /// The engine the device's runner sets up (`acp` for Antigravity), which is also the
    /// provider driver the signed-in account shows up as.
    #[must_use]
    pub const fn runner_engine(self) -> &'static str {
        match self {
            Self::Acp | Self::Antigravity => "acp",
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

/// Why a setup stopped, for the apps to act on without reading the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum EngineSetupErrorCode {
    /// The command line wasn't found after installing it.
    CliNotFound,
    /// Installing it failed.
    InstallFailed,
    /// The sign-in failed.
    LoginFailed,
    /// The sign-in wasn't finished in time.
    LoginTimeout,
    /// The sign-in was cancelled.
    LoginCancelled,
    /// The command line can't sign in with a device code here.
    DeviceAuthUnavailable,
    /// It finished, but the account isn't signed in.
    NotSignedIn,
    /// A selected Space doesn't exist.
    UnknownSpace,
    /// The device's runner couldn't be reached.
    RunnerUnreachable,
}

impl EngineSetupErrorCode {
    /// Every code.
    pub const ALL: [Self; 9] = [
        Self::CliNotFound,
        Self::InstallFailed,
        Self::LoginFailed,
        Self::LoginTimeout,
        Self::LoginCancelled,
        Self::DeviceAuthUnavailable,
        Self::NotSignedIn,
        Self::UnknownSpace,
        Self::RunnerUnreachable,
    ];

    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CliNotFound => "cli_not_found",
            Self::InstallFailed => "install_failed",
            Self::LoginFailed => "login_failed",
            Self::LoginTimeout => "login_timeout",
            Self::LoginCancelled => "login_cancelled",
            Self::DeviceAuthUnavailable => "device_auth_unavailable",
            Self::NotSignedIn => "not_signed_in",
            Self::UnknownSpace => "unknown_space",
            Self::RunnerUnreachable => "runner_unreachable",
        }
    }

    /// The code named `word`, as a runner reports it.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|code| code.as_str() == word)
    }
}

/// `POST /api/runners/{machine}/setup-engine`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct EngineSetupRequest {
    /// What to set up.
    pub engine: SetupEngine,
    /// The Space the account it signs in is bound to once it is ready, selected before signing
    /// in. With [`EngineSetupRequest::spaces`], both count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<i64>,
    /// The Spaces the account it signs in is bound to once it is ready. None, and no
    /// `spaceId`: the account keeps the default (the Personal Space).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spaces: Option<Vec<i64>>,
}

impl EngineSetupRequest {
    /// A request for `engine` with no Space selected.
    #[must_use]
    pub const fn new(engine: SetupEngine) -> Self {
        Self {
            engine,
            space_id: None,
            spaces: None,
        }
    }

    /// Every selected Space, `spaceId` first, each once.
    #[must_use]
    pub fn wanted_spaces(&self) -> Vec<i64> {
        let mut out = Vec::new();
        for id in self.space_id.iter().chain(self.spaces.iter().flatten()) {
            if !out.contains(id) {
                out.push(*id);
            }
        }
        out
    }
}

/// Where a setup job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum EngineSetupState {
    /// Still going.
    Running,
    /// Installed, checked, and the device's models are unlocked.
    Ready,
    /// Installed; the owner signs in with [`EngineSetupJob::sign_in_url`] to finish.
    SignIn,
    /// Stopped; [`EngineSetupJob::message`] says why.
    Failed,
}

/// Where one step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum EngineSetupStepState {
    /// Not started.
    Todo,
    /// Going now.
    Doing,
    /// Finished.
    Done,
    /// It failed.
    Failed,
    /// Not needed.
    Skipped,
}

/// One step of a setup job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct EngineSetupStep {
    /// `check`, `install`, `configure`, `verify` or `finish`.
    pub id: String,
    /// The step in plain words (`Installing Gemini CLI`).
    pub title: String,
    /// Where it is.
    pub state: EngineSetupStepState,
    /// One line more, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// A guided setup job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct EngineSetupJob {
    /// Its id.
    pub job_id: String,
    /// The device.
    pub machine: MachineId,
    /// The device's name for people.
    pub device_label: String,
    /// What is set up.
    pub engine: SetupEngine,
    /// Where it is.
    pub state: EngineSetupState,
    /// Its steps, in order.
    pub steps: Vec<EngineSetupStep>,
    /// Where the owner signs in, when [`EngineSetupState::SignIn`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in_url: Option<String>,
    /// The one-time code the owner types on [`EngineSetupJob::sign_in_url`], when the sign-in
    /// takes one (Codex's device sign-in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in_code: Option<String>,
    /// What happened, in one plain sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Why it stopped, when [`EngineSetupState::Failed`] and the reason is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<EngineSetupErrorCode>,
    /// The Spaces the account is bound to once it is ready (empty: the default).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spaces: Vec<i64>,
    /// When it started.
    pub started_at: Timestamp,
    /// When it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<Timestamp>,
}

/// `PUT /api/account/lite-token`: the app's fresh sign-in, or none on sign-out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LiteTokenRequest {
    /// The token; none or blank forgets the one held.
    #[serde(default)]
    pub token: Option<String>,
}

/// `PUT /api/account/lite-token`'s answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "camelCase")]
pub struct LiteTokenReply {
    /// Whether the server holds a fresh sign-in now.
    pub signed_in: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names() {
        assert_eq!(
            serde_json::to_string(&SetupEngine::Acp).unwrap(),
            r#""acp""#
        );
        assert_eq!(
            serde_json::to_string(&EngineSetupState::SignIn).unwrap(),
            r#""sign_in""#
        );
        let job = EngineSetupJob {
            job_id: "j1".to_owned(),
            machine: serde_json::from_str(r#""workstation""#).unwrap(),
            device_label: "Workstation".to_owned(),
            engine: SetupEngine::Acp,
            state: EngineSetupState::Running,
            steps: vec![EngineSetupStep {
                id: "check".to_owned(),
                title: "Checking Workstation".to_owned(),
                state: EngineSetupStepState::Doing,
                detail: None,
            }],
            sign_in_url: None,
            sign_in_code: None,
            message: None,
            error_code: None,
            spaces: Vec::new(),
            started_at: Timestamp::new("2026-12-09T10:00:00Z"),
            finished_at: None,
        };
        let value = serde_json::to_value(&job).unwrap();
        assert_eq!(value["jobId"], "j1");
        assert_eq!(value["deviceLabel"], "Workstation");
        assert!(value.get("signInUrl").is_none());
        assert!(value.get("errorCode").is_none());
        assert!(value.get("spaces").is_none());
        let back: EngineSetupJob = serde_json::from_value(value).unwrap();
        assert_eq!(back, job);
    }

    #[test]
    fn codex_and_antigravity_are_their_own_engines() {
        for (engine, wire, runner) in [
            (SetupEngine::Codex, "codex", "codex"),
            (SetupEngine::Antigravity, "antigravity", "acp"),
            (SetupEngine::Acp, "acp", "acp"),
            (SetupEngine::Claude, "claude", "claude"),
        ] {
            assert_eq!(serde_json::to_value(engine).unwrap(), wire);
            assert_eq!(engine.as_str(), wire);
            assert_eq!(engine.runner_engine(), runner);
            let back: SetupEngine = serde_json::from_value(serde_json::json!(wire)).unwrap();
            assert_eq!(back, engine);
        }
        assert_eq!(SetupEngine::Codex.tool(), "Codex CLI");
        assert_eq!(SetupEngine::Antigravity.tool(), "Antigravity CLI (agy)");
    }

    #[test]
    fn error_codes_round_trip() {
        for code in EngineSetupErrorCode::ALL {
            assert_eq!(EngineSetupErrorCode::parse(code.as_str()), Some(code));
            assert_eq!(serde_json::to_value(code).unwrap(), code.as_str());
        }
        assert_eq!(
            serde_json::to_value(EngineSetupErrorCode::DeviceAuthUnavailable).unwrap(),
            "device_auth_unavailable"
        );
        assert_eq!(EngineSetupErrorCode::parse("nope"), None);
    }

    #[test]
    fn a_request_names_its_spaces_once() {
        let request: EngineSetupRequest =
            serde_json::from_value(serde_json::json!({ "engine": "codex" })).unwrap();
        assert_eq!(request, EngineSetupRequest::new(SetupEngine::Codex));
        assert_eq!(request.wanted_spaces(), Vec::<i64>::new());
        let request: EngineSetupRequest = serde_json::from_value(
            serde_json::json!({ "engine": "codex", "spaceId": 2, "spaces": [3, 2] }),
        )
        .unwrap();
        assert_eq!(request.wanted_spaces(), vec![2, 3]);
    }
}
