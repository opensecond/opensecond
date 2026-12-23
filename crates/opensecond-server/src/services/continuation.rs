//! Conversation continuation and unified room "start afresh" helpers.
//!
//! Claude Code keeps per-session JSONL transcripts inside each `CLAUDE_CONFIG_DIR` under
//! `projects/<cwd-slug>/<session_id>.jsonl`. When failover moves a session from one Claude account
//! directory to another, relinking that transcript lets `--resume <session_id>` continue without
//! losing context. When relinking fails or the owner clicks "Start afresh", both the persisted
//! session pointer and the room's context window snapshot are cleared together.

use std::path::{Path, PathBuf};

use opensecond_core::failover::FailoverEvent;
use opensecond_core::providers::DriverKind;
use opensecond_core::providers::continuation::{ContinuationOutcome, claude_transcript_relpath};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{DbError, RoomStore, SettingKey, SettingStore};

use crate::services::claude::KeptSession;
use crate::services::compute::ComputeService;
use crate::services::pools::{PoolService, SERVER_CLAUDE_POOL_ID};
use crate::services::providers::SERVER_DEVICE;
use crate::services::room_context::RoomContextService;
use crate::services::talk::Assistant;

/// Attempts to relink a Claude Code transcript for `session_id` from `from_dir` (or any fallback
/// directory in `all_dirs`) into `to_dir`.
///
/// Searches using [`claude_transcript_relpath`] with the current working directory first and falls
/// back to scanning `projects/*/<session_id>.jsonl` when a transcript lives under another working
/// directory slug. Links with a Unix symlink when possible and falls back to copying otherwise.
#[must_use]
pub fn relink_claude_transcript(
    from_dir: &Path,
    to_dir: &Path,
    all_dirs: &[PathBuf],
    session_id: &str,
) -> bool {
    let cwd = std::env::current_dir()
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned));
    relink_claude_transcript_for_cwd(Some(from_dir), to_dir, all_dirs, cwd.as_deref(), session_id)
}

/// Variant of [`relink_claude_transcript`] that checks `cwd` first via
/// [`claude_transcript_relpath`] before scanning `projects/*`.
#[must_use]
pub fn relink_claude_transcript_for_cwd(
    from_dir: Option<&Path>,
    to_dir: &Path,
    all_dirs: &[PathBuf],
    cwd: Option<&str>,
    session_id: &str,
) -> bool {
    if !is_safe_session_id(session_id) {
        return false;
    }

    // Build preferred relative path when cwd is known.
    let preferred_rel = cwd.map(|dir| claude_transcript_relpath(dir, session_id));

    // If `to_dir` already has the transcript cleanly, nothing needs copying.
    if let Some(rel) = &preferred_rel
        && path_ready(&to_dir.join(rel))
    {
        return true;
    }
    if find_rel_in_projects(to_dir, session_id).is_some() {
        return true;
    }

    let mut search_dirs: Vec<&Path> = Vec::new();
    if let Some(from) = from_dir.filter(|dir| *dir != to_dir) {
        search_dirs.push(from);
    }
    for dir in all_dirs {
        let p = dir.as_path();
        if p != to_dir && !search_dirs.contains(&p) {
            search_dirs.push(p);
        }
    }

    let found = find_transcript(&search_dirs, preferred_rel.as_deref(), session_id);
    let Some((src, rel)) = found else {
        return false;
    };

    let dest = to_dir.join(&rel);
    if !link_or_copy_file(&src, &dest) {
        return false;
    }

    // Best-effort carry over sibling subagent directory (`<slug>/<session_id>/`) when present.
    if let (Some(src_parent), Some(dest_parent)) = (src.parent(), dest.parent()) {
        let src_sub = src_parent.join(session_id);
        let dest_sub = dest_parent.join(session_id);
        if src_sub.is_dir() && !path_ready(&dest_sub) {
            drop(link_or_copy_dir(&src_sub, &dest_sub));
        }
    }

    true
}

