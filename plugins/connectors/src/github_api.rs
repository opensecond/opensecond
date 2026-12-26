// License: PolyForm-Noncommercial-1.0.0

//! Strictly read-only, bounded GitHub REST and optional `GraphQL` client helpers used for
//! active pull-request reconciliation, granular CI suite counts, and merge-queue position lookups.

use std::time::Duration;

use jiff::Timestamp;
use opensecond_api::work_items::EvidenceState as ApiEvidenceState;
use opensecond_core::work_item::{
    CiCheckRunSample, CiSuiteEvidenceInfo, CommitStatusSample, EvidenceState as CoreEvidenceState,
    aggregate_ci_counts, canonicalize_github_repo,
};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::Deserialize;
use serde_json::json;

const DEFAULT_API_VERSION: &str = "2022-11-28";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const USER_AGENT: &str = concat!("opensecond-jisr/", env!("CARGO_PKG_VERSION"));

const MERGE_QUEUE_QUERY: &str = r"
query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      mergeQueueEntry {
        position
        state
      }
    }
  }
}
";

/// Subset of GitHub REST pull-request fields needed for verified work-item evidence.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct GitHubRestPullRequest {
    pub(crate) number: u64,
    #[serde(default)]
    pub(crate) body: Option<String>,
    #[serde(default)]
    pub(crate) state: Option<String>,
    #[serde(default)]
    pub(crate) draft: Option<bool>,
    #[serde(default)]
    pub(crate) merged: Option<bool>,
    #[serde(default)]
    pub(crate) merged_at: Option<String>,
    #[serde(default)]
    pub(crate) merge_commit_sha: Option<String>,
    #[serde(default)]
    pub(crate) auto_merge: Option<serde_json::Value>,
    #[serde(default)]
    pub(crate) mergeable_state: Option<String>,
    #[serde(default)]
    pub(crate) html_url: Option<String>,
    #[serde(default)]
    pub(crate) head: Option<GitHubGitRef>,
    #[serde(default)]
    pub(crate) created_at: Option<String>,
    #[serde(default)]
    pub(crate) updated_at: Option<String>,
}

/// Branch ref and commit SHA pair on a GitHub pull request payload.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct GitHubGitRef {
    #[serde(default)]
    pub(crate) r#ref: Option<String>,
    #[serde(default)]
    pub(crate) sha: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CheckRunsResponse {
    #[serde(default)]
    check_runs: Vec<RestCheckRun>,
}

#[derive(Debug, Deserialize)]
struct RestCheckRun {
    id: u64,
    name: String,
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
    #[serde(default)]
    app: Option<RestApp>,
}

#[derive(Debug, Deserialize)]
struct RestApp {
    #[serde(default)]
    slug: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CombinedStatusResponse {
    #[serde(default)]
    statuses: Vec<RestCommitStatus>,
}

#[derive(Debug, Deserialize)]
struct RestCommitStatus {
    context: String,
    state: String,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GraphQlResponse {
    #[serde(default)]
    data: Option<GraphQlData>,
    #[serde(default)]
    errors: Option<Vec<serde_json::Value>>,
}

#[derive(Debug, Deserialize)]
struct GraphQlData {
    #[serde(default)]
    repository: Option<GraphQlRepo>,
}

#[derive(Debug, Deserialize)]
struct GraphQlRepo {
    #[serde(rename = "pullRequest", default)]
    pull_request: Option<GraphQlPr>,
}

#[derive(Debug, Deserialize)]
struct GraphQlPr {
    #[serde(rename = "mergeQueueEntry", default)]
    merge_queue_entry: Option<GraphQlMergeQueueEntry>,
}

#[derive(Debug, Deserialize)]
struct GraphQlMergeQueueEntry {
    #[serde(default)]
    position: Option<u32>,
}

/// Aggregated CI check-suite snapshot fetched from GitHub REST endpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AggregatedCommitCi {
    pub(crate) state: ApiEvidenceState,
    pub(crate) info: CiSuiteEvidenceInfo,
    pub(crate) observed_at_ms: i64,
}

fn build_client() -> Result<Client, String> {
    Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .user_agent(USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| format!("failed building GitHub API client: {err}"))
}

fn apply_headers(mut req: RequestBuilder, token: Option<&str>) -> RequestBuilder {
    req = req
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", DEFAULT_API_VERSION);
    if let Some(tok) = token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.bearer_auth(tok);
    }
    req
}

pub(crate) fn parse_iso_ms(raw: Option<&str>) -> Option<i64> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    let ts: Timestamp = trimmed.parse().ok()?;
    Some(ts.as_millisecond())
}

fn map_core_state(state: CoreEvidenceState) -> ApiEvidenceState {
    match state {
        CoreEvidenceState::Open => ApiEvidenceState::Open,
        CoreEvidenceState::Pending => ApiEvidenceState::Pending,
        CoreEvidenceState::Passed => ApiEvidenceState::Passed,
        CoreEvidenceState::Failed => ApiEvidenceState::Failed,
        CoreEvidenceState::Merged => ApiEvidenceState::Merged,
        CoreEvidenceState::Closed => ApiEvidenceState::Closed,
        CoreEvidenceState::Reverted => ApiEvidenceState::Reverted,
    }
}

