//! Facts: the context folder, one small markdown file per fact (`opensecond_core::memory::facts`),
//! which the assistant keeps with its fact tools and the owner corrects, forgets and marks in
//! the app ("About you").
//!
//! The folder is `context/` beside the database, one file per fact, so a folder laid out the
//! same is used as it is; it goes into the server's backup with the database. Every
//! change goes through one lock, so two at once can't pick the same new file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jiff::Timestamp;
use opensecond_core::event::NewEvent;
use opensecond_core::memory::facts::{CATEGORIES, Fact, PEOPLE, is_id, parse, render};
use opensecond_core::memory::forget::{self, Tombstone};
use opensecond_core::memory::iso;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{DbError, EventStore};
use opensecond_plugin_memory::MemoryPlugin;
pub use opensecond_plugin_memory::facts::{
    FORGOTTEN, FactWriteDisposition, ProjectChange, SetFact, SetPerson, SpaceChange, fact_to_api,
};
use opensecond_plugin_memory::facts::{
    agent_category_of, find_person_by_chat, is_agent_category, plan_fact_write, plan_person_write,
    validate_profile_say,
};
use tokio::sync::Mutex;

/// Detailed result of persisting and grounding/revising a fact write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactWriteOutcome {
    /// Assigned or updated fact identifier (`category/slug`).
    pub id: String,
    /// Entrenchment disposition applied during write planning.
    pub disposition: FactWriteDisposition,
    /// Prior active/contested fact ids automatically marked superseded on disk.
    pub superseded_fact_ids: Vec<String>,
    /// True when `RevisionEngine` rejected overwriting a higher-authority incumbent.
    pub rejected_by_entrenchment: bool,
    /// Preserved higher-authority incumbent fact id when rejected by entrenchment.
    pub incumbent_id: Option<String>,
}

/// The context folder's name in the data folder.
pub const FOLDER: &str = "context";

