//! Routing a new request to its approver: the owner sees it in the apps; an external approver
//! gets a Slack DM (through the agent's bot token in the approver's workspace, with buttons
//! that prove the approver's Slack identity) and a signed call to their own app, carrying the
//! one-time link when the approver may have one. The link never goes into the DM: the agent's
//! bot is a member of it and could read it back, and a link needs no identity. Nothing is
//! routed outside without the server's public address, nor for a disabled agent: the request
//! then waits in the apps only. The agent is never shown where it went. Everything shown has
//! its invisible characters written out (`opensecond_core::approvals::shown`).

use std::collections::HashSet;

use jiff::Timestamp;
use opensecond_core::ApprovalId;
use opensecond_core::agents::{Agent, AgentId, ChannelKind};
use opensecond_core::approvals::link::{LinkNonce, link_token};
use opensecond_core::approvals::shown::{
    format_outcome, shown_summary, shown_target, shown_text, truncate_chars, visible,
};
use opensecond_core::approvals::{
    ApprovalRequest, Approver, ApproverId, ApproverRecord, NOTE_MAX, webhook,
};
use serde::Serialize;

use super::channels::{DmFile, DmMessage, SignedCall};
use super::files::{StepFile, bytes_if_unchanged};
use super::{ApprovalError, ApprovalService};
use crate::convert::timestamp_to_api;

/// How a request's approver hears of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// It waits on the owner, in the apps.
    Owner,
    /// It reached the external approver through at least one channel.
    Sent,
    /// It waits on the external approver in the apps only, for this reason.
    AppsOnly(&'static str),
    /// Delivery to the external approver failed: it waits in the apps and will be retried.
    Failed(String),
    /// The same payload was asked for before and still waits: nothing was sent again.
    AskedBefore,
}

impl Delivery {
    /// The sentence a tool answers with.
    #[must_use]
    pub fn describe(&self) -> &'static str {
        match self {
            Self::Owner => "It waits on the owner in the apps.",
            Self::Sent => "It was sent to the approver.",
            Self::AppsOnly(why) => why,
            Self::Failed(_) => {
                "Delivery to the approver failed; it waits in the apps and will be retried."
            }
            Self::AskedBefore => "It was asked for already and still waits.",
        }
    }
}

/// What an approver's app is sent when a request is made, signed with their secret.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WebhookNotice<'a> {
    id: i64,
    agent: &'a str,
    agent_name: &'a str,
    kind: &'a str,
    target: &'a str,
    summary: &'a str,
    text: Option<&'a str>,
    files: Vec<NoticeFile<'a>>,
    amount_cents: Option<u64>,
    payload_hash: String,
    expires_at: Option<String>,
    link: Option<&'a str>,
    answer_url: String,
}

/// A file as the webhook's notice lists it.
#[derive(Clone, Debug, Serialize)]
struct NoticeFile<'a> {
    name: &'a str,
    size: Option<u64>,
    sha256: String,
}

#[derive(Default)]
struct DeliveryOutcome {
    can_send_slack: bool,
    any_sent: bool,
    any_slack_sent: bool,
    slack_errors: Vec<String>,
    errors: Vec<String>,
}

impl DeliveryOutcome {
    fn record_error(&mut self, error: String) {
        if !self.errors.contains(&error) {
            self.errors.push(error);
        }
    }
}

