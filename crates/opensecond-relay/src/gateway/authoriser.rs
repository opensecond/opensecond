//! Which machines may connect (relay.md's handshake, step 5): an allow list for a self-hosted
//! relay, or the account directory.
//!
//! - [`AllowList`] reads `OPENSECOND_RELAY_MACHINES`, one id per line, and reads it again when it
//!   changes; an id taken off it is revoked.
//! - [`DirectoryAuthoriser`] asks a [`GatewayDirectory`]: in the same process for `--role all`,
//!   over the directory's private interface for `--role gateway`. Unknown ids are looked up at
//!   once, and the ids that arrive while a lookup runs go in the next one. Answers are kept for
//!   5 minutes, and used only when the directory can't be reached.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use opensecond_identity::{AccountId, MachineId};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::Instant;

use crate::directory::{GatewayDirectory, MachineStatus, Presence};

/// A boxed future, for the object-safe [`Authoriser`].
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The authoriser's answer for one id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// It may connect; machines are counted against `account`'s cap, if it has one.
    Allowed {
        /// The account it is linked to (none on an allow list).
        account: Option<AccountId>,
    },
    /// Not allowed, or revoked (4403).
    Refused,
    /// The authoriser can't be reached, and has no answer to fall back on (4502).
    Unreachable,
}

/// Which machines may connect, and the revocations of those that may no longer.
pub trait Authoriser: Send + Sync + 'static {
    /// Whether `id` may connect.
    fn check(&self, id: MachineId) -> BoxFuture<'_, Verdict>;

    /// Of `ids` (the machines connected now), those that may no longer connect.
    fn recheck(&self, ids: Vec<MachineId>) -> BoxFuture<'_, Vec<MachineId>>;

    /// Ids revoked from now on, as they are.
    fn revoked(&self) -> broadcast::Receiver<MachineId>;

    /// The uplink of `id` came up on this box, or went down.
    fn presence(&self, id: MachineId, up: bool);
}

/// How many revocations wait for the gateway before it misses some (its recheck catches them).
const REVOCATION_BACKLOG: usize = 1_024;
/// How often the allow list's file is looked at for a change.
const ALLOW_LIST_POLL: Duration = Duration::from_secs(5);

/// The allow list: a file of machine ids, one per line (blank lines and `#` comments are
/// skipped), read again when it changes.
#[derive(Debug)]
pub struct AllowList {
    path: PathBuf,
    state: Mutex<AllowState>,
    revoked: broadcast::Sender<MachineId>,
}

#[derive(Debug, Default)]
struct AllowState {
    ids: HashSet<MachineId>,
    modified: Option<SystemTime>,
}

/// The allow list's file can't be read.
#[derive(Debug, thiserror::Error)]
#[error("cannot read the allow list {path}")]
pub struct AllowListError {
    path: PathBuf,
    #[source]
    source: std::io::Error,
}

impl AllowList {
    /// Reads the list at `path`, and watches it for changes until the list is dropped.
    ///
    /// # Errors
    ///
    /// [`AllowListError`] when the file can't be read at start.
    pub fn open(path: PathBuf) -> Result<Arc<Self>, AllowListError> {
        let (revoked, _) = broadcast::channel(REVOCATION_BACKLOG);
        let list = Arc::new(Self {
            path,
            state: Mutex::default(),
            revoked,
        });
        list.reload().map_err(|source| AllowListError {
            path: list.path.clone(),
            source,
        })?;
        let weak = Arc::downgrade(&list);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(ALLOW_LIST_POLL);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await;
            loop {
                tick.tick().await;
                let Some(list) = weak.upgrade() else { break };
                if let Err(error) = list.reload_if_changed() {
                    tracing::warn!(%error, path = %list.path.display(), "cannot read the allow list; keeping the last one");
                }
            }
        });
        Ok(list)
    }

    fn reload_if_changed(&self) -> std::io::Result<()> {
        let modified = std::fs::metadata(&self.path)?.modified().ok();
        let unchanged = {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            modified.is_some() && state.modified == modified
        };
        if unchanged {
            return Ok(());
        }
        self.reload()
    }

    fn reload(&self) -> std::io::Result<()> {
        let modified = std::fs::metadata(&self.path)?.modified().ok();
        let text = std::fs::read_to_string(&self.path)?;
        let ids = parse_list(&text);
        let removed: Vec<MachineId> = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let removed = state.ids.difference(&ids).copied().collect();
            tracing::info!(machines = ids.len(), "read the allow list");
            state.ids = ids;
            state.modified = modified;
            removed
        };
        for id in removed {
            drop(self.revoked.send(id));
        }
        Ok(())
    }

    fn allows(&self, id: &MachineId) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ids
            .contains(id)
    }
}