/// Why a fact was not kept or forgotten.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FactError {
    /// The request can't be done; the text says why, for the one who asked.
    #[error("{0}")]
    Refused(String),
    /// The folder could not be read or written.
    #[error("the context folder could not be read or written")]
    Folder(#[source] io::Error),
    /// The event telling the assistant could not be stored.
    #[error("the assistant could not be told")]
    Event(#[source] DbError),
}

/// Keeps the context folder as a thin kernel shim backed by `opensecond-plugin-memory`.
#[derive(Clone, Debug)]
pub struct FactService {
    root: PathBuf,
    clock: Arc<dyn Clock>,
    events: EventStore,
    writing: Arc<Mutex<()>>,
    memory: Option<MemoryPlugin>,
}

impl FactService {
    /// A service keeping the facts in the folder `root`, telling the assistant through
    /// `events`.
    #[must_use]
    pub fn new(root: PathBuf, clock: Arc<dyn Clock>, events: EventStore) -> Self {
        Self {
            root,
            clock,
            events,
            writing: Arc::new(Mutex::new(())),
            memory: None,
        }
    }

    /// Attaches [`MemoryPlugin`] so fact mutations synchronize the in-memory context cache and
    /// ADR 0034 forgetting purges matching plugin cues.
    #[must_use]
    pub fn with_memory(mut self, memory: MemoryPlugin) -> Self {
        self.memory = Some(memory);
        self
    }

    /// The context folder beside the database file `database`.
    #[must_use]
    pub fn folder_beside(database: &Path) -> PathBuf {
        database
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(FOLDER)
    }

    /// Every fact (of `category`, when given), most recently changed first.
    ///
    /// # Errors
    ///
    /// [`FactError::Folder`].
    pub async fn facts(&self, category: Option<&str>) -> Result<Vec<Fact>, FactError> {
        let root = self.root.clone();
        let category = category.map(str::to_owned);
        blocking(move || read_all(&root, category.as_deref())).await
    }

    /// Every fact visible inside `space` (`None` returns all Spaces), most recently changed first.
    ///
    /// # Errors
    ///
    /// [`FactError::Folder`].
    pub async fn facts_in_space(
        &self,
        category: Option<&str>,
        space: Option<opensecond_core::SpaceId>,
    ) -> Result<Vec<Fact>, FactError> {
        let mut facts = self.facts(category).await?;
        if let Some(target) = space {
            facts.retain(|fact| fact.visible_in_space(target.get()));
        }
        Ok(facts)
    }

    /// What changes whenever a fact is written, moved or forgotten (for recall, to read the
    /// facts again only then).
    ///
    /// # Errors
    ///
    /// [`FactError::Folder`] (never, today: an unreadable folder stamps as empty).
    pub async fn stamp(&self) -> Result<String, FactError> {
        let root = self.root.clone();
        blocking(move || Ok(stamp(&root))).await
    }

    /// Keeps `change`: a new fact, or a changed one (moving to another category, or to a
    /// title with another file name, moves its file). Its id.
    ///
    /// # Errors
    ///
    /// [`FactError::Refused`] for a category that isn't one, or an id that isn't a fact;
    /// [`FactError::Folder`].
    pub async fn set_fact(&self, change: SetFact) -> Result<String, FactError> {
        self.set_fact_with_outcome(change)
            .await
            .map(|outcome| outcome.id)
    }

    /// Keeps `change`, runs grounding + belief revision, updates any auto-superseded incumbent on
    /// disk, and returns the detailed [`FactWriteOutcome`].
    ///
    /// # Errors
    ///
    /// [`FactError::Refused`] for a category that isn't one, or an id that isn't a fact;
    /// [`FactError::Folder`].
    pub async fn set_fact_with_outcome(
        &self,
        change: SetFact,
    ) -> Result<FactWriteOutcome, FactError> {
        let planned = {
            let _writing = self.writing.lock().await;
            let root = self.root.clone();
            let now = iso(self.clock.now());
            blocking(move || set_fact(&root, &change, &now)).await?
        };
        let id = planned.id;
        let disposition = planned.disposition;
        let mut superseded_fact_ids = Vec::new();
        let mut rejected_by_entrenchment = !matches!(disposition, FactWriteDisposition::Apply);
        let mut incumbent_id = match &disposition {
            FactWriteDisposition::Apply => None,
            FactWriteDisposition::IsolatedPendingByEntrenchment { incumbent_id, .. } => {
                Some(incumbent_id.clone())
            }
        };

        if let Some(memory) = &self.memory {
            if let Some(old_id) = planned.remove_old_id.as_deref() {
                memory
                    .on_fact_dropped(old_id, "fact renamed or moved")
                    .await;
            }
            if let Some(outcome) = memory
                .on_fact_written(&planned.fact, planned.updated_existing)
                .await
            {
                superseded_fact_ids = outcome.superseded_fact_ids;
                rejected_by_entrenchment |= outcome.rejected_by_entrenchment;
                if incumbent_id.is_none() {
                    incumbent_id = outcome.incumbent_id;
                }
                self.mark_superseded(&superseded_fact_ids, &id).await;
            }
        }
        Ok(FactWriteOutcome {
            id,
            disposition,
            superseded_fact_ids,
            rejected_by_entrenchment,
            incumbent_id,
        })
    }

    /// Keeps `change` on a person's card; its id.
    ///
    /// # Errors
    ///
    /// [`FactError::Refused`] for an id that isn't a card, or a new card without a name;
    /// [`FactError::Folder`].
    pub async fn set_person(&self, change: SetPerson) -> Result<String, FactError> {
        let planned = {
            let _writing = self.writing.lock().await;
            let root = self.root.clone();
            let now = iso(self.clock.now());
            blocking(move || set_person(&root, change, &now)).await?
        };
        let id = planned.id;
        if let Some(memory) = &self.memory
            && let Some(outcome) = memory
                .on_fact_written(&planned.fact, planned.updated_existing)
                .await
        {
            self.mark_superseded(&outcome.superseded_fact_ids, &id)
                .await;
        }
        Ok(id)
    }

    /// Converts a core [`Fact`] into its API wire representation enriched with cached cognition
    /// provenance (`authority`, `groundingStatus`, `groundingReceiptId`, `supersededBy`).
    #[must_use]
    pub fn enrich_fact(&self, fact: Fact) -> opensecond_api::facts::Fact {
        match &self.memory {
            Some(memory) => memory.enrich_fact(fact),
            None => fact_to_api(fact),
        }
    }

    async fn mark_superseded(&self, old_ids: &[String], by_id: &str) {
        for old_id in old_ids {
            if old_id == by_id {
                continue;
            }
            let by_owned = by_id.to_owned();
            if let Ok(updated) = self
                .change(old_id, move |fact| fact.superseded_by = Some(by_owned))
                .await
                && let Some(memory) = &self.memory
            {
                memory.notify_fact_upserted(updated);
            }
        }
    }

    /// Forgets the fact `id` for good, as the owner asked: its file goes, and a tombstone of
    /// `words` and `keys` (its distinctive words, as hashes) is kept, so the same thing isn't
    /// kept again.
    /// The fact as it was.
    ///
    /// # Errors
    ///
    /// [`FactError::Refused`] when there is no such fact; [`FactError::Folder`].
    pub async fn forget(
        &self,
        id: &str,
        words: &[String],
        keys: &[String],
    ) -> Result<Fact, FactError> {
        let tombstone = Tombstone::new(&iso(self.clock.now()), words, keys);
        let fact = {
            let _writing = self.writing.lock().await;
            let root = self.root.clone();
            let id_owned = id.to_owned();
            let tomb_copy = tombstone.clone();
            blocking(move || {
                let fact = read_one(&root, &id_owned)?;
                let mut kept = fs::read_to_string(root.join(forget::FILE)).unwrap_or_default();
                if !kept.is_empty() && !kept.ends_with('\n') {
                    kept.push('\n');
                }
                kept.push_str(&tomb_copy.line());
                kept.push('\n');
                write_whole(&root.join(forget::FILE), kept.as_bytes())
                    .map_err(FactError::Folder)?;
                fs::remove_file(file_of(&root, &id_owned)).map_err(FactError::Folder)?;
                Ok(fact)
            })
            .await?
        };
        if let Some(memory) = &self.memory {
            memory.on_fact_forgotten(id, &tombstone).await;
        }
        Ok(fact)
    }

    /// The tombstones of what the owner forgot.
    ///
    /// # Errors
    ///
    /// [`FactError::Folder`].
    pub async fn tombstones(&self) -> Result<Vec<Tombstone>, FactError> {
        let root = self.root.clone();
        blocking(move || Ok(tombstones(&root))).await
    }

    /// The owner confirms fact `id`: it no longer waits, and goes into the profile.
    ///
    /// # Errors
    ///
    /// [`FactError::Refused`] when there is no such fact; [`FactError::Folder`].
    pub async fn confirm(&self, id: &str) -> Result<(), FactError> {
        let updated = self
            .change(id, |fact| {
                fact.pending = false;
                if fact.confidence.is_none() {
                    fact.confidence = Some("owner_confirmed".to_owned());
                }
            })
            .await?;
        if let Some(memory) = &self.memory
            && let Some(outcome) = memory.on_fact_confirmed(&updated).await
        {
            self.mark_superseded(&outcome.superseded_fact_ids, &updated.id)
                .await;
        }
        Ok(())
    }

    /// The owner's say on fact `id` in the profile: `pin`, `hide`, or none (as it comes).
    ///
    /// # Errors
    ///
    /// [`FactError::Refused`] for another say or no such fact; [`FactError::Folder`].
    pub async fn set_profile(&self, id: &str, say: Option<&str>) -> Result<(), FactError> {
        let say = validate_profile_say(say).map_err(FactError::Refused)?;
        let updated = self.change(id, move |fact| fact.profile = say).await?;
        if let Some(memory) = &self.memory {
            memory.notify_fact_upserted(updated);
        }
        Ok(())
    }

    /// Changes fact `id` with `edit` and writes it.
    async fn change(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Fact) + Send + 'static,
    ) -> Result<Fact, FactError> {
        let _writing = self.writing.lock().await;
        let root = self.root.clone();
        let id = id.to_owned();
        let now = iso(self.clock.now());
        blocking(move || {
            let mut fact = read_one(&root, &id)?;
            edit(&mut fact);
            write(&root, &fact, &now)?;
            fact.updated = now;
            Ok(fact)
        })
        .await
    }

    /// Writes `profile` to the context folder's profile file (`_profile.md`).
    ///
    /// # Errors
    ///
    /// [`FactError::Folder`].
    pub async fn write_profile(&self, profile: String) -> Result<(), FactError> {
        let root = self.root.clone();
        blocking(move || {
            fs::create_dir_all(&root).map_err(FactError::Folder)?;
            let path = root.join(opensecond_core::memory::profile::FILE);
            if fs::read_to_string(&path).ok().as_deref() == Some(profile.as_str()) {
                return Ok(());
            }
            write_whole(&path, profile.as_bytes()).map_err(FactError::Folder)
        })
        .await
    }

    /// The context folder.
    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.root
    }

    /// Forgets the fact `id`.
    ///
    /// # Errors
    ///
    /// [`FactError::Refused`] when there is no such fact; [`FactError::Folder`].
    pub async fn drop_fact(&self, id: &str) -> Result<(), FactError> {
        {
            let _writing = self.writing.lock().await;
            let root = self.root.clone();
            let id_owned = id.to_owned();
            blocking(move || {
                let path = file_of(&root, &id_owned);
                if !is_id(&id_owned) || !path.is_file() {
                    return Err(FactError::Refused(format!("no fact {id_owned}")));
                }
                fs::remove_file(path).map_err(FactError::Folder)
            })
            .await?;
        }
        if let Some(memory) = &self.memory {
            memory.on_fact_dropped(id, "fact dropped").await;
        }
        Ok(())
    }

    /// The card of the person whose chat `chat` is, if any.
    ///
    /// # Errors
    ///
    /// [`FactError::Folder`].
    pub async fn person_for(&self, chat: &str) -> Result<Option<Fact>, FactError> {
        let people = self.facts(Some(PEOPLE)).await?;
        Ok(find_person_by_chat(&people, chat).cloned())
    }

    /// Tells Main's assistant `text` (a `fact` event), for what the owner changed in the app.
    ///
    /// # Errors
    ///
    /// [`FactError::Event`].
    pub async fn tell(&self, text: String) -> Result<(), FactError> {
        self.events
            .add(NewEvent::new(RoomId::MAIN, "fact", text), self.clock.now())
            .await
            .map(drop)
            .map_err(FactError::Event)
    }

    /// When the clock says it is.
    #[must_use]
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }
}

