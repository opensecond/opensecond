//! Agents, approvers and trusted requesters, from a signed-in device only (in either auth
//! mode): `GET`/`POST /api/agents`, `GET`/`PATCH`/`DELETE /api/agents/{id}`,
//! `PUT /api/agents/{id}/channels|tools|accounts|policies`, `GET`/`PUT
//! /api/agents/{id}/exemptions`, `GET`/`POST /api/approvers`,
//! `PATCH`/`DELETE /api/approvers/{id}`, `GET`/`PUT /api/trusted-requesters`.
//!
//! No agent's token reaches these: an agent never writes agents, policies, exemptions,
//! approvers or trusted requesters.

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::agents::{
    AccountsRequest, AddAgentToGroupRequest, AgentChange, AgentDmRequest, AgentDmResponse,
    AgentInfoResponse, AgentInfoUpdateRequest, AgentPage, AgentSupervisionActionRequest,
    AgentSupervisionActionResponse, AgentSupervisionChange, AgentsPage, AgentsQuery, Approver,
    ApproverChange, ApproversPage, ChannelsRequest, ExemptionsPage, ExemptionsRequest,
    HatchAgentRequest, HatchAgentResponse, NewAgent, PoliciesRequest, ToolsRequest,
    TrustedRequestersPage,
};
use opensecond_api::chat::{BotHatchedBlock, MessageBlock};
use opensecond_api::error::ErrorBody;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::services::agents::AgentServiceError;
use crate::services::approvals::ApprovalError;
use crate::services::compute::ComputeError;

/// Why an agents' or approvals' request failed: its status and `{ error }`, or the API's own
/// answer (no session, a body the route doesn't take). A server fault is logged and answered
/// with a fixed sentence.
#[derive(Debug)]
pub(super) enum Failure {
    /// The API's own refusal.
    Api(ApiError),
    /// The agents' service.
    Agents(AgentServiceError),
    /// The approvals' service.
    Approvals(ApprovalError),
}

impl From<ApiError> for Failure {
    fn from(error: ApiError) -> Self {
        Self::Api(error)
    }
}

impl From<Invalid> for Failure {
    fn from(invalid: Invalid) -> Self {
        Self::Api(ApiError::Invalid(invalid))
    }
}

impl From<AgentServiceError> for Failure {
    fn from(error: AgentServiceError) -> Self {
        Self::Agents(error)
    }
}

impl From<ApprovalError> for Failure {
    fn from(error: ApprovalError) -> Self {
        Self::Approvals(error)
    }
}

impl From<opensecond_db::DbError> for Failure {
    fn from(error: opensecond_db::DbError) -> Self {
        Self::Agents(AgentServiceError::Db(error))
    }
}

/// The status an approvals' error answers with.
pub(super) fn approval_status(error: &ApprovalError) -> StatusCode {
    match error {
        ApprovalError::NoAgent(_) | ApprovalError::NotFound => StatusCode::NOT_FOUND,
        ApprovalError::File(_)
        | ApprovalError::Invalid(_)
        | ApprovalError::OverCap(_)
        | ApprovalError::Malformed(_) => StatusCode::BAD_REQUEST,
        ApprovalError::Unproven(_) => StatusCode::UNAUTHORIZED,
        ApprovalError::NotYours(_) | ApprovalError::Disabled(_) => StatusCode::FORBIDDEN,
        ApprovalError::Mismatch | ApprovalError::Closed => StatusCode::CONFLICT,
        ApprovalError::Gone => StatusCode::GONE,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let (status, error, code): (StatusCode, String, Option<&'static str>) = match self {
            Self::Api(error) => return error.into_response(),
            Self::Agents(error) => match error {
                AgentServiceError::Refused(msg) => (StatusCode::BAD_REQUEST, msg, None),
                AgentServiceError::RefusedCode { message, code } => {
                    (StatusCode::BAD_REQUEST, message, Some(code))
                }
                AgentServiceError::Forbidden { message, code } => {
                    (StatusCode::FORBIDDEN, message, Some(code))
                }
                AgentServiceError::Unprocessable { message, code } => {
                    (StatusCode::UNPROCESSABLE_ENTITY, message, Some(code))
                }
                AgentServiceError::NotFound(msg) => (StatusCode::NOT_FOUND, msg, None),
                AgentServiceError::Conflict(msg) => (StatusCode::CONFLICT, msg, None),
                other => (StatusCode::INTERNAL_SERVER_ERROR, other.to_string(), None),
            },
            Self::Approvals(error) => (approval_status(&error), error.to_string(), None),
        };
        if status.is_server_error() {
            tracing::error!(%error, "an agents or approvals request failed");
            return (
                status,
                Json(ErrorBody::new("Something went wrong on the server.")),
            )
                .into_response();
        }
        let body = match code {
            Some(code) => ErrorBody::with_code(error, code),
            None => ErrorBody::new(error),
        };
        (status, Json(body)).into_response()
    }
}

