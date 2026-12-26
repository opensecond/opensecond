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
const CHECK_RUNS_PER_PAGE: usize = 100;
const MAX_CHECK_RUN_PAGES: usize = 5;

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
    total_count: Option<usize>,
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

#[derive(Debug, Deserialize)]
struct CommitRefResponse {
    sha: String,
}

#[derive(Debug, Deserialize)]
struct CompareCommitsResponse {
    #[serde(default)]
    commits: Vec<CommitRefResponse>,
}

const MAX_GIT_REF_LEN: usize = 128;
const COMPARE_COMMITS_PER_PAGE: usize = 100;
const MAX_COMPARE_PAGES: usize = 3;
const MAX_COMPARE_COMMITS: usize = 250;

/// Validates a git ref against a strict allowlist (max 128 chars, no `..`, no whitespace,
/// control chars, percent escapes, backslashes, `?`, or `#`) and percent-encodes `/` as `%2F`.
fn encode_validated_git_ref(git_ref: &str) -> Result<String, String> {
    if git_ref.is_empty() || git_ref.len() > MAX_GIT_REF_LEN || git_ref.contains("..") {
        return Err(format!("invalid git ref '{git_ref}'"));
    }
    let mut encoded_segments = Vec::new();
    for segment in git_ref.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment.starts_with('.')
            || segment.ends_with('.')
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
        {
            return Err(format!("invalid git ref '{git_ref}'"));
        }
        encoded_segments.push(segment);
    }
    Ok(encoded_segments.join("%2F"))
}

/// Resolves a git tag or branch ref to its 40-hex commit SHA (strictly read-only).
pub(crate) async fn fetch_tag_commit_sha(
    api_base_url: &str,
    token: Option<&str>,
    repo: &str,
    git_ref: &str,
) -> Result<String, String> {
    let canonical = canonicalize_github_repo(repo)
        .ok_or_else(|| format!("invalid GitHub repo slug '{repo}'"))?;
    let encoded_ref = encode_validated_git_ref(git_ref)?;
    let client = build_client()?;
    let url = format!(
        "{}/repos/{canonical}/commits/{encoded_ref}",
        api_base_url.trim_end_matches('/')
    );
    let resp = apply_headers(client.get(&url), token)
        .send()
        .await
        .map_err(|err| format!("GitHub GET commit {git_ref} failed: {err}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "GitHub GET commit {git_ref} returned HTTP {}",
            resp.status().as_u16()
        ));
    }
    let body: CommitRefResponse = resp
        .json()
        .await
        .map_err(|err| format!("failed decoding GitHub commit {git_ref}: {err}"))?;
    let sha = body.sha.trim();
    if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("GitHub returned invalid commit SHA '{sha}'"));
    }
    Ok(sha.to_ascii_lowercase())
}

/// Fetches the bounded commit SHAs between `base_ref` and `head_ref` via paginated GitHub REST
/// compare (`GET /repos/{owner}/{repo}/compare/{base}...{head}`), collecting up to 250 commits
/// across at most 3 pages of 100.
pub(crate) async fn fetch_compare_commits(
    api_base_url: &str,
    token: Option<&str>,
    repo: &str,
    base_ref: &str,
    head_ref: &str,
) -> Result<Vec<String>, String> {
    let canonical = canonicalize_github_repo(repo)
        .ok_or_else(|| format!("invalid GitHub repo slug '{repo}'"))?;
    let base_encoded = encode_validated_git_ref(base_ref)?;
    let head_encoded = encode_validated_git_ref(head_ref)?;
    let client = build_client()?;
    let api_base = api_base_url.trim_end_matches('/');
    let mut shas = Vec::new();
    for page in 1..=MAX_COMPARE_PAGES {
        let url = format!(
            "{api_base}/repos/{canonical}/compare/{base_encoded}...{head_encoded}?per_page={COMPARE_COMMITS_PER_PAGE}&page={page}"
        );
        let resp = apply_headers(client.get(&url), token)
            .send()
            .await
            .map_err(|err| format!("GitHub GET compare page {page} failed: {err}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "GitHub GET compare page {page} returned HTTP {}",
                resp.status().as_u16()
            ));
        }
        let body: CompareCommitsResponse = resp
            .json()
            .await
            .map_err(|err| format!("failed decoding GitHub compare page {page}: {err}"))?;
        let page_len = body.commits.len();
        for commit in body.commits {
            if shas.len() >= MAX_COMPARE_COMMITS {
                break;
            }
            let s = commit.sha.trim();
            if s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
                shas.push(s.to_ascii_lowercase());
            }
        }
        if page_len < COMPARE_COMMITS_PER_PAGE || shas.len() >= MAX_COMPARE_COMMITS {
            break;
        }
    }
    Ok(shas)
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

