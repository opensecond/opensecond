//! What the guard rails' tests share: an app whose judge and git remotes the test gives, and
//! the owner's and the assistant's lines in a room.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use opensecond_core::message::{Author, NewMessage};
use opensecond_core::task::TaskId;
use opensecond_core::{MessageId, RoomId};
use opensecond_db::Database;
use opensecond_server::app::{Dependencies, GuardDeps};
use opensecond_server::config::AuthMode;
use opensecond_server::services::guard::{GuardConfig, Judge, RepoRemotes};

use crate::common::TestApp;

static NEXT_TASK_ID: AtomicI64 = AtomicI64::new(1);

/// A judge that answers what the test set, and keeps the prompts it was given.
#[derive(Debug, Default)]
pub(crate) struct FakeJudge {
    pub(crate) answer: Mutex<Option<String>>,
    pub(crate) prompts: Mutex<Vec<String>>,
}

impl Judge for FakeJudge {
    fn judge<'a>(&'a self, _: &'a str, prompt: &'a str) -> BoxFuture<'a, Option<String>> {
        self.prompts.lock().unwrap().push(prompt.to_owned());
        let answer = self.answer.lock().unwrap().clone();
        Box::pin(async move { answer })
    }
}

/// Folders and their remotes, as the test sets them.
#[expect(dead_code, reason = "available for guard remote fixtures")]
#[derive(Debug, Default)]
pub(crate) struct FakeRemotes(pub(crate) Vec<(String, String)>);

impl RepoRemotes for FakeRemotes {
    fn remotes(&self, dir: &str) -> Option<Vec<String>> {
        let found: Vec<String> = self
            .0
            .iter()
            .filter(|(d, _)| d == dir)
            .map(|(_, r)| r.clone())
            .collect();
        (!found.is_empty()).then_some(found)
    }
}

/// An app with `judge`, `remotes` and the guard rails' `config`.
pub(crate) async fn guard_app(
    judge: Arc<dyn Judge>,
    remotes: Arc<dyn RepoRemotes>,
    config: GuardConfig,
) -> TestApp {
    TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| Dependencies {
        guard: GuardDeps {
            config,
            judge,
            remotes,
        },
        ..deps
    })
    .await
}

/// A second connection to the app's database.
pub(crate) async fn db(app: &TestApp) -> Database {
    Database::connect(&app.url).await.unwrap()
}

/// Says `text` in `room`: the owner's (`mine`) or the assistant's.
pub(crate) async fn say(app: &TestApp, room: RoomId, mine: bool, text: &str) -> MessageId {
    let message = NewMessage {
        room,
        author: if mine {
            Author::User
        } else {
            Author::Assistant
        },
        text: text.to_owned(),
        reply_to: None,
    };
    let store = db(app).await.messages();
    if mine {
        store.append(message, app.clock_now()).await.unwrap().id
    } else {
        store
            .append_attributed(
                message,
                Some(&opensecond_core::agents::AgentId::MAIN),
                0,
                None,
                app.clock_now(),
            )
            .await
            .unwrap()
            .id
    }
}

/// Allocates a synthetic [`TaskId`] for guard-rail tests that key grants by task id.
pub(crate) async fn task(_app: &TestApp, _title: &str, _request: Option<MessageId>) -> TaskId {
    TaskId::new(NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed))
}