/// The ids in an allow list's text; lines that aren't one are logged by number and skipped.
fn parse_list(text: &str) -> HashSet<MachineId> {
    let mut ids = HashSet::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(id) = line.parse() {
            ids.insert(id);
        } else {
            tracing::warn!(
                line = number + 1,
                "the allow list has a line that isn't a machine id"
            );
        }
    }
    ids
}

impl Authoriser for AllowList {
    fn check(&self, id: MachineId) -> BoxFuture<'_, Verdict> {
        let verdict = if self.allows(&id) {
            Verdict::Allowed { account: None }
        } else {
            Verdict::Refused
        };
        Box::pin(async move { verdict })
    }

    fn recheck(&self, ids: Vec<MachineId>) -> BoxFuture<'_, Vec<MachineId>> {
        let revoked = ids.into_iter().filter(|id| !self.allows(id)).collect();
        Box::pin(async move { revoked })
    }

    fn revoked(&self) -> broadcast::Receiver<MachineId> {
        self.revoked.subscribe()
    }

    fn presence(&self, _id: MachineId, _up: bool) {}
}

/// How long a known answer stands in when the directory can't be reached.
const KEEP_ANSWERS: Duration = Duration::from_mins(5);
/// The most ids in one lookup.
const MAX_BATCH: usize = 1_000;
/// Lookups waiting for the batcher before new ones are told to retry soon.
const LOOKUP_QUEUE: usize = 16_384;

/// The account directory as the authoriser.
pub struct DirectoryAuthoriser<G> {
    directory: Arc<G>,
    held_by: String,
    lookups: mpsc::Sender<(MachineId, oneshot::Sender<Verdict>)>,
    revoked: broadcast::Sender<MachineId>,
}

impl<G> std::fmt::Debug for DirectoryAuthoriser<G> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectoryAuthoriser")
            .field("held_by", &self.held_by)
            .finish_non_exhaustive()
    }
}