impl ApprovalService {
    /// Sends the new `request` of `agent` to its approver(s); `files` are its files as read.
    pub(super) async fn route(
        &self,
        agent: &Agent,
        request: &ApprovalRequest,
        files: &[StepFile],
    ) -> Delivery {
        let external_ids = request.approver.external_ids();
        if external_ids.is_empty() {
            return Delivery::Owner;
        }
        let Some(public) = self.inner.public_url.clone() else {
            return Delivery::AppsOnly(
                "It waits in the apps only: this server has no public address to send it from.",
            );
        };
        if !agent.enabled {
            return Delivery::AppsOnly("It waits in the apps only: the agent is disabled.");
        }
        let slack_guard = self.try_claim_delivery(request.id);
        let mut outcome = DeliveryOutcome {
            can_send_slack: slack_guard.is_some(),
            ..DeliveryOutcome::default()
        };
        if !outcome.can_send_slack
            && self
                .inner
                .approvals
                .get(request.id)
                .await
                .ok()
                .flatten()
                .is_some_and(|fresh| fresh.shown.is_some())
        {
            outcome.any_sent = true;
            outcome.any_slack_sent = true;
        }
        for approver_id in external_ids {
            self.route_to_approver(agent, request, approver_id, files, &public, &mut outcome)
                .await;
        }
        if !outcome.any_slack_sent && !outcome.slack_errors.is_empty() {
            self.record_delivery_failure(request.id);
        }
        if outcome.any_sent {
            return Delivery::Sent;
        }
        let reason = if outcome.errors.is_empty() {
            "Delivery to the approver failed: no delivery channel is configured.".to_owned()
        } else {
            truncate_chars(&outcome.errors.join("; "), NOTE_MAX)
        };
        if let Err(error) = self
            .inner
            .approvals
            .set_pending_reason(request.id, Some(&reason))
            .await
        {
            tracing::warn!(%error, request = %request.id, "approvals: delivery failure note was not kept");
        }
        Delivery::Failed(reason)
    }