/// Clears `room`'s persisted Claude and ACP session pointers and resets its live/stored context
/// indicator (always emitting `RoomContextEvent { context: None }`).
///
/// # Errors
///
/// [`DbError`] when updating settings or clearing `room_context` fails.
pub async fn clear_room_session_and_context(
    room: RoomId,
    settings: &SettingStore,
    room_context: Option<&RoomContextService>,
) -> Result<(), DbError> {
    settings
        .remove(&opensecond_db::agent_session_key::<serde_json::Value>(room))
        .await?;
    let acp_key: SettingKey<String> = SettingKey::named(format!("acpSession:{room}"));
    settings.remove(&acp_key).await?;
    if let Some(ctx) = room_context {
        ctx.clear_and_emit(room).await?;
    }
    Ok(())
}

/// Why a room session reset could not complete.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StartAfreshError {
    /// No room exists with that id.
    #[error("No such room.")]
    NoRoom,
    /// Storage failed while clearing session state or recording history.
    #[error("database error")]
    Database(#[from] DbError),
}

/// Unified manual "Start afresh" for `room`: verifies the room exists, clears
/// `agentSession:<room>` and `acpSession:<room>`, clears `room_context` and emits
/// `RoomContextEvent { context: None }`, drops any cached runtime session, and records
/// [`ContinuationOutcome::ManualReset`].
///
/// # Errors
///
/// [`StartAfreshError::NoRoom`] when `room` does not exist; [`StartAfreshError::Database`] when
/// persisting state or failover history fails.
#[expect(
    clippy::too_many_arguments,
    reason = "coordinates room check, session store, context indicator, runtime reset, compute resolution, and failover history"
)]
pub async fn start_afresh_room(
    room: RoomId,
    rooms: &RoomStore,
    settings: &SettingStore,
    room_context: &RoomContextService,
    assistant: &dyn Assistant,
    compute: &ComputeService,
    pools: &PoolService,
    clock: &dyn Clock,
) -> Result<(), StartAfreshError> {
    if rooms.get(room).await?.is_none() {
        return Err(StartAfreshError::NoRoom);
    }
    let kept: Option<KeptSession> = settings
        .get(&opensecond_db::agent_session_key(room))
        .await?;
    let resolved = compute.resolve_room_chat(room).await.ok().flatten();

    clear_room_session_and_context(room, settings, Some(room_context)).await?;
    assistant.reset_room_session(room);

    let driver = resolved.as_ref().map_or(DriverKind::Claude, |r| {
        opensecond_core::compute::compute_to_driver(r.decision.selected.driver)
    });
    let device = kept
        .as_ref()
        .and_then(|k| k.machine.clone())
        .or_else(|| {
            resolved
                .as_ref()
                .map(|r| r.decision.selected.device.clone())
        })
        .unwrap_or_else(|| SERVER_DEVICE.to_owned());
    let from_instance = kept
        .as_ref()
        .and_then(|k| k.account.clone())
        .or_else(|| {
            resolved
                .as_ref()
                .map(|r| r.decision.selected.instance_id.clone())
        })
        .unwrap_or_else(|| "default".to_owned());
    let (pool_id, continuation_family) = pools
        .pool_for_member(&device, &from_instance)
        .await
        .unwrap_or_else(|| {
            let pool = if device == SERVER_DEVICE && driver == DriverKind::Claude {
                SERVER_CLAUDE_POOL_ID.to_owned()
            } else {
                "manual".to_owned()
            };
            let family = match &driver {
                DriverKind::Claude | DriverKind::Http => "claude".to_owned(),
                DriverKind::Codex => "codex:~/.codex".to_owned(),
                DriverKind::OpenCode => "opencode:local".to_owned(),
                DriverKind::Acp => format!("acp:{from_instance}"),
                DriverKind::Other(w) => format!("{w}:{from_instance}"),
            };
            (pool, family)
        });

    pools
        .record_failover(FailoverEvent {
            id: 0,
            at: clock.now(),
            pool_id,
            continuation_family,
            driver,
            device,
            room_id: Some(room),
            session_id: kept.and_then(|k| k.id),
            from_instance,
            to_instance: None,
            reason: "manual start afresh".to_owned(),
            outcome: ContinuationOutcome::ManualReset,
            detail: None,
            resume_at: None,
        })
        .await?;
    Ok(())
}

fn is_safe_session_id(session_id: &str) -> bool {
    let trimmed = session_id.trim();
    !trimmed.is_empty()
        && trimmed == session_id
        && !trimmed.contains('/')
        && !trimmed.contains('\\')
        && !trimmed.contains("..")
}

fn path_ready(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => path.exists(),
        Ok(_) => true,
        Err(_) => false,
    }
}

