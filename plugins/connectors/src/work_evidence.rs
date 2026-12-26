// License: PolyForm-Noncommercial-1.0.0

//! Verified GitHub webhook, active-PR reconciliation, and commit-revert evidence ingestion into
//! [`WorkEvidenceSink`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use opensecond_api::work_items::{EvidenceKind, EvidenceState};
use opensecond_core::RoomId;
use opensecond_core::work_item::{
    EvidenceState as CoreEvidenceState, PrMergeStateInput, canonicalize_github_repo,
    extract_reverted_commit_shas, format_pr_target_ref, resolve_pr_merge_state,
};
use opensecond_plugin_sdk::{
    PrBindingLookup, RecordEvidenceInput, RecordReleaseBuildInput, RevertCommitEvidenceInput,
    WorkEvidenceSink,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::dto::JisrSignalEventView;
use crate::github_api::{
    GitHubRestPullRequest, fetch_commit_ci_suite, fetch_compare_commits,
    fetch_merge_queue_position, fetch_pull_request, fetch_tag_commit_sha, parse_iso_ms,
};
use crate::store::StoredConnectionRecord;

/// Summary returned after feeding a verified webhook delivery into [`WorkEvidenceSink`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WebhookEvidenceOutcome {
    pub(crate) handled: bool,
    pub(crate) external_id: Option<String>,
    pub(crate) recorded_count: usize,
}

#[derive(Debug, Deserialize)]
struct RepoInfo {
    full_name: String,
    #[serde(default)]
    default_branch: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LinkedPrRef {
    number: u64,
}

#[derive(Debug, Deserialize)]
struct PullRequestWebhook {
    #[serde(default)]
    action: Option<String>,
    repository: RepoInfo,
    pull_request: GitHubRestPullRequest,
}

#[derive(Debug, Deserialize)]
struct CheckRunWebhook {
    repository: RepoInfo,
    check_run: CheckRunBody,
}

#[derive(Debug, Deserialize)]
struct CheckRunBody {
    head_sha: String,
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
    #[serde(default)]
    pull_requests: Vec<LinkedPrRef>,
}

#[derive(Debug, Deserialize)]
struct CheckSuiteWebhook {
    repository: RepoInfo,
    check_suite: CheckSuiteBody,
}

#[derive(Debug, Deserialize)]
struct CheckSuiteBody {
    #[serde(default)]
    head_sha: Option<String>,
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    pull_requests: Vec<LinkedPrRef>,
}

#[derive(Debug, Deserialize)]
struct WorkflowRunWebhook {
    repository: RepoInfo,
    workflow_run: WorkflowRunBody,
}

#[derive(Debug, Deserialize)]
struct WorkflowRunBody {
    #[serde(default)]
    head_sha: Option<String>,
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    pull_requests: Vec<LinkedPrRef>,
}

#[derive(Debug, Deserialize)]
struct PullRequestReviewWebhook {
    repository: RepoInfo,
    pull_request: LinkedPrRef,
    review: ReviewBody,
}

#[derive(Debug, Deserialize)]
struct ReviewBody {
    #[serde(default)]
    state: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MergeGroupWebhook {
    repository: RepoInfo,
}

#[derive(Debug, Deserialize)]
struct PushWebhook {
    #[serde(rename = "ref")]
    git_ref: String,
    repository: RepoInfo,
    #[serde(default)]
    commits: Vec<PushCommit>,
    #[serde(default)]
    head_commit: Option<PushCommit>,
}

#[derive(Debug, Deserialize)]
struct PushCommit {
    id: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    timestamp: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ReleaseWebhook {
    #[serde(default)]
    action: Option<String>,
    repository: RepoInfo,
    release: ReleaseBody,
}

#[derive(Debug, Deserialize)]
struct ReleaseBody {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    target_commitish: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    published_at: Option<String>,
}

pub(crate) fn repo_allowed_for_connection(
    record: &StoredConnectionRecord,
    canonical_repo: &str,
) -> bool {
    record.repos.is_empty()
        || record
            .repos
            .iter()
            .filter_map(|slug| canonicalize_github_repo(slug))
            .any(|slug| slug == canonical_repo)
}

/// Processes an already HMAC-verified GitHub webhook delivery against `sink`.
#[expect(
    clippy::too_many_lines,
    reason = "dispatches the distinct verified GitHub webhook families cleanly in one place"
)]
pub(crate) async fn process_verified_webhook(
    sink: &Arc<dyn WorkEvidenceSink>,
    record: &StoredConnectionRecord,
    token: Option<&str>,
    event_name: &str,
    body: &[u8],
    now_ms: i64,
) -> WebhookEvidenceOutcome {
    match event_name.trim() {
        "pull_request" => {
            let Ok(payload) = serde_json::from_slice::<PullRequestWebhook>(body) else {
                return WebhookEvidenceOutcome::default();
            };
            handle_pull_request_webhook(sink, record, token, payload, now_ms).await
        }
        "check_run" => {
            let Ok(payload) = serde_json::from_slice::<CheckRunWebhook>(body) else {
                return WebhookEvidenceOutcome::default();
            };
            let Some(repo) = canonicalize_github_repo(&payload.repository.full_name) else {
                return WebhookEvidenceOutcome::default();
            };
            let fallback_ms = parse_iso_ms(payload.check_run.completed_at.as_deref())
                .or_else(|| parse_iso_ms(payload.check_run.started_at.as_deref()))
                .unwrap_or(now_ms);
            handle_ci_webhook(
                sink,
                record,
                token,
                &repo,
                &payload.check_run.head_sha,
                &payload.check_run.pull_requests,
                &payload.check_run.status,
                payload.check_run.conclusion.as_deref(),
                fallback_ms,
            )
            .await
        }
        "check_suite" => {
            let Ok(payload) = serde_json::from_slice::<CheckSuiteWebhook>(body) else {
                return WebhookEvidenceOutcome::default();
            };
            let Some(repo) = canonicalize_github_repo(&payload.repository.full_name) else {
                return WebhookEvidenceOutcome::default();
            };
            let Some(head_sha) = payload.check_suite.head_sha.as_deref() else {
                return WebhookEvidenceOutcome::default();
            };
            let fallback_ms = parse_iso_ms(payload.check_suite.updated_at.as_deref())
                .or_else(|| parse_iso_ms(payload.check_suite.created_at.as_deref()))
                .unwrap_or(now_ms);
            handle_ci_webhook(
                sink,
                record,
                token,
                &repo,
                head_sha,
                &payload.check_suite.pull_requests,
                &payload.check_suite.status,
                payload.check_suite.conclusion.as_deref(),
                fallback_ms,
            )
            .await
        }
        "workflow_run" => {
            let Ok(payload) = serde_json::from_slice::<WorkflowRunWebhook>(body) else {
                return WebhookEvidenceOutcome::default();
            };
            let Some(repo) = canonicalize_github_repo(&payload.repository.full_name) else {
                return WebhookEvidenceOutcome::default();
            };
            let Some(head_sha) = payload.workflow_run.head_sha.as_deref() else {
                return WebhookEvidenceOutcome::default();
            };
            let fallback_ms = parse_iso_ms(payload.workflow_run.updated_at.as_deref())
                .or_else(|| parse_iso_ms(payload.workflow_run.created_at.as_deref()))
                .unwrap_or(now_ms);
            handle_ci_webhook(
                sink,
                record,
                token,
                &repo,
                head_sha,
                &payload.workflow_run.pull_requests,
                &payload.workflow_run.status,
                payload.workflow_run.conclusion.as_deref(),
                fallback_ms,
            )
            .await
        }
        "pull_request_review" => {
            let Ok(payload) = serde_json::from_slice::<PullRequestReviewWebhook>(body) else {
                return WebhookEvidenceOutcome::default();
            };
            let Some(repo) = canonicalize_github_repo(&payload.repository.full_name) else {
                return WebhookEvidenceOutcome::default();
            };
            if !repo_allowed_for_connection(record, &repo) {
                return WebhookEvidenceOutcome::default();
            }
            let approved_hint = match payload
                .review
                .state
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("approved") => Some(true),
                Some("changes_requested") => Some(false),
                _ => return WebhookEvidenceOutcome::default(),
            };
            let lookup = PrBindingLookup {
                connection_id: record.connection_id.clone(),
                repo: repo.clone(),
                pr_number: payload.pull_request.number,
                head_ref: None,
                body: None,
            };
            let Ok(threads) = sink.resolve_pr_bindings(&lookup).await else {
                return WebhookEvidenceOutcome::default();
            };
            let mut recorded_count = 0;
            for thread_id in threads {
                if reconcile_bound_pr(
                    sink,
                    record,
                    token,
                    thread_id,
                    &repo,
                    payload.pull_request.number,
                    approved_hint,
                    now_ms,
                )
                .await
                {
                    recorded_count += 1;
                }
            }
            WebhookEvidenceOutcome {
                handled: recorded_count > 0,
                external_id: format_pr_target_ref(&repo, payload.pull_request.number),
                recorded_count,
            }
        }
        "merge_group" => {
            let Ok(payload) = serde_json::from_slice::<MergeGroupWebhook>(body) else {
                return WebhookEvidenceOutcome::default();
            };
            let Some(repo) = canonicalize_github_repo(&payload.repository.full_name) else {
                return WebhookEvidenceOutcome::default();
            };
            if !repo_allowed_for_connection(record, &repo) {
                return WebhookEvidenceOutcome::default();
            }
            let bindings = sink
                .list_active_pr_bindings_for_connection(&record.connection_id, &repo)
                .await
                .unwrap_or_default();
            let mut recorded_count = 0;
            let mut first_ext = None;
            for binding in bindings {
                if reconcile_bound_pr(
                    sink,
                    record,
                    token,
                    binding.thread_id,
                    &repo,
                    binding.pr_number,
                    None,
                    now_ms,
                )
                .await
                {
                    recorded_count += 1;
                    if first_ext.is_none() {
                        first_ext = format_pr_target_ref(&repo, binding.pr_number);
                    }
                }
            }
            WebhookEvidenceOutcome {
                handled: recorded_count > 0,
                external_id: first_ext,
                recorded_count,
            }
        }
        "push" => {
            let Ok(payload) = serde_json::from_slice::<PushWebhook>(body) else {
                return WebhookEvidenceOutcome::default();
            };
            handle_push_webhook(sink, record, payload, now_ms).await
        }
        "release" => {
            let Ok(payload) = serde_json::from_slice::<ReleaseWebhook>(body) else {
                return WebhookEvidenceOutcome::default();
            };
            handle_release_webhook(sink, record, token, payload, now_ms).await
        }
        _ => WebhookEvidenceOutcome::default(),
    }
}