fn map_compute_error(err: ComputeError) -> Failure {
    match err {
        ComputeError::SpaceComputeDenied(message) => {
            Failure::Agents(AgentServiceError::Forbidden {
                message,
                code: crate::services::compute::code::SPACE_COMPUTE_DENIED,
            })
        }
        ComputeError::Invalid(message) | ComputeError::NotFound(message) => {
            Failure::Agents(AgentServiceError::Refused(message))
        }
        ComputeError::Database(db) => Failure::Agents(AgentServiceError::Db(db)),
        other => Failure::Agents(AgentServiceError::Refused(other.to_string())),
    }
}

/// The signed-in device acting, then the body: a request without a session is refused before
/// its body is read.
fn signed_in_with<T>(
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<T>, Invalid>,
) -> Result<T, Failure> {
    SignedIn::acting(device)?;
    let Valid(body) = body?;
    Ok(body)
}

/// Every agent, or agents scoped to a Space (`?space=`), filtered by principal kind and guest
/// invitations, with how many of each agent's requests wait on an answer.
#[utoipa::path(
    get,
    path = "/api/agents",
    tag = "agents",
    security(("bearer" = [])),
    params(AgentsQuery),
    responses(
        (status = 200, description = "Matching agents", body = AgentsPage),
        (status = 400, description = "Invalid query parameters or non-positive Space id", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    query: Result<Query<AgentsQuery>, QueryRejection>,
) -> Result<Json<AgentsPage>, Failure> {
    SignedIn::acting(device)?;
    let Query(query) = query.map_err(|err| {
        Failure::Agents(AgentServiceError::RefusedCode {
            message: err.body_text(),
            code: "invalid_query",
        })
    })?;
    Ok(Json(app.agents().list_filtered(&query).await?))
}

/// Makes an agent, in the room it names or in a new room of its own.
#[utoipa::path(
    post,
    path = "/api/agents",
    tag = "agents",
    security(("bearer" = [])),
    request_body = NewAgent,
    responses(
        (status = 200, description = "The agent, with its (empty) lists", body = AgentPage),
        (status = 400, description = "Not an agent: a field breaks a rule, Main as its room, or a space, room, policy or project that isn't there", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 403, description = "Requested initial compute Brain target is denied for homeSpace (`space_compute_denied`)", body = ErrorBody),
        (status = 409, description = "The id is taken, or the room is another agent's", body = ErrorBody),
        (status = 422, description = "An external-principal Agent cannot belong to the Personal Space (`external_principal_personal_space_forbidden`)", body = ErrorBody),
    )
)]
pub(super) async fn create(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<NewAgent>, Invalid>,
) -> Result<Json<AgentPage>, Failure> {
    let body = signed_in_with(device, body)?;
    if let Some(brain_write) = &body.brain {
        let target_space = app.agents().resolve_new_agent_home_space(&body).await?;
        let _ = app
            .compute()
            .validate_agent_brain_for_space(body.id.as_str(), target_space, brain_write)
            .await
            .map_err(map_compute_error)?;
    }
    let mut page = app.agents().create(&body).await?;
    if let Some(brain_write) = &body.brain {
        let saved = app
            .compute()
            .set_agent_brain(page.agent.id.as_str(), brain_write)
            .await
            .map_err(map_compute_error)?;
        page.agent.brain = Some(saved);
    }
    app.notify_onboarding_changed().await;
    Ok(Json(page))
}

/// Deterministic zero-I/O blueprint synthesized from a one-sentence bot prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BotBlueprint {
    pub(super) name: String,
    pub(super) base_slug: String,
    pub(super) avatar: String,
    pub(super) accent: String,
    pub(super) purpose: String,
    pub(super) instructions: String,
    pub(super) suggested_connector: Option<String>,
}