/// Runs `work` on a blocking thread.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, FactError> + Send + 'static,
) -> Result<T, FactError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| FactError::Folder(io::Error::other(error)))?
}

/// The file of the fact `id`.
fn file_of(root: &Path, id: &str) -> PathBuf {
    root.join(format!("{id}.md"))
}

/// Every fact in `root` (of `category` only, when given), most recently changed first; within
/// a category, by file name.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "a fact's file ends in `.md` exactly, as it is written"
)]
fn read_all(root: &Path, category: Option<&str>) -> Result<Vec<Fact>, FactError> {
    let categories: Vec<&str> = match category {
        Some(category) => vec![category],
        None => CATEGORIES.to_vec(),
    };
    let mut facts = Vec::new();
    for category in categories {
        let folder = root.join(category);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(FactError::Folder(error)),
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".md"))
            .collect();
        names.sort_unstable();
        for name in names {
            let raw = fs::read_to_string(folder.join(&name)).map_err(FactError::Folder)?;
            facts.push(parse(category, &name, &raw));
        }
    }
    facts.sort_by(|a, b| b.updated.cmp(&a.updated));
    Ok(facts)
}

/// The fact `id`, refused when there is none.
fn read_one(root: &Path, id: &str) -> Result<Fact, FactError> {
    let category = id.split_once('/').map(|(category, _)| category);
    if !is_id(id) || !file_of(root, id).is_file() {
        return Err(FactError::Refused(format!("no fact {id}")));
    }
    let only = category.filter(|category| is_agent_category(category));
    read_all(root, only.or(category))?
        .into_iter()
        .find(|fact| fact.id == id)
        .ok_or_else(|| FactError::Refused(format!("no fact {id}")))
}

