// License: PolyForm-Noncommercial-1.0.0

//! Read queries for [`super::WorkItemStore`] backed by `read_conn`.

use std::collections::{BTreeMap, HashMap, HashSet};

use opensecond_core::RoomId;
use opensecond_core::agents::AgentId;
use opensecond_core::work_item::{
    CheckKind, CheckStatus, EvidenceKind, EvidenceState, WorkKind, WorkStatus,
    canonicalize_github_repo, format_pr_target_ref,
};
use sea_orm::sea_query::{Expr, Func};
use sea_orm::{ColumnTrait, EntityTrait, ExprTrait, QueryFilter, QueryOrder};

use super::WorkItemStore;
use super::helpers::{
    build_snapshot_in_tx, hydrate_children_ordered_in_tx, load_assignments_in_tx,
    load_checks_with_trust_in_tx, load_events_in_tx, load_evidence_in_tx,
    load_relations_for_thread_in_tx, load_work_item_row, parse_pr_target_ref, row_to_assignment,
    row_to_evidence, row_to_work_item,
};
use super::types::{
    ActivePrBinding, StoredWorkAssignment, StoredWorkCheck, StoredWorkEvent, StoredWorkEvidence,
    StoredWorkItem, StoredWorkRelation, WorkItemBoardData, WorkItemBoardQuery,
    WorkItemDetailRecord, WorkItemSnapshot, WorkItemStoreError,
};
use crate::entity::{room, thread_work, work_item_assignment, work_item_check, work_item_evidence};