/// Fetches a single pull request from GitHub REST API v3 (strictly read-only).
pub(crate) async fn fetch_pull_request(
    api_base_url: &str,
    token: Option<&str>,
    repo: &str,
    number: u64,
) -> Result<GitHubRestPullRequest, String> {
    let canonical = canonicalize_github_repo(repo)
        .ok_or_else(|| format!("invalid GitHub repo slug '{repo}'"))?;
    let client = build_client()?;
    let url = format!(
        "{}/repos/{canonical}/pulls/{number}",
        api_base_url.trim_end_matches('/')
    );
    let resp = apply_headers(client.get(&url), token)
        .send()
        .await
        .map_err(|err| format!("GitHub GET pull #{number} failed: {err}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "GitHub GET pull #{number} returned HTTP {}",
            resp.status().as_u16()
        ));
    }
    resp.json::<GitHubRestPullRequest>()
        .await
        .map_err(|err| format!("failed decoding GitHub pull #{number}: {err}"))
}

/// Fetches and aggregates check-runs and legacy commit statuses for `head_sha`.
pub(crate) async fn fetch_commit_ci_suite(
    api_base_url: &str,
    token: Option<&str>,
    repo: &str,
    head_sha: &str,
    fallback_observed_ms: i64,
) -> Result<AggregatedCommitCi, String> {
    let canonical = canonicalize_github_repo(repo)
        .ok_or_else(|| format!("invalid GitHub repo slug '{repo}'"))?;
    let sha = head_sha.trim();
    if sha.is_empty() {
        return Err("head_sha must not be empty".to_owned());
    }
    let client = build_client()?;
    let base = api_base_url.trim_end_matches('/');

    let check_runs_url = format!("{base}/repos/{canonical}/commits/{sha}/check-runs?per_page=100");
    let runs_resp = apply_headers(client.get(&check_runs_url), token)
        .send()
        .await
        .map_err(|err| format!("GitHub GET check-runs failed: {err}"))?;
    if !runs_resp.status().is_success() {
        return Err(format!(
            "GitHub GET check-runs returned HTTP {}",
            runs_resp.status().as_u16()
        ));
    }
    let runs_body: CheckRunsResponse = runs_resp
        .json()
        .await
        .map_err(|err| format!("failed decoding GitHub check-runs: {err}"))?;

    let status_url = format!("{base}/repos/{canonical}/commits/{sha}/status?per_page=100");
    let legacy_statuses: Vec<RestCommitStatus> =
        match apply_headers(client.get(&status_url), token).send().await {
            Ok(resp) if resp.status().is_success() => resp
                .json::<CombinedStatusResponse>()
                .await
                .map_or_default(|body| body.statuses),
            Ok(resp) if resp.status() == StatusCode::NOT_FOUND => Vec::new(),
            Ok(_) | Err(_) => Vec::new(),
        };

    let mut max_ts: Option<i64> = None;
    let run_samples: Vec<CiCheckRunSample<'_>> = runs_body
        .check_runs
        .iter()
        .map(|run| {
            let ts = parse_iso_ms(run.completed_at.as_deref())
                .or_else(|| parse_iso_ms(run.started_at.as_deref()));
            if let Some(ms) = ts {
                max_ts = Some(max_ts.map_or(ms, |prev| prev.max(ms)));
            }
            CiCheckRunSample {
                id: run.id,
                app_slug: run.app.as_ref().and_then(|a| a.slug.as_deref()),
                name: &run.name,
                status: &run.status,
                conclusion: run.conclusion.as_deref(),
            }
        })
        .collect();
    let status_samples: Vec<CommitStatusSample<'_>> = legacy_statuses
        .iter()
        .map(|st| {
            let ts = parse_iso_ms(st.updated_at.as_deref())
                .or_else(|| parse_iso_ms(st.created_at.as_deref()));
            if let Some(ms) = ts {
                max_ts = Some(max_ts.map_or(ms, |prev| prev.max(ms)));
            }
            CommitStatusSample {
                context: &st.context,
                state: &st.state,
            }
        })
        .collect();

    let (core_state, info) = aggregate_ci_counts(sha, &run_samples, &status_samples);
    Ok(AggregatedCommitCi {
        state: map_core_state(core_state),
        info,
        observed_at_ms: max_ts.unwrap_or(fallback_observed_ms),
    })
}

/// Best-effort `GraphQL` lookup for `pullRequest.mergeQueueEntry.position`.
///
/// Returns `Some(position)` strictly when the repository has Merge Queue enabled and reports a
/// positive position; returns `None` on every missing, disabled, error, or transport path.
pub(crate) async fn fetch_merge_queue_position(
    api_base_url: &str,
    token: Option<&str>,
    repo: &str,
    number: u64,
) -> Option<u32> {
    let canonical = canonicalize_github_repo(repo)?;
    let (owner, name) = canonical.split_once('/')?;
    let client = build_client().ok()?;
    let url = format!("{}/graphql", api_base_url.trim_end_matches('/'));
    let body = json!({
        "query": MERGE_QUEUE_QUERY,
        "variables": {
            "owner": owner,
            "name": name,
            "number": number,
        }
    });
    let resp = apply_headers(client.post(&url), token)
        .json(&body)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let decoded: GraphQlResponse = resp.json().await.ok()?;
    if decoded.errors.is_some_and(|errs| !errs.is_empty()) {
        return None;
    }
    decoded
        .data?
        .repository?
        .pull_request?
        .merge_queue_entry?
        .position
        .filter(|pos| *pos > 0)
}
