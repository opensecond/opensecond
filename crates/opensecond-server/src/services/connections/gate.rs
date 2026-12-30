//! The one dispatch gate (ADR 0046 Section 3): every MCP tool call that touches a connection
//! goes through [`super::ConnectionService::admit`], in this order and no other:
//!
//! 1. **Lifecycle.** Paused: refused (`connection_paused`). Sign-in expired: refused
//!    (`connection_auth_expired`).
//! 2. **Space.** `opensecond-rebac`: the calling Scope's Space must be one the connection is
//!    usable from.
//! 3. **Policy.** `opensecond-capability`'s `ReferenceMonitor` over the connection's scoped rules:
//!    `Allow` runs, `Elevate` asks (the tools that ask the owner themselves go on to their own
//!    OK; the others are refused until the owner allows the group), `Deny` (`never`) is final:
//!    no grant or approval can pass it.
//! 4. **Execute**, then
//! 5. **Ledger**: one append-only `action_ledger` row for every decision, refusals included.
//!
//! `bind` reads which connection, group and Space a tool call is, from the tool's name, its
//! arguments and its caller.

use opensecond_api::connections::GroupPolicy;
use opensecond_capability::{
    ActionGroup, Decision, DenyReason, EffectRequest, PolicyAction, PolicyScope, PolicyTable,
    PrincipalId, ResourceId, ScopedPolicy,
};
use opensecond_core::task::TaskId;
use opensecond_core::{RoomId, SpaceId};
use serde_json::Value;

use super::catalog::{GroupSpec, Policy, Source, resource_key};

/// One tool call, as the gate sees it.
#[derive(Clone, Debug)]
pub struct GateCall {
    /// The connection it touches.
    pub source: Source,
    /// Its action group's id.
    pub group: &'static str,
    /// The tool's name.
    pub tool: String,
    /// The calling Scope's Space.
    pub space: SpaceId,
    /// The calling Scope.
    pub scope: Option<RoomId>,
    /// The task it is for.
    pub task: Option<TaskId>,
    /// The Agent calling (`assistant`, `worker:T-12`).
    pub agent: String,
    /// The tool asks the owner itself before it acts (the sends): an `Ask` lets it go on to
    /// that OK instead of refusing.
    pub self_asks: bool,
    /// The call's arguments: only their digest is kept.
    pub payload: Value,
    /// The outside client that called through `/mcp/external`, with its limits.
    pub inbound: Option<super::inbound::InboundGate>,
}

/// What the policy step decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Runs.
    Allow,
    /// Needs the owner's OK.
    Ask,
    /// Never runs; the reason, for the log.
    Never(String),
}

/// The scoped rule for `source`'s `group` with `policy`.
///
/// # Errors
///
/// The library's, for a fixed-core group set to `allow` (or an id it refuses).
pub fn scoped_rule(
    source: &Source,
    group: &GroupSpec,
    policy: Policy,
) -> Result<ScopedPolicy, String> {
    if group.fixed_core && policy == Policy::Allow {
        return Err(format!(
            "{} is a fixed-core action: it can be asked for or never allowed, never allowed \
             without asking",
            group.label
        ));
    }
    let resource = ResourceId::new(resource_key(&source.id())).map_err(|e| e.to_string())?;
    let action_group = ActionGroup::new(group.id).map_err(|e| e.to_string())?;
    let scope = PolicyScope::resource(resource)
        .with_action_group(action_group)
        .with_effect(group.effect());
    let action = match policy {
        Policy::Allow => PolicyAction::ALLOW,
        Policy::Ask => PolicyAction::ASK_OWNER,
        Policy::Never => PolicyAction::Deny,
    };
    // The library checks it too: a fixed-core class is never loosened.
    let mut probe = PolicyTable::new();
    probe
        .set_scoped_rule(scope.clone(), action.clone())
        .map_err(|e| e.to_string())?;
    Ok(ScopedPolicy { scope, action })
}

