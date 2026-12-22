//! The owner's email, read only: each Gmail account the owner signed in (`gmail:<account>` in
//! Connections).
//!
//! - Signing in is the auth broker's (`services::connections::auth`): `gmail_connect` starts a
//!   flow and hands back its link; Google sends the owner's browser back to the broker, whose
//!   tokens are sealed in the vault. No token passes through a chat, a log or the assistant.
//!   Each access token comes fresh from the broker ([`MailAuth`]), refreshed by
//!   `opensecond-connector-oauth`.
//! - New mail: every 2 minutes, Gmail's history since the last look (no push, no public
//!   address); the history id is the connection's cursor in the connector store. Each message
//!   is kept with when the server got it.
//! - A chat is one correspondent in one account: `email:<account>:<address>`. Promotions,
//!   Social and Forums, and mail that skipped the inbox, are kept for search but never wake
//!   the assistant.
//! - Reading and searching ask Gmail live (the whole mailbox), falling back to what is kept.
//!
//! Nothing here sends mail.
//!
//! [`GoogleApi`] is the seam for Gmail's API: [`HttpGoogle`] is Google's, [`NoGoogleApi`] stands
//! in.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::host::{MailStorage, MessagingStorageError, SettingKey};
use futures_util::future::BoxFuture;
use jiff::{SignedDuration, Timestamp};
use opensecond_core::messaging::OWNER;
use opensecond_core::messaging::mail::{
    Address, CLIENT_ID_SECRET, CLIENT_SECRET_SECRET, MailMessage, addresses, body_text, chat_id,
    html_text, is_loud, is_skipped, parse_chat, source_of,
};
use opensecond_core::messaging::text::{first_chars, html_decode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::context::Context;
use super::mac::encode;
use super::web::{WebClient, WebRequest};

/// How long a call to Google may take.
const WAIT: Duration = Duration::from_secs(30);
/// What the first look reads.
const FIRST_LOOK: &str = "newer_than:7d -in:spam -in:trash -in:drafts";

/// Each account's state.
const ACCOUNTS: SettingKey<BTreeMap<String, MailAccount>> = SettingKey::new("gmail");

/// An account the server reads: its address, Gmail's history id as of the last look, when
/// that was, and what went wrong.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAccount {
    /// Its address.
    #[serde(default)]
    pub email: Option<String>,
    /// Gmail's history id at the last look, as kept before it moved into the connector store
    /// (read once, by the move).
    #[serde(default)]
    pub history: Option<String>,
    /// When the last look was.
    #[serde(default)]
    pub at: Option<String>,
    /// What went wrong last.
    #[serde(default)]
    pub error: Option<String>,
}

/// An answer from Google: its status and JSON (`null` when it had none).
#[derive(Clone, Debug, PartialEq)]
pub struct GoogleAnswer {
    /// Its status.
    pub status: u16,
    /// Its JSON.
    pub json: Value,
}

impl GoogleAnswer {
    fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Gmail's API.
pub trait GoogleApi: fmt::Debug + Send + Sync {
    /// `GET`s `users/me/<path>` with `access`.
    fn get<'a>(
        &'a self,
        access: &'a str,
        path: &'a str,
    ) -> BoxFuture<'a, Result<GoogleAnswer, String>>;
}

/// The Gmail accounts signed in, their access tokens and their cursors: the connector store
/// and the auth broker's (`services::connections`).
pub trait MailAuth: fmt::Debug + Send + Sync {
    /// The accounts signed in (`gmail:<account>`'s `<account>`), sorted.
    fn accounts(&self) -> BoxFuture<'_, Vec<String>>;

    /// A fresh access token for `account`, or why there is none.
    fn token<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Result<String, String>>;

    /// `account`'s Gmail history id as of the last look.
    fn cursor<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Option<String>>;

    /// Keeps `account`'s history id; none forgets it (the next look is a first look).
    fn set_cursor<'a>(&'a self, account: &'a str, history: Option<&'a str>) -> BoxFuture<'a, ()>;
}

/// No Gmail account is signed in.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoMailAuth;