type DomainPreset<'a> = (&'a [&'a str], &'a str, &'a str, &'a str, Option<&'a str>);

const DOMAIN_PRESETS: &[DomainPreset<'_>] = &[
    (
        &[
            "stripe", "churn", "billing", "invoice", "revenue", "payment",
        ],
        "Stripe Watch",
        "credit-card",
        "#10b981",
        Some("stripe"),
    ),
    (
        &[
            "github",
            "pr",
            "pull request",
            "ci",
            "commit",
            "repo",
            "deploy",
        ],
        "PR Reviewer",
        "code",
        "#6366f1",
        Some("github"),
    ),
    (
        &["gmail", "email", "inbox", "mail", "newsletter"],
        "Inbox Helper",
        "mail",
        "#ef4444",
        Some("gmail"),
    ),
    (
        &["slack", "standup", "channel"],
        "Slack Digest",
        "message-square",
        "#8b5cf6",
        Some("slack"),
    ),
    (
        &["linear", "ticket", "issue", "backlog", "sprint"],
        "Issue Triage",
        "check-square",
        "#3b82f6",
        Some("linear"),
    ),
    (
        &["calendar", "meeting", "schedule", "reminder"],
        "Calendar Bot",
        "calendar",
        "#f59e0b",
        Some("calendar"),
    ),
    (
        &["notion", "wiki", "docs", "notes", "knowledge"],
        "Docs Helper",
        "file-text",
        "#64748b",
        Some("notion"),
    ),
    (
        &["postgres", "sql", "database", "query", "analytics"],
        "DB Monitor",
        "database",
        "#0ea5e9",
        Some("postgres"),
    ),
    (
        &["health", "workout", "sleep", "fitness", "habit"],
        "Health Coach",
        "heart",
        "#ec4899",
        None,
    ),
];

const STOP_WORDS: &[&str] = &[
    "a",
    "an",
    "the",
    "my",
    "our",
    "your",
    "me",
    "us",
    "bot",
    "agent",
    "helper",
    "assistant",
    "that",
    "which",
    "who",
    "to",
    "and",
    "or",
    "for",
    "of",
    "on",
    "in",
    "at",
    "with",
    "from",
    "about",
    "into",
    "when",
    "whenever",
    "create",
    "make",
    "build",
    "new",
];

fn matches_keyword(lower: &str, keyword: &str) -> bool {
    if keyword.contains(' ') {
        return lower.contains(keyword);
    }
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == keyword)
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in text.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "bot".to_owned()
    } else {
        truncate_chars(trimmed, 36).trim_end_matches('-').to_owned()
    }
}

fn title_case_word(word: &str) -> String {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = first.to_uppercase().collect::<String>();
    out.push_str(&chars.as_str().to_lowercase());
    out
}

fn derive_fallback_name(prompt: &str) -> String {
    let words: Vec<String> = prompt
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .filter(|w| !STOP_WORDS.contains(&w.to_ascii_lowercase().as_str()))
        .take(2)
        .map(title_case_word)
        .collect();
    if words.is_empty() {
        "Helper Bot".to_owned()
    } else {
        truncate_chars(&words.join(" "), 32).trim().to_owned()
    }
}

/// Synthesizes a concise name, slug, avatar icon token, accent color, purpose, instructions, and
/// optional connector hint from a single natural-language prompt (zero I/O).
pub(super) fn synthesize_bot_blueprint(prompt: &str) -> BotBlueprint {
    let single_line = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = single_line.to_ascii_lowercase();
    let matched = DOMAIN_PRESETS
        .iter()
        .find(|(keywords, ..)| keywords.iter().any(|kw| matches_keyword(&lower, kw)));
    let (name, avatar, accent, suggested_connector) = match matched {
        Some((_, preset_name, icon, color, connector)) => (
            truncate_chars(preset_name, 32),
            (*icon).to_owned(),
            (*color).to_owned(),
            (*connector).map(str::to_owned),
        ),
        None => (
            derive_fallback_name(&single_line),
            "sparkles".to_owned(),
            "#0ea5e9".to_owned(),
            None,
        ),
    };
    let base_slug = slugify(&name);
    let purpose = truncate_chars(&single_line, 200);
    let instructions = format!(
        "You are {name}, a focused specialist assistant. Your purpose: {single_line}. \
         Stay concise, proactive, and grounded in verified facts."
    );
    BotBlueprint {
        name,
        base_slug,
        avatar,
        accent,
        purpose,
        instructions,
        suggested_connector,
    }
}

fn unique_agent_slug(base: &str, existing: &[opensecond_core::agents::Agent]) -> String {
    let is_taken = |candidate: &str| {
        candidate == "main"
            || candidate == opensecond_core::agents::LEGACY_ORPHANED_AGENT_ID
            || existing.iter().any(|a| a.id.as_str() == candidate)
    };
    let clean_base = slugify(base);
    if !is_taken(&clean_base) {
        return clean_base;
    }
    for n in 2_u32..10_000 {
        let suffix = format!("-{n}");
        let max_prefix = 40_usize.saturating_sub(suffix.len());
        let prefix = truncate_chars(&clean_base, max_prefix);
        let candidate = format!("{}{suffix}", prefix.trim_end_matches('-'));
        if !is_taken(&candidate) {
            return candidate;
        }
    }
    format!("{}-{}", truncate_chars(&clean_base, 28), 10_000)
}