/// The policy a stored rule says, if it is one the library takes (a tampered row is refused
/// when it is read, and the group falls back to `never`).
#[must_use]
pub fn stored_policy(rule: &str) -> Option<Policy> {
    let rule: ScopedPolicy = serde_json::from_str(rule).ok()?;
    let table = serde_json::from_value::<PolicyTable>(serde_json::json!({
        "rules": {},
        "owner_locked_principals": [],
        "scoped": [rule.clone()],
    }))
    .ok()?;
    drop(table);
    Some(match rule.action {
        PolicyAction::Deny => Policy::Never,
        PolicyAction::Require(opensecond_capability::Authority::Autonomous) => Policy::Allow,
        PolicyAction::Require(_) => Policy::Ask,
    })
}

/// Step 3: the `ReferenceMonitor`'s decision for `call` under the connection's rules (`rules`:
/// each group's serialized scoped rule, the groups without one at their default).
#[must_use]
pub fn evaluate(call: &GateCall, rules: &[(String, String)], now_secs: u64) -> Verdict {
    let Some(group) = call.source.group(call.group) else {
        return Verdict::Never(format!("{} has no {} group", call.source.id(), call.group));
    };
    let mut scoped = Vec::new();
    for spec in call.source.groups() {
        let stored = rules
            .iter()
            .find(|(id, _)| id == spec.id)
            .map(|(_, rule)| rule.as_str());
        let rule = match stored {
            Some(rule) => match serde_json::from_str::<ScopedPolicy>(rule) {
                Ok(rule) => rule,
                // Unreadable: the strictest.
                Err(_) => match scoped_rule(&call.source, spec, Policy::Never) {
                    Ok(rule) => rule,
                    Err(why) => return Verdict::Never(why),
                },
            },
            None => match scoped_rule(&call.source, spec, spec.default) {
                Ok(rule) => rule,
                Err(why) => return Verdict::Never(why),
            },
        };
        scoped.push(rule);
    }
    // Deserializing validates every rule: a tampered table (a fixed-core class loosened) is
    // refused whole, and the call with it.
    let table = match serde_json::from_value::<PolicyTable>(serde_json::json!({
        "rules": {},
        "owner_locked_principals": [],
        "scoped": scoped,
    })) {
        Ok(table) => table,
        Err(error) => {
            return Verdict::Never(format!("the connection's rules are invalid: {error}"));
        }
    };
    let monitor = match opensecond_capability::ReferenceMonitor::new(table) {
        Ok(monitor) => monitor,
        Err(error) => return Verdict::Never(error.to_string()),
    };
    let Ok(actor) = PrincipalId::new(principal(&call.agent)) else {
        return Verdict::Never(format!("{} is not an agent id", call.agent));
    };
    let (Ok(resource), Ok(action_group)) = (
        ResourceId::new(resource_key(&call.source.id())),
        ActionGroup::new(group.id),
    ) else {
        return Verdict::Never("the connection's id is not one the policy takes".to_owned());
    };
    let request = EffectRequest {
        actor,
        declared_class: group.effect(),
        target: resource_key(&call.source.id()),
        summary: group.label.to_owned(),
        text: None,
        scope_id: None,
        money: None,
        attachments: Vec::new(),
        resource: Some(resource),
        action_group: Some(action_group),
    };
    match monitor.evaluate(&request, now_secs) {
        Decision::Allow(_) => Verdict::Allow,
        Decision::Elevate(_) => Verdict::Ask,
        Decision::Deny(DenyReason::Never(denial)) => Verdict::Never(denial.to_string()),
        Decision::Deny(other) => Verdict::Never(other.to_string()),
    }
}

/// The digest of `call`'s payload, never the payload.
#[must_use]
pub fn payload_digest(call: &GateCall) -> Vec<u8> {
    let bytes = serde_json::to_vec(&call.payload).unwrap_or_default();
    opensecond_capability::PayloadDigest::sha256_raw(&bytes)
        .as_bytes()
        .to_vec()
}

/// An agent id as a principal: lowercase, the grammar's characters kept and the rest `-`.
fn principal(agent: &str) -> String {
    let cleaned: String = agent
        .chars()
        .take(64)
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) {
        cleaned
    } else {
        format!("agent{cleaned}")
    }
}