async fn record_reverts_from_pr_body(
    sink: &Arc<dyn WorkEvidenceSink>,
    record: &StoredConnectionRecord,
    repo: &str,
    pr: &GitHubRestPullRequest,
    observed_ms: i64,
) -> usize {
    let Some(body) = pr.body.as_deref() else {
        return 0;
    };
    let mut count = 0;
    for reverted_sha in extract_reverted_commit_shas(body) {
        let ext_uri = canonical_pr_uri(pr.html_url.as_deref(), repo, pr.number);
        let key = format!("github:revert:{repo}:pr-{}:{reverted_sha}", pr.number);
        if let Ok(reverted) = sink
            .record_revert_by_commit_sha(RevertCommitEvidenceInput {
                connection_id: record.connection_id.clone(),
                repo: repo.to_owned(),
                reverted_commit_sha: reverted_sha,
                revert_commit_sha: pr.merge_commit_sha.clone(),
                external_uri: ext_uri,
                observed_at_ms: observed_ms,
                idempotency_key: key,
            })
            .await
        {
            count += reverted.len();
        }
    }
    count
}

fn should_query_merge_queue(
    pr: &GitHubRestPullRequest,
    action: Option<&str>,
    is_merged: bool,
    is_closed: bool,
    is_draft: bool,
) -> bool {
    !is_merged
        && !is_closed
        && !is_draft
        && (pr.auto_merge.is_some()
            || pr
                .mergeable_state
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("queued"))
            || matches!(
                action,
                Some(
                    "enqueued"
                        | "auto_merge_enabled"
                        | "ready_for_review"
                        | "synchronize"
                        | "opened"
                        | "reopened"
                )
            ))
}

async fn handle_pull_request_webhook(
    sink: &Arc<dyn WorkEvidenceSink>,
    record: &StoredConnectionRecord,
    token: Option<&str>,
    payload: PullRequestWebhook,
    now_ms: i64,
) -> WebhookEvidenceOutcome {
    let Some(repo) = canonicalize_github_repo(&payload.repository.full_name) else {
        return WebhookEvidenceOutcome::default();
    };
    if !repo_allowed_for_connection(record, &repo) {
        return WebhookEvidenceOutcome::default();
    }
    let pr = payload.pull_request;
    let is_merged = pr.merged.unwrap_or_else(|| pr.merged_at.is_some());
    let observed_ms = pr_observed_at_ms(&pr, now_ms);
    let mut recorded_count = if is_merged {
        record_reverts_from_pr_body(sink, record, &repo, &pr, observed_ms).await
    } else {
        0
    };
    let mut first_ext = format_pr_target_ref(&repo, pr.number);

    let lookup = PrBindingLookup {
        connection_id: record.connection_id.clone(),
        repo: repo.clone(),
        pr_number: pr.number,
        head_ref: pr.head.as_ref().and_then(|h| h.r#ref.clone()),
        body: pr.body.clone(),
    };
    let Ok(threads) = sink.resolve_pr_bindings(&lookup).await else {
        return WebhookEvidenceOutcome {
            handled: recorded_count > 0,
            external_id: first_ext,
            recorded_count,
        };
    };
    if threads.is_empty() {
        return WebhookEvidenceOutcome {
            handled: recorded_count > 0,
            external_id: first_ext,
            recorded_count,
        };
    }

    let is_closed = pr
        .state
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("closed"));
    let is_draft = pr.draft.unwrap_or(false);
    let head_sha = pr.head.as_ref().and_then(|h| h.sha.as_deref());
    let ci_suite = if (!is_closed || is_merged)
        && let Some(sha) = head_sha
    {
        fetch_commit_ci_suite(&record.api_base_url, token, &repo, sha, observed_ms)
            .await
            .ok()
    } else {
        None
    };

    let queue_position = if should_query_merge_queue(
        &pr,
        payload.action.as_deref(),
        is_merged,
        is_closed,
        is_draft,
    ) {
        fetch_merge_queue_position(&record.api_base_url, token, &repo, pr.number).await
    } else {
        None
    };

    for thread_id in threads {
        recorded_count += record_pr_and_ci(
            sink,
            &record.connection_id,
            thread_id,
            &repo,
            &pr,
            ci_suite.as_ref(),
            queue_position,
            None,
            observed_ms,
        )
        .await;
    }

    if recorded_count > 0 && first_ext.is_none() {
        first_ext = format_pr_target_ref(&repo, pr.number);
    }
    WebhookEvidenceOutcome {
        handled: recorded_count > 0,
        external_id: first_ext,
        recorded_count,
    }
}

async fn resolve_ci_targets(
    sink: &Arc<dyn WorkEvidenceSink>,
    connection_id: &str,
    repo: &str,
    sha: &str,
    pull_requests: &[LinkedPrRef],
) -> BTreeMap<(i64, u64), RoomId> {
    let mut targets: BTreeMap<(i64, u64), RoomId> = BTreeMap::new();
    for pr in pull_requests {
        let lookup = PrBindingLookup {
            connection_id: connection_id.to_owned(),
            repo: repo.to_owned(),
            pr_number: pr.number,
            head_ref: None,
            body: None,
        };
        if let Ok(threads) = sink.resolve_pr_bindings(&lookup).await {
            for thread_id in threads {
                targets.insert((thread_id.get(), pr.number), thread_id);
            }
        }
    }
    if let Ok(active) = sink
        .list_active_pr_bindings_for_connection(connection_id, repo)
        .await
    {
        for binding in active {
            if binding
                .last_head_sha
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(sha))
            {
                targets.insert(
                    (binding.thread_id.get(), binding.pr_number),
                    binding.thread_id,
                );
            }
        }
    }
    targets
}