    async fn route_to_approver(
        &self,
        agent: &Agent,
        request: &ApprovalRequest,
        approver_id: &ApproverId,
        files: &[StepFile],
        public: &str,
        outcome: &mut DeliveryOutcome,
    ) {
        let record = match self.inner.agents.approver(approver_id).await {
            Ok(Some(record)) => record,
            Ok(None) => {
                tracing::warn!(
                    request = %request.id,
                    approver = %approver_id,
                    "approvals: the approver could not be found"
                );
                outcome.record_error(
                    "Delivery to the approver failed: approver could not be found".to_owned(),
                );
                return;
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    request = %request.id,
                    approver = %approver_id,
                    "approvals: the approver could not be read"
                );
                outcome.record_error(
                    "Delivery to the approver failed: approver could not be read".to_owned(),
                );
                return;
            }
        };
        let link = if record.link && record.webhook.is_some() {
            self.make_link(request, approver_id, public).await
        } else {
            None
        };
        if record.slack.is_some() && outcome.can_send_slack {
            match self.send_dm(agent, request, &record, files).await {
                Ok(()) => {
                    outcome.any_sent = true;
                    outcome.any_slack_sent = true;
                }
                Err(reason) => {
                    outcome.slack_errors.push(reason.clone());
                    outcome.record_error(reason);
                }
            }
        }
        if record.webhook.is_some() {
            match self
                .call_webhook(agent, request, &record, public, link.as_deref())
                .await
            {
                Ok(()) => outcome.any_sent = true,
                Err(reason) => outcome.record_error(reason),
            }
        }
    }

    /// A one-time link to `request`'s page for `approver`: its nonce kept (hashed), the token
    /// signed with the link key (made on first use). None when it could not be made.
    async fn make_link(
        &self,
        request: &ApprovalRequest,
        approver: &ApproverId,
        public: &str,
    ) -> Option<String> {
        let made = async {
            let nonce = LinkNonce::generate(self.inner.random.as_ref())
                .map_err(super::secrets::SecretError::from)?;
            let key = self
                .inner
                .secrets
                .link_key_or_new(self.inner.random.as_ref())
                .await?;
            if !self
                .inner
                .approvals
                .add_link_nonce(request.id, approver, &nonce.hash())
                .await?
            {
                return Ok::<_, ApprovalError>(None);
            }
            let expires = request
                .expires_at()
                .unwrap_or_else(|| self.inner.clock.now());
            let token = link_token(&key, request.id, &request.payload_hash, expires, &nonce);
            Ok(Some(format!("{public}/approve/{token}")))
        };
        made.await.unwrap_or_else(|error| {
            tracing::warn!(%error, request = %request.id, "approvals: no link was made");
            None
        })
    }

    /// The bot token of `agent`'s Slack channel in `workspace`, read now.
    pub(super) async fn bot_token(
        &self,
        agent: &AgentId,
        workspace: &str,
    ) -> Result<Option<String>, ApprovalError> {
        let channels = self.inner.agents.channels(agent).await?;
        let secret = channels.into_iter().find_map(|channel| {
            (channel.kind == ChannelKind::Slack && channel.workspace.as_deref() == Some(workspace))
                .then_some(channel.token_secret)
                .flatten()
        });
        match secret {
            Some(secret) => Ok(self.inner.secrets.read(&secret).await?),
            None => Ok(None),
        }
    }

    /// Posts `request` to the approver's Slack DM, returning an error summary if delivery failed.
    async fn send_dm(
        &self,
        agent: &Agent,
        request: &ApprovalRequest,
        record: &ApproverRecord,
        files: &[StepFile],
    ) -> Result<(), String> {
        let Some(slack) = &record.slack else {
            return Err("Slack DM delivery failed: approver has no Slack identity".to_owned());
        };
        let token = match self.bot_token(&agent.id, &slack.workspace).await {
            Ok(Some(token)) => token,
            Ok(None) => {
                tracing::error!(
                    request = %request.id,
                    agent = %agent.id,
                    "approvals: Slack DM delivery failed: no bot token configured in workspace"
                );
                return Err(
                    "Slack DM delivery failed: no bot token configured in workspace".to_owned(),
                );
            }
            Err(error) => {
                tracing::error!(
                    %error,
                    request = %request.id,
                    agent = %agent.id,
                    "approvals: Slack DM delivery failed: bot token could not be read"
                );
                return Err("Slack DM delivery failed: bot token could not be read".to_owned());
            }
        };
        let known_channel = match self
            .inner
            .approvals
            .last_slack_channel(&agent.id, &record.id)
            .await
        {
            Ok(channel) => channel,
            Err(error) => {
                tracing::warn!(%error, request = %request.id, "approvals: could not read previous DM channel");
                None
            }
        };
        let message = dm_message(agent, request, &slack.user, known_channel, files).await;
        match self.inner.slack.post(&token, &message).await {
            Ok(post) => {
                if let Err(error) = self
                    .inner
                    .approvals
                    .mark_shown_for(request.id, &record.id, &post)
                    .await
                {
                    tracing::warn!(%error, request = %request.id, "approvals: the DM's place was not kept");
                }
                self.clear_delivery_retry(request.id);
                Ok(())
            }
            Err(error) => {
                tracing::error!(
                    %error,
                    request = %request.id,
                    agent = %agent.id,
                    "approvals: Slack DM delivery failed"
                );
                Err(format!("Slack DM delivery failed: {error}"))
            }
        }
    }

    /// Posts `request` to the approver's own app, signed with their secret.
    async fn call_webhook(
        &self,
        agent: &Agent,
        request: &ApprovalRequest,
        record: &ApproverRecord,
        public: &str,
        link: Option<&str>,
    ) -> Result<(), String> {
        let Some(target) = &record.webhook else {
            return Err("Webhook delivery failed: no webhook configured".to_owned());
        };
        let secret = match self.inner.secrets.read(&target.secret).await {
            Ok(Some(secret)) => secret,
            Ok(None) => {
                tracing::error!(
                    request = %request.id,
                    agent = %agent.id,
                    "approvals: webhook delivery failed: secret is missing"
                );
                return Err("Webhook delivery failed: secret is missing".to_owned());
            }
            Err(error) => {
                tracing::error!(
                    %error,
                    request = %request.id,
                    agent = %agent.id,
                    "approvals: webhook delivery failed: secret could not be read"
                );
                return Err("Webhook delivery failed: secret could not be read".to_owned());
            }
        };
        let summary = shown_summary(request);
        let notice = WebhookNotice {
            id: request.id.get(),
            agent: agent.id.as_str(),
            agent_name: &agent.name,
            kind: request.kind.as_str(),
            target: shown_target(request).unwrap_or_default(),
            summary: &summary,
            text: shown_text(request),
            files: request
                .files
                .iter()
                .map(|file| NoticeFile {
                    name: &file.name,
                    size: file.size,
                    sha256: file.sha256.to_hex(),
                })
                .collect(),
            amount_cents: request.amount_cents,
            payload_hash: request.payload_hash.to_hex(),
            expires_at: request
                .expires_at()
                .map(|at| timestamp_to_api(at).as_str().to_owned()),
            link,
            answer_url: format!("{public}/api/approvals/{}/webhook", request.id),
        };
        let body = match serde_json::to_vec(&notice) {
            Ok(body) => body,
            Err(error) => {
                tracing::error!(
                    %error,
                    request = %request.id,
                    "approvals: webhook delivery failed: notice could not be written"
                );
                return Err("Webhook delivery failed: notice could not be encoded".to_owned());
            }
        };
        let timestamp = self.inner.clock.now().as_second();
        let call = SignedCall {
            signature: webhook::sign(
                secret.as_bytes(),
                timestamp,
                "POST",
                target.url.path(),
                &body,
            ),
            url: target.url.clone(),
            timestamp,
            body,
        };
        match self.inner.webhook.post(&call).await {
            Ok(()) => Ok(()),
            Err(error) => {
                tracing::error!(
                    %error,
                    request = %request.id,
                    agent = %agent.id,
                    "approvals: webhook delivery failed"
                );
                Err(format!("Webhook delivery failed: {error}"))
            }
        }
    }

    /// Attempts Slack DM delivery for open external-approver requests whose Slack post has not
    /// yet been recorded (`slack_channel` and `slack_ts` both `NULL`), respecting capped
    /// exponential backoff. Returns how many requests were newly delivered.
    ///
    /// # Errors
    ///
    /// [`ApprovalError::Db`] if reading pending requests fails.
    pub async fn deliver_pending_slack(&self) -> Result<usize, ApprovalError> {
        if self.inner.public_url.is_none() {
            return Ok(0);
        }
        let now = self.now();
        let pending = self.inner.approvals.undelivered_slack_pending(now).await?;
        let active_ids: HashSet<ApprovalId> = pending.iter().map(|request| request.id).collect();
        self.prune_delivery_retries(&active_ids);
        let mut delivered = 0;
        for request in pending {
            if self.deliver_one_pending_slack(request, now).await? {
                delivered += 1;
            }
        }
        Ok(delivered)
    }

    async fn deliver_one_pending_slack(
        &self,
        request: ApprovalRequest,
        now: Timestamp,
    ) -> Result<bool, ApprovalError> {
        if !request.approver.is_external() || !self.can_retry_delivery(request.id, now) {
            return Ok(false);
        }
        let Some(agent) = self.inner.agents.get(&request.agent).await? else {
            return Ok(false);
        };
        if !agent.enabled {
            return Ok(false);
        }
        let Some(_guard) = self.try_claim_delivery(request.id) else {
            return Ok(false);
        };
        let Some(fresh) = self.inner.approvals.get(request.id).await? else {
            return Ok(false);
        };
        if !fresh.is_open(self.now()) || fresh.shown.is_some() {
            return Ok(false);
        }
        let mut any_delivered = false;
        let mut errors = Vec::new();
        for approver_id in fresh.approver.external_ids() {
            if fresh
                .slack_posts
                .iter()
                .any(|post| post.approver == *approver_id)
            {
                continue;
            }
            let Some(record) = self.inner.agents.approver(approver_id).await? else {
                continue;
            };
            if record.slack.is_none() {
                continue;
            }
            match self.send_dm(&agent, &fresh, &record, &[]).await {
                Ok(()) => {
                    tracing::info!(
                        request = %fresh.id,
                        agent = %agent.id,
                        approver = %record.id,
                        "approvals: delivered pending Slack DM on retry"
                    );
                    any_delivered = true;
                }
                Err(reason) => {
                    if !errors.contains(&reason) {
                        errors.push(reason);
                    }
                }
            }
        }
        if any_delivered {
            let updated = self.inner.approvals.get(fresh.id).await?.unwrap_or(fresh);
            self.publish(&updated).await;
            return Ok(true);
        }
        if !errors.is_empty() {
            self.record_delivery_failure(fresh.id);
            let reason = truncate_chars(&errors.join("; "), NOTE_MAX);
            match self
                .inner
                .approvals
                .set_pending_reason(fresh.id, Some(&reason))
                .await
            {
                Ok(true) => {
                    let updated = self.inner.approvals.get(fresh.id).await?.unwrap_or(fresh);
                    self.publish(&updated).await;
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%error, request = %fresh.id, "approvals: delivery failure note was not kept");
                }
            }
        }
        Ok(false)
    }

    /// Says in `request`'s Slack DM(s) what became of it, for every approver's card posted.
    pub(super) async fn tell_slack(&self, request: &ApprovalRequest) {
        let legacy;
        let posts: &[opensecond_core::approvals::ApproverSlackPost] =
            if !request.slack_posts.is_empty() {
                &request.slack_posts
            } else if let (Some(post), Approver::External(approver)) =
                (&request.shown, &request.approver)
            {
                legacy = [opensecond_core::approvals::ApproverSlackPost {
                    approver: approver.clone(),
                    post: post.clone(),
                }];
                &legacy
            } else {
                return;
            };
        let outcome = format_outcome(request, &self.inner.zone);
        for entry in posts {
            let told = async {
                let Some(slack) = self
                    .inner
                    .agents
                    .approver(&entry.approver)
                    .await?
                    .and_then(|record| record.slack)
                else {
                    return Ok(());
                };
                let Some(token) = self.bot_token(&request.agent, &slack.workspace).await? else {
                    return Ok(());
                };
                self.inner
                    .slack
                    .update(&token, &entry.post, &outcome)
                    .await
                    .map_err(|error| {
                        tracing::warn!(
                            %error,
                            request = %request.id,
                            approver = %entry.approver,
                            "approvals: the DM was not updated"
                        );
                    })
                    .ok();
                Ok::<_, ApprovalError>(())
            };
            if let Err(error) = told.await {
                tracing::warn!(
                    %error,
                    request = %request.id,
                    approver = %entry.approver,
                    "approvals: the DM could not be updated"
                );
            }
        }
    }
}

