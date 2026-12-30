//! Parsing helpers for runner accounts, engines, transcript steps, session metadata, and queries.

use jiff::Timestamp;
use opensecond_api as api;
use opensecond_api::wire::session_meta;
use opensecond_core::RoomId;
use opensecond_core::account::AccountUse;
use opensecond_core::runner::clip;
use opensecond_core::task::TaskId;
use opensecond_core::thread::CodingThread;
use serde_json::{Map, Value};

use super::types::{DirectSession, RunnerEngines, SessionError};
use crate::services::runner_api::by;
use crate::services::tasks::TaskError;

/// A transcript step as one plain line (`None` for one that says nothing).
pub(super) fn step_line(step: &Value) -> Option<String> {
    let field = |key: &str| text(step, key).unwrap_or_default();
    Some(match field("kind").as_str() {
        "user" => format!(
            "[{}] {}",
            text(step, "by").unwrap_or_else(|| by::ASSISTANT.to_owned()),
            clip(&field("text"), 1500)
        ),
        "text" => format!("[agent] {}", clip(&field("text"), 2000)),
        "tool" => {
            let summary = text(step, "summary")
                .filter(|summary| !summary.is_empty())
                .map_or_default(|summary| format!(": {}", clip(&summary, 160)));
            format!("  · {}{summary}", js(step.get("doing")))
        }
        "result" => {
            if !truthy(step.get("error")) {
                return None;
            }
            format!("    ! {}", clip(&field("text"), 300))
        }
        "end" => format!("— turn {} {}", js(step.get("n")), js(step.get("outcome"))),
        "question" => {
            let questions = step
                .get("questions")
                .and_then(Value::as_array)
                .map_or_default(|questions| {
                    questions
                        .iter()
                        .map(|question| {
                            let options = question
                                .get("options")
                                .and_then(Value::as_array)
                                .map_or_default(|options| {
                                    options
                                        .iter()
                                        .map(|option| text(option, "label").unwrap_or_default())
                                        .collect::<Vec<_>>()
                                        .join(" / ")
                                });
                            format!("{} ({options})", js(question.get("question")))
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                });
            format!("[the agent asks the person] {questions}")
        }
        _ => format!("({})", clip(&field("text"), 200)),
    })
}

/// A value as a JavaScript template prints it: `undefined` when it isn't there.
pub(super) fn js(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

/// A runner's account as it listed it; its login is never kept.
pub(super) fn account_of(machine: &str, item: &Value) -> Option<AccountUse> {
    let id = text(item, "id").filter(|id| !id.is_empty())?;
    let mut account = AccountUse::new(machine, id.clone(), text(item, "name").unwrap_or(id));
    if let Some(provider) = text(item, "provider").filter(|provider| !provider.is_empty()) {
        account.provider = provider;
    }
    if let Some(scope) = text(item, "scope") {
        account.scope = scope;
    }
    account.opt_in = item.get("optIn").and_then(Value::as_bool) == Some(true);
    account.enabled = item.get("enabled").and_then(Value::as_bool) != Some(false);
    account.logged_in = item.get("loggedIn").and_then(Value::as_bool) == Some(true);
    account.rank = item.get("order").and_then(Value::as_i64);
    account.email = text(item, "email");
    account.plan = text(item, "plan");
    account.used5h = item.get("used5h").and_then(Value::as_f64);
    account.used7d = item.get("used7d").and_then(Value::as_f64);
    let when = |key: &str| text(item, key).and_then(|at| at.parse::<Timestamp>().ok());
    account.resets5h = when("resets5h");
    account.resets7d = when("resets7d");
    account.limited_until = when("limitedUntil");
    account.limited_why = text(item, "limitedWhy");
    account.checked = when("checked");
    account.error = text(item, "error");
    Some(account)
}

pub(super) fn parse_engines(answer: &Value, accounts: &[AccountUse]) -> RunnerEngines {
    let advert = engine_infos(answer);
    let acp = advert
        .iter()
        .rfind(|engine| engine.kind == api::providers::ProviderDriver::Acp);
    let claude_installed = advert
        .iter()
        .rfind(|engine| engine.kind == api::providers::ProviderDriver::Claude)
        .and_then(|engine| engine.installed);
    let has_claude = accounts.iter().any(|a| a.enabled && a.logged_in);
    RunnerEngines {
        acp: acp.is_some_and(|engine| engine.available),
        acp_models: acp.map_or_default(|engine| engine.models.clone()),
        claude_accounts: Some(has_claude),
        claude_installed,
        advert,
    }
}

/// The engines a runner's info or accounts answer says it has (its `engines`), read leniently.
#[must_use]
pub fn engine_infos(answer: &Value) -> Vec<api::providers::EngineInfo> {
    answer
        .get("engines")
        .and_then(Value::as_array)
        .map_or_default(|engines| engines.iter().filter_map(engine_info).collect())
}

fn engine_info(engine: &Value) -> Option<api::providers::EngineInfo> {
    let kind = engine
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|kind| !kind.is_empty())?;
    let word = |key: &str| {
        engine
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
    };
    let mut models: Vec<String> = Vec::new();
    for key in ["models", "extra"] {
        let listed = engine.get(key).and_then(Value::as_array);
        for model in listed.into_iter().flatten().filter_map(Value::as_str) {
            if !model.is_empty() && !models.iter().any(|known| known == model) {
                models.push(model.to_owned());
            }
        }
    }
    Some(api::providers::EngineInfo {
        kind: api::providers::ProviderDriver::from(kind),
        available: engine.get("available").and_then(Value::as_bool) == Some(true),
        installed: engine.get("installed").and_then(Value::as_bool),
        version: word("version"),
        command: word("command"),
        models,
    })
}

/// The account `id`'s name: `machine`'s runner's, else another runner's, else the id.
pub(crate) fn name_in(accounts: &[AccountUse], machine: &str, id: &str) -> String {
    accounts
        .iter()
        .find(|account| account.machine == machine && account.id == id)
        .or_else(|| accounts.iter().find(|account| account.id == id))
        .map_or_else(|| id.to_owned(), |account| account.name.clone())
}

/// The room a session belongs to. Rooms don't carry projects yet, so every session is Main's.
pub(super) fn room_of(_thread: &CodingThread) -> RoomId {
    RoomId::MAIN
}

/// `key`'s text in `value` (a string, or another value as JSON writes it; `None` for null or
/// missing).
pub(crate) fn text(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// The task a session's meta names (`meta.task`).
pub(super) fn task_in(session: &Value) -> Option<TaskId> {
    let named = session.pointer(&format!("/meta/{}", session_meta::TASK))?;
    let number = match named {
        Value::Number(n) => n.as_i64(),
        Value::String(text) => {
            let text = text.trim();
            text.strip_prefix(opensecond_core::task::wire::KEY_PREFIX)
                .unwrap_or(text)
                .parse()
                .ok()
        }
        _ => None,
    }?;
    (number > 0).then(|| TaskId::new(number))
}

/// Whether a JSON value is truthy, as JavaScript reads it.
pub(crate) fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

/// The runner's body for the person's new session `ask`.
pub(super) fn direct_body(ask: &DirectSession) -> Map<String, Value> {
    let mut body = Map::new();
    body.insert("cwd".to_owned(), Value::String(ask.cwd.clone()));
    body.insert("project".to_owned(), Value::Null);
    for (key, value) in [
        ("account", &ask.account),
        ("model", &ask.model),
        ("effort", &ask.effort),
    ] {
        if let Some(value) = value.as_ref().filter(|value| !value.is_empty()) {
            body.insert(key.to_owned(), Value::String(value.clone()));
        }
    }
    if ask
        .worktree
        .as_ref()
        .is_some_and(|worktree| truthy(Some(worktree)))
    {
        body.insert(
            "worktree".to_owned(),
            ask.worktree.clone().unwrap_or(Value::Null),
        );
    }
    body
}

/// Whether `model` runs on an ACP agent, not Claude Code.
#[must_use]
pub fn is_acp_model(model: &str, acp_models: &[String]) -> bool {
    crate::services::providers::runs_on_acp(model, acp_models)
}

/// A task call's failure as a session operation's.
pub(super) fn task_error(error: TaskError) -> SessionError {
    match error {
        TaskError::Db(error) => SessionError::Database(error),
        other @ TaskError::Refused(_) => SessionError::Refused(other.to_string()),
    }
}

/// An answer as an object (anything else is `{}`).
pub(super) fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// `pairs` as a form-encoded query.
pub(crate) fn form(pairs: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

/// Whether `id` is a runner session's id as the runners make them: `r-` and 8 hex digits.
#[must_use]
pub fn is_session_id(id: &str) -> bool {
    id.strip_prefix("r-")
        .is_some_and(|hex| hex.len() == 8 && hex.bytes().all(is_lower_hex))
}

/// Whether `b` is a hex digit, lowercase.
pub(super) fn is_lower_hex(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}