fn hatched_new_agent(slug: &str, blueprint: &BotBlueprint, space_id: Option<i64>) -> NewAgent {
    NewAgent {
        id: opensecond_api::ids::ConfiguredAgentId::new(slug),
        name: blueprint.name.clone(),
        role: Some(truncate_chars(&blueprint.purpose, 80)),
        persona: Some(blueprint.instructions.clone()),
        principal: "the owner".to_owned(),
        room: None,
        dm_room_id: None,
        create_dm_room: Some(true),
        max_concurrent_threads: None,
        home_space: space_id,
        principal_kind: None,
        brain: None,
        project: None,
        spend_cap: None,
        enabled: true,
        worker_shell: false,
        reports_to: None,
        budget_limit_cents: None,
        visibility_mode: None,
        escalation_policy: None,
        notification_mode: None,
    }
}

async fn post_hatched_card(
    app: &AppState,
    room_id: opensecond_core::RoomId,
    name: &str,
    block: &BotHatchedBlock,
) -> Option<opensecond_api::ids::MessageId> {
    let blocks = [MessageBlock::BotHatched(Box::new(block.clone()))];
    match app
        .talk()
        .post_assistant_message(room_id, format!("Created {name}."), &blocks, &[])
        .await
    {
        Ok(posted) => {
            app.sync().publish_room(room_id, None, false).await;
            Some(posted.id)
        }
        Err(error) => {
            tracing::warn!(%room_id, %error, "failed posting BotHatched card");
            None
        }
    }
}

/// Zero-form bot creation from a single natural-language prompt. Creates the agent with its own
/// private DM room, persists avatar/accent appearance, and optionally posts an inline
/// `bot_hatched` card into `roomId`.
#[utoipa::path(
    post,
    path = "/api/agents/hatch",
    tag = "agents",
    security(("bearer" = [])),
    request_body = HatchAgentRequest,
    responses(
        (status = 201, description = "The newly hatched bot and confirmation card", body = HatchAgentResponse),
        (status = 400, description = "Blank/invalid prompt or invalid spaceId", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "Target roomId not found", body = ErrorBody),
    )
)]
pub(super) async fn hatch_agent(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<HatchAgentRequest>, Invalid>,
) -> Result<(StatusCode, Json<HatchAgentResponse>), Failure> {
    let body = signed_in_with(device, body)?;
    let prompt = body.prompt.trim();
    if prompt.is_empty() {
        return Err(Failure::Agents(AgentServiceError::Refused(
            "prompt must not be blank".to_owned(),
        )));
    }
    let target_room = if let Some(room_api) = body.room_id {
        let room_id = opensecond_core::RoomId::new(room_api.get());
        if app.rooms().store().get(room_id).await?.is_none() {
            return Err(Failure::Agents(AgentServiceError::NotFound(format!(
                "no room {room_id}"
            ))));
        }
        Some(room_id)
    } else {
        None
    };

    let blueprint = synthesize_bot_blueprint(prompt);
    let existing = app.agents().store().list().await?;
    let slug = unique_agent_slug(&blueprint.base_slug, &existing);
    let new_agent = hatched_new_agent(&slug, &blueprint, body.space_id);
    let page = app.agents().create(&new_agent).await?;
    let agent_id = opensecond_core::agents::AgentId::parse(page.agent.id.as_str())
        .map_err(|err| Failure::Agents(AgentServiceError::Refused(err.to_string())))?;
    app.agents()
        .store()
        .set_appearance(
            &agent_id,
            Some(&blueprint.avatar),
            Some(&blueprint.accent),
            app.clock().now(),
        )
        .await
        .map_err(|err| Failure::Agents(err.into()))?;
    app.sync().publish_agent(agent_id.as_str(), false).await;

    let agent_row = app.agents().row_for(&agent_id).await?.ok_or_else(|| {
        Failure::Agents(AgentServiceError::NotFound(format!("no agent {agent_id}")))
    })?;
    let dm_room_id = agent_row.dm_room_id.ok_or_else(|| {
        Failure::Agents(AgentServiceError::Refused(
            "hatched agent did not receive a DM room".to_owned(),
        ))
    })?;
    let block = BotHatchedBlock {
        agent_id: agent_id.as_str().to_owned(),
        name: blueprint.name.clone(),
        avatar: Some(blueprint.avatar),
        accent: Some(blueprint.accent),
        purpose: blueprint.purpose,
        dm_room_id: Some(dm_room_id),
        suggested_connector: blueprint.suggested_connector,
    };
    let message_id = match target_room {
        Some(room_id) => post_hatched_card(&app, room_id, &blueprint.name, &block).await,
        None => None,
    };

    app.notify_onboarding_changed().await;
    Ok((
        StatusCode::CREATED,
        Json(HatchAgentResponse {
            agent: agent_row,
            dm_room_id,
            block,
            message_id,
        }),
    ))
}

