//! The Tasks list's filters and views: a filter's tasks with each value's count, the built-in
//! and saved views with theirs, and the saved views kept for every device. The rules are
//! [`super::filter`]'s; this gathers what they look at.

use std::collections::{BTreeMap, BTreeSet};

use api::task_filter::{
    NewTaskView, TaskFilter, TaskQueryAnswer, TaskQueryRequest, TaskSort, TaskView, TaskViewPatch,
    TaskViews,
};
use jiff::ToSpan as _;
use opensecond_api as api;
use opensecond_core::task::board::ProjectStatus;
use opensecond_core::task::search::TaskSearch;
use opensecond_core::task::{Task, TaskId};
use opensecond_db::{StoredView, ViewChange};

use super::filter::{self, Candidate, Facts, Profiled, ProjectFact};
use super::{TaskError, TaskService};
use opensecond_server_foundation::convert::timestamp_to_api;

/// How far back finished and put-away tasks are looked at.
const CLOSED_DAYS: i64 = 30;
/// At most this many tasks in an answer.
const MAX_LIMIT: u32 = 500;
const DEFAULT_LIMIT: u32 = 200;
/// How long the state's view counts are kept before they are counted again.
const VIEWS_FRESH: jiff::SignedDuration = jiff::SignedDuration::from_secs(20);
/// How long the tasks the board doesn't list are kept shaped.
const EXTRA_FRESH: jiff::SignedDuration = jiff::SignedDuration::from_secs(60);

/// A saved view's id as the API words it, and back.
fn view_id(id: i64) -> String {
    id.to_string()
}

impl TaskService {
    /// What the filters look at: every open task (parked ones too), and those finished or put
    /// away in the last month, top-level ones only, with every subtask that runs now (its own
    /// row under Running, so nothing at work is left out); `words` adds any older task they
    /// find.
    async fn profiles(&self, words: &str) -> Result<(Vec<Profiled>, Facts), TaskError> {
        let now = self.now();
        let (board, listed, _, family) = self.board().await?;
        let shaped_listed = self.shape_with(&listed, Some(&board), &family).await?;
        let listed_ids: BTreeSet<TaskId> = listed.iter().map(|t| t.id).collect();
        let mut issues: Vec<api::tasks::Issue> = shaped_listed
            .into_iter()
            .filter(|i| {
                i.kind.is_none()
                    && (i.parent.is_none()
                        || i.section == Some(api::task_filter::TaskState::Running))
            })
            .collect();
        // The tasks the board doesn't list (parked, finished before this week, put away) change
        // seldom and are many: shaped at most every EXTRA_FRESH.
        let cached = self
            .extras_cache
            .lock()
            .map_or(None, |c| c.clone())
            .filter(|(at, _)| now.duration_since(*at) < EXTRA_FRESH);
        let extras = if let Some((_, extras)) = cached {
            extras
        } else {
            let since = now.checked_sub((CLOSED_DAYS * 24).hours()).unwrap_or(now);
            let extra = self.tasks.filter_extra(since, now).await?;
            let shaped = self.shape_with(&extra, Some(&board), &family).await?;
            if let Ok(mut cache) = self.extras_cache.lock() {
                *cache = Some((now, shaped.clone()));
            }
            shaped
        };
        issues.extend(
            extras
                .into_iter()
                .filter(|i| !listed_ids.contains(&TaskId::new(i.id.get()))),
        );
        if !words.trim().is_empty() {
            let mut search = TaskSearch::new(words).limited(Some(100));
            search.statuses = Vec::new();
            let found: Vec<Task> = self
                .tasks
                .search(&search)
                .await?
                .into_iter()
                .filter(|t| {
                    t.parent.is_none()
                        && !t.finding
                        && !issues.iter().any(|i| i.id.get() == t.id.get())
                })
                .collect();
            issues.extend(self.shape_with(&found, Some(&board), &family).await?);
        }
        let ids: Vec<TaskId> = issues.iter().map(|i| TaskId::new(i.id.get())).collect();
        let links = self.links.of_each(&ids).await?;
        let facts = self.facts(now).await?;
        let profiled = issues
            .into_iter()
            .map(|issue| {
                let mine = links.get(&TaskId::new(issue.id.get()));
                let mut kinds: BTreeSet<String> =
                    mine.map_or_default(|l| l.iter().map(|l| l.kind.clone()).collect());
                let huts: BTreeSet<String> =
                    mine.map_or_default(|l| l.iter().filter_map(|l| l.machine.clone()).collect());
                if issue
                    .artifacts
                    .iter()
                    .any(|a| a.kind == "link" && a.url.contains("/pull/"))
                {
                    kinds.insert("pr".to_owned());
                }
                filter::profile(
                    Candidate {
                        issue,
                        links: kinds,
                        huts,
                    },
                    &facts,
                )
            })
            .collect();
        Ok((profiled, facts))
    }

