//! The coding-thread app's tool answers, read into typed values. Envelope decoding and
//! `isError` unwrapping live in `opensecond_mcp_client`. A field the app may leave out is
//! optional here; one it must send is required, so an answer that renames it is an error, not an
//! empty value.

use opensecond_core::thread::ActivityItem;
use serde::Deserialize;
use serde_json::Value;

use super::{ListedThread, Sent, ThreadPage};

/// What the project list tool answers.
#[derive(Debug, Deserialize)]
pub(super) struct ProjectList {
    /// Every project.
    pub(super) projects: Vec<Project>,
}

/// A project, as listed.
#[derive(Debug, Deserialize)]
pub(super) struct Project {
    /// Its id, as the app gave it (sent back as is to list its threads).
    pub(super) id: Value,
    /// Its title.
    #[serde(default)]
    pub(super) title: Option<String>,
}

/// What the thread list tool answers.
#[derive(Debug, Deserialize)]
pub(super) struct ThreadList {
    threads: Vec<ThreadEntry>,
}

/// A thread, as listed.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadEntry {
    thread_id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    parent_thread_id: Option<String>,
}

impl ThreadList {
    /// The threads, in the project titled `project`.
    pub(super) fn into_listed(self, project: &str) -> impl Iterator<Item = ListedThread> {
        self.threads.into_iter().map(move |thread| ListedThread {
            id: thread.thread_id,
            title: thread.title.unwrap_or_default(),
            project: project.to_owned(),
            status: thread.status.unwrap_or_default(),
            updated_at: thread.updated_at.unwrap_or_default(),
            parent: thread.parent_thread_id,
        })
    }
}

/// What the thread read tool answers.
#[derive(Debug, Default, Deserialize)]
pub(super) struct ReadAnswer {
    #[serde(default)]
    thread: Option<ThreadHead>,
    #[serde(default)]
    items: Vec<Item>,
}

/// What a read says of the thread itself.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadHead {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    item_count: Option<f64>,
}

/// One of a thread's items.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

impl ReadAnswer {
    /// The answer as a page.
    pub(super) fn into_page(self) -> ThreadPage {
        let (title, status, updated_at, item_count) = match self.thread {
            Some(head) => (
                head.title,
                head.status,
                head.updated_at,
                head.item_count.map_or(0, whole_count),
            ),
            None => (None, None, None, 0),
        };
        ThreadPage {
            title,
            status,
            updated_at,
            item_count,
            items: self
                .items
                .into_iter()
                .map(|item| ActivityItem {
                    kind: item.kind,
                    title: item.title,
                    text: item.text.unwrap_or_default(),
                    at: item.updated_at,
                })
                .collect(),
        }
    }
}

/// A count the app wrote as a JSON number: a positive one as a whole number (a fraction rounds
/// down), anything else 0.
fn whole_count(count: f64) -> u64 {
    if count > 0.0 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a positive count, whole in practice; a fraction rounds down"
        )]
        let whole = count as u64;
        whole
    } else {
        0
    }
}

/// What the thread send tool answers.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SendAnswer {
    #[serde(default)]
    run_id: Option<Value>,
    #[serde(default)]
    run: Option<RunRef>,
    #[serde(default)]
    queued: Option<Value>,
    #[serde(default)]
    mode: Option<String>,
}

/// The run a message became, when the app answers it nested.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunRef {
    #[serde(default)]
    run_id: Option<Value>,
}

impl SendAnswer {
    /// What the app said, as the server keeps it.
    pub(super) fn into_sent(self) -> Sent {
        let run_id = self
            .run_id
            .or_else(|| self.run.and_then(|run| run.run_id))
            .filter(|id| !id.is_null())
            .map(|id| id.as_str().map_or_else(|| id.to_string(), str::to_owned));
        let queued =
            self.queued.as_ref().is_some_and(truthy) || self.mode.as_deref() == Some("queue");
        Sent { run_id, queued }
    }
}

