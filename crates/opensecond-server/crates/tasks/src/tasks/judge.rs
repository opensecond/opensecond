//! The judge model interface shared between task filter parsing and the server's ask guard.

use std::fmt;

use futures_util::future::BoxFuture;

/// The judge model: one turn, no tools, its instructions and the prompt in, its text out.
pub trait Judge: fmt::Debug + Send + Sync {
    /// Whether there is a judge to ask: without one the guard is off.
    fn on(&self) -> bool {
        true
    }

    /// The judge's answer to `prompt` under `rules`; none when it couldn't answer.
    fn judge<'a>(&'a self, rules: &'a str, prompt: &'a str) -> BoxFuture<'a, Option<String>>;
}

/// No judge: the guard is off, and every ask reaches the owner.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoJudge;

impl Judge for NoJudge {
    fn on(&self) -> bool {
        false
    }

    fn judge<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }
}