/// Validates a git commit SHA before interpolating it into GitHub REST request URLs.
pub(crate) fn is_valid_commit_sha(sha: &str) -> bool {
    let trimmed = sha.trim();
    (7..=64).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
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

async fn fetch_all_check_runs(
    client: &Client,
    base: &str,
    token: Option<&str>,
    canonical: &str,
    sha: &str,
) -> Result<Vec<RestCheckRun>, String> {
    let mut all_runs = Vec::new();
    let mut expected_total: Option<usize> = None;
    let mut last_page_len = 0usize;
    for page in 1..=MAX_CHECK_RUN_PAGES {
        let url = format!(
            "{base}/repos/{canonical}/commits/{sha}/check-runs?per_page={CHECK_RUNS_PER_PAGE}&page={page}"
        );
        let resp = apply_headers(client.get(&url), token)
            .send()
            .await
            .map_err(|err| format!("GitHub GET check-runs page {page} failed: {err}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "GitHub GET check-runs page {page} returned HTTP {}",
                resp.status().as_u16()
            ));
        }
        let body: CheckRunsResponse = resp
            .json()
            .await
            .map_err(|err| format!("failed decoding GitHub check-runs page {page}: {err}"))?;
        if let Some(tc) = body.total_count {
            expected_total = Some(expected_total.map_or(tc, |prev| prev.max(tc)));
        }
        last_page_len = body.check_runs.len();
        all_runs.extend(body.check_runs);
        if last_page_len == 0
            || expected_total.is_some_and(|total| all_runs.len() >= total)
            || (expected_total.is_none() && last_page_len < CHECK_RUNS_PER_PAGE)
        {
            break;
        }
    }
    if let Some(total) = expected_total
        && total > all_runs.len()
    {
        return Err(format!(
            "GitHub check-runs truncated: collected {} of {total}",
            all_runs.len()
        ));
    }
    if expected_total.is_none() && last_page_len == CHECK_RUNS_PER_PAGE {
        return Err(format!(
            "GitHub check-runs exceeded {MAX_CHECK_RUN_PAGES}-page cap without total_count"
        ));
    }
    Ok(all_runs)
}