fn find_transcript(
    search_dirs: &[&Path],
    preferred_rel: Option<&Path>,
    session_id: &str,
) -> Option<(PathBuf, PathBuf)> {
    if let Some(rel) = preferred_rel {
        for dir in search_dirs {
            let candidate = dir.join(rel);
            if candidate.is_file() {
                return Some((candidate, rel.to_path_buf()));
            }
        }
    }
    for dir in search_dirs {
        if let Some(rel) = find_rel_in_projects(dir, session_id) {
            let candidate = dir.join(&rel);
            if candidate.is_file() {
                return Some((candidate, rel));
            }
        }
    }
    None
}

fn find_rel_in_projects(config_dir: &Path, session_id: &str) -> Option<PathBuf> {
    let projects_dir = config_dir.join("projects");
    let entries = std::fs::read_dir(projects_dir).ok()?;
    let file_name = format!("{session_id}.jsonl");
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join(&file_name).is_file() {
            return Some(
                Path::new("projects")
                    .join(entry.file_name())
                    .join(&file_name),
            );
        }
    }
    None
}

fn remove_dangling_symlink(dest: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(dest)
        && meta.file_type().is_symlink()
        && !dest.exists()
    {
        drop(std::fs::remove_file(dest));
    }
}

fn link_or_copy_file(src: &Path, dest: &Path) -> bool {
    if src == dest {
        return true;
    }
    let Some(parent) = dest.parent() else {
        return false;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return false;
    }
    remove_dangling_symlink(dest);
    #[cfg(unix)]
    {
        let target = std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
        if std::os::unix::fs::symlink(&target, dest).is_ok() {
            return true;
        }
    }
    copy_file(src, dest)
}

fn copy_file(src: &Path, dest: &Path) -> bool {
    std::fs::copy(src, dest).is_ok()
}

fn link_or_copy_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    {
        let target = std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
        if std::os::unix::fs::symlink(&target, dest).is_ok() {
            return Ok(());
        }
    }
    copy_dir_recursive(src, dest)
}

fn copy_dir_recursive(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dest.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use opensecond_core::providers::continuation::claude_transcript_relpath;

    use super::*;

    #[test]
    fn relinks_transcript_for_known_cwd() {
        let tmp = tempfile::tempdir().unwrap();
        let from_dir = tmp.path().join("acct-a");
        let to_dir = tmp.path().join("acct-b");
        let rel = claude_transcript_relpath("/workspace/demo", "sess-123");
        let src = from_dir.join(&rel);
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, "{\"type\":\"user\"}\n").unwrap();

        assert!(relink_claude_transcript_for_cwd(
            Some(&from_dir),
            &to_dir,
            &[],
            Some("/workspace/demo"),
            "sess-123"
        ));

        let dest = to_dir.join(&rel);
        assert!(dest.exists());
        assert_eq!(
            std::fs::read_to_string(&dest).unwrap(),
            "{\"type\":\"user\"}\n"
        );
        #[cfg(unix)]
        assert!(
            std::fs::symlink_metadata(&dest)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn copy_fallback_writes_identical_transcript() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.jsonl");
        let dest = tmp.path().join("b").join("a.jsonl");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&src, "{\"hello\":1}\n").unwrap();

        assert!(copy_file(&src, &dest));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "{\"hello\":1}\n");
    }

    #[test]
    fn relink_scans_all_dirs_and_rejects_traversal() {
        let tmp = tempfile::tempdir().unwrap();
        let from_dir = tmp.path().join("acct-a");
        let fallback_dir = tmp.path().join("acct-c");
        let to_dir = tmp.path().join("acct-b");
        let rel = Path::new("projects")
            .join("-custom-slug")
            .join("sess-999.jsonl");
        let src = fallback_dir.join(&rel);
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, "{\"line\":1}\n").unwrap();

        assert!(!relink_claude_transcript(
            &from_dir,
            &to_dir,
            &[],
            "../evil"
        ));
        assert!(!relink_claude_transcript(
            &from_dir,
            &to_dir,
            &[],
            "missing"
        ));
        assert!(relink_claude_transcript(
            &from_dir,
            &to_dir,
            std::slice::from_ref(&fallback_dir),
            "sess-999"
        ));
        assert!(to_dir.join(&rel).exists());
    }
}
