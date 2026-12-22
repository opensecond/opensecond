//! Shared Mac helper command, health, and error types exchanged across the microkernel and
//! built-in plugins (`calls`, `hands`, `messaging`).

use std::time::Duration;

/// How long starting a call's recording waits for the helper.
const RECORD_START_WAIT: Duration = Duration::from_secs(20);
/// How long stopping a recording waits for the helper (it sends the tracks first).
const RECORD_STOP_WAIT: Duration = Duration::from_secs(30);
/// How long asking whether it records waits for the helper.
const RECORD_STATUS_WAIT: Duration = Duration::from_secs(8);

/// What the Mac's call recorder is asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecorderCommand {
    /// Start recording (the body names the call: `{ id, title }`).
    Start,
    /// Stop, and send the tracks to the server.
    Stop,
    /// Say whether it records.
    Status,
}

impl RecorderCommand {
    /// The helper's path for it.
    #[must_use]
    pub const fn path(self) -> &'static str {
        match self {
            Self::Start => "/record/start",
            Self::Stop => "/record/stop",
            Self::Status => "/record/status",
        }
    }

    /// How long the helper is waited for.
    #[must_use]
    pub const fn wait(self) -> Duration {
        match self {
            Self::Start => RECORD_START_WAIT,
            Self::Stop => RECORD_STOP_WAIT,
            Self::Status => RECORD_STATUS_WAIT,
        }
    }
}

/// Why the helper did not do what was asked.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MacError {
    /// No helper is configured on this server.
    #[error("No Mac helper is set up on this server. Nothing was done.")]
    NotSetUp,
    /// The helper didn't answer: it is off, or the Mac is asleep or off the network.
    #[error(
        "The Mac helper isn't answering (it's off, or the Mac is asleep or away from the \
         network). Nothing was done."
    )]
    Unreachable(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The helper answered with a refusal; its words, or its status when it gave none.
    #[error("{0}")]
    Refused(String),
}

/// What the helper says of the Mac's health.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MacHealth {
    /// The screen is locked.
    pub locked: bool,
    /// Seconds since the last mouse or key input, when the helper says.
    pub idle: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_commands_and_errors_keep_wire_contract() {
        assert_eq!(RecorderCommand::Start.path(), "/record/start");
        assert_eq!(RecorderCommand::Stop.path(), "/record/stop");
        assert_eq!(RecorderCommand::Status.path(), "/record/status");
        assert_eq!(RecorderCommand::Start.wait(), Duration::from_secs(20));
        assert_eq!(RecorderCommand::Stop.wait(), Duration::from_secs(30));
        assert_eq!(RecorderCommand::Status.wait(), Duration::from_secs(8));

        assert_eq!(
            MacError::NotSetUp.to_string(),
            "No Mac helper is set up on this server. Nothing was done."
        );
        assert_eq!(
            MacError::Unreachable(Box::new(std::io::Error::other("down"))).to_string(),
            "The Mac helper isn't answering (it's off, or the Mac is asleep or away from the \
             network). Nothing was done."
        );
        assert_eq!(MacError::Refused("busy".to_owned()).to_string(), "busy");
    }
}
