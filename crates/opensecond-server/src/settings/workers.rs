//! Legacy `taskStart` / `taskStop` settings actions.
//!
//! Core owns no task workers; worker orchestration lives in the `tasks` microkernel plugin.

use opensecond_core::task::TaskId;
use serde_json::Value;

use super::{Action, ActionContext, ActionError, Body};

fn task_id(body: &Body, key: &str) -> Option<TaskId> {
    let Value::Number(id) = body.get(key)? else {
        return None;
    };
    id.as_i64()
        .or_else(|| {
            id.as_f64().filter(|n| n.fract() == 0.0).map(|n| {
                #[expect(clippy::cast_possible_truncation, reason = "a whole task id")]
                let id = n as i64;
                id
            })
        })
        .map(TaskId::new)
}

/// `{ taskStart: <id> }`: starts a task's worker (refused in Core; managed by the tasks plugin).
#[derive(Clone, Copy, Debug)]
pub(super) struct TaskStart;

impl Action for TaskStart {
    fn key(&self) -> &'static str {
        "taskStart"
    }

    fn needs_device(&self) -> bool {
        true
    }

    fn apply(
        &self,
        _ctx: &ActionContext,
        body: &Body,
    ) -> impl Future<Output = Result<(), ActionError>> {
        let Some(_id) = task_id(body, "taskStart") else {
            return std::future::ready(Ok(()));
        };
        std::future::ready(Err(ActionError::Refused(
            "task workers are managed by the tasks plugin".to_owned(),
        )))
    }
}

/// `{ taskStop: <id> }`: stops a task's worker (refused in Core; managed by the tasks plugin).
#[derive(Clone, Copy, Debug)]
pub(super) struct TaskStop;

impl Action for TaskStop {
    fn key(&self) -> &'static str {
        "taskStop"
    }

    fn apply(
        &self,
        _ctx: &ActionContext,
        body: &Body,
    ) -> impl Future<Output = Result<(), ActionError>> {
        let Some(_id) = task_id(body, "taskStop") else {
            return std::future::ready(Ok(()));
        };
        std::future::ready(Err(ActionError::Refused(
            "task workers are managed by the tasks plugin".to_owned(),
        )))
    }
}