/// `request`'s DM for the Slack user `user`, an approver who may be outside the owner's team:
/// what the step does in plain words ([`shown_summary`], [`shown_target`], [`shown_text`]:
/// never a path, a command or a hash of the server's), and each file's name and size (attached
/// when the bytes read again from its handle still have the hash).
async fn dm_message(
    agent: &Agent,
    request: &ApprovalRequest,
    user: &str,
    channel: Option<String>,
    files: &[StepFile],
) -> DmMessage {
    let mut file_lines = Vec::new();
    let mut attached = Vec::new();
    if files.is_empty() {
        for file in &request.files {
            let size = file
                .size
                .map_or_else(|| "unknown size".to_owned(), |s| format!("{s} bytes"));
            file_lines.push(format!(
                "{}, {size} (not attached on retry)",
                visible(&file.name)
            ));
        }
    }
    for file in files {
        let digest = &file.digest;
        let mut entry = format!("{}, {} bytes", visible(&digest.name), digest.size);
        match bytes_if_unchanged(file).await {
            Some(bytes) => attached.push(DmFile {
                name: digest.name.clone(),
                bytes,
            }),
            None => entry.push_str(" (changed since it was read: not attached)"),
        }
        file_lines.push(entry);
    }
    let amount = request.amount_cents.map_or_else(String::new, |cents| {
        format!(" of {}.{:02}", cents / 100, cents % 100)
    });
    DmMessage {
        user: user.to_owned(),
        channel,
        heading: match shown_target(request) {
            Some(target) => format!(
                "{} asks for your approval: {}{amount} to {}",
                visible(&agent.name),
                request.kind,
                visible(target)
            ),
            None => format!(
                "{} asks for your approval: {}{amount}",
                visible(&agent.name),
                request.kind
            ),
        },
        summary: visible(&shown_summary(request)).into_owned(),
        text: shown_text(request).map(|text| visible(text).into_owned()),
        file_lines,
        files: attached,
        button_value: format!("{}.{}", request.id, request.payload_hash),
    }
}