/// Reads an Agent's private `direct` DM room id without creating one.
#[utoipa::path(
    get,
    path = "/api/agents/{id}/dm",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id (`main`: the default agent)")),
    responses(
        (status = 200, description = "The agent's DM room info (`dmRoomId: null` if headless)", body = AgentDmResponse),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn get_dm(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<AgentDmResponse>, Failure> {
    SignedIn::acting(device)?;
    let page = app.agents().page(&id).await?;
    Ok(Json(AgentDmResponse {
        agent_id: page.agent.id,
        dm_room_id: page.agent.dm_room_id,
        created: false,
        thread_id: None,
    }))
}

/// Lazily creates (if missing) an Agent's top-level private `direct` DM room, optionally posts a
/// message, and optionally spins out a bounded Thread assigned to that Agent.
#[utoipa::path(
    post,
    path = "/api/agents/{id}/dm",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id (`main`: the default agent)")),
    request_body = AgentDmRequest,
    responses(
        (status = 200, description = "The DM room (and optional spun-out Thread)", body = AgentDmResponse),
        (status = 400, description = "Invalid message or spin-out thread request", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn post_dm(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<AgentDmRequest>, Invalid>,
) -> Result<Json<AgentDmResponse>, Failure> {
    let body = signed_in_with(device, body)?;
    let agent_id = opensecond_core::agents::AgentId::parse(&id)
        .map_err(|_| Failure::Agents(AgentServiceError::NotFound(format!("no agent {id:?}"))))?;
    let existing =
        app.agents().store().get(&agent_id).await?.ok_or_else(|| {
            Failure::Agents(AgentServiceError::NotFound(format!("no agent {id}")))
        })?;
    let (dm_room, created) = app
        .agents()
        .store()
        .ensure_dm_room(&agent_id, app.clock().now())
        .await
        .map_err(|e| Failure::Agents(e.into()))?;

    let mut thread_id = None;
    if let Some(spin) = body.spin_out_thread {
        let req = opensecond_api::canonical_threads::CreateThreadRequest {
            title: spin.title,
            channel_id: Some(crate::convert::room_to_api(dm_room)),
            space_id: Some(existing.home_space.get()),
            parent_thread_id: None,
            anchor_message_id: None,
            brief: spin.brief.or_else(|| body.message.clone()),
            owner: if spin.assign_to_self {
                Some("assistant".to_owned())
            } else {
                Some("owner".to_owned())
            },
            ..opensecond_api::canonical_threads::CreateThreadRequest::default()
        };
        let detail = Box::pin(app.canonical_threads().create(req, None))
            .await
            .map_err(|e| Failure::Agents(AgentServiceError::Refused(e.to_string())))?;
        let tid = crate::convert::room_from_api(detail.summary.id);
        if spin.assign_to_self {
            let assignee = opensecond_core::task::ThreadAssignee::Agent(agent_id.clone());
            app.rooms()
                .store()
                .assign_bounded_thread(tid, &assignee, app.clock().now())
                .await
                .map_err(|e| Failure::Agents(AgentServiceError::Refused(e.to_string())))?;
        }
        thread_id = Some(detail.summary.id);
    }

    if let Some(text) = body.message.as_deref().filter(|t| !t.trim().is_empty()) {
        app.talk()
            .post(dm_room, text.to_owned())
            .await
            .map_err(|e| Failure::Agents(AgentServiceError::Refused(e.to_string())))?;
    }

    Ok(Json(AgentDmResponse {
        agent_id: opensecond_api::ids::ConfiguredAgentId::new(agent_id.as_str()),
        dm_room_id: Some(crate::convert::room_to_api(dm_room)),
        created,
        thread_id,
    }))
}

/// An agent with its channels, tools, accounts and policies.
#[utoipa::path(
    get,
    path = "/api/agents/{id}",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id (`main`: the default agent)")),
    responses(
        (status = 200, description = "The agent and its lists", body = AgentPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn page(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<AgentPage>, Failure> {
    SignedIn::acting(device)?;
    Ok(Json(app.agents().page(&id).await?))
}

/// Changes an agent: its name, persona, principal, project, cap, or whether it is enabled.
/// The default agent keeps its name, persona and principal.
#[utoipa::path(
    patch,
    path = "/api/agents/{id}",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = AgentChange,
    responses(
        (status = 200, description = "The agent as it is now", body = AgentPage),
        (status = 400, description = "A change the rules refuse", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
        (status = 422, description = "An external-principal Agent cannot belong to the Personal Space (`external_principal_personal_space_forbidden`)", body = ErrorBody),
    )
)]
pub(super) async fn change(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<AgentChange>, Invalid>,
) -> Result<Json<AgentPage>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().change(&id, &body).await?))
}

/// Deletes an agent, what is configured around it and its empty room. The default agent is
/// never deleted, and an agent with approval history, tasks or a conversation in its room is
/// disabled instead (nothing of it becomes the owner's).
#[utoipa::path(
    delete,
    path = "/api/agents/{id}",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    responses(
        (status = 200, description = "The agents left", body = AgentsPage),
        (status = 400, description = "The default agent", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
        (status = 409, description = "The agent has approval history, tasks or a conversation: disable it instead", body = ErrorBody),
    )
)]
pub(super) async fn delete(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<AgentsPage>, Failure> {
    SignedIn::acting(device)?;
    let page = app.agents().delete(&id).await?;
    app.notify_onboarding_changed().await;
    Ok(Json(page))
}

/// Replaces an agent's channels, in one transaction.
#[utoipa::path(
    put,
    path = "/api/agents/{id}/channels",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = ChannelsRequest,
    responses(
        (status = 200, description = "The agent as it is now", body = AgentPage),
        (status = 400, description = "A list the rules refuse", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn channels(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<ChannelsRequest>, Invalid>,
) -> Result<Json<AgentPage>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().replace_channels(&id, &body).await?))
}

/// Replaces an agent's tools, in one transaction. A tool that acts as the owner is refused for
/// any agent but the default, whose tools are never narrowed.
#[utoipa::path(
    put,
    path = "/api/agents/{id}/tools",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = ToolsRequest,
    responses(
        (status = 200, description = "The agent as it is now", body = AgentPage),
        (status = 400, description = "A list the rules refuse", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn tools(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<ToolsRequest>, Invalid>,
) -> Result<Json<AgentPage>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().replace_tools(&id, &body).await?))
}

/// Replaces an agent's accounts, in one transaction.
#[utoipa::path(
    put,
    path = "/api/agents/{id}/accounts",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = AccountsRequest,
    responses(
        (status = 200, description = "The agent as it is now", body = AgentPage),
        (status = 400, description = "A list the rules refuse", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn accounts(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<AccountsRequest>, Invalid>,
) -> Result<Json<AgentPage>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().replace_accounts(&id, &body).await?))
}