/// A group's policy as the contract writes it.
#[must_use]
pub fn api_policy(policy: Policy) -> GroupPolicy {
    policy.to_api()
}

// ── Which connection a tool call touches ──

/// Browser tools that only look.
const BROWSER_READS: [&str; 5] = [
    "browser_snapshot",
    "browser_tabs",
    "browser_wait_for",
    "browser_scroll",
    "browser_download",
];

/// Mac tools that only look.
const MAC_READS: [&str; 3] = ["mac_apps", "mac_app_snapshot", "mac_screen"];

/// Every tool that touches a connection, by name prefix or name (the test that every one is
/// routed through the gate reads this list).
/// Normalizes an MCP server id argument to `mcp:<name>`.
#[must_use]
pub fn mcp_server_id(server: &str) -> String {
    let server = server.trim();
    if server.starts_with("mcp:") {
        server.to_owned()
    } else {
        format!("mcp:{server}")
    }
}

/// Minimal caller metadata needed to bind a tool call to a gated connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallContext {
    /// Calling room identifier.
    pub room: RoomId,
    /// Optional worker task identifier.
    pub worker: Option<TaskId>,
    /// Optional Space chosen by an external `/mcp/external` caller.
    pub inbound_space: Option<SpaceId>,
}

/// Every tool name (or prefix ending in `*`) that passes through the connection gate.
pub const GATED: [&str; 14] = [
    "browser_*",
    "mac_*",
    "calendar",
    "reminders",
    "add_event",
    "add_reminder",
    "slack_send",
    "whatsapp_send",
    "wa_group_reply",
    "jisr_sync",
    "jisr_recent",
    "mcp_call",
    "imap_*",
    "gdrive_*",
];