impl<G: GatewayDirectory> DirectoryAuthoriser<G> {
    /// Asks `directory`, as the box `held_by`; tells it that this box started (so the machines
    /// it held before show as down) and forwards its unlinks as revocations.
    pub async fn start(directory: G, held_by: String) -> Arc<Self> {
        let directory = Arc::new(directory);
        if let Err(error) = directory.started(&held_by).await {
            tracing::warn!(%error, "cannot tell the directory this box started");
        }
        let (lookups, queue) = mpsc::channel(LOOKUP_QUEUE);
        let (revoked, _) = broadcast::channel(REVOCATION_BACKLOG);
        let cache = Arc::new(Mutex::new(HashMap::new()));
        tokio::spawn(batch(Arc::clone(&directory), queue, cache));
        let mut unlinked = directory.unlinked();
        let forward = revoked.clone();
        tokio::spawn(async move {
            loop {
                match unlinked.recv().await {
                    Ok(id) => {
                        drop(forward.send(id));
                    }
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "missed unlinks; the next recheck catches them");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        Arc::new(Self {
            directory,
            held_by,
            lookups,
            revoked,
        })
    }
}

/// Answers lookups: the first at once, with whatever else is queued by then, up to a batch.
async fn batch<G: GatewayDirectory>(
    directory: Arc<G>,
    mut queue: mpsc::Receiver<(MachineId, oneshot::Sender<Verdict>)>,
    cache: Arc<Mutex<HashMap<MachineId, (Verdict, Instant)>>>,
) {
    while let Some(first) = queue.recv().await {
        let mut waiting = vec![first];
        while waiting.len() < MAX_BATCH {
            match queue.try_recv() {
                Ok(next) => waiting.push(next),
                Err(_) => break,
            }
        }
        let ids: Vec<MachineId> = waiting.iter().map(|(id, _)| *id).collect();
        let answers = directory.lookup(&ids).await;
        let now = Instant::now();
        let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.retain(|_, (_, at)| now.duration_since(*at) < KEEP_ANSWERS);
        match answers {
            Ok(statuses) if statuses.len() == ids.len() => {
                for ((id, reply), status) in waiting.into_iter().zip(statuses) {
                    let verdict = verdict_of(status);
                    cache.insert(id, (verdict.clone(), now));
                    drop(reply.send(verdict));
                }
            }
            other => {
                if let Err(error) = other {
                    tracing::warn!(%error, "the directory can't be reached");
                } else {
                    tracing::error!("the directory answered a lookup with the wrong count");
                }
                for (id, reply) in waiting {
                    let verdict = cache
                        .get(&id)
                        .map_or(Verdict::Unreachable, |(verdict, _)| verdict.clone());
                    drop(reply.send(verdict));
                }
            }
        }
    }
}

fn verdict_of(status: MachineStatus) -> Verdict {
    match status {
        MachineStatus::Linked { account } => Verdict::Allowed {
            account: Some(account),
        },
        MachineStatus::NotLinked => Verdict::Refused,
    }
}

impl<G: GatewayDirectory> Authoriser for DirectoryAuthoriser<G> {
    fn check(&self, id: MachineId) -> BoxFuture<'_, Verdict> {
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            if self.lookups.try_send((id, reply)).is_err() {
                return Verdict::Unreachable;
            }
            answer.await.unwrap_or(Verdict::Unreachable)
        })
    }

    fn recheck(&self, ids: Vec<MachineId>) -> BoxFuture<'_, Vec<MachineId>> {
        Box::pin(async move {
            let mut revoked = Vec::new();
            for chunk in ids.chunks(MAX_BATCH) {
                match self.directory.lookup(chunk).await {
                    Ok(statuses) => revoked.extend(
                        chunk
                            .iter()
                            .zip(statuses)
                            .filter(|(_, status)| *status == MachineStatus::NotLinked)
                            .map(|(id, _)| *id),
                    ),
                    Err(error) => {
                        tracing::warn!(%error, "cannot recheck the connected machines");
                        break;
                    }
                }
            }
            revoked
        })
    }

    fn revoked(&self) -> broadcast::Receiver<MachineId> {
        self.revoked.subscribe()
    }

    fn presence(&self, id: MachineId, up: bool) {
        let directory = Arc::clone(&self.directory);
        let presence = if up {
            Presence::Up {
                held_by: self.held_by.clone(),
            }
        } else {
            Presence::DownFrom {
                held_by: self.held_by.clone(),
            }
        };
        tokio::spawn(async move {
            if let Err(error) = directory.report(&id, presence).await {
                tracing::debug!(%error, "cannot report a machine's presence");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_allow_list_skips_comments_and_bad_lines() {
        let id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let text = format!("# machines\n{id}  # the main one\n\nnot-an-id\n");
        let ids = parse_list(&text);
        assert_eq!(ids.len(), 1);
        assert!(ids.contains(&id.parse().unwrap()));
    }

    #[tokio::test]
    async fn a_line_taken_off_the_list_is_revoked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machines");
        let a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        std::fs::write(&path, format!("{a}\n{b}\n")).unwrap();
        let list = AllowList::open(path.clone()).unwrap();
        let mut revoked = list.revoked();
        assert_eq!(
            list.check(a.parse().unwrap()).await,
            Verdict::Allowed { account: None }
        );
        std::fs::write(&path, format!("{a}\n")).unwrap();
        list.reload().unwrap();
        assert_eq!(revoked.recv().await.unwrap(), b.parse().unwrap());
        assert_eq!(list.check(b.parse().unwrap()).await, Verdict::Refused);
        assert_eq!(
            list.recheck(vec![a.parse().unwrap(), b.parse().unwrap()])
                .await,
            [b.parse::<MachineId>().unwrap()]
        );
    }
}