#[expect(
    clippy::too_many_arguments,
    reason = "shares one CI reconciliation and anti-false-green path across check_run, check_suite, and workflow_run"
)]
async fn handle_ci_webhook(
    sink: &Arc<dyn WorkEvidenceSink>,
    record: &StoredConnectionRecord,
    token: Option<&str>,
    repo: &str,
    head_sha: &str,
    pull_requests: &[LinkedPrRef],
    status: &str,
    conclusion: Option<&str>,
    fallback_ms: i64,
) -> WebhookEvidenceOutcome {
    if !repo_allowed_for_connection(record, repo) {
        return WebhookEvidenceOutcome::default();
    }
    let sha = head_sha.trim();
    if !crate::github_api::is_valid_commit_sha(sha) {
        return WebhookEvidenceOutcome::default();
    }

    let targets = resolve_ci_targets(sink, &record.connection_id, repo, sha, pull_requests).await;
    if targets.is_empty() {
        return WebhookEvidenceOutcome::default();
    }

    let ci_from_rest = fetch_commit_ci_suite(&record.api_base_url, token, repo, sha, fallback_ms)
        .await
        .ok();
    let fallback_ci = if ci_from_rest.is_none() {
        build_fallback_ci(sha, status, conclusion, fallback_ms)
    } else {
        None
    };
    let Some(ci) = ci_from_rest.as_ref().or(fallback_ci.as_ref()) else {
        return WebhookEvidenceOutcome::default();
    };
    if ci.info.total_count == 0 {
        return WebhookEvidenceOutcome::default();
    }

    let mut recorded_count = 0;
    let mut first_ext = None;
    for ((_, pr_number), thread_id) in targets {
        let Some(target_ref) = format_pr_target_ref(repo, pr_number) else {
            continue;
        };
        let input = build_ci_evidence_input(
            &record.connection_id,
            thread_id,
            repo,
            pr_number,
            &target_ref,
            sha,
            ci,
        );
        if let Err(err) = sink.record_evidence(input).await {
            tracing::debug!(error = %err, target_ref, "failed recording CI evidence");
        } else {
            recorded_count += 1;
            if first_ext.is_none() {
                first_ext = Some(target_ref);
            }
        }
    }

    WebhookEvidenceOutcome {
        handled: recorded_count > 0,
        external_id: first_ext,
        recorded_count,
    }
}

fn build_fallback_ci(
    sha: &str,
    status: &str,
    conclusion: Option<&str>,
    observed_at_ms: i64,
) -> Option<crate::github_api::AggregatedCommitCi> {
    let completed = status.trim().eq_ignore_ascii_case("completed");
    if !completed {
        return Some(crate::github_api::AggregatedCommitCi {
            state: EvidenceState::Pending,
            info: opensecond_core::work_item::CiSuiteEvidenceInfo {
                head_sha: sha.to_owned(),
                passed_count: 0,
                failed_count: 0,
                pending_count: 1,
                total_count: 1,
            },
            observed_at_ms,
        });
    }
    let conc = conclusion.map(|s| s.trim().to_ascii_lowercase());
    match conc.as_deref() {
        Some(
            "failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure" | "stale",
        ) => Some(crate::github_api::AggregatedCommitCi {
            state: EvidenceState::Failed,
            info: opensecond_core::work_item::CiSuiteEvidenceInfo {
                head_sha: sha.to_owned(),
                passed_count: 0,
                failed_count: 1,
                pending_count: 0,
                total_count: 1,
            },
            observed_at_ms,
        }),
        // Anti-false-green rule: REST-failure fallback never emits Passed (not even for
        // check_suite, which covers only a single GitHub App).
        _ => None,
    }
}

async fn handle_push_webhook(
    sink: &Arc<dyn WorkEvidenceSink>,
    record: &StoredConnectionRecord,
    payload: PushWebhook,
    now_ms: i64,
) -> WebhookEvidenceOutcome {
    let Some(repo) = canonicalize_github_repo(&payload.repository.full_name) else {
        return WebhookEvidenceOutcome::default();
    };
    if !repo_allowed_for_connection(record, &repo) {
        return WebhookEvidenceOutcome::default();
    }
    let Some(default_branch) = payload
        .repository
        .default_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return WebhookEvidenceOutcome::default();
    };
    if payload.git_ref.trim() != format!("refs/heads/{default_branch}") {
        return WebhookEvidenceOutcome::default();
    }

    let mut seen_commit_ids = BTreeSet::new();
    let mut commits: Vec<&PushCommit> = Vec::new();
    for commit in &payload.commits {
        if seen_commit_ids.insert(commit.id.as_str()) {
            commits.push(commit);
        }
    }
    if let Some(ref head) = payload.head_commit
        && seen_commit_ids.insert(head.id.as_str())
    {
        commits.push(head);
    }

    let mut recorded_count = 0;
    let mut first_ext = None;
    for commit in commits {
        let reverted_shas = extract_reverted_commit_shas(&commit.message);
        if reverted_shas.is_empty() {
            continue;
        }
        let observed_ms = parse_iso_ms(commit.timestamp.as_deref()).unwrap_or(now_ms);
        let uri = sanitize_external_uri(
            commit.url.as_deref(),
            format!("https://github.com/{repo}/commit/{}", commit.id),
        );
        for reverted_sha in reverted_shas {
            let key = format!("github:revert:{repo}:{}:{reverted_sha}", commit.id);
            match sink
                .record_revert_by_commit_sha(RevertCommitEvidenceInput {
                    connection_id: record.connection_id.clone(),
                    repo: repo.clone(),
                    reverted_commit_sha: reverted_sha,
                    revert_commit_sha: Some(commit.id.clone()),
                    external_uri: uri.clone(),
                    observed_at_ms: observed_ms,
                    idempotency_key: key,
                })
                .await
            {
                Ok(outcomes) => {
                    if !outcomes.is_empty() {
                        recorded_count += outcomes.len();
                        if first_ext.is_none() {
                            first_ext = Some(format!("github:{repo}@commit:{}", commit.id));
                        }
                    }
                }
                Err(err) => {
                    tracing::debug!(error = %err, repo, commit = %commit.id, "failed recording revert evidence");
                }
            }
        }
    }

    WebhookEvidenceOutcome {
        handled: recorded_count > 0,
        external_id: first_ext,
        recorded_count,
    }
}

fn infer_release_platform(tag_name: &str, release_name: Option<&str>) -> &'static str {
    let haystack = format!("{tag_name} {}", release_name.unwrap_or("")).to_ascii_lowercase();
    if haystack.contains("ios") || haystack.contains("iphone") {
        "ios"
    } else if haystack.contains("mac") || haystack.contains("desktop") || haystack.contains("dmg") {
        "mac"
    } else {
        "server"
    }
}

fn is_bare_year(digits: &str) -> bool {
    digits.len() == 4
        && digits
            .parse::<u16>()
            .is_ok_and(|y| (1900..=2199).contains(&y))
}

fn extract_explicit_build_keyword(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let keyword = b"build";
    let mut i = 0usize;
    while i + keyword.len() <= bytes.len() {
        let boundary_before = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if boundary_before && bytes[i..i + keyword.len()].eq_ignore_ascii_case(keyword) {
            let mut j = i + keyword.len();
            while j < bytes.len()
                && matches!(
                    bytes[j],
                    b' ' | b'\t' | b'\r' | b'\n' | b'#' | b'.' | b'_' | b':' | b'-'
                )
            {
                j += 1;
            }
            let num_start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let boundary_after = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
            if j > num_start && boundary_after {
                return Some(&text[num_start..j]);
            }
        }
        i += 1;
    }
    None
}

fn extract_semver_build_metadata(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'+' && i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
            let num_start = i + 1;
            let mut j = num_start;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let boundary_after = j == bytes.len()
                || bytes[j].is_ascii_whitespace()
                || matches!(bytes[j], b')' | b',');
            if j > num_start && boundary_after {
                return Some(&text[num_start..j]);
            }
        }
        i += 1;
    }
    None
}

fn extract_trailing_numeric_segment(tag: &str) -> Option<&str> {
    let trimmed = tag.trim();
    let sep_idx = trimmed.rfind(['-', '/'])?;
    let tail = &trimmed[sep_idx + 1..];
    if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) && !is_bare_year(tail) {
        Some(tail)
    } else {
        None
    }
}

fn truncate_build_number(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= 64 {
        trimmed.to_owned()
    } else {
        trimmed.chars().take(64).collect()
    }
}

fn extract_release_build_number(tag_name: &str, release_name: Option<&str>) -> String {
    let matched = extract_explicit_build_keyword(tag_name)
        .or_else(|| release_name.and_then(extract_explicit_build_keyword))
        .or_else(|| extract_semver_build_metadata(tag_name))
        .or_else(|| release_name.and_then(extract_semver_build_metadata))
        .or_else(|| extract_trailing_numeric_segment(tag_name));
    truncate_build_number(matched.unwrap_or(tag_name))
}