impl MailAuth for NoMailAuth {
    fn accounts(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn token<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async move { Err(format!("{account} isn't signed in (gmail_connect)")) })
    }

    fn cursor<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }

    fn set_cursor<'a>(&'a self, _: &'a str, _: Option<&'a str>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// Google isn't set up.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoGoogleApi;

impl GoogleApi for NoGoogleApi {
    fn get<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, Result<GoogleAnswer, String>> {
        Box::pin(async { Err("Google isn't set up on this server".to_owned()) })
    }
}

/// Gmail over HTTPS: Google's own address, or a stand-in `base` (`<base>/gmail/v1/...`).
#[derive(Clone, Debug)]
pub struct HttpGoogle {
    web: WebClient,
    api: String,
}

impl HttpGoogle {
    /// Google's own address, or `base`'s.
    #[must_use]
    pub fn new(web: WebClient, base: Option<&str>) -> Self {
        Self {
            web,
            api: base.map_or_else(
                || "https://gmail.googleapis.com".to_owned(),
                |b| b.trim_end_matches('/').to_owned(),
            ),
        }
    }
}

impl GoogleApi for HttpGoogle {
    fn get<'a>(
        &'a self,
        access: &'a str,
        path: &'a str,
    ) -> BoxFuture<'a, Result<GoogleAnswer, String>> {
        Box::pin(async move {
            let url = format!("{}/gmail/v1/users/me/{path}", self.api);
            let answer = self
                .web
                .send(WebRequest::get(url, WAIT).bearer(access).limit(32 << 20))
                .await
                .map_err(|e| e.to_string())?;
            Ok(GoogleAnswer {
                status: answer.status.as_u16(),
                json: answer.json(),
            })
        })
    }
}

/// `messages_chats`' email row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailChat {
    /// The chat id.
    pub id: String,
    /// The correspondent.
    pub name: String,
    /// `Email`, `Email <Account>`.
    pub source: String,
    /// When the newest was sent.
    pub last_at: String,
    /// How many.
    pub messages: u64,
}

/// `messages_search`' email hit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MailHit {
    /// The chat id.
    pub chat: String,
    /// The account's source name.
    pub source: String,
    /// When it was sent.
    pub at: String,
    /// Who wrote it.
    pub sender: String,
    /// Its subject.
    pub subject: String,
    /// Its text (Gmail's snippet).
    pub text: String,
}

/// `messages_read`' answer for an email chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MailRead {
    /// Who, in which account.
    pub conversation: String,
    /// Where the messages come from.
    pub note: String,
    /// `[at] sender: «subject» text`, oldest first.
    pub messages: Vec<String>,
}

/// What the Gmail service is made of besides the context.
#[derive(Clone, Debug)]
pub struct GmailParts {
    /// The mail.
    pub store: Arc<dyn MailStorage>,
    /// Gmail's API.
    pub api: Arc<dyn GoogleApi>,
    /// The accounts, their tokens and their cursors.
    pub auth: Arc<dyn MailAuth>,
}

/// The owner's Gmail accounts.
#[derive(Clone, Debug)]
pub struct GmailService {
    ctx: Context,
    parts: GmailParts,
    collecting: Arc<tokio::sync::Mutex<()>>,
}

/// Why a Gmail call failed: its words.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct GmailError(String);

impl From<MessagingStorageError> for GmailError {
    fn from(error: MessagingStorageError) -> Self {
        Self(error.to_string())
    }
}

impl GmailService {
    /// The service over `parts`.
    #[must_use]
    pub fn new(ctx: Context, parts: GmailParts) -> Self {
        Self {
            ctx,
            parts,
            collecting: Arc::default(),
        }
    }

    /// Whether the server's Google OAuth client (its id and secret) is saved: without it, no
    /// account can sign in.
    pub async fn client_saved(&self) -> bool {
        !self.ctx.secrets.read(CLIENT_ID_SECRET).await.is_empty()
            && !self.ctx.secrets.read(CLIENT_SECRET_SECRET).await.is_empty()
    }

    /// The accounts signed in (`gmail:<account>` in Connections), in name order.
    pub async fn accounts(&self) -> Vec<String> {
        self.parts.auth.accounts().await
    }