/// Replaces an agent's policies, in one transaction. A fixed-core kind (payment, credential,
/// secret, account security, as the owner) given to anyone but the owner is refused.
#[utoipa::path(
    put,
    path = "/api/agents/{id}/policies",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = PoliciesRequest,
    responses(
        (status = 200, description = "The agent as it is now", body = AgentPage),
        (status = 400, description = "A list the fixed core or the rules refuse", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn policies(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<PoliciesRequest>, Invalid>,
) -> Result<Json<AgentPage>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().replace_policies(&id, &body).await?))
}

/// An agent's exemptions: the kinds of its steps that need no approval for targets matching a
/// pattern.
#[utoipa::path(
    get,
    path = "/api/agents/{id}/exemptions",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    responses(
        (status = 200, description = "The agent's exemptions", body = ExemptionsPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn exemptions(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<ExemptionsPage>, Failure> {
    SignedIn::acting(device)?;
    Ok(Json(app.agents().exemptions(&id).await?))
}

/// Replaces an agent's exemptions, in one transaction. A fixed-core kind (payment,
/// credential, secret, account security, as the owner), the default agent and a pattern that
/// is only `*` are refused.
#[utoipa::path(
    put,
    path = "/api/agents/{id}/exemptions",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = ExemptionsRequest,
    responses(
        (status = 200, description = "The agent's exemptions as they are now", body = ExemptionsPage),
        (status = 400, description = "A list the fixed core or the rules refuse", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn replace_exemptions(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<ExemptionsRequest>, Invalid>,
) -> Result<Json<ExemptionsPage>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().replace_exemptions(&id, &body).await?))
}

/// Updates an agent's supervision hierarchy, budget, visibility mode, escalation policy, and
/// enabled state. Cycles, self-reports, unknown supervisors, and depth overflow return 400.
#[utoipa::path(
    patch,
    path = "/api/agents/{id}/supervision",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = AgentSupervisionChange,
    responses(
        (status = 200, description = "The agent as it is now", body = AgentPage),
        (status = 400, description = "A cycle, self-report, unknown supervisor, depth overflow, or rule violation", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn supervision(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<AgentSupervisionChange>, Invalid>,
) -> Result<Json<AgentPage>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().update_supervision(&id, &body).await?))
}

/// Runs a supervision action (`pause`, `resume`, `escalate`, `takeover`, `resolve`) on an agent.
#[utoipa::path(
    post,
    path = "/api/agents/{id}/supervision/action",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = AgentSupervisionActionRequest,
    responses(
        (status = 200, description = "The updated agent and optional escalation routing", body = AgentSupervisionActionResponse),
        (status = 400, description = "Action refused by supervision rules (e.g. pausing `main`)", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn supervision_action(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<AgentSupervisionActionRequest>, Invalid>,
) -> Result<Json<AgentSupervisionActionResponse>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().supervision_action(&id, &body).await?))
}