    /// The names the filters show: projects in the list's order, areas, goals and huts.
    async fn facts(&self, now: jiff::Timestamp) -> Result<Facts, TaskError> {
        let mut projects = self.projects.list().await?;
        projects.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.id.cmp(&b.id)));
        let projects = projects
            .into_iter()
            .filter(|p| p.status != ProjectStatus::Done)
            .map(|p| ProjectFact {
                id: p.id.get(),
                name: p.name,
                resting: matches!(p.status, ProjectStatus::Paused | ProjectStatus::Archived),
                goal: p.goal.map(opensecond_core::task::GoalId::get),
            })
            .collect();
        let areas = self
            .areas
            .list(None)
            .await?
            .into_iter()
            .map(|a| (a.id.get(), a.name))
            .collect();
        let goals = self
            .plan
            .goals()
            .await?
            .into_iter()
            .map(|g| (g.id.get(), g.short.clone().unwrap_or(g.title)))
            .collect();
        Ok(Facts {
            now,
            zone: self.zone.clone(),
            projects,
            areas,
            goals,
            huts: self.hut_names.read().map_or_default(|names| names.clone()),
        })
    }

    /// The tasks `request`'s filter keeps, sorted, at most its limit, with each value's count.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn query(&self, request: &TaskQueryRequest) -> Result<TaskQueryAnswer, TaskError> {
        let (profiled, mut facts) = self.profiles(&request.filter.text).await?;
        add_huts(&mut facts, &profiled);
        let sort = request.sort.clone().unwrap_or(TaskSort::Board);
        let kept = filter::apply(&profiled, &request.filter, &sort, &facts);
        let limit = request.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        Ok(TaskQueryAnswer {
            total: u32::try_from(kept.len()).unwrap_or(u32::MAX),
            tasks: kept
                .into_iter()
                .take(usize::try_from(limit).unwrap_or(usize::MAX))
                .map(|t| t.issue.clone())
                .collect(),
            facets: filter::counts(&profiled, &request.filter, &facts),
        })
    }

    /// The built-in views, then the saved ones, each with its count now.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn views(&self) -> Result<TaskViews, TaskError> {
        let (profiled, mut facts) = self.profiles("").await?;
        add_huts(&mut facts, &profiled);
        self.views_over(&profiled, &facts).await
    }

    /// The views for the state, counted at most every `VIEWS_FRESH`: the state is read
    /// often, and counting looks at every task.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn state_views(&self) -> Result<Vec<TaskView>, TaskError> {
        let now = self.now();
        let cached = self.views_cache.lock().map_or(None, |c| c.clone());
        match cached {
            Some((at, views)) if now.duration_since(at) < VIEWS_FRESH => Ok(views),
            // Older: these now, counted again behind them for the next look.
            Some((_, views)) => {
                if !self
                    .views_counting
                    .swap(true, std::sync::atomic::Ordering::AcqRel)
                {
                    let service = self.clone();
                    tokio::spawn(async move {
                        if let Ok(fresh) = service.views().await
                            && let Ok(mut cache) = service.views_cache.lock()
                        {
                            *cache = Some((service.now(), fresh.views));
                        }
                        service
                            .views_counting
                            .store(false, std::sync::atomic::Ordering::Release);
                    });
                }
                Ok(views)
            }
            None => {
                let views = self.views().await?.views;
                if let Ok(mut cache) = self.views_cache.lock() {
                    *cache = Some((now, views.clone()));
                }
                Ok(views)
            }
        }
    }

    /// Names the huts the filters show (`machine` → its name in words).
    pub fn name_huts(&self, names: BTreeMap<String, String>) {
        if let Ok(mut huts) = self.hut_names.write() {
            *huts = names;
        }
    }

    /// Counts the views again at the next look (one was saved, changed or dropped).
    fn forget_views(&self) {
        if let Ok(mut cache) = self.views_cache.lock() {
            *cache = None;
        }
    }

    async fn views_over(
        &self,
        profiled: &[Profiled],
        facts: &Facts,
    ) -> Result<TaskViews, TaskError> {
        let mut views = filter::builtin_views();
        for (place, view) in views.iter_mut().enumerate() {
            view.position = i32::try_from(place).unwrap_or(i32::MAX);
        }
        views.extend(self.task_views.list().await?.into_iter().map(saved));
        for view in &mut views {
            view.count = filter::count(profiled, &view.filter, facts);
        }
        Ok(TaskViews { views })
    }

    /// Saves a view.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn save_view(&self, new: &NewTaskView) -> Result<TaskView, TaskError> {
        let filter = serde_json::to_string(&new.filter).unwrap_or_else(|_| "{}".to_owned());
        let stored = self
            .task_views
            .create(
                new.name.trim(),
                &filter,
                new.sort.as_ref().map(TaskSort::as_str),
                new.pinned,
                self.now(),
            )
            .await?;
        self.forget_views();
        Ok(saved(stored))
    }

    /// Changes saved view `id`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn change_view(
        &self,
        id: i64,
        patch: &TaskViewPatch,
    ) -> Result<Option<TaskView>, TaskError> {
        let change = ViewChange {
            name: patch.name.as_ref().map(|n| n.trim().to_owned()),
            filter: patch
                .filter
                .as_ref()
                .map(|f| serde_json::to_string(f).unwrap_or_else(|_| "{}".to_owned())),
            sort: patch.sort.as_ref().map(|s| match s {
                TaskSort::Board => None,
                other => Some(other.as_str().to_owned()),
            }),
            pinned: patch.pinned,
            position: patch.position,
        };
        let changed = self.task_views.update(id, change, self.now()).await?;
        if changed.is_some() {
            self.forget_views();
        }
        Ok(changed.map(saved))
    }

    /// Drops saved view `id`; whether there was one.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn drop_view(&self, id: i64) -> Result<bool, TaskError> {
        let gone = self.task_views.delete(id).await?;
        if gone {
            self.forget_views();
        }
        Ok(gone)
    }
}