async fn handle_release_webhook(
    sink: &Arc<dyn WorkEvidenceSink>,
    record: &StoredConnectionRecord,
    token: Option<&str>,
    payload: ReleaseWebhook,
    now_ms: i64,
) -> WebhookEvidenceOutcome {
    if payload.release.draft {
        return WebhookEvidenceOutcome::default();
    }
    if !matches!(
        payload.action.as_deref().map(str::trim),
        Some("published" | "released")
    ) {
        return WebhookEvidenceOutcome::default();
    }
    let Some(repo) = canonicalize_github_repo(&payload.repository.full_name) else {
        return WebhookEvidenceOutcome::default();
    };
    if !repo_allowed_for_connection(record, &repo) {
        return WebhookEvidenceOutcome::default();
    }
    let tag_name = payload.release.tag_name.trim();
    if tag_name.is_empty() {
        return WebhookEvidenceOutcome::default();
    }

    let direct_sha = payload
        .release
        .target_commitish
        .as_deref()
        .map(str::trim)
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase);
    let commit_sha = match direct_sha {
        Some(sha) => sha,
        None => match fetch_tag_commit_sha(&record.api_base_url, token, &repo, tag_name).await {
            Ok(sha) => sha,
            Err(err) => {
                tracing::debug!(error = %err, repo, tag = tag_name, "could not resolve release tag commit SHA");
                return WebhookEvidenceOutcome::default();
            }
        },
    };

    let platform = infer_release_platform(tag_name, payload.release.name.as_deref());
    let mut commit_shas = BTreeSet::new();
    commit_shas.insert(commit_sha.clone());
    if let Ok(Some(prev_tag)) = sink.latest_release_tag(platform, &repo, tag_name).await
        && let Ok(compared) =
            fetch_compare_commits(&record.api_base_url, token, &repo, &prev_tag, tag_name).await
    {
        for sha in compared {
            commit_shas.insert(sha);
        }
    }

    let build_number = extract_release_build_number(tag_name, payload.release.name.as_deref());
    let published_at_ms = parse_iso_ms(payload.release.published_at.as_deref()).unwrap_or(now_ms);
    let version = tag_name
        .strip_prefix('v')
        .unwrap_or(tag_name)
        .chars()
        .take(64)
        .collect::<String>();

    match sink
        .record_release_build(RecordReleaseBuildInput {
            connection_id: record.connection_id.clone(),
            platform: platform.to_owned(),
            repo: repo.clone(),
            build_number: build_number.clone(),
            version: (!version.is_empty()).then_some(version),
            commit_sha,
            parent_commit_sha: None,
            commit_shas: commit_shas.into_iter().collect(),
            release_tag: Some(tag_name.to_owned()),
            published_at_ms,
        })
        .await
    {
        Ok(matched) => WebhookEvidenceOutcome {
            handled: true,
            external_id: Some(format!("build:{platform}:{repo}#{build_number}")),
            recorded_count: matched.len(),
        },
        Err(err) => {
            tracing::debug!(error = %err, repo, tag = tag_name, "failed recording release build provenance");
            WebhookEvidenceOutcome::default()
        }
    }
}

/// Reconciles one bound PR via read-only GitHub REST (+ optional `GraphQL` merge queue lookup).
#[expect(
    clippy::too_many_arguments,
    reason = "single helper invoked by link-pr, review webhook, merge_group, and periodic sync"
)]
pub(crate) async fn reconcile_bound_pr(
    sink: &Arc<dyn WorkEvidenceSink>,
    record: &StoredConnectionRecord,
    token: Option<&str>,
    thread_id: RoomId,
    repo: &str,
    pr_number: u64,
    approved_hint: Option<bool>,
    now_ms: i64,
) -> bool {
    let Some(canonical_repo) = canonicalize_github_repo(repo) else {
        return false;
    };
    let pr = match fetch_pull_request(&record.api_base_url, token, &canonical_repo, pr_number).await
    {
        Ok(pr) => pr,
        Err(err) => {
            tracing::debug!(
                error = %err,
                repo = %canonical_repo,
                pr_number,
                "active PR reconciliation fetch skipped"
            );
            return false;
        }
    };
    let is_merged = pr.merged.unwrap_or_else(|| pr.merged_at.is_some());
    let is_closed = pr
        .state
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("closed"));
    let is_draft = pr.draft.unwrap_or(false);
    let observed_ms = pr_observed_at_ms(&pr, now_ms);
    let head_sha = pr.head.as_ref().and_then(|h| h.sha.as_deref());
    let ci_suite = if (!is_closed || is_merged)
        && let Some(sha) = head_sha
    {
        fetch_commit_ci_suite(
            &record.api_base_url,
            token,
            &canonical_repo,
            sha,
            observed_ms,
        )
        .await
        .ok()
    } else {
        None
    };
    let queue_position = if !is_merged && !is_closed && !is_draft {
        fetch_merge_queue_position(&record.api_base_url, token, &canonical_repo, pr_number).await
    } else {
        None
    };

    record_pr_and_ci(
        sink,
        &record.connection_id,
        thread_id,
        &canonical_repo,
        &pr,
        ci_suite.as_ref(),
        queue_position,
        approved_hint,
        observed_ms,
    )
    .await
        > 0
}

/// Reconciles active PR bindings and any newly polled PR events for one connection.
pub(crate) async fn reconcile_connection_prs(
    sink: &Arc<dyn WorkEvidenceSink>,
    record: &StoredConnectionRecord,
    token: Option<&str>,
    recent_events: &[JisrSignalEventView],
    now_ms: i64,
) {
    let mut targets: BTreeMap<(i64, String, u64), RoomId> = BTreeMap::new();
    for repo in &record.repos {
        let Some(canonical) = canonicalize_github_repo(repo) else {
            continue;
        };
        if let Ok(bindings) = sink
            .list_active_pr_bindings_for_connection(&record.connection_id, &canonical)
            .await
        {
            for binding in bindings {
                targets.insert(
                    (
                        binding.thread_id.get(),
                        canonical.clone(),
                        binding.pr_number,
                    ),
                    binding.thread_id,
                );
            }
        }
    }

    // Discover webhook-free PRs matching branch/trailer conventions from recent polled events.
    for ev in recent_events {
        if ev.connection_id != record.connection_id
            || ev.source != "github"
            || ev.headers.get("event").map(String::as_str) != Some("pull_request")
        {
            continue;
        }
        let Some(repo) = ev
            .metadata
            .get("repo")
            .and_then(Value::as_str)
            .or(Some(ev.account.as_str()))
            .and_then(canonicalize_github_repo)
        else {
            continue;
        };
        if !repo_allowed_for_connection(record, &repo) {
            continue;
        }
        let Some(pr_number) = ev.metadata.get("number").and_then(Value::as_u64) else {
            continue;
        };
        let head_ref = ev
            .metadata
            .get("head_ref")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let lookup = PrBindingLookup {
            connection_id: record.connection_id.clone(),
            repo: repo.clone(),
            pr_number,
            head_ref,
            body: Some(ev.body.clone()),
        };
        if let Ok(threads) = sink.resolve_pr_bindings(&lookup).await {
            for thread_id in threads {
                targets.insert((thread_id.get(), repo.clone(), pr_number), thread_id);
            }
        }
    }

    for ((_, repo, pr_number), thread_id) in targets {
        let _ = reconcile_bound_pr(
            sink, record, token, thread_id, &repo, pr_number, None, now_ms,
        )
        .await;
    }
}

fn build_ci_evidence_input(
    connection_id: &str,
    thread_id: RoomId,
    repo: &str,
    pr_number: u64,
    target_ref: &str,
    head_sha: &str,
    ci: &crate::github_api::AggregatedCommitCi,
) -> RecordEvidenceInput {
    let key = format!(
        "github:ci:{repo}#{pr_number}:thread-{}:{head_sha}:{}:{}/{}/{}:{}",
        thread_id.get(),
        evidence_state_label(ci.state),
        ci.info.passed_count,
        ci.info.failed_count,
        ci.info.pending_count,
        ci.observed_at_ms
    );
    RecordEvidenceInput {
        connection_id: connection_id.to_owned(),
        thread_id,
        kind: EvidenceKind::CiSuite,
        external_uri: format!("https://github.com/{repo}/pull/{pr_number}/checks"),
        external_id: Some(target_ref.to_owned()),
        commit_sha: Some(head_sha.to_owned()),
        state: ci.state,
        payload_json: json!({
            "repo": repo,
            "headSha": ci.info.head_sha,
            "passedCount": ci.info.passed_count,
            "failedCount": ci.info.failed_count,
            "pendingCount": ci.info.pending_count,
            "totalCount": ci.info.total_count,
            "confirmedBy": "github",
        }),
        observed_at_ms: ci.observed_at_ms,
        idempotency_key: key,
    }
}

fn sanitize_external_uri(raw: Option<&str>, fallback: String) -> String {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    if trimmed
        .bytes()
        .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return fallback;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("https://") {
        if !rest.is_empty() && !rest.starts_with('/') {
            return trimmed.to_owned();
        }
        return fallback;
    }
    if let Some(rest) = lower.strip_prefix("http://") {
        for host in ["127.0.0.1", "localhost", "[::1]"] {
            if let Some(after) = rest.strip_prefix(host)
                && (after.is_empty() || after.starts_with(':') || after.starts_with('/'))
            {
                return trimmed.to_owned();
            }
        }
    }
    fallback
}

