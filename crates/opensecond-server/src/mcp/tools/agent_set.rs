//! Identity and ownership helpers for configured agent MCP tools.
//!
//! Each core agent tool registers itself directly with `ToolRegistry` via
//! `CoreToolScope::{AgentBase, AgentOptInRoom, AgentOptInTask, AgentTask}`. The agent is always
//! the one whose room's token called: never an argument.

use opensecond_core::agents::Agent;
use opensecond_core::task::TaskId;

use super::{ToolContext, ToolError};

/// Resolves the calling Agent strictly from `ctx.identity` (never inferred from `ctx.room`).
/// `ctx.identity` is `None` only on legacy direct-human runner compatibility calls, which map to
/// `Agent::main()`.
pub(crate) async fn calling_agent(ctx: &ToolContext) -> Result<Agent, ToolError> {
    let Some(identity) = ctx.identity.as_ref() else {
        return Ok(Agent::main());
    };
    if identity.actor_agent_id.is_main() {
        return Ok(Agent::main());
    }
    ctx.app
        .agents()
        .store()
        .get(&identity.actor_agent_id)
        .await
        .map_err(ToolError::failed)?
        .ok_or_else(|| ToolError::refused(format!("agent '{}' not found", identity.actor_agent_id)))
}

/// Fails unless task `id` is assigned to `agent` via `thread_work.assignee_agent_id`
/// (human/main tasks belong to `AgentId::MAIN`).
pub(crate) async fn own_task(
    ctx: &ToolContext,
    agent: &Agent,
    id: TaskId,
) -> Result<(), ToolError> {
    let owner = match ctx
        .app
        .tasks()
        .store()
        .assignee_of_task(id)
        .await
        .map_err(ToolError::failed)?
    {
        Some((_, opensecond_core::task::ThreadAssignee::Agent(a))) => a,
        Some((_, opensecond_core::task::ThreadAssignee::Human)) | None => {
            opensecond_core::agents::AgentId::MAIN
        }
    };
    if owner == agent.id {
        Ok(())
    } else {
        Err(ToolError::refused(format!(
            "{} isn't one of your tasks.",
            id.key()
        )))
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::RoomId;
    use opensecond_core::agents::{AgentId, AgentTool, acts_as_owner};

    use super::*;
    use crate::mcp::tools::{AnyTool, ToolSet};
    use crate::plugins::ToolRegistry;

    const EXPECTED_BASE: [&str; 19] = [
        "approval_request",
        "approval_status",
        "approval_withdraw",
        "approval_use",
        "agent_reply",
        "agent_thread",
        "facts",
        "fact_set",
        "fact_drop",
        "agent_dm",
        "agent_send",
        "room_send",
        "thread_ask",
        "thread_assign",
        "thread_link_pr",
        "thread_add_check",
        "thread_link_relation",
        "thread_assign_helper",
        "thread_delegate",
    ];

    const EXPECTED_OPT_IN_ROOM: [&str; 8] = [
        "wake_me_at",
        "list_checkins",
        "cancel_checkin",
        "watch",
        "watch_note",
        "list_watches",
        "stop_watch",
        "send_file",
    ];

    const EXPECTED_OPT_IN_TASK: [&str; 5] = [
        "tasks",
        "task_create",
        "task_send",
        "task_stop",
        "task_cancel",
    ];

    fn agent() -> Agent {
        Agent {
            id: AgentId::parse("client-a").unwrap(),
            name: "Example helper".to_owned(),
            principal: "Example Ltd".to_owned(),
            dm_room_id: Some(RoomId::new(5)),
            ..Agent::main()
        }
    }

    fn server(name: &str) -> AgentTool {
        AgentTool::Server {
            name: name.to_owned(),
        }
    }

    fn sorted_names(set: &ToolSet) -> Vec<&str> {
        let mut out: Vec<&str> = set.iter().map(AnyTool::name).collect();
        out.sort_unstable();
        out
    }

    fn sorted(items: &[&'static str]) -> Vec<&'static str> {
        let mut out = items.to_vec();
        out.sort_unstable();
        out
    }

    #[test]
    fn an_agent_gets_its_own_tools_and_only_what_acts_for_it() {
        let registry = ToolRegistry::new();
        let set = registry.agent_tools(
            &agent(),
            &[
                server("tasks"),
                server("wake_me_at"),
                server("slack_send"),
                server("messages_read"),
                server("recall"),
                server("room_send"),
                AgentTool::Mcp {
                    name: "example-admin".to_owned(),
                    config: "/srv/a.json".to_owned(),
                },
            ],
        );
        let mut want = EXPECTED_BASE.to_vec();
        want.extend(["tasks", "wake_me_at"]);
        want.sort_unstable();
        assert_eq!(sorted_names(&set), want);
    }

    #[test]
    fn with_nothing_listed_an_agent_has_its_own_tools() {
        let registry = ToolRegistry::new();
        assert_eq!(
            sorted_names(&registry.agent_tools(&agent(), &[])),
            sorted(&EXPECTED_BASE)
        );
    }

    #[test]
    fn every_listable_tool_is_served_and_acts_for_no_owner() {
        let registry = ToolRegistry::new();
        let listed: Vec<AgentTool> = EXPECTED_OPT_IN_ROOM
            .iter()
            .chain(EXPECTED_OPT_IN_TASK.iter())
            .map(|name| server(name))
            .collect();
        let set = registry.agent_tools(&agent(), &listed);
        for name in EXPECTED_OPT_IN_ROOM
            .iter()
            .chain(EXPECTED_OPT_IN_TASK.iter())
        {
            assert!(set.get(name).is_some(), "{name}");
            assert!(!acts_as_owner(name), "{name}");
        }
    }

    #[test]
    fn an_agent_s_task_session_reads_none_of_the_owner_s_things() {
        let set = ToolRegistry::new().agent_task_tools();
        assert_eq!(
            sorted_names(&set),
            sorted(&[
                "thread_read",
                "thread_reply",
                "thread_ask",
                "thread_update",
                "plan_set",
                "plan_step",
                "plan_read",
                "approval_request",
                "approval_status",
                "approval_withdraw",
                "approval_use",
                "facts",
            ])
        );
        for name in [
            "messages_read",
            "calendar",
            "health",
            "threads",
            "plan",
            "recall",
            "room_send",
            "browser_open",
            "browser_click",
            "browser_handoff",
            "chrome_pair",
            "mac_apps",
            "mac_screen",
        ] {
            assert!(set.get(name).is_none(), "{name}");
        }
        assert!(
            set.get("fact_set").is_none(),
            "a task session reads the agent's memory only"
        );
    }
}