    async fn states(&self) -> BTreeMap<String, MailAccount> {
        self.ctx
            .settings
            .get_or(&ACCOUNTS, BTreeMap::new())
            .await
            .unwrap_or_default()
    }

    /// `account`'s state.
    pub async fn state(&self, account: &str) -> MailAccount {
        self.states().await.remove(account).unwrap_or_default()
    }

    async fn set_state(
        &self,
        account: &str,
        change: impl FnOnce(&mut MailAccount),
    ) -> Result<(), MessagingStorageError> {
        let mut all = self.states().await;
        change(all.entry(account.to_owned()).or_default());
        self.ctx.settings.set(&ACCOUNTS, &all).await
    }

    /// An access token for `account`, from its refresh token (kept until a minute before it
    /// expires).
    async fn access_token(&self, account: &str) -> Result<String, GmailError> {
        self.parts.auth.token(account).await.map_err(GmailError)
    }

    /// `GET users/me/<path>`: its JSON, or none for a 404 (gone).
    async fn get(&self, account: &str, path: &str) -> Result<Option<Value>, GmailError> {
        let token = self.access_token(account).await?;
        let answer = self.parts.api.get(&token, path).await.map_err(GmailError)?;
        if answer.status == 404 {
            return Ok(None);
        }
        if !answer.ok() {
            let why = answer.json["error"]["message"].as_str().unwrap_or_default();
            return Err(GmailError(
                format!("Gmail said {} {}", answer.status, first_chars(why, 160))
                    .trim_end()
                    .to_owned(),
            ));
        }
        Ok(Some(answer.json))
    }

    /// A message as Gmail gives it, kept with `got`; false for drafts, spam and trash.
    async fn keep(
        &self,
        account: &str,
        m: &Value,
        got: Timestamp,
    ) -> Result<bool, MessagingStorageError> {
        let labels: Vec<String> = m["labelIds"].as_array().map_or_else(Vec::new, |l| {
            l.iter()
                .filter_map(|l| l.as_str().map(str::to_owned))
                .collect()
        });
        if is_skipped(&labels) {
            return Ok(false);
        }
        let me = self
            .state(account)
            .await
            .email
            .unwrap_or_default()
            .to_lowercase();
        let from = addresses(&header(m, "From").unwrap_or_default())
            .into_iter()
            .next()
            .unwrap_or_else(|| Address {
                name: String::new(),
                address: String::new(),
            });
        let from_me = labels.iter().any(|l| l == "SENT") || (!me.is_empty() && from.address == me);
        let other = if from_me {
            let to = header(m, "To").unwrap_or_default();
            let cc = header(m, "Cc").unwrap_or_default();
            addresses(&to)
                .into_iter()
                .chain(addresses(&cc))
                .find(|a| a.address != me)
                .unwrap_or_else(|| Address {
                    name: String::new(),
                    address: me.clone(),
                })
        } else {
            from.clone()
        };
        if other.address.is_empty() {
            return Ok(false);
        }
        let text = part(&m["payload"], "text/plain")
            .or_else(|| part(&m["payload"], "text/html").map(|h| html_text(&h)))
            .unwrap_or_else(|| html_decode(m["snippet"].as_str().unwrap_or_default()));
        let at = internal_date(m).unwrap_or(self.ctx.now());
        let sender = if from_me {
            OWNER.to_owned()
        } else if from.name.is_empty() {
            from.address.clone()
        } else {
            format!("{} <{}>", from.name, from.address)
        };
        let message = MailMessage {
            id: format!("{account}:{}", m["id"].as_str().unwrap_or_default()),
            account: account.to_owned(),
            chat: chat_id(account, &other.address),
            who: if other.name.is_empty() {
                other.address.clone()
            } else {
                other.name.clone()
            },
            sender,
            from_me,
            subject: header(m, "Subject").unwrap_or_default(),
            body: first_chars(&body_text(&text), 8000),
            at,
            got: got.max(at),
            loud: is_loud(&labels),
            thread: m["threadId"].as_str().map(str::to_owned),
        };
        self.parts.store.add(&message).await?;
        Ok(true)
    }