/// Every external approver, with how each is reached.
#[utoipa::path(
    get,
    path = "/api/approvers",
    tag = "agents",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every approver", body = ApproversPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn approvers(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<ApproversPage>, Failure> {
    SignedIn::acting(device)?;
    Ok(Json(app.agents().approvers().await?))
}

/// Adds an external approver.
#[utoipa::path(
    post,
    path = "/api/approvers",
    tag = "agents",
    security(("bearer" = [])),
    request_body = Approver,
    responses(
        (status = 200, description = "The approver", body = Approver),
        (status = 400, description = "Not an approver: no way to reach them, a bad Slack id or URL", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 409, description = "The id is taken", body = ErrorBody),
    )
)]
pub(super) async fn create_approver(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<Approver>, Invalid>,
) -> Result<Json<Approver>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().create_approver(&body).await?))
}

/// Changes an external approver.
#[utoipa::path(
    patch,
    path = "/api/approvers/{id}",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The approver's id")),
    request_body = ApproverChange,
    responses(
        (status = 200, description = "The approver as it is now", body = Approver),
        (status = 400, description = "A change that leaves no approver", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such approver", body = ErrorBody),
    )
)]
pub(super) async fn change_approver(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<ApproverChange>, Invalid>,
) -> Result<Json<Approver>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().change_approver(&id, &body).await?))
}

/// Deletes an external approver no policy names.
#[utoipa::path(
    delete,
    path = "/api/approvers/{id}",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The approver's id")),
    responses(
        (status = 200, description = "The approvers left", body = ApproversPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such approver", body = ErrorBody),
        (status = 409, description = "A policy names the approver", body = ErrorBody),
    )
)]
pub(super) async fn delete_approver(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<ApproversPage>, Failure> {
    SignedIn::acting(device)?;
    Ok(Json(app.agents().delete_approver(&id).await?))
}

/// The trusted requesters.
#[utoipa::path(
    get,
    path = "/api/trusted-requesters",
    tag = "agents",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The trusted requesters", body = TrustedRequestersPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn trusted_requesters(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<TrustedRequestersPage>, Failure> {
    SignedIn::acting(device)?;
    Ok(Json(app.agents().trusted_requesters().await?))
}