/// The tombstones in `root` (none when it has no file of them).
fn tombstones(root: &Path) -> Vec<Tombstone> {
    fs::read_to_string(root.join(forget::FILE)).map_or_default(|text| forget::read_all(&text))
}

/// Writes `fact` to its file at `now`.
fn write(root: &Path, fact: &Fact, now: &str) -> Result<(), FactError> {
    fs::create_dir_all(root.join(&fact.category)).map_err(FactError::Folder)?;
    write_whole(&file_of(root, &fact.id), render(fact, now).as_bytes()).map_err(FactError::Folder)
}

/// Writes `bytes` to `path` whole or not at all: into a hidden file beside it, flushed to the
/// disk, then renamed over it, so a crash leaves the old file or the new one, never half of one.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("no file name"))?
        .to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.tmp"));
    let written = (|| {
        let mut file = fs::File::create(&temporary)?;
        io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if written.is_err()
        && let Err(error) = fs::remove_file(&temporary)
    {
        tracing::debug!(error = %error, "a half-written fact file was left behind");
    }
    written
}

/// What changes whenever a fact is written, moved or forgotten: for each category's folder,
/// how many facts it holds, when the newest changed and their total size.
fn stamp(root: &Path) -> String {
    let mut out = Vec::new();
    for category in CATEGORIES {
        let Ok(entries) = fs::read_dir(root.join(category)) else {
            continue;
        };
        let (mut count, mut newest, mut size) = (0_u64, 0_u128, 0_u64);
        for entry in entries.filter_map(Result::ok) {
            if !entry.file_name().to_string_lossy().ends_with(".md") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            count += 1;
            size += meta.len();
            let changed = meta
                .modified()
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |at| at.as_nanos());
            newest = newest.max(changed);
        }
        out.push(format!("{category}:{count}:{newest}:{size}"));
    }
    out.join(";")
}

