//! Pure 9-step First Steps evaluator combining live workspace readiness with stored overrides.

use opensecond_api::onboarding::{
    HostingMode, OnboardingStage, OnboardingStateResponse, OnboardingStepId, OnboardingStepState,
    OnboardingStepStatus,
};
use opensecond_plugin_sdk::WorkspaceReadinessSnapshot;

use crate::store::{StepOverride, StoredOnboardingState};

/// Evaluates all 9 First Steps cleanly with zero side effects.
///
/// Live readiness always overrides any prior `skip` or `ack` override.
pub(crate) fn evaluate(
    snap: &WorkspaceReadinessSnapshot,
    stored: &StoredOnboardingState,
) -> OnboardingStateResponse {
    let steps: Vec<OnboardingStepState> = OnboardingStepId::ALL
        .into_iter()
        .map(|id| evaluate_step(id, snap, stored.step_overrides.get(&id).copied()))
        .collect();

    let done_count = count_steps(&steps, |step| step.status == OnboardingStepStatus::Done);
    let required_done_count = count_steps(&steps, |step| {
        !step.optional && step.status == OnboardingStepStatus::Done
    });
    let completed = steps
        .iter()
        .filter(|step| !step.optional)
        .all(|step| step.status != OnboardingStepStatus::Todo);
    let dismissed = stored.dismissed_at.is_some();
    let next_step_id = if dismissed {
        None
    } else {
        steps
            .iter()
            .find(|step| step.status == OnboardingStepStatus::Todo)
            .map(|step| step.id)
    };

    let connect_ai_done = is_step_done(&steps, OnboardingStepId::ConnectAi);
    let first_task_done = is_step_done(&steps, OnboardingStepId::FirstTask);
    let stage = if dismissed || completed || (connect_ai_done && first_task_done) {
        OnboardingStage::Active
    } else {
        OnboardingStage::New
    };

    OnboardingStateResponse {
        stage,
        done_count,
        total_count: OnboardingStepId::TOTAL_COUNT,
        required_done_count,
        required_total_count: OnboardingStepId::REQUIRED_COUNT,
        next_step_id,
        dismissed,
        completed,
        dismissed_at: stored.dismissed_at.clone(),
        completed_at: stored.completed_at.clone(),
        first_chat_seeded_at: stored.first_chat_seeded_at.clone(),
        how_tasks_work_shown_at: stored.how_tasks_work_shown_at.clone(),
        steps,
    }
}

fn count_steps(steps: &[OnboardingStepState], pred: impl Fn(&OnboardingStepState) -> bool) -> u32 {
    u32::try_from(steps.iter().filter(|step| pred(step)).count()).unwrap_or(u32::MAX)
}

fn is_step_done(steps: &[OnboardingStepState], id: OnboardingStepId) -> bool {
    steps
        .iter()
        .find(|step| step.id == id)
        .is_some_and(|step| step.status == OnboardingStepStatus::Done)
}

fn evaluate_step(
    id: OnboardingStepId,
    snap: &WorkspaceReadinessSnapshot,
    override_kind: Option<StepOverride>,
) -> OnboardingStepState {
    let (live_done, detail) = live_status(id, snap);
    let status = if live_done {
        OnboardingStepStatus::Done
    } else {
        match override_kind {
            Some(StepOverride::Ack) if id.can_ack() => OnboardingStepStatus::Done,
            Some(StepOverride::Skip) => OnboardingStepStatus::Skipped,
            Some(StepOverride::Ack) | None => OnboardingStepStatus::Todo,
        }
    };

    OnboardingStepState {
        id,
        title: id.title().to_owned(),
        summary: id.summary().to_owned(),
        optional: id.is_optional(),
        status,
        live_done,
        detail,
        can_ack: id.can_ack(),
    }
}

