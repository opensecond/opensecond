//! Transcript enrichment, live stream passthrough, and plain-text session reading.

use serde_json::{Map, Value, json};

use super::RunnerService;
use super::parse::{form, js, step_line, text, truthy};
use super::types::{SessionError, SessionId};
use crate::services::runner_api::{ByteStream, Verb};

impl RunnerService {
    /// The transcript of the session `id`: the runner's, `after` the step it names and at most
    /// `limit` of them, its head with what the server knows of it added.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Malformed`] when the runner's answer has no
    /// session.
    pub async fn transcript(
        &self,
        id: &SessionId,
        after: &str,
        limit: &str,
    ) -> Result<Map<String, Value>, SessionError> {
        let machine = self.machine_of(id).await?;
        let query = form(&[("after", after), ("limit", limit)]);
        let answer = self
            .parts
            .api
            .call(
                &machine,
                Verb::Get,
                &format!("/sessions/{id}/transcript?{query}"),
                None,
            )
            .await?;
        let Value::Object(mut answer) = answer else {
            return Err(SessionError::Malformed(
                "the runner's transcript is not an object".to_owned(),
            ));
        };
        let Some(Value::Object(mut head)) = answer.remove("session") else {
            return Err(SessionError::Malformed(
                "the runner's transcript has no session".to_owned(),
            ));
        };
        head.insert("place".to_owned(), Value::String(self.place(&machine)));
        let account = head
            .get("account")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let name = self.account_name(&machine, account.as_deref()).await?;
        head.insert(
            "accountName".to_owned(),
            name.map_or(Value::Null, Value::String),
        );
        if let Some(mine) = self.parts.store.get(&machine, id.as_str()).await? {
            let accounts = self.parts.usage.all().await?;
            let room = self
                .parts
                .store
                .thread_room_of(&mine.id, Some(&mine.machine))
                .await
                .ok()
                .flatten();
            let row = self.row(&mine, &accounts, None, room);
            head.insert("accountName".to_owned(), json!(row.account_name));
            head.insert("tasks".to_owned(), json!(row.tasks));
            head.insert("doing".to_owned(), json!(row.doing));
            head.insert("project".to_owned(), json!(row.project));
            head.insert("threadRoom".to_owned(), json!(row.thread_room));
        }
        answer.insert("session".to_owned(), Value::Object(head));
        if !answer.get("events").is_some_and(Value::is_array) {
            answer.insert("events".to_owned(), Value::Array(Vec::new()));
        }
        Ok(answer)
    }

    /// The session `id`'s live stream from its runner, from the step after `after`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn live(&self, id: &SessionId, after: &str) -> Result<ByteStream, SessionError> {
        let machine = self.machine_of(id).await?;
        let after = after
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .unwrap_or(0.0);
        let path = format!(
            "/sessions/{id}/live?after={}",
            opensecond_core::machine::num(after.trunc())
        );
        Ok(self.parts.api.stream(&machine, &path).await?)
    }

    /// The `session_read` tool: the session `id`'s last `limit` steps, plainly, after a line
    /// about it.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Malformed`] when the transcript has no steps.
    pub async fn read(&self, id: &SessionId, limit: usize) -> Result<String, SessionError> {
        let machine = self.machine_of(id).await?;
        let answer = self
            .parts
            .api
            .call(
                &machine,
                Verb::Get,
                &format!("/sessions/{id}/transcript?limit={}", limit.min(400)),
                None,
            )
            .await?;
        let Some(events) = answer.get("events").and_then(Value::as_array) else {
            return Err(SessionError::Malformed(
                "the runner's transcript has no steps".to_owned(),
            ));
        };
        let lines: Vec<String> = events.iter().filter_map(step_line).collect();
        let head = answer.get("session").unwrap_or(&Value::Null);
        let account = self
            .account_name(&machine, head.get("account").and_then(Value::as_str))
            .await?
            .unwrap_or_else(|| "null".to_owned());
        let running = if truthy(head.get("running")) {
            ", running"
        } else {
            ""
        };
        let direct = if truthy(head.pointer("/meta/direct")) {
            " (the person's own session)"
        } else {
            ""
        };
        let branch = text(head, "branch")
            .filter(|branch| !branch.is_empty())
            .map_or_default(|branch| format!(" (branch {branch})"));
        Ok(format!(
            "{} [{}{running}]{direct} on the {}'s runner, account {account}, in {}{branch}\n{}",
            js(head.get("title")),
            js(head.get("status")),
            self.place(&machine),
            js(head.get("cwd")),
            lines.join("\n")
        ))
    }
}