fn set_fact(
    root: &Path,
    change: &SetFact,
    now: &str,
) -> Result<opensecond_plugin_memory::facts::PlannedFactWrite, FactError> {
    let scope = match change.id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => agent_category_of(id),
        None => Some(change.category.as_str()),
    };
    let existing = if scope.is_some_and(is_agent_category) || change.id.is_none() {
        read_all(root, scope)?
    } else {
        read_all(root, None)?
    };
    let mut planned = plan_fact_write(change, &existing, &tombstones(root), |id| {
        file_of(root, id).is_file()
    })
    .map_err(FactError::Refused)?;

    if let Some(old_id) = planned.remove_old_id.as_deref() {
        fs::remove_file(file_of(root, old_id)).map_err(FactError::Folder)?;
    }
    write(root, &planned.fact, now)?;
    now.clone_into(&mut planned.fact.updated);
    Ok(planned)
}

fn set_person(
    root: &Path,
    change: SetPerson,
    now: &str,
) -> Result<opensecond_plugin_memory::facts::PlannedPersonWrite, FactError> {
    let people = read_all(root, Some(PEOPLE))?;
    let mut planned = plan_person_write(change, &people, now, |id| file_of(root, id).is_file())
        .map_err(FactError::Refused)?;
    write(root, &planned.fact, now)?;
    now.clone_into(&mut planned.fact.updated);
    Ok(planned)
}

#[cfg(test)]
mod tests {
    use opensecond_core::ManualClock;

    use super::*;

    async fn service() -> (tempfile::TempDir, FactService) {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = opensecond_db::Database::connect(&url).await.unwrap();
        let clock = Arc::new(ManualClock::new("2026-11-24T10:00:00Z".parse().unwrap()));
        let facts = FactService::new(dir.path().join(FOLDER), clock, db.events());
        (dir, facts)
    }