fn live_status(id: OnboardingStepId, snap: &WorkspaceReadinessSnapshot) -> (bool, String) {
    match id {
        OnboardingStepId::ConnectAi => (snap.ai.ready, ai_detail(snap)),
        OnboardingStepId::ConnectApps => (
            snap.non_ai_connections_count >= 1,
            count_detail(
                snap.non_ai_connections_count,
                "No non-AI apps or MCP servers connected yet.",
                "app or MCP server connected",
                "apps or MCP servers connected",
            ),
        ),
        OnboardingStepId::FirstTask => (
            snap.tasks_count >= 1,
            count_detail(
                snap.tasks_count,
                "No tasks created yet.",
                "task created",
                "tasks created",
            ),
        ),
        OnboardingStepId::MeetAgents => (
            snap.custom_agents_count >= 1,
            count_detail(
                snap.custom_agents_count,
                "Using the default Main assistant; add specialized agents anytime.",
                "custom agent configured",
                "custom agents configured",
            ),
        ),
        OnboardingStepId::Memory => {
            let total = snap.user_facts_count.saturating_add(snap.user_rules_count);
            let detail = if total == 0 {
                "No personal facts or standing rules saved yet.".to_owned()
            } else {
                format!(
                    "{} and {} saved.",
                    plural(snap.user_facts_count, "fact", "facts"),
                    plural(snap.user_rules_count, "rule", "rules"),
                )
            };
            (total >= 1, detail)
        }
        OnboardingStepId::HostingDevices => {
            let total_endpoints = snap
                .hosting
                .paired_devices_count
                .saturating_add(snap.hosting.paired_machines_count);
            let live_done = snap.hosting.current_mode != HostingMode::Local || total_endpoints >= 2;
            let detail = format!(
                "Mode: {}; role: {}; {}, {}.",
                hosting_label(snap.hosting.current_mode),
                snap.hosting.workspace_role,
                plural(snap.hosting.paired_devices_count, "device", "devices"),
                plural(snap.hosting.paired_machines_count, "machine", "machines"),
            );
            (live_done, detail)
        }
        OnboardingStepId::PhoneApp => {
            let detail = if snap.mobile_paired {
                "A phone client (iOS/Android) or push target is paired.".to_owned()
            } else {
                "No paired iOS or Android client detected yet.".to_owned()
            };
            (snap.mobile_paired, detail)
        }
        OnboardingStepId::Spaces => {
            let live_done = snap.spaces_count >= 2;
            let detail = if live_done {
                format!(
                    "{} configured.",
                    plural(snap.spaces_count, "Space", "Spaces")
                )
            } else {
                "Only the default Personal Space exists right now.".to_owned()
            };
            (live_done, detail)
        }
        OnboardingStepId::Goals => (
            snap.goals_count >= 1,
            count_detail(
                snap.goals_count,
                "No goals tracked on the Goals Compass yet.",
                "goal tracked",
                "goals tracked",
            ),
        ),
    }
}

fn ai_detail(snap: &WorkspaceReadinessSnapshot) -> String {
    if !snap.ai.detail.trim().is_empty() {
        return snap.ai.detail.clone();
    }
    if snap.ai.ready {
        match (&snap.ai.provider, &snap.ai.model) {
            (Some(provider), Some(model)) => format!("Configured {provider} ({model})."),
            (Some(provider), None) => format!("Configured {provider}."),
            _ => "AI provider configured.".to_owned(),
        }
    } else {
        "No active AI provider, account, or subscription configured yet.".to_owned()
    }
}

fn hosting_label(mode: HostingMode) -> &'static str {
    match mode {
        HostingMode::Local => "local",
        HostingMode::SelfHosted => "self_hosted",
        HostingMode::Hosted => "hosted",
    }
}

fn count_detail(count: u32, zero_msg: &str, singular: &str, plural_word: &str) -> String {
    if count == 0 {
        zero_msg.to_owned()
    } else {
        format!(
            "{} {plural_word_or_singular}.",
            count,
            plural_word_or_singular = if count == 1 { singular } else { plural_word }
        )
    }
}

fn plural(count: u32, singular: &str, plural_word: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural_word}")
    }
}