/// Whether a JSON value counts as set (JavaScript's truthiness).
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(set) => *set,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use opensecond_mcp_client::{
        HttpResponse, RequestId, decode_http_response, decode_tool_result, parse_tool_result,
    };
    use serde::de::DeserializeOwned;
    use serde_json::json;

    use super::*;
    use crate::services::coding_app::CodingAppError;
    use crate::services::coding_app::transport::map_error;

    fn decode<T: DeserializeOwned>(machine: &str, body: &str) -> Result<T, CodingAppError> {
        let id = RequestId::Number(1);
        let response = HttpResponse::new(200, body);
        let rpc = decode_http_response(&response, &id)
            .and_then(opensecond_mcp_client::JsonRpcResponse::into_result)
            .and_then(parse_tool_result)
            .map_err(|err| map_error(machine, err.into()))?;
        decode_tool_result(&rpc).map_err(|err| map_error(machine, err))
    }

    fn result_of(value: &Value) -> String {
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "content": [{ "type": "text", "text": value.to_string() }] }
        })
        .to_string()
    }

    #[test]
    fn a_result_is_read_from_json_or_an_event_stream() {
        let body = result_of(&json!({ "projects": [{ "id": "p1", "title": "Example" }] }));
        let listed: ProjectList = decode("m", &body).unwrap();
        assert_eq!(listed.projects[0].id, json!("p1"));
        let stream = format!("event: message\ndata: {body}\n\n");
        let listed: ProjectList = decode("m", &stream).unwrap();
        assert_eq!(listed.projects[0].title.as_deref(), Some("Example"));
        assert!(matches!(
            decode::<ProjectList>("m", "nonsense"),
            Err(CodingAppError::Unreachable { .. })
        ));
    }

    #[test]
    fn a_renamed_field_is_an_error_not_an_empty_value() {
        let renamed = result_of(&json!({ "threads": [{ "id": "mcp:a", "title": "Fix it" }] }));
        let error = decode::<ThreadList>("laptop", &renamed).unwrap_err();
        assert!(
            error.to_string().contains("missing field `threadId`"),
            "{error}"
        );
        let no_list = result_of(&json!({ "items": [] }));
        assert!(decode::<ProjectList>("laptop", &no_list).is_err());
        let untyped_item = result_of(&json!({ "items": [{ "kind": "user_message" }] }));
        assert!(decode::<ReadAnswer>("laptop", &untyped_item).is_err());
    }

    #[test]
    fn a_failed_tool_or_call_is_a_refusal_with_its_reason() {
        let failed = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "isError": true, "content": [{ "text":
                "{\"code\":\"thread_not_found\",\"message\":\"No such thread\"}" }] }
        });
        let error = decode::<Value>("laptop", &failed.to_string()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "laptop: thread_not_found: No such thread"
        );
        let plain = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "isError": true, "content": [{ "text": "busy" }] }
        });
        assert_eq!(
            decode::<Value>("m", &plain.to_string())
                .unwrap_err()
                .to_string(),
            "m: busy"
        );
        let bare = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "isError": true }
        });
        assert_eq!(
            decode::<Value>("m", &bare.to_string())
                .unwrap_err()
                .to_string(),
            "m: the coding-thread app refused it"
        );
        let rpc = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32601, "message": "Method not found" }
        });
        assert_eq!(
            decode::<Value>("m", &rpc.to_string())
                .unwrap_err()
                .to_string(),
            "m: Method not found"
        );
    }

    #[test]
    fn a_page_reads_its_thread_and_items() {
        let answer: ReadAnswer = serde_json::from_value(json!({
            "thread": { "title": "Fix it", "status": "running", "updatedAt": "2026-11-24T21:00:00Z", "itemCount": 12 },
            "items": [{ "type": "user_message", "text": "Fix it", "updatedAt": "2026-11-24T20:00:00Z" }],
        }))
        .unwrap();
        let page = answer.into_page();
        assert_eq!(page.title.as_deref(), Some("Fix it"));
        assert_eq!(page.item_count, 12);
        assert_eq!(page.items[0].kind, "user_message");
        assert_eq!(page.items[0].at.as_deref(), Some("2026-11-24T20:00:00Z"));
        let empty: ReadAnswer = serde_json::from_value(json!({})).unwrap();
        assert_eq!(empty.into_page(), ThreadPage::default());
    }

    #[test]
    fn a_send_names_its_run_either_way() {
        let flat: SendAnswer =
            serde_json::from_value(json!({ "runId": "run-1", "queued": true })).unwrap();
        assert_eq!(
            flat.into_sent(),
            Sent {
                run_id: Some("run-1".to_owned()),
                queued: true
            }
        );
        let nested: SendAnswer =
            serde_json::from_value(json!({ "run": { "runId": 9 }, "mode": "queue" })).unwrap();
        assert_eq!(
            nested.into_sent(),
            Sent {
                run_id: Some("9".to_owned()),
                queued: true
            }
        );
        let bare: SendAnswer = serde_json::from_value(json!({})).unwrap();
        assert_eq!(bare.into_sent(), Sent::default());
    }
}