    /// Fetches these messages (`format=full`), the ones not kept yet, into the table, each
    /// with the `got` its JSON gives; gone ones skipped. How many were kept.
    async fn fetch(
        &self,
        account: &str,
        ids: &[String],
        got: impl Fn(&Value) -> Timestamp,
    ) -> Result<usize, GmailError> {
        let mut kept = 0;
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            if !seen.insert(id.clone()) || self.parts.store.has(&format!("{account}:{id}")).await? {
                continue;
            }
            if let Some(m) = self
                .get(account, &format!("messages/{id}?format=full"))
                .await?
                && self.keep(account, &m, got(&m)).await?
            {
                kept += 1;
            }
        }
        Ok(kept)
    }

    /// New mail in every account signed in (one look at a time: a second waits for the
    /// first).
    pub async fn collect(&self) {
        let _alone = self.collecting.lock().await;
        for account in self.accounts().await {
            let result = self.collect_one(&account).await;
            let was = self.state(&account).await.error;
            let error = result.err().map(|e| e.0);
            if error != was {
                if let Some(error) = &error {
                    self.ctx
                        .activity(format!("Email ({account}): {}", first_chars(error, 200)))
                        .await;
                }
                if let Err(e) = self
                    .set_state(&account, |s| s.error.clone_from(&error))
                    .await
                {
                    tracing::warn!(%e, "an account's state wasn't kept");
                }
            }
        }
    }

    async fn collect_one(&self, account: &str) -> Result<(), GmailError> {
        let state = self.state(account).await;
        let (Some(start), Some(_)) = (self.parts.auth.cursor(account).await, state.email.clone())
        else {
            return self.first_look(account).await;
        };
        let mut ids = Vec::new();
        let mut history = start.clone();
        let mut page: Option<String> = None;
        loop {
            let token = page
                .as_ref()
                .map_or_else(String::new, |p| format!("&pageToken={p}"));
            let path = format!(
                "history?startHistoryId={start}&historyTypes=messageAdded&maxResults=500{token}"
            );
            let Some(j) = self.get(account, &path).await? else {
                return self.first_look(account).await;
            };
            for h in j["history"].as_array().cloned().unwrap_or_default() {
                for added in h["messagesAdded"].as_array().cloned().unwrap_or_default() {
                    if let Some(id) = added["message"]["id"].as_str() {
                        ids.push(id.to_owned());
                    }
                }
            }
            if let Some(next) = j["historyId"].as_str() {
                next.clone_into(&mut history);
            }
            page = j["nextPageToken"].as_str().map(str::to_owned);
            if page.is_none() {
                break;
            }
        }
        let now = self.ctx.now();
        let kept = self.fetch(account, &ids, |_| now).await?;
        self.parts.auth.set_cursor(account, Some(&history)).await;
        self.set_state(account, |s| s.at = Some(now.to_string()))
            .await?;
        if kept > 0 {
            self.ctx
                .activity(format!("Email ({account}): {kept} new"))
                .await;
        }
        Ok(())
    }

    /// Signed in, or Gmail lost its place: who the owner is there and where its history is
    /// now, then the last week's mail for reading and search. What came into the inbox in
    /// the last 12 hours (at most 10) is new: it gets the next look's news.
    async fn first_look(&self, account: &str) -> Result<(), GmailError> {
        let profile = self
            .get(account, "profile")
            .await?
            .ok_or_else(|| GmailError("Gmail has no profile for this sign-in".to_owned()))?;
        let history = profile["historyId"].as_str().map(str::to_owned);
        let email = profile["emailAddress"].as_str().map(str::to_owned);
        self.set_state(account, |s| s.email.clone_from(&email))
            .await?;
        self.parts.auth.set_cursor(account, None).await;
        let listed = self
            .get(
                account,
                &format!("messages?maxResults=100&q={}", encode(FIRST_LOOK)),
            )
            .await?
            .unwrap_or(Value::Null);
        let ids = message_ids(&listed);
        let now = self.ctx.now();
        let fresh = now - SignedDuration::from_hours(12);
        let shown = std::sync::atomic::AtomicUsize::new(0);
        let kept = self
            .fetch(account, &ids, |m| {
                let at = internal_date(m).unwrap_or(Timestamp::UNIX_EPOCH);
                let inbox = m["labelIds"]
                    .as_array()
                    .is_some_and(|l| l.iter().any(|l| l == "INBOX"));
                if at > fresh && inbox && shown.fetch_add(1, Ordering::SeqCst) < 10 {
                    now
                } else {
                    at
                }
            })
            .await?;
        self.parts
            .auth
            .set_cursor(account, history.as_deref())
            .await;
        self.set_state(account, |s| s.at = Some(now.to_string()))
            .await?;
        self.ctx
            .activity(format!(
                "Email ({account}, {}): read the last week ({kept} messages); new mail comes in \
                 every 2 minutes",
                email.as_deref().unwrap_or("?")
            ))
            .await;
        Ok(())
    }

    /// The correspondents with mail in the last `days`.
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`].
    pub async fn chats(&self, days: i64) -> Result<Vec<MailChat>, MessagingStorageError> {
        let since = self.ctx.now() - SignedDuration::from_hours(24 * days);
        Ok(self
            .parts
            .store
            .conversations(since)
            .await?
            .into_iter()
            .map(|c| MailChat {
                id: c.chat,
                name: c.who,
                source: source_of(&c.account),
                last_at: c.last_at.to_string(),
                messages: c.messages,
            })
            .collect())
    }

    /// Each account, for `messages_chats`' header: its source name, its address, and what's
    /// wrong with it.
    pub async fn summary(&self) -> Option<String> {
        let accounts = self.accounts().await;
        if accounts.is_empty() {
            return None;
        }
        let mut parts = Vec::new();
        for account in &accounts {
            let state = self.state(account).await;
            let error = state
                .error
                .map_or_else(String::new, |e| format!(", not read now: {e}"));
            parts.push(format!(
                "{}: {}{error}",
                source_of(account),
                state.email.unwrap_or_else(|| account.clone())
            ));
        }
        Some(parts.join(", "))
    }

    /// The correspondents with loud mail the server got after `since`, each with its source
    /// (`Email Work, me@example.com`).
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`].
    pub async fn changes(
        &self,
        since: Timestamp,
    ) -> Result<
        Vec<(opensecond_core::messaging::mail::MailConversation, String)>,
        MessagingStorageError,
    > {
        let mut changes = Vec::new();
        for change in self.parts.store.changes(since).await? {
            let state = self.state(&change.account).await;
            let source = format!(
                "{}, {}",
                source_of(&change.account),
                state.email.unwrap_or_else(|| change.account.clone())
            );
            changes.push((change, source));
        }
        Ok(changes)
    }

    /// `chat`'s newest `limit` messages the server got after `since`, oldest first.
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`].
    pub async fn new_since(
        &self,
        chat: &str,
        since: Timestamp,
        limit: u64,
    ) -> Result<Vec<MailMessage>, MessagingStorageError> {
        self.parts.store.new_since(chat, since, limit).await
    }

    /// A chat's newest `limit` messages, oldest first, each cut to `chars`.
    ///
    /// # Errors
    ///
    /// [`MessagingStorageError`].
    pub async fn messages(
        &self,
        chat: &str,
        limit: u64,
    ) -> Result<Vec<MailMessage>, MessagingStorageError> {
        self.parts.store.messages(chat, limit).await
    }

    /// `messages_read` on an email chat: that correspondent's mail, asked from Gmail first
    /// (the whole mailbox), then from the table.
    ///
    /// # Errors
    ///
    /// [`GmailError`] for a chat id that isn't an email one, or the database's.
    pub async fn read(&self, chat: &str, limit: u64) -> Result<MailRead, GmailError> {
        let (account, address) = parse_chat(chat).ok_or_else(|| {
            GmailError(format!(
                "{chat} isn't an email chat id (email:home:name@example.com)"
            ))
        })?;
        let note = if self.accounts().await.contains(&account) {
            let q = format!(
                "(from:{address} OR to:{address} OR cc:{address}) -in:spam -in:trash -in:drafts"
            );
            let fetched = async {
                let listed = self
                    .get(
                        &account,
                        &format!("messages?maxResults={}&q={}", limit.min(50), encode(&q)),
                    )
                    .await?
                    .unwrap_or(Value::Null);
                self.fetch(&account, &message_ids(&listed), |m| {
                    internal_date(m).unwrap_or(Timestamp::UNIX_EPOCH)
                })
                .await
            };
            fetched
                .await
                .err()
                .map(|e| format!("Gmail didn't answer ({e}): this is what was kept already."))
        } else {
            Some(format!(
                "{account} isn't signed in: this is what was kept already."
            ))
        };
        let messages = self.parts.store.messages(chat, limit).await?;
        let who = messages
            .iter()
            .rev()
            .find(|m| !m.from_me)
            .map_or_else(|| address.clone(), |m| m.sender.clone());
        let email = self.state(&account).await.email.unwrap_or_default();
        Ok(MailRead {
            conversation: format!("{who} ({}, {email})", source_of(&account)),
            note: note.unwrap_or_else(|| {
                "Every email with this address in the mailbox (quoted earlier mail cut), oldest \
                 first."
                    .to_owned()
            }),
            messages: messages
                .iter()
                .map(|m| format!("[{}] {}", m.at, line(m, 3000)))
                .collect(),
        })
    }

    /// `messages_search` in the mail: Gmail's own search on each account (its words work:
    /// `from:ann`), its snippet as the text; what is kept when Gmail doesn't answer.
    pub async fn search(&self, words: &str, days: i64, limit: u64) -> Vec<MailHit> {
        let mut hits = Vec::new();
        for account in self.accounts().await {
            match self.search_one(&account, words, days, limit).await {
                Ok(found) => hits.extend(found),
                Err(error) => {
                    tracing::debug!(%error, account, "Gmail's search failed; the kept mail instead");
                    let since = self.ctx.now() - SignedDuration::from_hours(24 * days);
                    let kept = self
                        .parts
                        .store
                        .search(&account, words, since, limit)
                        .await
                        .unwrap_or_default();
                    hits.extend(kept.into_iter().map(|m| MailHit {
                        chat: m.chat,
                        source: source_of(&account),
                        at: m.at.to_string(),
                        sender: m.sender,
                        subject: m.subject,
                        text: first_chars(&m.body, 300),
                    }));
                }
            }
        }
        hits.sort_by(|a, b| b.at.cmp(&a.at));
        hits.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        hits
    }

    async fn search_one(
        &self,
        account: &str,
        words: &str,
        days: i64,
        limit: u64,
    ) -> Result<Vec<MailHit>, GmailError> {
        let q = format!("{words} newer_than:{days}d -in:spam -in:trash -in:drafts");
        let listed = self
            .get(
                account,
                &format!("messages?maxResults={}&q={}", limit.min(25), encode(&q)),
            )
            .await?
            .unwrap_or(Value::Null);
        let me = self
            .state(account)
            .await
            .email
            .unwrap_or_default()
            .to_lowercase();
        let mut hits = Vec::new();
        for id in message_ids(&listed) {
            let path = format!(
                "messages/{id}?format=metadata&metadataHeaders=From&metadataHeaders=To&metadataHeaders=Subject"
            );
            let Some(m) = self.get(account, &path).await? else {
                continue;
            };
            let from = addresses(&header(&m, "From").unwrap_or_default())
                .into_iter()
                .next()
                .unwrap_or_else(|| Address {
                    name: String::new(),
                    address: String::new(),
                });
            let mine = m["labelIds"]
                .as_array()
                .is_some_and(|l| l.iter().any(|l| l == "SENT"))
                || from.address == me;
            let other = if mine {
                addresses(&header(&m, "To").unwrap_or_default())
                    .into_iter()
                    .find(|a| a.address != me)
                    .unwrap_or_else(|| from.clone())
            } else {
                from.clone()
            };
            hits.push(MailHit {
                chat: chat_id(account, &other.address),
                source: source_of(account),
                at: internal_date(&m)
                    .unwrap_or(Timestamp::UNIX_EPOCH)
                    .to_string(),
                sender: if mine {
                    OWNER.to_owned()
                } else if from.name.is_empty() {
                    from.address.clone()
                } else {
                    format!("{} <{}>", from.name, from.address)
                },
                subject: header(&m, "Subject").unwrap_or_default(),
                text: html_decode(m["snippet"].as_str().unwrap_or_default()),
            });
        }
        Ok(hits)
    }

    // ── Signing in ──
}

/// A message's header.
fn header(m: &Value, name: &str) -> Option<String> {
    m["payload"]["headers"]
        .as_array()?
        .iter()
        .find(|h| {
            h["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
        .and_then(|h| h["value"].as_str().map(str::to_owned))
}

/// The first part of `kind`, depth first, decoded.
fn part(p: &Value, kind: &str) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let mime = p["mimeType"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if mime.starts_with(kind)
        && let Some(data) = p["body"]["data"].as_str().filter(|d| !d.is_empty())
    {
        return Some(base64url(data));
    }
    p["parts"]
        .as_array()?
        .iter()
        .find_map(|child| part(child, kind))
}

/// Gmail's base64url, decoded as UTF-8 (empty when it isn't).
fn base64url(data: &str) -> String {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(data.trim_end_matches('='))
        .unwrap_or_default();
    String::from_utf8(bytes).unwrap_or_default()
}

/// A message's `internalDate` (milliseconds, as text).
fn internal_date(m: &Value) -> Option<Timestamp> {
    m["internalDate"]
        .as_str()
        .and_then(|ms| ms.parse::<i64>().ok())
        .and_then(|ms| Timestamp::from_millisecond(ms).ok())
}

/// The message ids of a list.
fn message_ids(listed: &Value) -> Vec<String> {
    listed["messages"].as_array().map_or_else(Vec::new, |all| {
        all.iter()
            .filter_map(|m| m["id"].as_str().map(str::to_owned))
            .collect()
    })
}

/// A message as one line: `sender: «subject» text`, the text cut to `chars`.
#[must_use]
pub fn line(m: &MailMessage, chars: usize) -> String {
    let subject = if m.subject.is_empty() {
        String::new()
    } else {
        format!("«{}» ", m.subject)
    };
    let more = if m.body.chars().count() > chars {
        " …"
    } else {
        ""
    };
    format!(
        "{}: {subject}{}{more}",
        m.sender,
        first_chars(&m.body, chars)
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_message_s_parts_and_headers_are_read() {
        let m = json!({
            "payload": {
                "headers": [{ "name": "subject", "value": "Hi" }],
                "mimeType": "multipart/alternative",
                "parts": [
                    { "mimeType": "text/html", "body": { "data": "PGI-aGk8L2I-" } },
                    { "mimeType": "text/plain", "body": { "data": "aGk" } }
                ]
            },
            "internalDate": "1800000000000"
        });
        assert_eq!(header(&m, "Subject").as_deref(), Some("Hi"));
        assert_eq!(part(&m["payload"], "text/plain").as_deref(), Some("hi"));
        assert_eq!(
            part(&m["payload"], "text/html").as_deref(),
            Some("<b>hi</b>")
        );
        assert_eq!(
            internal_date(&m).map(Timestamp::as_millisecond),
            Some(1_800_000_000_000)
        );
    }

    #[test]
    fn a_line_shows_the_subject_and_cuts_the_text() {
        let m = MailMessage {
            id: "home:1".to_owned(),
            account: "home".to_owned(),
            chat: "email:home:a@example.com".to_owned(),
            who: "Ann".to_owned(),
            sender: "Ann <a@example.com>".to_owned(),
            from_me: false,
            subject: "Lunch".to_owned(),
            body: "Friday works for me".to_owned(),
            at: Timestamp::UNIX_EPOCH,
            got: Timestamp::UNIX_EPOCH,
            loud: true,
            thread: None,
        };
        assert_eq!(line(&m, 6), "Ann <a@example.com>: «Lunch» Friday …");
    }
}
