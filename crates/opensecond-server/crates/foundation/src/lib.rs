//! Layer 0 shared foundation primitives for `opensecond-server` and its internal sub-crates.

use std::fmt;

pub mod activity;
pub mod convert;
pub mod display;
pub mod ember_name;
pub mod family_lookup;
pub mod http;
pub mod live;
pub mod presence;
pub mod private;
pub mod quiet;
pub mod state_version;
pub mod web_client;

/// An error and its sources, joined with `": "`, for a log line (`%CauseChain(&error)`).
pub struct CauseChain<'a>(pub &'a dyn std::error::Error);

impl fmt::Debug for CauseChain<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CauseChain")
            .field(&self.0.to_string())
            .finish()
    }
}

impl fmt::Display for CauseChain<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)?;
        let mut source = self.0.source();
        while let Some(cause) = source {
            write!(f, ": {cause}")?;
            source = cause.source();
        }
        Ok(())
    }
}

/// Formats `error` and its chain of causes, joined with `": "`.
#[must_use]
pub fn error_chain(error: &dyn std::error::Error) -> String {
    CauseChain(error).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Outer(std::io::Error);

    impl fmt::Display for Outer {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("outer failed")
        }
    }

    impl std::error::Error for Outer {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn error_chain_joins_sources() {
        let err = Outer(std::io::Error::other("inner boom"));
        assert_eq!(error_chain(&err), "outer failed: inner boom");
    }
}