fn canonical_pr_uri(html_url: Option<&str>, repo: &str, pr_number: u64) -> String {
    let default_uri = format!("https://github.com/{repo}/pull/{pr_number}");
    let Some(raw) = html_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return default_uri;
    };
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("https://github.com/") || lower.starts_with("http://github.com/") {
        default_uri
    } else {
        sanitize_external_uri(Some(raw), default_uri)
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "builds the PR evidence input with all normalized GitHub fields"
)]
fn build_pr_evidence_input(
    connection_id: &str,
    thread_id: RoomId,
    repo: &str,
    pr: &GitHubRestPullRequest,
    target_ref: &str,
    is_merged: bool,
    is_closed: bool,
    is_draft: bool,
    effective_ci: Option<&crate::github_api::AggregatedCommitCi>,
    queue_position: Option<u32>,
    approved_hint: Option<bool>,
    observed_ms: i64,
) -> RecordEvidenceInput {
    let head_sha = pr.head.as_ref().and_then(|h| h.sha.clone());
    let pr_state = if is_merged {
        EvidenceState::Merged
    } else if is_closed {
        EvidenceState::Closed
    } else {
        EvidenceState::Open
    };
    let in_merge_queue = queue_position.is_some()
        || pr
            .mergeable_state
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("queued"));
    let ci_core_state = effective_ci.map(|ci| match ci.state {
        EvidenceState::Passed => CoreEvidenceState::Passed,
        EvidenceState::Failed => CoreEvidenceState::Failed,
        EvidenceState::Pending => CoreEvidenceState::Pending,
        EvidenceState::Open => CoreEvidenceState::Open,
        EvidenceState::Merged => CoreEvidenceState::Merged,
        EvidenceState::Closed => CoreEvidenceState::Closed,
        EvidenceState::Reverted => CoreEvidenceState::Reverted,
    });
    let merge_state = resolve_pr_merge_state(&PrMergeStateInput {
        draft: is_draft,
        closed: is_closed,
        merged: is_merged,
        reverted: false,
        auto_merge_enabled: pr.auto_merge.is_some(),
        in_merge_queue,
        merge_queue_position: queue_position,
        approved: approved_hint.unwrap_or(false),
        ci_state: ci_core_state,
    });
    let pr_uri = canonical_pr_uri(pr.html_url.as_deref(), repo, pr.number);
    let pr_commit_sha = if is_merged {
        pr.merge_commit_sha.clone().or_else(|| head_sha.clone())
    } else {
        head_sha.clone()
    };
    let mut pr_payload = json!({
        "repo": repo,
        "number": pr.number,
        "mergeState": merge_state.as_str(),
        "confirmedBy": "github",
    });
    if let Some(obj) = pr_payload.as_object_mut() {
        if let Some(ref sha) = head_sha {
            obj.insert("headSha".to_owned(), json!(sha));
        }
        if let Some(ref sha) = pr.merge_commit_sha {
            obj.insert("mergeCommitSha".to_owned(), json!(sha));
        }
        if let Some(pos) = queue_position {
            obj.insert("mergeQueuePosition".to_owned(), json!(pos));
        }
        if let Some(ref merged_at) = pr.merged_at {
            obj.insert("mergedAt".to_owned(), json!(merged_at));
        }
    }
    let pr_key = format!(
        "github:pr:{repo}#{}:thread-{}:{}:{}:{}:{}:{}",
        pr.number,
        thread_id.get(),
        evidence_state_label(pr_state),
        merge_state.as_str(),
        pr_commit_sha.as_deref().unwrap_or(""),
        queue_position.map_or_else(String::new, |p| p.to_string()),
        observed_ms
    );
    RecordEvidenceInput {
        connection_id: connection_id.to_owned(),
        thread_id,
        kind: EvidenceKind::Pr,
        external_uri: pr_uri,
        external_id: Some(target_ref.to_owned()),
        commit_sha: pr_commit_sha,
        state: pr_state,
        payload_json: pr_payload,
        observed_at_ms: observed_ms,
        idempotency_key: pr_key,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "enforces safe PR/CI write ordering for both open and merged PRs in one helper"
)]
async fn record_pr_and_ci(
    sink: &Arc<dyn WorkEvidenceSink>,
    connection_id: &str,
    thread_id: RoomId,
    repo: &str,
    pr: &GitHubRestPullRequest,
    ci_suite: Option<&crate::github_api::AggregatedCommitCi>,
    queue_position: Option<u32>,
    approved_hint: Option<bool>,
    observed_ms: i64,
) -> usize {
    let Some(target_ref) = format_pr_target_ref(repo, pr.number) else {
        return 0;
    };
    let is_merged = pr.merged.unwrap_or_else(|| pr.merged_at.is_some());
    let is_closed = pr
        .state
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("closed"));
    let is_draft = pr.draft.unwrap_or(false);
    let head_sha = pr.head.as_ref().and_then(|h| h.sha.as_deref());
    let effective_ci = ci_suite.filter(|ci| ci.info.total_count > 0);
    let pr_input = build_pr_evidence_input(
        connection_id,
        thread_id,
        repo,
        pr,
        &target_ref,
        is_merged,
        is_closed,
        is_draft,
        effective_ci,
        queue_position,
        approved_hint,
        observed_ms,
    );
    let ci_input = effective_ci.zip(head_sha).map(|(ci, sha)| {
        build_ci_evidence_input(
            connection_id,
            thread_id,
            repo,
            pr.number,
            &target_ref,
            sha,
            ci,
        )
    });

    let mut count = 0;
    if is_merged {
        // When merged, record CI first so Pr(Merged) evaluates DoD straight to Done.
        if let Some(ci) = ci_input
            && sink.record_evidence(ci).await.is_ok()
        {
            count += 1;
        }
        if sink.record_evidence(pr_input).await.is_ok() {
            count += 1;
        }
    } else {
        // When open/draft/closed, record PR first so head_sha advances & resets stale CI.
        if sink.record_evidence(pr_input).await.is_ok() {
            count += 1;
        }
        if let Some(ci) = ci_input
            && sink.record_evidence(ci).await.is_ok()
        {
            count += 1;
        }
    }
    count
}

fn pr_observed_at_ms(pr: &GitHubRestPullRequest, fallback_ms: i64) -> i64 {
    let updated = parse_iso_ms(pr.updated_at.as_deref());
    let merged = parse_iso_ms(pr.merged_at.as_deref());
    let created = parse_iso_ms(pr.created_at.as_deref());
    match (updated, merged) {
        (Some(u), Some(m)) => u.max(m),
        (Some(u), None) => u,
        (None, Some(m)) => m,
        (None, None) => created.unwrap_or(fallback_ms),
    }
}