/// The connection, group and Space of `tool` called with `args` by `ctx`'s session, if it
/// touches one.
#[expect(clippy::too_many_lines, reason = "every bound tool, in one match")]
pub async fn bind(
    service: &super::ConnectionService,
    tool: &str,
    args: &Value,
    ctx: &ToolCallContext,
) -> Option<GateCall> {
    let task = args
        .get("task_id")
        .and_then(Value::as_i64)
        .filter(|t| *t > 0)
        .map(TaskId::new)
        .or(ctx.worker);
    let text = |key: &str| args.get(key).and_then(Value::as_str).map(str::trim);
    let (source, group, self_asks): (Source, &'static str, bool) = if tool.starts_with("browser_") {
        let said = text("browser")
            .filter(|b| !b.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                text("chrome")
                    .filter(|c| !c.is_empty())
                    .map(|c| format!("chrome:{c}"))
            })
            .unwrap_or_default();
        let profile = service
            .host_port()
            .chrome_connection_profile(&said, task.map(TaskId::get))
            .await?;
        let group = if BROWSER_READS.contains(&tool) {
            "read"
        } else {
            "change"
        };
        (Source::Chrome(profile), group, false)
    } else if tool.starts_with("mac_") {
        let group = if MAC_READS.contains(&tool) {
            "read"
        } else {
            "change"
        };
        (Source::Hands, group, false)
    } else {
        match tool {
            // A cloud calendar usable from the caller's Space takes the calendar; the Mac's
            // is used only when there is none.
            "calendar" | "add_event" => {
                let (space, _) =
                    caller_space(service, ctx.room, ctx.worker, ctx.inbound_space).await;
                let group = if tool == "calendar" { "read" } else { "change" };
                let cloud = match service.external_connectors() {
                    Some(ext) => Box::pin(ext.cloud_calendar(space)).await,
                    None => None,
                };
                match cloud {
                    Some(cloud) => (Source::of(&cloud.id).unwrap_or(Source::Hands), group, false),
                    None => (Source::Hands, group, false),
                }
            }
            "reminders" => (Source::Hands, "read", false),
            "add_reminder" => (Source::Hands, "change", false),
            "slack_send" => {
                let chat = text("chat")?;
                let workspace = chat.strip_prefix("slack:")?.split(':').next()?;
                if workspace.is_empty() {
                    return None;
                }
                // A workspace's connection is its short name, as its token's secret names it.
                (Source::Slack(workspace.to_lowercase()), "send", true)
            }
            "whatsapp_send" => (Source::WhatsAppOwner, "send", true),
            "wa_group_reply" => (Source::WhatsAppAssistant, "send", false),
            "mcp_call" => {
                // Drop-in runtime extensions (`runtime:<id>`) are local loopback-only
                // extensions managed by `RuntimeExtensionLoader`, not Connections DB servers.
                // Never bypass the gate for external inbound callers (`ctx.inbound_space`).
                if ctx.inbound_space.is_none()
                    && text("server")
                        .and_then(crate::plugins::runtime_mcp::parse_runtime_server_id)
                        .is_some()
                {
                    return None;
                }
                // Always bound: a call the gate can't place is refused by it, never let through.
                let id = mcp_server_id(text("server").unwrap_or_default());
                let source = Source::of(&id).unwrap_or_else(|| Source::Mcp(id.clone()));
                let group = match text("tool").filter(|t| !t.is_empty()) {
                    // Boxed: the tool list's look-up is a deep future, and this one is awaited
                    // on every tool call.
                    Some(name) => Box::pin(service.mcp_group(&id, name))
                        .await
                        .unwrap_or("change"),
                    None => "change",
                };
                (source, group, false)
            }
            "jisr_sync" | "jisr_recent" => {
                let connection = text("connectionId")
                    .or_else(|| text("connection_id"))
                    .filter(|c| !c.is_empty())?;
                (
                    Source::Bridge {
                        connector: super::catalog::BRIDGE_CONNECTOR.to_owned(),
                        connection: connection.to_owned(),
                    },
                    "read",
                    false,
                )
            }
            "imap_list_folders" | "imap_read" | "imap_search" | "imap_draft" | "imap_send" => {
                let (space, _) =
                    caller_space(service, ctx.room, ctx.worker, ctx.inbound_space).await;
                let ext = service.external_connectors()?;
                let id = Box::pin(ext.resolve_imap(text("connection"), space)).await?;
                let source = Source::of(&id)?;
                let group = match tool {
                    "imap_draft" => "change",
                    "imap_send" => "send",
                    _ => "read",
                };
                (source, group, false)
            }
            "gdrive_list" | "gdrive_search" | "gdrive_read" | "gdrive_create_doc"
            | "gdrive_update_doc" | "gdrive_share" | "gdrive_trash" => {
                let (space, _) =
                    caller_space(service, ctx.room, ctx.worker, ctx.inbound_space).await;
                let ext = service.external_connectors()?;
                let id = Box::pin(ext.resolve_gdrive(text("connection"), space)).await?;
                let source = Source::of(&id)?;
                let group = match tool {
                    "gdrive_create_doc" | "gdrive_update_doc" => "change",
                    "gdrive_share" => "share",
                    "gdrive_trash" => "delete",
                    _ => "read",
                };
                (source, group, false)
            }
            _ => return None,
        }
    };
    let (space, scope) = caller_space(service, ctx.room, ctx.worker, ctx.inbound_space).await;
    Some(GateCall {
        source,
        group,
        tool: tool.to_owned(),
        space,
        scope,
        task,
        agent: ctx
            .worker
            .map_or_else(|| "assistant".to_owned(), |t| format!("worker:{}", t.key())),
        self_asks,
        payload: args.clone(),
        inbound: None,
    })
}