async fn fetch_combined_statuses(
    client: &Client,
    base: &str,
    token: Option<&str>,
    canonical: &str,
    sha: &str,
) -> Result<Vec<RestCommitStatus>, String> {
    let url = format!("{base}/repos/{canonical}/commits/{sha}/status?per_page=100");
    let resp = apply_headers(client.get(&url), token)
        .send()
        .await
        .map_err(|err| format!("GitHub GET commit status failed: {err}"))?;
    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    if !resp.status().is_success() {
        return Err(format!(
            "GitHub GET commit status returned HTTP {}",
            resp.status().as_u16()
        ));
    }
    resp.json::<CombinedStatusResponse>()
        .await
        .map(|body| body.statuses)
        .map_err(|err| format!("failed decoding GitHub commit status: {err}"))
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
    if !is_valid_commit_sha(sha) {
        return Err(format!("invalid git commit SHA '{sha}'"));
    }
    let client = build_client()?;
    let base = api_base_url.trim_end_matches('/');

    let check_runs = fetch_all_check_runs(&client, base, token, &canonical, sha).await?;
    let legacy_statuses = fetch_combined_statuses(&client, base, token, &canonical, sha).await?;

    let mut max_ts: Option<i64> = None;
    let run_samples: Vec<CiCheckRunSample<'_>> = check_runs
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::extract::{Query, State};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use axum::{Json, Router};
    use serde::Deserialize;

    use super::*;

    const VALID_SHA: &str = "1111111111111111111111111111111111111111";

    #[derive(Deserialize)]
    struct PageQuery {
        #[serde(default)]
        page: Option<usize>,
    }

    #[derive(Default)]
    struct CiMock {
        hits: AtomicUsize,
        total_count: usize,
        fail_on_page2: bool,
        status_code: u16,
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "local loopback mock GitHub server in unit test"
    )]
    async fn start_ci_mock(
        state: Arc<CiMock>,
    ) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route(
                "/repos/{owner}/{repo}/commits/{sha}/check-runs",
                get(
                    |State(st): State<Arc<CiMock>>, Query(q): Query<PageQuery>| async move {
                        st.hits.fetch_add(1, Ordering::Relaxed);
                        let page = q.page.unwrap_or(1);
                        let runs: Vec<serde_json::Value> = if page == 1 {
                            (1..=100)
                                .map(|id| json!({"id": id, "name": format!("c-{id}"), "status": "completed", "conclusion": "success"}))
                                .collect()
                        } else if page == 2 && st.total_count == 105 {
                            (101..=105)
                                .map(|id| {
                                    let conc = if id == 105 && st.fail_on_page2 { "failure" } else { "success" };
                                    json!({"id": id, "name": format!("c-{id}"), "status": "completed", "conclusion": conc})
                                })
                                .collect()
                        } else {
                            (1..=100)
                                .map(|i| {
                                    let id = (page - 1) * 100 + i;
                                    json!({"id": id, "name": format!("c-{id}"), "status": "completed", "conclusion": "success"})
                                })
                                .collect()
                        };
                        Json(json!({ "total_count": st.total_count, "check_runs": runs }))
                    },
                ),
            )
            .route(
                "/repos/{owner}/{repo}/commits/{sha}/status",
                get(|State(st): State<Arc<CiMock>>| async move {
                    st.hits.fetch_add(1, Ordering::Relaxed);
                    let code = StatusCode::from_u16(st.status_code).unwrap_or(StatusCode::OK);
                    if !code.is_success() {
                        return code.into_response();
                    }
                    Json(json!({ "statuses": [] })).into_response()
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

    #[tokio::test]
    async fn fetch_commit_ci_suite_validates_sha_paginates_and_fails_closed() {
        let state = Arc::new(CiMock {
            total_count: 105,
            fail_on_page2: true,
            status_code: 200,
            ..CiMock::default()
        });
        let (addr, task) = start_ci_mock(Arc::clone(&state)).await;
        let base = format!("http://{addr}");

        // Invalid / non-hex / path-traversal SHAs fail before issuing any HTTP request.
        for bad in ["../repos/other", "sha1", "123456", &"g".repeat(40)] {
            assert!(
                fetch_commit_ci_suite(&base, Some("t"), "acme/app", bad, 1)
                    .await
                    .is_err()
            );
        }
        assert_eq!(state.hits.load(Ordering::Relaxed), 0);

        // Paginated check-runs (>100) fetches page 2 and catches failure #105.
        let ci = fetch_commit_ci_suite(&base, Some("t"), "acme/app", VALID_SHA, 1)
            .await
            .unwrap();
        assert_eq!(ci.state, ApiEvidenceState::Failed);
        assert_eq!(ci.info.total_count, 105);
        assert_eq!(ci.info.passed_count, 104);
        assert_eq!(ci.info.failed_count, 1);

        // Legacy /status HTTP 500 fails closed instead of silently returning empty statuses.
        let status_fail = Arc::new(CiMock {
            total_count: 105,
            status_code: 500,
            ..CiMock::default()
        });
        let (sf_addr, sf_task) = start_ci_mock(status_fail).await;
        assert!(
            fetch_commit_ci_suite(
                &format!("http://{sf_addr}"),
                Some("t"),
                "acme/app",
                VALID_SHA,
                1
            )
            .await
            .is_err()
        );

        // Truncated check-runs exceeding the 5-page cap fail closed.
        let truncated = Arc::new(CiMock {
            total_count: 600,
            status_code: 200,
            ..CiMock::default()
        });
        let (tr_addr, tr_task) = start_ci_mock(truncated).await;
        assert!(
            fetch_commit_ci_suite(
                &format!("http://{tr_addr}"),
                Some("t"),
                "acme/app",
                VALID_SHA,
                1
            )
            .await
            .is_err()
        );

        task.abort();
        sf_task.abort();
        tr_task.abort();
    }

    #[derive(Default)]
    struct RefMock {
        hits: AtomicUsize,
        compare_total: usize,
        raw_uris: std::sync::Mutex<Vec<String>>,
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "local loopback mock GitHub server in unit test"
    )]
    async fn start_ref_mock(
        state: Arc<RefMock>,
    ) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
        use axum::http::Uri;

        let app = Router::new()
            .route(
                "/repos/{owner}/{repo}/commits/{git_ref}",
                get(
                    |State(st): State<Arc<RefMock>>, uri: Uri| async move {
                        st.hits.fetch_add(1, Ordering::Relaxed);
                        st.raw_uris.lock().unwrap().push(uri.to_string());
                        Json(json!({ "sha": VALID_SHA }))
                    },
                ),
            )
            .route(
                "/repos/{owner}/{repo}/compare/{basehead}",
                get(
                    |State(st): State<Arc<RefMock>>,
                     uri: Uri,
                     Query(q): Query<PageQuery>| async move {
                        st.hits.fetch_add(1, Ordering::Relaxed);
                        st.raw_uris.lock().unwrap().push(uri.to_string());
                        let page = q.page.unwrap_or(1);
                        let start = (page - 1) * 100;
                        let end = st.compare_total.min(start + 100);
                        let commits: Vec<serde_json::Value> = (start..end)
                            .map(|idx| json!({ "sha": format!("{idx:040x}") }))
                            .collect();
                        Json(json!({ "commits": commits }))
                    },
                ),
            )
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            drop(axum::serve(listener, app).await);
        });
        (addr, task)
    }

    #[tokio::test]
    async fn tag_and_compare_refs_enforce_allowlist_encode_slashes_and_paginate() {
        let state = Arc::new(RefMock {
            compare_total: 135,
            ..RefMock::default()
        });
        let (addr, task) = start_ref_mock(Arc::clone(&state)).await;
        let base = format!("http://{addr}");

        let overlong = "a".repeat(129);
        for bad in [
            "",
            "..",
            "../other",
            "a..b",
            "v1%2f0",
            "v1%2F0",
            "v1\\0",
            "v1?a=1",
            "v1#frag",
            "v1 0",
            " v1",
            "v1\n",
            "v1\x00",
            "/v1",
            "v1/",
            "a//b",
            ".",
            ".v1",
            "v1.",
            overlong.as_str(),
        ] {
            assert!(
                fetch_tag_commit_sha(&base, Some("t"), "acme/app", bad)
                    .await
                    .is_err(),
                "expected tag ref rejection for {bad:?}"
            );
            assert!(
                fetch_compare_commits(&base, Some("t"), "acme/app", bad, "v1.0.0")
                    .await
                    .is_err(),
                "expected compare base rejection for {bad:?}"
            );
            assert!(
                fetch_compare_commits(&base, Some("t"), "acme/app", "v1.0.0", bad)
                    .await
                    .is_err(),
                "expected compare head rejection for {bad:?}"
            );
        }
        assert_eq!(state.hits.load(Ordering::Relaxed), 0);

        // Slash tags are percent-encoded as %2F on the wire.
        let sha = fetch_tag_commit_sha(&base, Some("t"), "acme/app", "ios/v1.9.1")
            .await
            .unwrap();
        assert_eq!(sha, VALID_SHA);
        assert_eq!(
            state.raw_uris.lock().unwrap().last().map(String::as_str),
            Some("/repos/acme/app/commits/ios%2Fv1.9.1")
        );

        // 135 commits across 2 pages (100 + 35) collects all 135 in 2 requests.
        state.hits.store(0, Ordering::Relaxed);
        let commits_135 =
            fetch_compare_commits(&base, Some("t"), "acme/app", "ios/v1.9.0", "ios/v1.9.1")
                .await
                .unwrap();
        assert_eq!(state.hits.load(Ordering::Relaxed), 2);
        assert_eq!(commits_135.len(), 135);
        assert_eq!(commits_135[0], format!("{:040x}", 0));
        assert_eq!(commits_135[134], format!("{:040x}", 134));
        assert_eq!(
            state.raw_uris.lock().unwrap().last().map(String::as_str),
            Some("/repos/acme/app/compare/ios%2Fv1.9.0...ios%2Fv1.9.1?per_page=100&page=2")
        );

        // 300 commits across 3 pages caps at MAX_COMPARE_COMMITS (250) in 3 requests.
        let cap_state = Arc::new(RefMock {
            compare_total: 300,
            ..RefMock::default()
        });
        let (cap_addr, cap_task) = start_ref_mock(Arc::clone(&cap_state)).await;
        let commits_cap = fetch_compare_commits(
            &format!("http://{cap_addr}"),
            Some("t"),
            "acme/app",
            "v1",
            "v2",
        )
        .await
        .unwrap();
        assert_eq!(cap_state.hits.load(Ordering::Relaxed), 3);
        assert_eq!(commits_cap.len(), MAX_COMPARE_COMMITS);
        assert_eq!(commits_cap[249], format!("{:040x}", 249));

        task.abort();
        cap_task.abort();
    }
}