const fn evidence_state_label(state: EvidenceState) -> &'static str {
    match state {
        EvidenceState::Open => "open",
        EvidenceState::Pending => "pending",
        EvidenceState::Passed => "passed",
        EvidenceState::Failed => "failed",
        EvidenceState::Merged => "merged",
        EvidenceState::Closed => "closed",
        EvidenceState::Reverted => "reverted",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::{Path, State};
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use futures_util::future::BoxFuture;
    use opensecond_core::work_item::{
        extract_unique_issue_key, parse_thread_trailer, parse_worktree_branch_thread_id,
    };
    use opensecond_plugin_sdk::{ActivePrBinding, PluginError, RecordedEvidenceResult};

    use super::*;

    #[derive(Debug, Default)]
    struct MockSink {
        bindings: Mutex<Vec<ActivePrBinding>>,
        recorded: Mutex<Vec<RecordEvidenceInput>>,
        reverts: Mutex<Vec<RevertCommitEvidenceInput>>,
        latest_tags: Mutex<BTreeMap<(String, String), String>>,
        recorded_builds: Mutex<Vec<RecordReleaseBuildInput>>,
        branch_map: Mutex<BTreeMap<i64, RoomId>>,
        next_id: Mutex<i64>,
    }

    impl MockSink {
        fn add_binding(&self, binding: ActivePrBinding) {
            self.bindings.lock().unwrap().push(binding);
        }

        fn recorded(&self) -> Vec<RecordEvidenceInput> {
            self.recorded.lock().unwrap().clone()
        }

        fn reverts(&self) -> Vec<RevertCommitEvidenceInput> {
            self.reverts.lock().unwrap().clone()
        }
    }

    impl WorkEvidenceSink for MockSink {
        fn record_evidence(
            &self,
            input: RecordEvidenceInput,
        ) -> BoxFuture<'_, Result<RecordedEvidenceResult, PluginError>> {
            let mut next = self.next_id.lock().unwrap();
            *next += 1;
            let id = *next;
            self.recorded.lock().unwrap().push(input);
            Box::pin(async move {
                Ok(RecordedEvidenceResult {
                    evidence_id: id,
                    transitioned_to: None,
                })
            })
        }

        fn list_active_pr_bindings(
            &self,
            repo: &str,
        ) -> BoxFuture<'_, Result<Vec<ActivePrBinding>, PluginError>> {
            let canonical = canonicalize_github_repo(repo).unwrap_or_default();
            let list = self
                .bindings
                .lock()
                .unwrap()
                .iter()
                .filter(|b| b.repo == canonical)
                .cloned()
                .collect();
            Box::pin(async move { Ok(list) })
        }

        fn find_work_items_by_commit_sha(
            &self,
            _commit_sha: &str,
        ) -> BoxFuture<'_, Result<Vec<RoomId>, PluginError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn resolve_pr_bindings<'a>(
            &'a self,
            lookup: &'a PrBindingLookup,
        ) -> BoxFuture<'a, Result<Vec<RoomId>, PluginError>> {
            let canonical = canonicalize_github_repo(&lookup.repo).unwrap_or_default();
            let mut matched: Vec<RoomId> = self
                .bindings
                .lock()
                .unwrap()
                .iter()
                .filter(|b| b.repo == canonical && b.pr_number == lookup.pr_number)
                .map(|b| b.thread_id)
                .collect();
            if matched.is_empty() {
                if let Some(id) = lookup
                    .head_ref
                    .as_deref()
                    .and_then(parse_worktree_branch_thread_id)
                    .and_then(|id| self.branch_map.lock().unwrap().get(&id).copied())
                {
                    matched.push(id);
                } else if let Some(body) = lookup.body.as_deref()
                    && let Some(id) = parse_thread_trailer(body)
                        .or_else(|| extract_unique_issue_key(body))
                        .and_then(|id| self.branch_map.lock().unwrap().get(&id).copied())
                {
                    matched.push(id);
                }
            }
            Box::pin(async move { Ok(matched) })
        }

        fn record_revert_by_commit_sha(
            &self,
            input: RevertCommitEvidenceInput,
        ) -> BoxFuture<'_, Result<Vec<RecordedEvidenceResult>, PluginError>> {
            let mut next = self.next_id.lock().unwrap();
            *next += 1;
            let id = *next;
            self.reverts.lock().unwrap().push(input);
            Box::pin(async move {
                Ok(vec![RecordedEvidenceResult {
                    evidence_id: id,
                    transitioned_to: Some("in_review".to_owned()),
                }])
            })
        }

        fn latest_release_tag<'a>(
            &'a self,
            platform: &'a str,
            repo: &'a str,
            exclude_tag: &'a str,
        ) -> BoxFuture<'a, Result<Option<String>, PluginError>> {
            let key = (
                platform.to_owned(),
                canonicalize_github_repo(repo).unwrap_or_default(),
            );
            let tag = self
                .latest_tags
                .lock()
                .unwrap()
                .get(&key)
                .filter(|t| t.as_str() != exclude_tag)
                .cloned();
            Box::pin(async move { Ok(tag) })
        }

        fn record_release_build(
            &self,
            input: RecordReleaseBuildInput,
        ) -> BoxFuture<'_, Result<Vec<RoomId>, PluginError>> {
            self.recorded_builds.lock().unwrap().push(input);
            Box::pin(async move { Ok(vec![RoomId::new(10)]) })
        }
    }

    #[derive(Default)]
    struct MockApiState {
        pr_body: Mutex<Value>,
        check_runs: Mutex<BTreeMap<String, Value>>,
        check_runs_status: Mutex<StatusCode>,
        statuses: Mutex<BTreeMap<String, Value>>,
        statuses_status: Mutex<StatusCode>,
        compares: Mutex<BTreeMap<String, Value>>,
        compare_hits: Mutex<Vec<String>>,
        graphql_response: Mutex<Option<(StatusCode, Value)>>,
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "local loopback mock GitHub server in unit test"
    )]
    async fn start_mock_api(
        state: Arc<MockApiState>,
    ) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route(
                "/repos/{owner}/{repo}/pulls/{number}",
                get(|State(st): State<Arc<MockApiState>>| async move {
                    Json(st.pr_body.lock().unwrap().clone())
                }),
            )
            .route(
                "/repos/{owner}/{repo}/commits/{sha}/check-runs",
                get(
                    |State(st): State<Arc<MockApiState>>,
                     Path((_, _, sha)): Path<(String, String, String)>| async move {
                        let code = *st.check_runs_status.lock().unwrap();
                        if !code.is_success() {
                            return code.into_response();
                        }
                        let body = st
                            .check_runs
                            .lock()
                            .unwrap()
                            .get(&sha)
                            .cloned()
                            .unwrap_or_else(|| json!({ "check_runs": [] }));
                        Json(body).into_response()
                    },
                ),
            )
            .route(
                "/repos/{owner}/{repo}/commits/{sha}/status",
                get(
                    |State(st): State<Arc<MockApiState>>,
                     Path((_, _, sha)): Path<(String, String, String)>| async move {
                        let code = *st.statuses_status.lock().unwrap();
                        if !code.is_success() && code.as_u16() != 0 {
                            return code.into_response();
                        }
                        let body = st
                            .statuses
                            .lock()
                            .unwrap()
                            .get(&sha)
                            .cloned()
                            .unwrap_or_else(|| json!({ "statuses": [] }));
                        Json(body).into_response()
                    },
                ),
            )
            .route(
                "/repos/{owner}/{repo}/compare/{basehead}",
                get(
                    |State(st): State<Arc<MockApiState>>,
                     Path((_, _, basehead)): Path<(String, String, String)>| async move {
                        st.compare_hits.lock().unwrap().push(basehead.clone());
                        match st.compares.lock().unwrap().get(&basehead).cloned() {
                            Some(body) => Json(body).into_response(),
                            None => StatusCode::NOT_FOUND.into_response(),
                        }
                    },
                ),
            )
            .route(
                "/graphql",
                post(|State(st): State<Arc<MockApiState>>| async move {
                    match st.graphql_response.lock().unwrap().clone() {
                        Some((code, body)) => (code, Json(body)).into_response(),
                        None => StatusCode::NOT_FOUND.into_response(),
                    }
                }),
            )
            .with_state(state);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            drop(axum::serve(listener, app).await);
        });
        (addr, task)
    }

    fn test_record(base_url: String) -> StoredConnectionRecord {
        StoredConnectionRecord {
            connection_id: "gh-test".to_owned(),
            connector_id: "github".to_owned(),
            enabled: true,
            api_base_url: base_url,
            repos: vec!["acme/app".to_owned()],
            poll_issues: false,
            poll_pulls: true,
            poll_issue_comments: false,
            poll_notifications: false,
            notifications_include_read: false,
            per_page: 50,
            token_env: "GITHUB_TOKEN".to_owned(),
            webhook_secret_env: "GITHUB_WEBHOOK_SECRET".to_owned(),
            allow_unauthenticated: true,
            rate_limit_floor: 0,
            updated_at_secs: 1_700_000_000,
            lifecycle: crate::store::StoredLifecycle::default(),
        }
    }

    const TEST_SHA1: &str = "1111111111111111111111111111111111111111";
    const TEST_SHA_UNMATCHED: &str = "9999999999999999999999999999999999999999";

    fn bound_sink() -> (Arc<MockSink>, Arc<dyn WorkEvidenceSink>) {
        let mock_sink = Arc::new(MockSink::default());
        mock_sink.add_binding(ActivePrBinding {
            thread_id: RoomId::new(10),
            repo: "acme/app".to_owned(),
            pr_number: 42,
            last_head_sha: Some(TEST_SHA1.to_owned()),
        });
        let sink: Arc<dyn WorkEvidenceSink> = mock_sink.clone();
        (mock_sink, sink)
    }

    async fn send_webhook(
        sink: &Arc<dyn WorkEvidenceSink>,
        record: &StoredConnectionRecord,
        event_name: &str,
        body: &[u8],
    ) -> WebhookEvidenceOutcome {
        process_verified_webhook(
            sink,
            record,
            Some("test-github-token"),
            event_name,
            body,
            1_700_000_000_000,
        )
        .await
    }

    #[tokio::test]
    async fn webhook_pr_draft_queue_canonical_uri_and_merge_order() {
        let api_state = Arc::new(MockApiState {
            check_runs_status: Mutex::new(StatusCode::OK),
            statuses_status: Mutex::new(StatusCode::OK),
            ..MockApiState::default()
        });
        let (addr, task) = start_mock_api(Arc::clone(&api_state)).await;
        let record = test_record(format!("http://{addr}"));
        let (mock_sink, sink) = bound_sink();

        let draft_body = format!(
            r#"{{"action":"opened","repository":{{"full_name":"Acme/App","default_branch":"main"}},"pull_request":{{"number":42,"state":"open","draft":true,"merged":false,"html_url":"https://github.com/Acme/App/pull/42","head":{{"ref":"feature/x","sha":"{TEST_SHA1}"}},"updated_at":"2026-12-06T12:00:00Z"}}}}"#
        );
        let out = send_webhook(&sink, &record, "pull_request", draft_body.as_bytes()).await;
        assert!(out.handled);
        let draft_ev = &mock_sink.recorded()[0];
        assert_eq!(draft_ev.connection_id, "gh-test");
        assert_eq!(draft_ev.external_uri, "https://github.com/acme/app/pull/42");
        assert_eq!(draft_ev.payload_json["mergeState"], "draft");
        assert_eq!(draft_ev.payload_json["confirmedBy"], "github");

        *api_state.graphql_response.lock().unwrap() = Some((
            StatusCode::OK,
            json!({
                "data": { "repository": { "pullRequest": {
                    "mergeQueueEntry": { "position": 2, "state": "QUEUED" }
                }}}
            }),
        ));
        let ready_body = format!(
            r#"{{"action":"enqueued","repository":{{"full_name":"acme/app","default_branch":"main"}},"pull_request":{{"number":42,"state":"open","draft":false,"merged":false,"auto_merge":{{"enabled_by":{{"login":"owner"}}}},"html_url":"https://github.com/acme/app/pull/42","head":{{"ref":"feature/x","sha":"{TEST_SHA1}"}},"updated_at":"2026-12-06T12:01:00Z"}}}}"#
        );
        send_webhook(&sink, &record, "pull_request", ready_body.as_bytes()).await;
        let queued = mock_sink.recorded().pop().unwrap();
        assert_eq!(queued.payload_json["mergeState"], "in_merge_queue");
        assert_eq!(queued.payload_json["mergeQueuePosition"], 2);

        api_state.check_runs.lock().unwrap().insert(
            TEST_SHA1.to_owned(),
            json!({ "check_runs": [
                { "id": 10, "name": "ci", "status": "completed", "conclusion": "success", "completed_at": "2026-12-06T12:04:00Z" }
            ]}),
        );
        let merged_body = format!(
            r#"{{"action":"closed","repository":{{"full_name":"acme/app","default_branch":"main"}},"pull_request":{{"number":42,"state":"closed","draft":false,"merged":true,"merged_at":"2026-12-06T12:05:00Z","merge_commit_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","html_url":"https://github.com/Acme/App/pull/42","head":{{"ref":"feature/x","sha":"{TEST_SHA1}"}},"updated_at":"2026-12-06T12:05:00Z"}}}}"#
        );
        let before_merge = mock_sink.recorded().len();
        send_webhook(&sink, &record, "pull_request", merged_body.as_bytes()).await;
        let after = mock_sink.recorded();
        let added = &after[before_merge..];
        assert_eq!(added.len(), 2);
        assert_eq!(added[0].kind, EvidenceKind::CiSuite);
        assert_eq!(added[1].kind, EvidenceKind::Pr);
        assert_eq!(added[1].state, EvidenceState::Merged);
        assert_eq!(added[1].external_uri, "https://github.com/acme/app/pull/42");
        assert_eq!(
            added[1].commit_sha.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );

        task.abort();
    }

    #[tokio::test]
    async fn webhook_ci_aggregation_and_anti_false_green() {
        let api_state = Arc::new(MockApiState {
            check_runs_status: Mutex::new(StatusCode::OK),
            statuses_status: Mutex::new(StatusCode::OK),
            graphql_response: Mutex::new(Some((StatusCode::NOT_FOUND, json!({})))),
            ..MockApiState::default()
        });
        api_state.check_runs.lock().unwrap().insert(
            TEST_SHA1.to_owned(),
            json!({ "check_runs": [
                { "id": 1, "name": "test", "status": "completed", "conclusion": "failure", "app": { "slug": "gha" } },
                { "id": 2, "name": "test", "status": "completed", "conclusion": "success", "app": { "slug": "gha" } },
                { "id": 3, "name": "lint", "status": "in_progress", "conclusion": null, "app": { "slug": "gha" } }
            ]}),
        );
        api_state.statuses.lock().unwrap().insert(
            TEST_SHA1.to_owned(),
            json!({ "statuses": [
                { "context": "preview", "state": "success", "updated_at": "2026-12-06T12:02:00Z" }
            ]}),
        );
        let (addr, task) = start_mock_api(Arc::clone(&api_state)).await;
        let record = test_record(format!("http://{addr}"));
        let (mock_sink, sink) = bound_sink();

        let check_run_body = format!(
            r#"{{"action":"completed","repository":{{"full_name":"acme/app"}},"check_run":{{"head_sha":"{TEST_SHA1}","status":"completed","conclusion":"success","completed_at":"2026-12-06T12:02:00Z","pull_requests":[]}}}}"#
        );
        let ci_out = send_webhook(&sink, &record, "check_run", check_run_body.as_bytes()).await;
        assert!(ci_out.handled);
        let ci_ev = mock_sink.recorded().pop().unwrap();
        assert_eq!(ci_ev.connection_id, "gh-test");
        assert_eq!(ci_ev.kind, EvidenceKind::CiSuite);
        assert_eq!(ci_ev.state, EvidenceState::Pending);
        assert_eq!(ci_ev.payload_json["passedCount"], 2);
        assert_eq!(ci_ev.payload_json["pendingCount"], 1);
        assert_eq!(ci_ev.payload_json["totalCount"], 3);

        // /status HTTP 500 fails closed instead of ignoring legacy statuses.
        *api_state.statuses_status.lock().unwrap() = StatusCode::INTERNAL_SERVER_ERROR;
        let before_status_err = mock_sink.recorded().len();
        assert!(
            !send_webhook(&sink, &record, "check_run", check_run_body.as_bytes())
                .await
                .handled
        );
        assert_eq!(mock_sink.recorded().len(), before_status_err);

        // Passing check_run and passing single-app check_suite with REST 500 NEVER emit Passed.
        *api_state.statuses_status.lock().unwrap() = StatusCode::OK;
        *api_state.check_runs_status.lock().unwrap() = StatusCode::INTERNAL_SERVER_ERROR;
        assert!(
            !send_webhook(&sink, &record, "check_run", check_run_body.as_bytes())
                .await
                .handled
        );
        let suite_pass = format!(
            r#"{{"action":"completed","repository":{{"full_name":"acme/app"}},"check_suite":{{"head_sha":"{TEST_SHA1}","status":"completed","conclusion":"success","updated_at":"2026-12-06T12:03:00Z","pull_requests":[{{"number":42}}]}}}}"#
        );
        assert!(
            !send_webhook(&sink, &record, "check_suite", suite_pass.as_bytes())
                .await
                .handled
        );
        assert_eq!(mock_sink.recorded().len(), before_status_err);

        // Failing check_suite with REST 500 safely falls back to Failed.
        let suite_fail = format!(
            r#"{{"action":"completed","repository":{{"full_name":"acme/app"}},"check_suite":{{"head_sha":"{TEST_SHA1}","status":"completed","conclusion":"failure","updated_at":"2026-12-06T12:04:00Z","pull_requests":[{{"number":42}}]}}}}"#
        );
        assert!(
            send_webhook(&sink, &record, "check_suite", suite_fail.as_bytes())
                .await
                .handled
        );
        assert_eq!(
            mock_sink.recorded().last().unwrap().state,
            EvidenceState::Failed
        );

        task.abort();
    }

    #[tokio::test]
    async fn webhook_push_reverts_unmatched_and_rest_reconcile() {
        let api_state = Arc::new(MockApiState {
            check_runs_status: Mutex::new(StatusCode::OK),
            statuses_status: Mutex::new(StatusCode::OK),
            graphql_response: Mutex::new(Some((StatusCode::NOT_FOUND, json!({})))),
            ..MockApiState::default()
        });
        api_state.check_runs.lock().unwrap().insert(
            TEST_SHA1.to_owned(),
            json!({ "check_runs": [
                { "id": 10, "name": "ci", "status": "completed", "conclusion": "success", "completed_at": "2026-12-06T12:04:00Z" }
            ]}),
        );
        *api_state.pr_body.lock().unwrap() = json!({
            "number": 42, "state": "open", "draft": false, "merged": false,
            "auto_merge": { "enabled_by": { "login": "owner" } },
            "html_url": "https://github.com/Acme/App/pull/42",
            "head": { "ref": "feature/x", "sha": TEST_SHA1 },
            "updated_at": "2026-12-06T12:09:00Z"
        });
        let (addr, task) = start_mock_api(Arc::clone(&api_state)).await;
        let record = test_record(format!("http://{addr}"));
        let (mock_sink, sink) = bound_sink();

        let feat_push = br#"{"ref":"refs/heads/feature/revert-exp","repository":{"full_name":"acme/app","default_branch":"main"},"commits":[{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","message":"This reverts commit aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.","timestamp":"2026-12-06T12:06:00Z"}]}"#;
        assert!(
            !send_webhook(&sink, &record, "push", feat_push)
                .await
                .handled
        );
        assert_eq!(mock_sink.reverts(), Vec::<RevertCommitEvidenceInput>::new());

        let main_push = br#"{"ref":"refs/heads/main","repository":{"full_name":"acme/app","default_branch":"main"},"commits":[{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","message":"Revert fix\n\nThis reverts commit aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.","url":"https://github.com/acme/app/commit/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","timestamp":"2026-12-06T12:07:00Z"}]}"#;
        assert!(
            send_webhook(&sink, &record, "push", main_push)
                .await
                .handled
        );
        assert_eq!(mock_sink.reverts().len(), 1);
        assert_eq!(
            mock_sink.reverts()[0].reverted_commit_sha,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );

        let before_unmatched = mock_sink.recorded().len();
        let unmatched_body = format!(
            r#"{{"action":"opened","repository":{{"full_name":"acme/app","default_branch":"main"}},"pull_request":{{"number":999,"state":"open","draft":false,"merged":false,"html_url":"https://github.com/acme/app/pull/999","head":{{"ref":"chore/unrelated","sha":"{TEST_SHA_UNMATCHED}"}},"updated_at":"2026-12-06T12:08:00Z"}}}}"#
        );
        assert!(
            !send_webhook(&sink, &record, "pull_request", unmatched_body.as_bytes())
                .await
                .handled
        );
        assert_eq!(mock_sink.recorded().len(), before_unmatched);

        let before_sync = mock_sink.recorded().len();
        reconcile_connection_prs(
            &sink,
            &record,
            Some("test-github-token"),
            &[],
            1_700_000_000_000,
        )
        .await;
        let synced = mock_sink.recorded();
        let synced_added = &synced[before_sync..];
        assert_eq!(synced_added.len(), 2);
        assert_eq!(synced_added[0].connection_id, "gh-test");
        assert_eq!(
            synced_added[0].external_uri,
            "https://github.com/acme/app/pull/42"
        );
        assert_eq!(
            synced_added[0].payload_json["mergeState"],
            "auto_merge_enabled"
        );
        assert!(
            synced_added[0]
                .payload_json
                .get("mergeQueuePosition")
                .is_none()
        );
        assert_eq!(synced_added[1].kind, EvidenceKind::CiSuite);
        assert_eq!(synced_added[1].state, EvidenceState::Passed);

        task.abort();
    }

    #[tokio::test]
    async fn uri_scheme_sanitization_rejects_non_https_and_non_loopback() {
        assert_eq!(
            canonical_pr_uri(Some("javascript:alert(1)"), "acme/app", 42),
            "https://github.com/acme/app/pull/42"
        );
        assert_eq!(
            canonical_pr_uri(Some("http://evil.example/pull/42"), "acme/app", 42),
            "https://github.com/acme/app/pull/42"
        );
        assert_eq!(
            canonical_pr_uri(Some("http://localhost.evil.com/pull/42"), "acme/app", 42),
            "https://github.com/acme/app/pull/42"
        );
        assert_eq!(
            canonical_pr_uri(
                Some("https://git.corp.example/acme/app/pull/42"),
                "acme/app",
                42
            ),
            "https://git.corp.example/acme/app/pull/42"
        );
        assert_eq!(
            canonical_pr_uri(
                Some("http://127.0.0.1:8080/acme/app/pull/42"),
                "acme/app",
                42
            ),
            "http://127.0.0.1:8080/acme/app/pull/42"
        );

        let record = test_record("http://127.0.0.1:1".to_owned());
        let (mock_sink, sink) = bound_sink();
        let bad_push = br#"{"ref":"refs/heads/main","repository":{"full_name":"acme/app","default_branch":"main"},"commits":[{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","message":"This reverts commit aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.","url":"javascript:alert(1)","timestamp":"2026-12-06T12:07:00Z"}]}"#;
        assert!(send_webhook(&sink, &record, "push", bad_push).await.handled);
        assert_eq!(
            mock_sink.reverts()[0].external_uri,
            "https://github.com/acme/app/commit/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
        );
    }

    #[test]
    fn extract_release_build_number_handles_explicit_semver_trailing_and_fallback() {
        // Explicit build keyword patterns (ignoring "rebuild").
        for (tag, name, expected) in [
            ("v1.9.1-ios", Some("iOS 1.9.1 (build 10034)"), "10034"),
            ("v1.9.1-ios", Some("iOS 1.9.1 Build #10035"), "10035"),
            ("v1.9.1-build.10034", None, "10034"),
            ("ios-build_42", None, "42"),
            ("mac-build-99", None, "99"),
            ("server-build:777", None, "777"),
            ("ios-build10035", None, "10035"),
            ("v1.9.1-ios", Some("rebuild 123 release"), "v1.9.1-ios"),
            // Semver + build metadata (ignoring arithmetic and non-numeric metadata).
            ("v1.0.0+10035", None, "10035"),
            ("ios/v1.2.3-rc.1+888", None, "888"),
            ("v1.9.1-ios", Some("1 + 2 fixes"), "v1.9.1-ios"),
            ("v1.0.0+abc", None, "v1.0.0+abc"),
            // Trailing numeric segment after - or /, excluding bare years 1900..=2199.
            ("ios-v1.9.1-10035", None, "10035"),
            ("ios/10035", None, "10035"),
            ("mac-2026-10035", None, "10035"),
            ("v1.0.0-2026", None, "v1.0.0-2026"),
            ("release/2026", None, "release/2026"),
            // Prose numbers / years are never hijacked.
            (
                "v1.9.1-ios",
                Some("2026 Spring Release — 500 fixes"),
                "v1.9.1-ios",
            ),
        ] {
            assert_eq!(
                extract_release_build_number(tag, name),
                expected,
                "tag={tag:?} name={name:?}"
            );
        }

        // Clean tag fallback truncated to 64 chars.
        let long_tag = format!("release-{}", "x".repeat(80));
        let truncated = extract_release_build_number(&long_tag, None);
        assert_eq!(truncated.chars().count(), 64);
        assert!(long_tag.starts_with(&truncated));
    }

    #[tokio::test]
    async fn release_webhook_scopes_latest_release_tag_by_platform() {
        let api_state = Arc::new(MockApiState::default());
        api_state.compares.lock().unwrap().insert(
            "v1.9.0-ios...v1.9.1-ios".to_owned(),
            json!({ "commits": [{ "sha": TEST_SHA1 }] }),
        );
        let (addr, task) = start_mock_api(Arc::clone(&api_state)).await;
        let record = test_record(format!("http://{addr}"));
        let (mock_sink, sink) = bound_sink();
        mock_sink.latest_tags.lock().unwrap().insert(
            ("ios".to_owned(), "acme/app".to_owned()),
            "v1.9.0-ios".to_owned(),
        );
        mock_sink.latest_tags.lock().unwrap().insert(
            ("mac".to_owned(), "acme/app".to_owned()),
            "v2.0.0-mac".to_owned(),
        );

        let release_body = serde_json::to_vec(&json!({
            "action": "published",
            "repository": { "full_name": "acme/app" },
            "release": {
                "tag_name": "v1.9.1-ios",
                "name": "iOS 1.9.1 (build 10035)",
                "target_commitish": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "draft": false,
                "published_at": "2026-12-26T12:15:00Z"
            }
        }))
        .unwrap();
        let out = send_webhook(&sink, &record, "release", &release_body).await;
        assert!(out.handled);
        assert_eq!(
            *api_state.compare_hits.lock().unwrap(),
            vec!["v1.9.0-ios...v1.9.1-ios".to_owned()]
        );
        let builds = mock_sink.recorded_builds.lock().unwrap();
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].platform, "ios");
        assert_eq!(builds[0].build_number, "10035");
        assert!(builds[0].commit_shas.contains(&TEST_SHA1.to_owned()));

        task.abort();
    }
}