/// The calling Scope and its Space: a worker's task's Scope, else the calling room; the
/// Personal Space when the database doesn't say.
pub async fn caller_space(
    service: &super::ConnectionService,
    room: RoomId,
    worker: Option<TaskId>,
    inbound_space: Option<SpaceId>,
) -> (SpaceId, Option<RoomId>) {
    if let Some(space) = inbound_space {
        return (space, None);
    }
    if let Some(task) = worker
        && let Ok(all) = service.scopes_all_meta().await
        && let Some(meta) = all.into_iter().find(|m| m.task == Some(task))
    {
        return (meta.space, Some(meta.room));
    }
    match service.scope_meta(room).await {
        Ok(Some(meta)) => (meta.space, Some(meta.room)),
        _ => (SpaceId::PERSONAL, Some(room)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(source: Source, group: &'static str) -> GateCall {
        GateCall {
            source,
            group,
            tool: "browser_click".to_owned(),
            space: SpaceId::PERSONAL,
            scope: Some(RoomId::MAIN),
            task: None,
            agent: "assistant".to_owned(),
            self_asks: false,
            payload: serde_json::json!({ "ref": "e1" }),
            inbound: None,
        }
    }

    fn rule(source: &Source, group: &str, policy: Policy) -> (String, String) {
        let spec = source.group(group).unwrap();
        let rule = scoped_rule(source, spec, policy).unwrap();
        (group.to_owned(), serde_json::to_string(&rule).unwrap())
    }

    #[test]
    fn defaults_keep_what_ran_before_and_ask_for_sends() {
        let chrome = Source::Chrome(1);
        assert_eq!(
            evaluate(&call(chrome.clone(), "read"), &[], 0),
            Verdict::Allow
        );
        assert_eq!(
            evaluate(&call(chrome.clone(), "change"), &[], 0),
            Verdict::Allow
        );
        assert_eq!(evaluate(&call(chrome, "pay"), &[], 0), Verdict::Ask);
        let slack = Source::Slack("acme".to_owned());
        assert_eq!(evaluate(&call(slack, "send"), &[], 0), Verdict::Ask);
    }

    #[test]
    fn allow_ask_and_never_are_what_the_owner_set() {
        let chrome = Source::Chrome(1);
        let rules = [
            rule(&chrome, "read", Policy::Ask),
            rule(&chrome, "change", Policy::Never),
        ];
        assert_eq!(
            evaluate(&call(chrome.clone(), "read"), &rules, 0),
            Verdict::Ask
        );
        assert!(matches!(
            evaluate(&call(chrome, "change"), &rules, 0),
            Verdict::Never(_)
        ));
    }

    #[test]
    fn payment_tightened_to_never_is_refused_and_can_never_be_allowed() {
        let chrome = Source::Chrome(1);
        let pay = chrome.group("pay").unwrap();
        assert!(scoped_rule(&chrome, pay, Policy::Allow).is_err());
        let rules = [rule(&chrome, "pay", Policy::Never)];
        assert!(matches!(
            evaluate(&call(chrome.clone(), "pay"), &rules, 0),
            Verdict::Never(_)
        ));
        // A tampered row that loosens payments makes the whole table refuse.
        let loosened = ScopedPolicy {
            scope: PolicyScope::resource(ResourceId::new("chrome:1").unwrap())
                .with_action_group(ActionGroup::new("pay").unwrap())
                .with_effect(opensecond_capability::EffectClass::Payment),
            action: PolicyAction::ALLOW,
        };
        let tampered = [("pay".to_owned(), serde_json::to_string(&loosened).unwrap())];
        assert!(stored_policy(&tampered[0].1).is_none());
        assert!(matches!(
            evaluate(&call(chrome, "pay"), &tampered, 0),
            Verdict::Never(_)
        ));
    }

    #[test]
    fn a_stored_rule_reads_back_as_its_policy() {
        let chrome = Source::Chrome(4);
        for policy in [Policy::Allow, Policy::Ask, Policy::Never] {
            let (_, text) = rule(&chrome, "change", policy);
            assert_eq!(stored_policy(&text), Some(policy));
        }
        assert_eq!(stored_policy("{}"), None);
    }

    #[test]
    fn principals_fit_the_grammar() {
        assert_eq!(principal("worker:T-12"), "worker-t-12");
        assert_eq!(principal("an agent"), "an-agent");
        for agent in ["assistant", "worker:T-2", "@x", "Ägent", &"x".repeat(300)] {
            assert!(PrincipalId::new(principal(agent)).is_ok(), "{agent}");
        }
    }
}