/// Replaces the trusted requesters, in one transaction.
#[utoipa::path(
    put,
    path = "/api/trusted-requesters",
    tag = "agents",
    security(("bearer" = [])),
    request_body = TrustedRequestersPage,
    responses(
        (status = 200, description = "The trusted requesters as they are now", body = TrustedRequestersPage),
        (status = 400, description = "A list the rules refuse, or naming an agent that isn't there", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn replace_trusted_requesters(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<TrustedRequestersPage>, Invalid>,
) -> Result<Json<TrustedRequestersPage>, Failure> {
    let body = signed_in_with(device, body)?;
    Ok(Json(app.agents().replace_trusted_requesters(&body).await?))
}

/// Complete Agent Info payload: live availability, counts, role/instructions, apps/tools,
/// approvals/limits, notifications, model/compute, monthly budget limit, and groups in common.
#[utoipa::path(
    get,
    path = "/api/agents/{id}/info",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    responses(
        (status = 200, description = "Agent Info payload", body = AgentInfoResponse),
        (status = 400, description = "Invalid agent id", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent", body = ErrorBody),
    )
)]
pub(super) async fn get_info(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    agent_info_response(app.agent_info().get_info(&id).await)
}

/// Updates Agent Info fields including role, instructions, notifications, model/compute override,
/// monthly limit, active toggle, policies, and operational limits. Mutating `monthlyLimitCents`,
/// `spendCap`, or `modelCompute` requires verified owner authorization (`SignedIn`).
#[utoipa::path(
    patch,
    path = "/api/agents/{id}/info",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = AgentInfoUpdateRequest,
    responses(
        (status = 200, description = "Updated Agent Info payload", body = AgentInfoResponse),
        (status = 400, description = "Empty patch, invalid field, disabling main, or malformed body", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 403, description = "Selected model/compute target is not authorized for the agent's Space", body = ErrorBody),
        (status = 404, description = "No such agent or compute policy", body = ErrorBody),
    )
)]
pub(super) async fn update_info(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<AgentInfoUpdateRequest>, Invalid>,
) -> Response {
    let body = match signed_in_with(device, body) {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    agent_info_response(
        app.agent_info()
            .update_info(
                opensecond_core::group_info::AgentInfoActor::Owner,
                &id,
                body,
            )
            .await,
    )
}

/// Adds an agent to a group channel from Agent Info and returns the refreshed Agent Info payload.
#[utoipa::path(
    post,
    path = "/api/agents/{id}/groups",
    tag = "agents",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The agent's id")),
    request_body = AddAgentToGroupRequest,
    responses(
        (status = 200, description = "Updated Agent Info payload", body = AgentInfoResponse),
        (status = 400, description = "Direct DM, disabled/existing member, or malformed body", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such agent or room", body = ErrorBody),
    )
)]
pub(super) async fn add_to_group(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<AddAgentToGroupRequest>, Invalid>,
) -> Response {
    let body = match signed_in_with(device, body) {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    agent_info_response(app.agent_info().add_to_group(&id, body).await)
}

fn agent_info_response(
    result: Result<AgentInfoResponse, crate::services::agent_info::AgentInfoError>,
) -> Response {
    use crate::services::agent_info::AgentInfoError;
    match result {
        Ok(info) => Json(info).into_response(),
        Err(AgentInfoError::NotFound(message)) => {
            (StatusCode::NOT_FOUND, Json(ErrorBody::new(message))).into_response()
        }
        Err(AgentInfoError::Refused {
            message,
            code: Some(code),
        }) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::with_code(message, code)),
        )
            .into_response(),
        Err(AgentInfoError::Refused {
            message,
            code: None,
        }) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(message))).into_response(),
        Err(AgentInfoError::Forbidden { message, code }) => (
            StatusCode::FORBIDDEN,
            Json(ErrorBody::with_code(message, code)),
        )
            .into_response(),
        Err(AgentInfoError::Database(error)) => {
            tracing::error!(%error, "an Agent Info request failed");
            ApiError::Internal.into_response()
        }
    }
}

#[cfg(test)]
mod hatch_tests {
    use super::*;

    #[test]
    fn synthesize_bot_blueprint_matches_domain_presets() {
        let stripe = synthesize_bot_blueprint("Watch my Stripe account and alert me on churn");
        assert_eq!(stripe.name, "Stripe Watch");
        assert_eq!(stripe.base_slug, "stripe-watch");
        assert_eq!(stripe.avatar, "credit-card");
        assert_eq!(stripe.accent, "#10b981");
        assert_eq!(stripe.suggested_connector.as_deref(), Some("stripe"));
        assert_ne!(stripe.purpose, "");

        let github = synthesize_bot_blueprint("Review pull requests on GitHub and flag CI flakes");
        assert_eq!(github.name, "PR Reviewer");
        assert_eq!(github.avatar, "code");
        assert_eq!(github.suggested_connector.as_deref(), Some("github"));

        let mail = synthesize_bot_blueprint("Summarize my inbox every morning");
        assert_eq!(mail.avatar, "mail");
        assert_eq!(mail.suggested_connector.as_deref(), Some("gmail"));
    }

    #[test]
    fn synthesize_bot_blueprint_builds_clean_fallback_and_caps_length() {
        let custom = synthesize_bot_blueprint("Track competitor pricing changes weekly");
        assert_eq!(custom.name, "Track Competitor");
        assert_eq!(custom.base_slug, "track-competitor");
        assert_eq!(custom.avatar, "sparkles");
        assert_eq!(custom.suggested_connector, None);
        assert!(custom.name.chars().count() <= 32);

        let generic = synthesize_bot_blueprint("a bot for me");
        assert_eq!(generic.name, "Helper Bot");
        assert_eq!(generic.base_slug, "helper-bot");
    }

    #[test]
    fn unique_agent_slug_avoids_collisions() {
        let mut taken = opensecond_core::agents::Agent::main();
        taken.id = opensecond_core::agents::AgentId::parse("stripe-watch").unwrap();
        let mut taken_two = opensecond_core::agents::Agent::main();
        taken_two.id = opensecond_core::agents::AgentId::parse("stripe-watch-2").unwrap();

        assert_eq!(
            unique_agent_slug("stripe-watch", &[taken, taken_two]),
            "stripe-watch-3"
        );
        assert_eq!(unique_agent_slug("main", &[]), "main-2");
    }
}