impl WorkItemStore {
    /// Reads the stored fields of one work item, or `None` when absent.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn get(
        &self,
        thread_id: RoomId,
    ) -> Result<Option<StoredWorkItem>, WorkItemStoreError> {
        let Some(tw) = thread_work::Entity::find_by_id(thread_id.get())
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        let Some(rm) = room::Entity::find_by_id(thread_id.get())
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(row_to_work_item(&tw, &rm)?))
    }

    /// Reads one hydrated card snapshot including derived flags, proof rollup, and deterministic
    /// status line.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn get_snapshot(
        &self,
        thread_id: RoomId,
        build_tracking_enabled: bool,
    ) -> Result<Option<WorkItemSnapshot>, WorkItemStoreError> {
        let Some(tw) = thread_work::Entity::find_by_id(thread_id.get())
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        let Some(rm) = room::Entity::find_by_id(thread_id.get())
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        let tracked_repos = crate::release_builds::tracked_repos_in_tx(&self.read_conn).await?;
        Ok(Some(
            build_snapshot_in_tx(
                &self.read_conn,
                &tw,
                &rm,
                build_tracking_enabled,
                &tracked_repos,
            )
            .await?,
        ))
    }

    /// Reads the full detail view for one work item including topologically sorted children,
    /// checks, evidence, relations, and append-only event history.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn get_detail(
        &self,
        thread_id: RoomId,
        build_tracking_enabled: bool,
    ) -> Result<Option<WorkItemDetailRecord>, WorkItemStoreError> {
        let Some(tw) = thread_work::Entity::find_by_id(thread_id.get())
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        let Some(rm) = room::Entity::find_by_id(thread_id.get())
            .one(&self.read_conn)
            .await?
        else {
            return Ok(None);
        };
        let tracked_repos = crate::release_builds::tracked_repos_in_tx(&self.read_conn).await?;
        let snapshot = build_snapshot_in_tx(
            &self.read_conn,
            &tw,
            &rm,
            build_tracking_enabled,
            &tracked_repos,
        )
        .await?;
        let children = hydrate_children_ordered_in_tx(&self.read_conn, thread_id).await?;
        let evidence = load_evidence_in_tx(&self.read_conn, thread_id).await?;
        let checks = load_checks_with_trust_in_tx(&self.read_conn, thread_id, &evidence).await?;
        let relations = load_relations_for_thread_in_tx(&self.read_conn, thread_id).await?;
        let events = load_events_in_tx(&self.read_conn, thread_id).await?;
        Ok(Some(WorkItemDetailRecord {
            snapshot,
            children,
            checks,
            evidence,
            relations,
            events,
        }))
    }

    /// Loads the Space's board projection containing strictly top-level `work_kind = 'issue'`
    /// rows (`parent_thread_id IS NULL`).
    ///
    /// `subtask`, `personal_todo`, `finding`, and `session_task` rows never appear on the board.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn board(
        &self,
        query: &WorkItemBoardQuery,
    ) -> Result<WorkItemBoardData, WorkItemStoreError> {
        let space_rooms: HashMap<i64, room::Model> = room::Entity::find()
            .filter(room::Column::SpaceId.eq(query.space_id.get()))
            .filter(room::Column::Kind.eq("bounded"))
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(|r| (r.id, r))
            .collect();

        let mut data = WorkItemBoardData {
            space_id: query.space_id,
            needs_you: Vec::new(),
            backlog: Vec::new(),
            todo: Vec::new(),
            working: Vec::new(),
            in_review: Vec::new(),
            done: Vec::new(),
            canceled_count: 0,
            older_done_count: 0,
        };
        if space_rooms.is_empty() {
            return Ok(data);
        }

        let room_ids: Vec<i64> = space_rooms.keys().copied().collect();
        let tws = thread_work::Entity::find()
            .filter(thread_work::Column::RoomId.is_in(room_ids))
            .filter(thread_work::Column::WorkKind.eq(WorkKind::Issue.as_str()))
            .filter(thread_work::Column::ParentThreadId.is_null())
            .filter(thread_work::Column::Kind.is_null())
            .order_by_desc(thread_work::Column::Updated)
            .order_by_desc(thread_work::Column::RoomId)
            .all(&self.read_conn)
            .await?;

        let tracked_repos = crate::release_builds::tracked_repos_in_tx(&self.read_conn).await?;
        for tw in tws {
            let Some(rm) = space_rooms.get(&tw.room_id) else {
                continue;
            };
            let snap = build_snapshot_in_tx(
                &self.read_conn,
                &tw,
                rm,
                query.build_tracking_enabled,
                &tracked_repos,
            )
            .await?;
            if snap.flags.needs_you
                && snap.item.stage != WorkStatus::Canceled
                && (query.include_backlog || snap.item.stage != WorkStatus::Backlog)
            {
                data.needs_you.push(snap.clone());
            }
            match snap.item.stage {
                WorkStatus::Backlog => {
                    if query.include_backlog {
                        data.backlog.push(snap);
                    }
                }
                WorkStatus::Todo => data.todo.push(snap),
                WorkStatus::Working => data.working.push(snap),
                WorkStatus::InReview => data.in_review.push(snap),
                WorkStatus::Done => {
                    let done_at = snap
                        .item
                        .first_done_at
                        .or(snap.item.done_at)
                        .unwrap_or(snap.item.updated_at);
                    if done_at >= query.done_since {
                        data.done.push(snap);
                    } else {
                        data.older_done_count = data.older_done_count.saturating_add(1);
                    }
                }
                WorkStatus::Canceled => {
                    data.canceled_count = data.canceled_count.saturating_add(1);
                }
            }
        }
        Ok(data)
    }

    /// Lists all role assignments on `thread_id`.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn list_assignments(
        &self,
        thread_id: RoomId,
    ) -> Result<Vec<StoredWorkAssignment>, WorkItemStoreError> {
        Ok(load_assignments_in_tx(&self.read_conn, thread_id).await?)
    }

    /// Lists all role assignments held by `agent_id`.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn list_assignments_for_agent(
        &self,
        agent_id: &AgentId,
    ) -> Result<Vec<StoredWorkAssignment>, WorkItemStoreError> {
        let rows = work_item_assignment::Entity::find()
            .filter(work_item_assignment::Column::AgentId.eq(agent_id.as_str()))
            .order_by_asc(work_item_assignment::Column::ThreadId)
            .order_by_asc(work_item_assignment::Column::Id)
            .all(&self.read_conn)
            .await?;
        rows.into_iter()
            .map(row_to_assignment)
            .map(|r| r.map_err(WorkItemStoreError::from))
            .collect()
    }

    /// Lists all checks attached to `thread_id` with evidence trust levels hydrated.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn list_checks(
        &self,
        thread_id: RoomId,
    ) -> Result<Vec<StoredWorkCheck>, WorkItemStoreError> {
        let evidence = load_evidence_in_tx(&self.read_conn, thread_id).await?;
        Ok(load_checks_with_trust_in_tx(&self.read_conn, thread_id, &evidence).await?)
    }

    /// Lists all evidence records attached to `thread_id`.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn list_evidence(
        &self,
        thread_id: RoomId,
    ) -> Result<Vec<StoredWorkEvidence>, WorkItemStoreError> {
        Ok(load_evidence_in_tx(&self.read_conn, thread_id).await?)
    }

    /// Resolves the work-item thread identifier corresponding to a legacy `task_id`.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query failures.
    pub async fn find_thread_by_task_id(
        &self,
        task_id: i64,
    ) -> Result<Option<RoomId>, WorkItemStoreError> {
        if task_id <= 0 {
            return Ok(None);
        }
        let row = thread_work::Entity::find()
            .filter(thread_work::Column::TaskId.eq(task_id))
            .one(&self.read_conn)
            .await?;
        Ok(row.map(|tw| RoomId::new(tw.room_id)))
    }

    /// Finds work item threads whose stored evidence references `commit_sha` (ASCII
    /// case-insensitive).
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query failures.
    pub async fn find_threads_by_commit_sha(
        &self,
        commit_sha: &str,
    ) -> Result<Vec<RoomId>, WorkItemStoreError> {
        let needle = commit_sha.trim();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let rows = work_item_evidence::Entity::find()
            .filter(
                Expr::expr(Func::lower(Expr::col(
                    work_item_evidence::Column::CommitSha,
                )))
                .eq(needle.to_ascii_lowercase()),
            )
            .order_by_asc(work_item_evidence::Column::ThreadId)
            .all(&self.read_conn)
            .await?;
        let mut ids = Vec::new();
        for row in rows {
            let rid = RoomId::new(row.thread_id);
            if !ids.contains(&rid) {
                ids.push(rid);
            }
        }
        Ok(ids)
    }

    /// Finds work item threads matching an external identifier (for example `github:owner/repo#42`)
    /// across both evidence rows and check `target_ref` rows.
    ///
    /// GitHub PR refs compare `owner/repo` case-insensitively; non-PR refs match verbatim.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query failures.
    pub async fn find_threads_by_external_id(
        &self,
        external_id: &str,
    ) -> Result<Vec<RoomId>, WorkItemStoreError> {
        let needle = external_id.trim();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let canonical_pr = parse_pr_target_ref(needle)
            .and_then(|(repo, number)| format_pr_target_ref(&repo, number));
        let mut ids = Vec::new();
        let ev_query = work_item_evidence::Entity::find();
        let ev_query = if let Some(ref canonical) = canonical_pr {
            ev_query.filter(
                Expr::expr(Func::lower(Expr::col(
                    work_item_evidence::Column::ExternalId,
                )))
                .eq(canonical.as_str()),
            )
        } else {
            ev_query.filter(work_item_evidence::Column::ExternalId.eq(needle))
        };
        let ev_rows = ev_query
            .order_by_asc(work_item_evidence::Column::ThreadId)
            .all(&self.read_conn)
            .await?;
        for row in ev_rows {
            let rid = RoomId::new(row.thread_id);
            if !ids.contains(&rid) {
                ids.push(rid);
            }
        }
        let check_query = work_item_check::Entity::find();
        let check_query = if let Some(ref canonical) = canonical_pr {
            check_query.filter(
                Expr::expr(Func::lower(Expr::col(work_item_check::Column::TargetRef)))
                    .eq(canonical.as_str()),
            )
        } else {
            check_query.filter(work_item_check::Column::TargetRef.eq(needle))
        };
        let check_rows = check_query
            .order_by_asc(work_item_check::Column::ThreadId)
            .all(&self.read_conn)
            .await?;
        for row in check_rows {
            let rid = RoomId::new(row.thread_id);
            if !ids.contains(&rid) {
                ids.push(rid);
            }
        }
        ids.sort_by_key(|r| r.get());
        Ok(ids)
    }

    /// Lists active pull-request bindings for `repo` across both open/pending PR evidence and
    /// pending/failed `pr_merged`/`ci_green` checks, excluding `Canceled` threads.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn list_active_pr_bindings(
        &self,
        repo: &str,
    ) -> Result<Vec<ActivePrBinding>, WorkItemStoreError> {
        let Some(target_repo) = canonicalize_github_repo(repo) else {
            return Ok(Vec::new());
        };
        let prefix = format!("github:{target_repo}#");
        let like_pattern = format!("{prefix}%");

        let mut bindings: BTreeMap<(i64, u64), ActivePrBinding> = BTreeMap::new();
        let ev_rows = work_item_evidence::Entity::find()
            .filter(work_item_evidence::Column::Kind.eq(EvidenceKind::Pr.as_str()))
            .filter(work_item_evidence::Column::State.is_in([
                EvidenceState::Open.as_str(),
                EvidenceState::Pending.as_str(),
            ]))
            .filter(
                Expr::expr(Func::lower(Expr::col(
                    work_item_evidence::Column::ExternalId,
                )))
                .like(&like_pattern),
            )
            .order_by_asc(work_item_evidence::Column::ThreadId)
            .all(&self.read_conn)
            .await?;
        for row in ev_rows {
            let stored = row_to_evidence(row)?;
            let Some(ext_id) = stored.external_id.as_deref() else {
                continue;
            };
            let Some((parsed_repo, pr_number)) = parse_pr_target_ref(ext_id) else {
                continue;
            };
            if parsed_repo != target_repo {
                continue;
            }
            let last_head_sha = match stored.detail {
                opensecond_core::work_item::EvidenceDetail::Pr(info) => info.head_sha,
                _ => stored.commit_sha,
            };
            bindings
                .entry((stored.thread_id.get(), pr_number))
                .and_modify(|existing| {
                    if existing.last_head_sha.is_none() {
                        existing.last_head_sha.clone_from(&last_head_sha);
                    }
                })
                .or_insert(ActivePrBinding {
                    thread_id: stored.thread_id,
                    repo: parsed_repo,
                    pr_number,
                    last_head_sha,
                });
        }

        self.collect_active_pr_check_bindings(&target_repo, &like_pattern, &mut bindings)
            .await?;

        if bindings.is_empty() {
            return Ok(Vec::new());
        }
        let thread_ids: Vec<i64> = bindings
            .keys()
            .map(|(tid, _)| *tid)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let active_threads: HashSet<i64> = thread_work::Entity::find()
            .filter(thread_work::Column::RoomId.is_in(thread_ids))
            .all(&self.read_conn)
            .await?
            .into_iter()
            .filter(|tw| {
                tw.work_status.as_deref() != Some(WorkStatus::Canceled.as_str())
                    && tw.status != "canceled"
            })
            .map(|tw| tw.room_id)
            .collect();

        Ok(bindings
            .into_values()
            .filter(|b| active_threads.contains(&b.thread_id.get()))
            .collect())
    }

    async fn collect_active_pr_check_bindings(
        &self,
        target_repo: &str,
        like_pattern: &str,
        bindings: &mut BTreeMap<(i64, u64), ActivePrBinding>,
    ) -> Result<(), WorkItemStoreError> {
        let check_rows = work_item_check::Entity::find()
            .filter(
                work_item_check::Column::Kind
                    .is_in([CheckKind::PrMerged.as_str(), CheckKind::CiGreen.as_str()]),
            )
            .filter(
                work_item_check::Column::Status
                    .is_in([CheckStatus::Pending.as_str(), CheckStatus::Failed.as_str()]),
            )
            .filter(
                Expr::expr(Func::lower(Expr::col(work_item_check::Column::TargetRef)))
                    .like(like_pattern),
            )
            .order_by_asc(work_item_check::Column::ThreadId)
            .all(&self.read_conn)
            .await?;
        for row in check_rows {
            let Some(target_ref) = row.target_ref.as_deref() else {
                continue;
            };
            let Some((parsed_repo, pr_number)) = parse_pr_target_ref(target_ref) else {
                continue;
            };
            if parsed_repo != target_repo {
                continue;
            }
            bindings
                .entry((row.thread_id, pr_number))
                .or_insert(ActivePrBinding {
                    thread_id: RoomId::new(row.thread_id),
                    repo: parsed_repo,
                    pr_number,
                    last_head_sha: None,
                });
        }
        Ok(())
    }

    /// Lists all directed relation edges touching `thread_id` (incoming and outgoing).
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn list_relations(
        &self,
        thread_id: RoomId,
    ) -> Result<Vec<StoredWorkRelation>, WorkItemStoreError> {
        Ok(load_relations_for_thread_in_tx(&self.read_conn, thread_id).await?)
    }

    /// Lists immutable audit events for `thread_id` in chronological `(at_ms, id)` order.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Db`] on query or corrupt-row failures.
    pub async fn list_events(
        &self,
        thread_id: RoomId,
    ) -> Result<Vec<StoredWorkEvent>, WorkItemStoreError> {
        let _ = load_work_item_row(&self.read_conn, thread_id).await?;
        Ok(load_events_in_tx(&self.read_conn, thread_id).await?)
    }
}