    fn fact(category: &str, title: &str, text: &str) -> SetFact {
        SetFact {
            category: category.to_owned(),
            title: title.to_owned(),
            text: text.to_owned(),
            ..SetFact::default()
        }
    }

    #[tokio::test]
    async fn a_fact_is_kept_found_by_title_moved_and_forgotten() {
        let (dir, facts) = service().await;
        let id = facts
            .set_fact(fact("home", "Keys", "Under the mat"))
            .await
            .unwrap();
        assert_eq!(id, "home/keys");
        let raw =
            fs::read_to_string(dir.path().join("context").join("home").join("keys.md")).unwrap();
        assert!(
            raw.starts_with("---\ntitle: Keys\nsource: \nupdated: 2026-11-24T10:00:00.000Z\n"),
            "{raw}"
        );

        let again = facts
            .set_fact(fact("home", "keys", "In the drawer"))
            .await
            .unwrap();
        assert_eq!(again, "home/keys", "the same title is the same fact");
        assert_eq!(facts.facts(None).await.unwrap().len(), 1);

        let other = facts
            .set_fact(fact("home", "Keys!", "A second set"))
            .await
            .unwrap();
        assert_eq!(
            other, "home/keys-2",
            "another title never overwrites a fact"
        );

        let moved = facts
            .set_fact(SetFact {
                id: Some("home/keys".to_owned()),
                ..fact("work", "Office keys", "At reception")
            })
            .await
            .unwrap();
        assert_eq!(moved, "work/office-keys");
        assert!(
            !dir.path()
                .join("context")
                .join("home")
                .join("keys.md")
                .exists()
        );

        let refused = facts
            .set_fact(fact("pets", "Cat", "Grey"))
            .await
            .unwrap_err();
        assert!(
            refused
                .to_string()
                .starts_with("category must be one of people")
        );
        let missing = facts
            .set_fact(SetFact {
                id: Some("work/nothing".to_owned()),
                ..fact("work", "x", "y")
            })
            .await
            .unwrap_err();
        assert_eq!(missing.to_string(), "no fact work/nothing");

        facts.drop_fact("work/office-keys").await.unwrap();
        let left = facts.facts(None).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, "home/keys-2");
        assert_eq!(
            facts
                .drop_fact("../opensecond")
                .await
                .unwrap_err()
                .to_string(),
            "no fact ../opensecond"
        );
    }

    #[tokio::test]
    async fn a_card_is_found_by_chat_or_name_and_keeps_what_it_had() {
        let (_dir, facts) = service().await;
        let id = facts
            .set_person(SetPerson {
                who: Some("Ada Lovelace (engine team)".to_owned()),
                now: Some("Waiting on the contract".to_owned()),
                chat: Some("wa:662".to_owned()),
                ..SetPerson::default()
            })
            .await
            .unwrap();
        assert_eq!(id, "people/ada-lovelace");
        let same = facts
            .set_person(SetPerson {
                chat: Some("wa:662".to_owned()),
                important: Some(true),
                ..SetPerson::default()
            })
            .await
            .unwrap();
        assert_eq!(same, id);
        let card = facts.person_for("wa:662").await.unwrap().unwrap();
        assert_eq!(card.title, "Ada Lovelace");
        assert_eq!(card.now.as_deref(), Some("Waiting on the contract"));
        assert_eq!(card.important, Some(true));
        facts
            .set_person(SetPerson {
                id: Some(id.clone()),
                important: Some(false),
                ..SetPerson::default()
            })
            .await
            .unwrap();
        assert_eq!(
            facts.person_for("wa:662").await.unwrap().unwrap().important,
            None
        );
        let refused = facts.set_person(SetPerson::default()).await.unwrap_err();
        assert_eq!(refused.to_string(), "a new person needs who");
        let missing = facts
            .set_person(SetPerson {
                id: Some("people/nobody".to_owned()),
                ..SetPerson::default()
            })
            .await
            .unwrap_err();
        assert_eq!(missing.to_string(), "no person people/nobody");
    }
}