/// The huts the tasks run on, named unless named already: its run's words ("the Mac"), else
/// its id ("pc" → "Pc").
fn add_huts(facts: &mut Facts, profiled: &[Profiled]) {
    for t in profiled {
        let place = t
            .issue
            .live
            .as_ref()
            .and_then(|l| l.run.as_ref())
            .and_then(|r| r.place.clone());
        for hut in t.hut_values() {
            if hut == "none" {
                continue;
            }
            facts.huts.entry(hut.clone()).or_insert_with(|| {
                place.clone().unwrap_or_else(|| {
                    let mut chars = hut.chars();
                    chars
                        .next()
                        .map_or_default(|c| c.to_uppercase().chain(chars).collect())
                })
            });
        }
    }
}

/// How long the model may take to read a typed filter.
const PARSE_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

impl TaskService {
    /// `text` read as a filter to offer: by the model `judge` (unless `quick`, or it is off,
    /// slow or answers no filter), else by known words.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn parse(
        &self,
        text: &str,
        quick: bool,
        judge: std::sync::Arc<dyn super::Judge>,
    ) -> Result<api::task_filter::ParsedFilter, TaskError> {
        let (profiled, mut facts) = self.profiles("").await?;
        add_huts(&mut facts, &profiled);
        let keywords = super::parse::by_keywords(text, &facts);
        if quick || !judge.on() || text.trim().is_empty() {
            return Ok(keywords);
        }
        let rules = super::parse::model_rules(&facts);
        let answer = tokio::time::timeout(PARSE_WAIT, judge.judge(&rules, text))
            .await
            .ok()
            .flatten();
        Ok(answer
            .and_then(|a| super::parse::from_model(&a, &facts))
            .unwrap_or(keywords))
    }
}

/// A saved view as the API writes it (its count filled in later).
fn saved(view: StoredView) -> TaskView {
    TaskView {
        id: view_id(view.id),
        name: view.name,
        builtin: false,
        pinned: view.pinned,
        position: view.position,
        filter: serde_json::from_str::<TaskFilter>(&view.filter).unwrap_or_default(),
        sort: view.sort.map(TaskSort::from),
        count: 0,
        updated: Some(timestamp_to_api(view.updated)),
    }
}
