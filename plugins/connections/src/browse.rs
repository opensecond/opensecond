//! Browse (ADR 0046 Server PR 4): the catalog of everything the owner can connect, the
//! connectors suggested for a Space, its "Try asking" prompts, and the owner's requests.
//!
//! The catalog is composed, never stored:
//!
//! - **Library** entries come from the connector library's manifests (`gmail`,
//!   `google-calendar`, `outlook`, `slack`, `github`, `imap`, `google-drive`, `mcp`): their
//!   names, sign-in, capabilities, action groups and starter prompts. Where the server's gate
//!   already governs a connector (the action gate's groups), its groups are the ones shown, so Browse
//!   never promises a default the gate doesn't apply.
//! - **Curated** entries are well-known remote MCP servers, added through the MCP host.
//! - **Built-in** entries are the AI accounts and the owner's devices.
//!
//! Each entry's status in a Space is read from the composite view: it is `connected` when a
//! connection of it is usable from that Space.
//!
//! Suggestions rank the entries not connected in a Space, deterministically, from the Space's
//! action ledger (calls refused there for want of a connection weigh most, then how much the
//! Space uses each kind of work), the apps connected there (their usual companions), and the
//! names of its Channels. Equal scores keep catalog order.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use crate::port::{ConnectionsCorePort, PortConnectorRequest, PortError, PortNewConnectorRequest};
use jiff::SignedDuration;
use opensecond_api::connection_catalog::{
    CATEGORIES, CatalogCategory, CatalogEntry, CatalogGroup, CatalogPage, CatalogQuery,
    ConnectorRequestView, ConnectorRequestWrite, ConnectorRequestsPage, StarterPrompt,
    SuggestedConnector, SuggestionsPage,
};
use opensecond_api::connections::{ConnectionKind, ConnectionView, GroupPolicy};
use opensecond_connector_core::{ActionPolicyDefault, AuthFlow, ConnectorManifest};
use opensecond_core::SpaceId;

use opensecond_plugin_sdk::timestamp_to_api;

/// How far back the suggestions read a Space's ledger.
const LEDGER_WINDOW: SignedDuration = SignedDuration::from_hours(24 * 30);
/// The most connectors suggested at once.
const MAX_SUGGESTIONS: usize = 8;
/// The most "Try asking" prompts per connection.
const PROMPTS_PER_CONNECTION: usize = 2;
/// The most "Try asking" prompts in all.
const MAX_PROMPTS: usize = 12;

/// A category's name.
#[must_use]
pub fn category_label(id: &str) -> &'static str {
    match id {
        "mail_calendar" => "Mail and calendar",
        "messaging" => "Messaging",
        "code_dev" => "Code and development",
        "docs_storage" => "Docs and storage",
        "analytics_ops" => "Analytics and operations",
        "ai_models" => "AI models",
        "devices" => "Devices",
        "mcp" => "MCP servers",
        _ => "Other",
    }
}

/// How an entry's connections are recognized in the composite view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Matcher {
    /// A connection whose connector is this.
    Connector(&'static str),
    /// An MCP server whose name is this slug, or starts with it and `-`.
    McpServer(&'static str),
    /// Any MCP server no curated entry claims.
    AnyMcp,
    /// The connection with exactly this id.
    Id(&'static str),
}

/// One catalog entry, before its status in a Space.
#[derive(Clone, Debug)]
struct Spec {
    entry: CatalogEntry,
    matcher: Matcher,
    /// The entries it is usually used with.
    companions: &'static [&'static str],
}

/// What the server adds to a library manifest.
struct LibraryExtra {
    id: &'static str,
    category: &'static str,
    kind: &'static str,
    description: &'static str,
    /// The gate's groups for it, when the gate governs it.
    gate: Option<GateKind>,
    tags: &'static [&'static str],
    starters: &'static [&'static str],
    companions: &'static [&'static str],
}

/// A curated remote MCP server, or a built-in AI account or device.
struct Curated {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    kind: &'static str,
    category: &'static str,
    url: Option<&'static str>,
    auth_modes: &'static [&'static str],
    capabilities: &'static [&'static str],
    gate: Option<GateKind>,
    matcher: Matcher,
    tags: &'static [&'static str],
    starters: &'static [&'static str],
    companions: &'static [&'static str],
}

#[expect(
    clippy::too_many_lines,
    reason = "the library's connectors, an entry each"
)]
fn library_extras() -> [LibraryExtra; 8] {
    [
        LibraryExtra {
            id: "gmail",
            category: "mail_calendar",
            kind: "app",
            description: "Read, search and answer your Gmail; sending always asks you first.",
            gate: Some(GateKind::Gmail),
            tags: &[
                "email",
                "mail",
                "inbox",
                "google",
                "reply",
                "receipts",
                "newsletter",
            ],
            starters: &[
                "Summarize the unread email in my inbox from today",
                "Which emails from this week still need a reply from me?",
                "Find the flight confirmation for my Denver trip",
            ],
            companions: &["google-calendar", "google-drive"],
        },
        LibraryExtra {
            id: "google-calendar",
            category: "mail_calendar",
            kind: "app",
            description: "See your Google Calendar and add or move events, asking first.",
            gate: Some(GateKind::GoogleCalendar),
            tags: &[
                "calendar",
                "meetings",
                "events",
                "schedule",
                "google",
                "availability",
            ],
            starters: &[
                "What's on my calendar tomorrow?",
                "Find a free hour on Thursday afternoon",
                "Add a dentist appointment next Tuesday at 3 PM",
            ],
            companions: &["gmail", "google-drive"],
        },
        LibraryExtra {
            id: "outlook",
            category: "mail_calendar",
            kind: "app",
            description: "Microsoft 365 mail and calendar: read, plan and send as you, with your OK.",
            gate: Some(GateKind::Outlook),
            tags: &[
                "email",
                "mail",
                "calendar",
                "microsoft",
                "office",
                "meetings",
                "teams",
            ],
            starters: &[
                "What meetings do I have this week?",
                "Summarize the unread mail from my manager",
                "Move my 4 PM call to Friday morning",
            ],
            companions: &["slack", "notion"],
        },
        LibraryExtra {
            id: "slack",
            category: "messaging",
            kind: "app",
            description: "Catch up on Slack channels and threads; posting as you always asks.",
            gate: Some(GateKind::Slack),
            tags: &[
                "chat", "messages", "channels", "team", "threads", "mentions",
            ],
            starters: &[
                "Catch me up on #general since yesterday",
                "Summarize the threads where I was mentioned today",
                "Draft a reply to the latest message in #support",
            ],
            companions: &["linear", "notion", "github"],
        },
        LibraryExtra {
            id: "github",
            category: "code_dev",
            kind: "app",
            description: "Issues, pull requests and reviews from your GitHub repositories.",
            gate: Some(GateKind::Bridge),
            tags: &[
                "code",
                "repositories",
                "pull",
                "requests",
                "issues",
                "reviews",
                "engineering",
                "dev",
            ],
            starters: &[
                "Which pull requests are waiting on my review?",
                "Summarize what merged to main this week",
                "List the open issues labeled bug in the web repo",
            ],
            companions: &["linear", "sentry", "vercel"],
        },
        LibraryExtra {
            id: "imap",
            category: "mail_calendar",
            kind: "app",
            description: "Any mailbox with an app password: iCloud Mail, Fastmail or your own host.",
            gate: Some(GateKind::Imap),
            tags: &[
                "email", "mail", "inbox", "icloud", "fastmail", "smtp", "imap",
            ],
            starters: &[],
            companions: &["google-calendar"],
        },
        LibraryExtra {
            id: "google-drive",
            category: "docs_storage",
            kind: "app",
            description: "Find, read and draft documents in your Google Drive folders.",
            gate: Some(GateKind::GoogleDrive),
            tags: &[
                "files",
                "documents",
                "docs",
                "folders",
                "google",
                "storage",
                "receipts",
            ],
            starters: &[],
            companions: &["gmail", "notion"],
        },
        LibraryExtra {
            id: "mcp",
            category: "mcp",
            kind: "mcp",
            description: "Add any remote or local MCP server by its address or command.",
            gate: Some(GateKind::Mcp),
            tags: &["tools", "server", "custom", "integration", "protocol"],
            starters: &[
                "List the tools my MCP servers offer",
                "Search the docs server for rate limits",
            ],
            companions: &[],
        },
    ]
}

fn library_manifests() -> Vec<ConnectorManifest> {
    vec![
        opensecond_connector_gmail::config::gmail_manifest(),
        opensecond_connector_google_calendar::config::google_calendar_manifest(),
        opensecond_connector_outlook::config::outlook_manifest(),
        opensecond_connector_slack::config::slack_manifest(),
        opensecond_connector_github::config::github_manifest(),
        opensecond_connector_imap::config::imap_manifest(),
        opensecond_connector_google_drive::config::google_drive_manifest(),
        opensecond_connector_mcp::config::mcp_manifest(),
    ]
}

/// Every remote MCP server read and change group, as the MCP host classifies its tools.
const MCP_CAPABILITIES: &[&str] = &["read", "act"];

#[expect(clippy::too_many_lines, reason = "the curated catalog, an entry each")]
fn curated() -> Vec<Curated> {
    let mcp = |id: &'static str,
               title: &'static str,
               description: &'static str,
               category: &'static str,
               url: &'static str,
               tags: &'static [&'static str],
               starters: &'static [&'static str],
               companions: &'static [&'static str]| Curated {
        id,
        title,
        description,
        kind: "mcp",
        category,
        url: Some(url),
        auth_modes: &["oauth"],
        capabilities: MCP_CAPABILITIES,
        gate: Some(GateKind::Mcp),
        matcher: Matcher::McpServer(id),
        tags,
        starters,
        companions,
    };
    vec![
        mcp(
            "linear",
            "Linear",
            "Plan and track issues, cycles and projects in Linear.",
            "code_dev",
            "https://mcp.linear.app/mcp",
            &[
                "issues",
                "tickets",
                "projects",
                "roadmap",
                "sprint",
                "cycle",
                "engineering",
            ],
            &[
                "What's assigned to me in Linear this cycle?",
                "Create a Linear issue for the checkout timeout bug",
                "Summarize progress on the Q1 roadmap project",
            ],
            &["github", "slack"],
        ),
        mcp(
            "notion",
            "Notion",
            "Search, read and add pages in your Notion workspace.",
            "docs_storage",
            "https://mcp.notion.com/mcp",
            &["docs", "wiki", "notes", "pages", "knowledge", "meeting"],
            &[
                "Find our onboarding checklist in Notion",
                "Summarize the meeting notes from Monday",
                "Add a page with the agenda for the team offsite",
            ],
            &["slack", "google-drive"],
        ),
        mcp(
            "figma",
            "Figma",
            "Read designs, components and styles from your Figma files.",
            "code_dev",
            "https://mcp.figma.com/mcp",
            &["design", "mockups", "components", "ui", "prototypes"],
            &[
                "Describe the components in the checkout screen design",
                "Get the colors and spacing used in the latest mockup",
            ],
            &["linear", "notion"],
        ),
        mcp(
            "posthog",
            "PostHog",
            "Product analytics: trends, funnels, feature flags and session data.",
            "analytics_ops",
            "https://mcp.posthog.com/mcp",
            &[
                "analytics",
                "metrics",
                "funnels",
                "signups",
                "flags",
                "product",
                "growth",
            ],
            &[
                "How many people signed up last week?",
                "Show the funnel drop-off on the pricing page",
            ],
            &["stripe", "sentry"],
        ),
        mcp(
            "stripe",
            "Stripe",
            "Payments, customers, invoices and subscriptions in your Stripe account.",
            "analytics_ops",
            "https://mcp.stripe.com",
            &[
                "payments",
                "revenue",
                "billing",
                "invoices",
                "customers",
                "subscriptions",
                "finance",
            ],
            &[
                "What was revenue yesterday?",
                "List the failed payments from this week",
            ],
            &["posthog"],
        ),
        mcp(
            "sentry",
            "Sentry",
            "Errors, issues and releases from your Sentry projects.",
            "analytics_ops",
            "https://mcp.sentry.dev/mcp",
            &[
                "errors",
                "crashes",
                "monitoring",
                "alerts",
                "releases",
                "incidents",
                "ops",
            ],
            &[
                "What are the top new errors since the last release?",
                "Summarize the details of the checkout crash issue",
            ],
            &["github", "linear"],
        ),
        mcp(
            "supabase",
            "Supabase",
            "Query your Supabase projects: tables, logs and edge functions.",
            "code_dev",
            "https://mcp.supabase.com/mcp",
            &["database", "postgres", "sql", "backend", "tables", "dev"],
            &[
                "List the tables in my Supabase project",
                "How many orders were added today?",
            ],
            &["github", "vercel"],
        ),
        mcp(
            "cloudflare",
            "Cloudflare",
            "Workers, KV, R2 and D1 resources in your Cloudflare account.",
            "analytics_ops",
            "https://bindings.mcp.cloudflare.com/mcp",
            &[
                "workers",
                "dns",
                "edge",
                "hosting",
                "infrastructure",
                "ops",
                "cdn",
            ],
            &[
                "Which Workers are deployed in my account?",
                "List my KV namespaces",
            ],
            &["github", "sentry"],
        ),
        mcp(
            "vercel",
            "Vercel",
            "Deployments, build logs and projects on Vercel.",
            "code_dev",
            "https://mcp.vercel.com",
            &[
                "deployments",
                "hosting",
                "builds",
                "frontend",
                "preview",
                "dev",
            ],
            &[
                "Did the latest production deploy succeed?",
                "Show the build logs for the failed preview",
            ],
            &["github", "sentry"],
        ),
        mcp(
            "hugging-face",
            "Hugging Face",
            "Search models, datasets and Spaces on the Hugging Face Hub.",
            "ai_models",
            "https://huggingface.co/mcp",
            &["models", "datasets", "ml", "research", "open", "ai"],
            &[
                "Find a small open model for text classification",
                "Search for datasets about customer support chats",
            ],
            &[],
        ),
        Curated {
            id: "claude",
            title: "Claude Code",
            description: "Run the assistant's work on your Claude subscription or API key.",
            kind: "ai",
            category: "ai_models",
            url: None,
            auth_modes: &["oauth", "api_key"],
            capabilities: &["act"],
            gate: None,
            matcher: Matcher::Connector("claude"),
            tags: &[
                "ai",
                "model",
                "coding",
                "anthropic",
                "subscription",
                "agent",
            ],
            starters: &["Run this coding task on Claude Code"],
            companions: &[],
        },
        Curated {
            id: "codex",
            title: "Codex",
            description: "Run coding work on your ChatGPT sign-in or OpenAI API key.",
            kind: "ai",
            category: "ai_models",
            url: None,
            auth_modes: &["oauth", "api_key"],
            capabilities: &["act"],
            gate: None,
            matcher: Matcher::Connector("codex"),
            tags: &["ai", "model", "coding", "openai", "chatgpt", "agent"],
            starters: &["Have Codex write tests for the parser"],
            companions: &[],
        },
        Curated {
            id: "acp",
            title: "Gemini and ACP agents",
            description: "Agents that speak the Agent Client Protocol, Gemini among them.",
            kind: "ai",
            category: "ai_models",
            url: None,
            auth_modes: &["oauth", "local_handoff"],
            capabilities: &["act"],
            gate: None,
            matcher: Matcher::Connector("acp"),
            tags: &["ai", "model", "gemini", "google", "agent", "acp"],
            starters: &["Ask Gemini to summarize this long report"],
            companions: &[],
        },
        Curated {
            id: "openai-compatible",
            title: "OpenAI-compatible API",
            description: "Any model behind an OpenAI-compatible endpoint, with your own key.",
            kind: "ai",
            category: "ai_models",
            url: None,
            auth_modes: &["api_key"],
            capabilities: &["act"],
            gate: None,
            matcher: Matcher::Connector("http"),
            tags: &["ai", "model", "api", "openai", "local", "self-hosted"],
            starters: &[],
            companions: &[],
        },
        Curated {
            id: "chrome",
            title: "Chrome profile",
            description: "Let the assistant read and act on pages in one of your Chrome profiles.",
            kind: "device",
            category: "devices",
            url: None,
            auth_modes: &["local_handoff"],
            capabilities: &["read", "act"],
            gate: Some(GateKind::Chrome),
            matcher: Matcher::Connector("chrome"),
            tags: &["browser", "web", "pages", "shopping", "forms", "chrome"],
            starters: &[
                "Check the order status on the store's site in my browser",
                "Compare flight prices to Denver for next weekend",
            ],
            companions: &[],
        },
        Curated {
            id: "hands",
            title: "Your Mac",
            description: "Apps, the screen, Calendar and Reminders on your Mac, through its helper.",
            kind: "device",
            category: "devices",
            url: None,
            auth_modes: &["local_handoff"],
            capabilities: &["read", "act"],
            gate: Some(GateKind::Hands),
            matcher: Matcher::Connector("hands"),
            tags: &["mac", "computer", "apps", "screen", "reminders", "calendar"],
            starters: &[
                "What apps are open on my Mac?",
                "Add a reminder to call the plumber at 5 PM",
            ],
            companions: &[],
        },
        Curated {
            id: "whatsapp",
            title: "WhatsApp (assistant's number)",
            description: "The assistant's own WhatsApp number, answering where it is asked.",
            kind: "app",
            category: "messaging",
            url: None,
            auth_modes: &["local_handoff"],
            capabilities: &["read", "act"],
            gate: Some(GateKind::WhatsAppAssistant),
            matcher: Matcher::Id("whatsapp:assistant"),
            tags: &["chat", "messages", "phone", "groups", "family", "whatsapp"],
            starters: &["Reply to the family group with today's schedule"],
            companions: &[],
        },
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GateKind {
    Gmail,
    GoogleCalendar,
    Outlook,
    Slack,
    Bridge,
    Imap,
    GoogleDrive,
    Mcp,
    Chrome,
    Hands,
    WhatsAppAssistant,
}

fn gate_groups(kind: GateKind) -> Vec<CatalogGroup> {
    let group =
        |id: &str, label: &str, default_policy: GroupPolicy, fixed_core: bool| CatalogGroup {
            id: id.to_owned(),
            label: label.to_owned(),
            default_policy,
            fixed_core,
        };
    match kind {
        GateKind::Chrome => vec![
            group("read", "Read pages", GroupPolicy::Allow, false),
            group(
                "change",
                "Click, type and open pages",
                GroupPolicy::Allow,
                false,
            ),
            group("pay", "Pay", GroupPolicy::Ask, true),
        ],
        GateKind::Hands => vec![
            group(
                "read",
                "See apps, the screen and the calendar",
                GroupPolicy::Allow,
                false,
            ),
            group(
                "change",
                "Use apps and add to the calendar",
                GroupPolicy::Allow,
                false,
            ),
        ],
        GateKind::Bridge => vec![
            group("read", "Search and read", GroupPolicy::Allow, false),
            group("change", "Change things", GroupPolicy::Ask, false),
        ],
        GateKind::Slack => vec![
            group("read", "Read messages", GroupPolicy::Allow, false),
            group("send", "Send as you", GroupPolicy::Ask, true),
        ],
        GateKind::WhatsAppAssistant => vec![
            group("read", "Read messages", GroupPolicy::Allow, false),
            group("send", "Answer as the assistant", GroupPolicy::Allow, false),
        ],
        GateKind::Gmail => vec![
            group("read", "Search and read mail", GroupPolicy::Allow, false),
            group("send", "Send mail as you", GroupPolicy::Ask, true),
        ],
        GateKind::Imap => vec![
            group("read", "Search and read mail", GroupPolicy::Allow, false),
            group("change", "Save drafts", GroupPolicy::Ask, false),
            group("send", "Send mail as you", GroupPolicy::Ask, true),
        ],
        GateKind::GoogleCalendar => vec![
            group("read", "See your calendar", GroupPolicy::Allow, false),
            group("change", "Add and change events", GroupPolicy::Ask, false),
        ],
        GateKind::GoogleDrive => vec![
            group("read", "Search and read files", GroupPolicy::Allow, false),
            group(
                "change",
                "Create and edit documents",
                GroupPolicy::Ask,
                false,
            ),
            group("share", "Share files with others", GroupPolicy::Ask, false),
            group("delete", "Move files to trash", GroupPolicy::Never, false),
        ],
        GateKind::Outlook => vec![
            group("read", "Read mail and calendar", GroupPolicy::Allow, false),
            group("change", "Add and change events", GroupPolicy::Ask, false),
            group("send", "Send mail as you", GroupPolicy::Ask, true),
        ],
        GateKind::Mcp => vec![
            group("read", "Look up and read", GroupPolicy::Allow, false),
            group("change", "Make changes", GroupPolicy::Ask, false),
            group("delete", "Delete", GroupPolicy::Ask, false),
        ],
    }
}

const fn auth_mode(flow: AuthFlow) -> &'static str {
    match flow {
        AuthFlow::OAuth2Pkce | AuthFlow::McpOAuth => "oauth",
        AuthFlow::ApiKey => "api_key",
        AuthFlow::QrCode | AuthFlow::LocalPermission => "local_handoff",
    }
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| (*w).to_owned()).collect()
}

/// The whole catalog, in Browse's order: library apps, curated MCP servers, then the
/// built-in AI accounts and devices.
fn specs() -> &'static [Spec] {
    static SPECS: LazyLock<Vec<Spec>> = LazyLock::new(build_specs);
    &SPECS
}

fn build_specs() -> Vec<Spec> {
    let extras = library_extras();
    let mut out = Vec::new();
    for manifest in library_manifests() {
        let Some(extra) = extras.iter().find(|e| e.id == manifest.id) else {
            continue;
        };
        let mut auth_modes = vec![auth_mode(manifest.auth_flow).to_owned()];
        if manifest.id == "mcp" {
            auth_modes.extend(["api_key".to_owned(), "none".to_owned()]);
        }
        let caps = manifest.capabilities;
        let capabilities = [
            ("read", caps.read),
            ("watch", caps.watch),
            ("act", caps.act),
        ]
        .into_iter()
        .filter(|(_, on)| *on)
        .map(|(word, _)| word.to_owned())
        .collect();
        let action_groups = match &extra.gate {
            Some(source) => gate_groups(*source),
            None => manifest
                .action_groups
                .iter()
                .map(|group| CatalogGroup {
                    id: group.id.clone(),
                    label: group.title.clone(),
                    default_policy: match group.default_policy {
                        ActionPolicyDefault::Allow => GroupPolicy::Allow,
                        ActionPolicyDefault::Ask => GroupPolicy::Ask,
                        ActionPolicyDefault::Never => GroupPolicy::Never,
                    },
                    fixed_core: group.id.contains("send") || group.id.contains("pay"),
                })
                .collect(),
        };
        let starter_prompts = if manifest.starter_prompts.is_empty() {
            words(extra.starters)
        } else {
            manifest.starter_prompts.clone()
        };
        let matcher = if manifest.id == "mcp" {
            Matcher::AnyMcp
        } else {
            Matcher::Connector(extra.id)
        };
        out.push(Spec {
            entry: CatalogEntry {
                id: manifest.id.clone(),
                title: manifest.display_name.clone(),
                description: extra.description.to_owned(),
                kind: extra.kind.to_owned(),
                category: extra.category.to_owned(),
                source: "library".to_owned(),
                url: None,
                auth_modes,
                capabilities,
                action_groups,
                tags: words(extra.tags),
                starter_prompts,
                connected: false,
                connection_ids: Vec::new(),
            },
            matcher,
            companions: extra.companions,
        });
    }
    for item in curated() {
        out.push(Spec {
            entry: CatalogEntry {
                id: item.id.to_owned(),
                title: item.title.to_owned(),
                description: item.description.to_owned(),
                kind: item.kind.to_owned(),
                category: item.category.to_owned(),
                source: if item.kind == "mcp" {
                    "curated"
                } else {
                    "builtin"
                }
                .to_owned(),
                url: item.url.map(str::to_owned),
                auth_modes: words(item.auth_modes),
                capabilities: words(item.capabilities),
                action_groups: item.gate.map_or_else(Vec::new, gate_groups),
                tags: words(item.tags),
                starter_prompts: words(item.starters),
                connected: false,
                connection_ids: Vec::new(),
            },
            matcher: item.matcher,
            companions: item.companions,
        });
    }
    out
}

/// The catalog entry a connection is an instance of, if any (curated MCP servers before the
/// generic one).
fn spec_of(view: &ConnectionView) -> Option<&'static Spec> {
    let specs = specs();
    specs
        .iter()
        .find(|spec| matches_view(spec.matcher, view))
        .or_else(|| {
            specs
                .iter()
                .find(|spec| spec.matcher == Matcher::AnyMcp && view.kind == ConnectionKind::Mcp)
        })
}

fn matches_view(matcher: Matcher, view: &ConnectionView) -> bool {
    match matcher {
        Matcher::Connector(connector) => view.connector == connector,
        Matcher::McpServer(slug) => view.kind == ConnectionKind::Mcp && mcp_named(&view.id, slug),
        Matcher::AnyMcp => false,
        Matcher::Id(id) => view.id == id,
    }
}

fn mcp_named(id: &str, slug: &str) -> bool {
    id.strip_prefix("mcp:").is_some_and(|name| {
        let name = name.to_ascii_lowercase();
        name == slug
            || name
                .strip_prefix(slug)
                .is_some_and(|rest| rest.starts_with('-'))
    })
}

/// The catalog entry id a ledger row's connection id is an instance of, when its id says.
fn spec_id_of_connection(id: &str) -> Option<&'static str> {
    let key = if id == "hands" {
        "hands"
    } else if id == "whatsapp:assistant" || id == "whatsapp:owner" {
        "whatsapp"
    } else {
        let (prefix, rest) = id.split_once(':')?;
        if rest.is_empty() {
            return None;
        }
        match prefix {
            "gmail" => "gmail",
            "imap" => "imap",
            "google-calendar" => "google-calendar",
            "google-drive" => "google-drive",
            "outlook" => "outlook",
            "slack" => "slack",
            "github" => "github",
            "chrome" => "chrome",
            "mcp" => {
                return specs()
                    .iter()
                    .find(|spec| match spec.matcher {
                        Matcher::McpServer(slug) => mcp_named(id, slug),
                        _ => false,
                    })
                    .map_or(Some("mcp"), |spec| Some(spec_id(spec)));
            }
            _ => return None,
        }
    };
    specs()
        .iter()
        .find(|spec| spec.entry.id == key)
        .map(spec_id)
}

fn spec_id(spec: &'static Spec) -> &'static str {
    spec.entry.id.as_str()
}

/// Lowercase words of `text`, each with a trailing plural `s` dropped (`emails` → `email`).
fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let w = w.to_lowercase();
            match w.strip_suffix('s') {
                Some(stem) if stem.len() >= 3 && !stem.ends_with('s') => stem.to_owned(),
                _ => w,
            }
        })
        .collect()
}

/// How well `entry` matches every word of `query` (none: it doesn't); a title hit weighs
/// most, then tags, prompts, action groups and the description.
fn relevance(entry: &CatalogEntry, query: &[String]) -> Option<u32> {
    let title = tokens(&format!("{} {}", entry.title, entry.id));
    let tags = tokens(&entry.tags.join(" "));
    let prompts = tokens(&entry.starter_prompts.join(" "));
    let groups = tokens(
        &entry
            .action_groups
            .iter()
            .map(|g| format!("{} {}", g.id, g.label))
            .chain(entry.capabilities.iter().cloned())
            .collect::<Vec<_>>()
            .join(" "),
    );
    let description = tokens(&format!(
        "{} {}",
        entry.description,
        category_label(&entry.category)
    ));
    let hit = |list: &[String], word: &str| list.iter().any(|t| t.starts_with(word));
    let mut score = 0;
    for word in query {
        let mut best = 0;
        for (list, weight) in [
            (&title, 10),
            (&tags, 6),
            (&prompts, 4),
            (&groups, 3),
            (&description, 2),
        ] {
            if hit(list, word) {
                best = best.max(weight);
            }
        }
        if best == 0 {
            return None;
        }
        score += best;
    }
    Some(score)
}

/// Each entry with its status in a Space: the connections of it usable from there.
fn with_status(views: &[ConnectionView], space: i64) -> Vec<CatalogEntry> {
    let mut ids: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for view in views.iter().filter(|v| v.spaces.contains(&space)) {
        if let Some(spec) = spec_of(view) {
            ids.entry(spec_id(spec)).or_default().push(view.id.clone());
        }
    }
    specs()
        .iter()
        .map(|spec| {
            let mut entry = spec.entry.clone();
            if let Some(found) = ids.get(entry.id.as_str()) {
                entry.connected = true;
                entry.connection_ids.clone_from(found);
            }
            entry
        })
        .collect()
}

/// One reason a connector is suggested, with what it weighs.
struct Weighed {
    score: u32,
    reason: String,
}

fn add(reasons: &mut BTreeMap<&'static str, Vec<Weighed>>, id: &'static str, weighed: Weighed) {
    reasons.entry(id).or_default().push(weighed);
}

/// What a Space's ledger and Channels say, for [`rank`].
#[derive(Debug, Default)]
struct SpaceSignals {
    /// Calls refused in the Space for want of a usable connection, by catalog entry.
    refused: BTreeMap<&'static str, u32>,
    /// Actions taken in the Space, by catalog entry.
    used: BTreeMap<&'static str, u32>,
    /// The Space's room names.
    rooms: Vec<String>,
}

/// The suggestions for a Space whose entries (with status) are `entries`, best first.
#[expect(clippy::too_many_lines, reason = "each signal, in the order it weighs")]
fn rank(entries: &[CatalogEntry], signals: &SpaceSignals) -> Vec<SuggestedConnector> {
    let by_id = |id: &str| entries.iter().find(|e| e.id == id);
    let mut reasons: BTreeMap<&'static str, Vec<Weighed>> = BTreeMap::new();
    for (index, spec) in specs().iter().enumerate() {
        let Some(entry) = entries.get(index) else {
            continue;
        };
        let id = spec_id(spec);
        if let Some(&refused) = signals.refused.get(id) {
            add(
                &mut reasons,
                id,
                Weighed {
                    score: 40 + 5 * refused.min(10),
                    reason: format!(
                        "Work in this Space tried to use {} {} this month, but it isn't connected here.",
                        entry.title,
                        times(refused)
                    ),
                },
            );
        }
        if entry.connected {
            // Its usual companions.
            for companion in spec.companions {
                if by_id(companion).is_some_and(|c| !c.connected) {
                    let companion = specs()
                        .iter()
                        .find(|s| s.entry.id == *companion)
                        .map_or(*companion, spec_id);
                    add(
                        &mut reasons,
                        companion,
                        Weighed {
                            score: 15,
                            reason: format!(
                                "Works well with {}, which is connected in this Space.",
                                entry.title
                            ),
                        },
                    );
                }
            }
            // The kind of work the Space does most.
            if let Some(&used) = signals.used.get(id) {
                for other in specs().iter().filter(|s| {
                    s.entry.category == spec.entry.category
                        && s.entry.id != spec.entry.id
                        && s.matcher != Matcher::AnyMcp
                }) {
                    add(
                        &mut reasons,
                        spec_id(other),
                        Weighed {
                            score: 2 * used.min(20),
                            reason: format!(
                                "This Space used {} {} this month; {} covers the same kind of work.",
                                entry.title,
                                times(used),
                                other.entry.title
                            ),
                        },
                    );
                }
            }
        }
        // The Space's Channels.
        let tags: BTreeSet<String> = tokens(&spec.entry.tags.join(" ")).into_iter().collect();
        let mut matched = 0u32;
        for room in &signals.rooms {
            if matched == 3 {
                break;
            }
            if tokens(room).iter().any(|word| tags.contains(word)) {
                matched += 1;
                add(
                    &mut reasons,
                    id,
                    Weighed {
                        score: 8,
                        reason: format!("Fits the work in #{room}."),
                    },
                );
            }
        }
    }
    // Popular first connections, for a Space with nothing to go on.
    for (rank, id) in [
        "gmail",
        "google-calendar",
        "slack",
        "github",
        "notion",
        "linear",
    ]
    .into_iter()
    .enumerate()
    {
        add(
            &mut reasons,
            id,
            Weighed {
                score: u32::try_from(6 - rank).unwrap_or(0),
                reason: "A popular first connection.".to_owned(),
            },
        );
    }
    let mut ranked: Vec<(usize, SuggestedConnector)> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| !entry.connected)
        .filter_map(|(index, entry)| {
            let found = reasons.get(entry.id.as_str())?;
            let score: u32 = found.iter().map(|w| w.score).sum();
            let best = found.iter().max_by_key(|w| w.score)?;
            (score > 0).then(|| {
                (
                    index,
                    SuggestedConnector {
                        entry: entry.clone(),
                        reason: best.reason.clone(),
                        score,
                    },
                )
            })
        })
        .collect();
    ranked.sort_by(|(a_index, a), (b_index, b)| b.score.cmp(&a.score).then(a_index.cmp(b_index)));
    ranked
        .into_iter()
        .map(|(_, suggested)| suggested)
        .take(MAX_SUGGESTIONS)
        .collect()
}

fn times(n: u32) -> String {
    if n == 1 {
        "once".to_owned()
    } else {
        format!("{n} times")
    }
}

/// "Try asking" prompts for the connections usable from `space`, in the view's order.
fn starters(views: &[ConnectionView], space: i64) -> Vec<StarterPrompt> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for view in views
        .iter()
        .filter(|v| v.spaces.contains(&space) && v.paused.is_none())
    {
        let Some(spec) = spec_of(view) else {
            continue;
        };
        for prompt in spec
            .entry
            .starter_prompts
            .iter()
            .take(PROMPTS_PER_CONNECTION)
        {
            if seen.insert(prompt.clone()) {
                out.push(StarterPrompt {
                    prompt: prompt.clone(),
                    connector: spec.entry.id.clone(),
                    connection_id: view.id.clone(),
                });
            }
        }
    }
    out.truncate(MAX_PROMPTS);
    out
}

fn request_view(request: &PortConnectorRequest) -> ConnectorRequestView {
    ConnectorRequestView {
        id: request.id,
        name: request.name.clone(),
        url: request.url.clone(),
        notes: request.notes.clone(),
        category: request.category.clone(),
        status: request.status.clone(),
        created_at: timestamp_to_api(request.created_at),
        updated_at: timestamp_to_api(request.updated_at),
    }
}

fn trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// The Space `space` names (left out: the Personal Space), if it is one.
async fn browse_space(
    port: &dyn ConnectionsCorePort,
    space: Option<i64>,
) -> Result<i64, PortError> {
    let space = space.unwrap_or(SpaceId::PERSONAL.get());
    if port.unknown_spaces(&[space]).await?.is_empty() {
        Ok(space)
    } else {
        Err(PortError::Invalid(format!("No Space {space}.")))
    }
}

/// The Browse catalog under `query`.
///
/// # Errors
///
/// [`PortError::Invalid`] for an unknown category or Space; the database's.
pub async fn catalog(
    port: &dyn ConnectionsCorePort,
    query: &CatalogQuery,
) -> Result<CatalogPage, PortError> {
    if let Some(category) = query.category.as_deref()
        && !CATEGORIES.contains(&category)
    {
        return Err(PortError::Invalid(format!(
            "category is one of {}.",
            CATEGORIES.join(", ")
        )));
    }
    let space = browse_space(port, query.space).await?;
    let views = port.views().await?;
    let words = query.q.as_deref().map_or_else(Vec::new, tokens);
    let mut matched: Vec<(u32, usize, CatalogEntry)> = with_status(&views, space)
        .into_iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let score = if words.is_empty() {
                0
            } else {
                relevance(&entry, &words)?
            };
            Some((score, index, entry))
        })
        .collect();
    let categories = CATEGORIES
        .iter()
        .map(|id| CatalogCategory {
            id: (*id).to_owned(),
            label: category_label(id).to_owned(),
            count: u32::try_from(matched.iter().filter(|(_, _, e)| e.category == *id).count())
                .unwrap_or(u32::MAX),
        })
        .collect();
    if let Some(category) = query.category.as_deref() {
        matched.retain(|(_, _, e)| e.category == category);
    }
    matched.sort_by(|(a_score, a_index, _), (b_score, b_index, _)| {
        b_score.cmp(a_score).then(a_index.cmp(b_index))
    });
    Ok(CatalogPage {
        space,
        categories,
        entries: matched.into_iter().map(|(_, _, e)| e).collect(),
    })
}

/// The connectors suggested for `space`, and its "Try asking" prompts.
///
/// # Errors
///
/// [`PortError::Invalid`] for an unknown Space; the database's.
pub async fn suggestions(
    port: &dyn ConnectionsCorePort,
    space: Option<i64>,
) -> Result<SuggestionsPage, PortError> {
    let space = browse_space(port, space).await?;
    let views = port.views().await?;
    let entries = with_status(&views, space);
    let mut signals = SpaceSignals {
        rooms: port.room_names_in(SpaceId::new(space)).await?,
        ..SpaceSignals::default()
    };
    let since = port.now() - LEDGER_WINDOW;
    for (connection, decision) in port.decisions_in_space(&space.to_string(), since).await? {
        let Some(id) = spec_id_of_connection(&connection) else {
            continue;
        };
        match decision.as_str() {
            "space_denied" | "auth_expired" => *signals.refused.entry(id).or_default() += 1,
            "allowed" | "approved" => *signals.used.entry(id).or_default() += 1,
            _ => {}
        }
    }
    Ok(SuggestionsPage {
        space,
        recommended_connectors: rank(&entries, &signals),
        starter_prompts: starters(&views, space),
    })
}

/// The owner's connector requests, newest first.
///
/// # Errors
///
/// The database's.
pub async fn requests(port: &dyn ConnectionsCorePort) -> Result<ConnectorRequestsPage, PortError> {
    Ok(ConnectorRequestsPage {
        requests: port
            .request_list()
            .await?
            .iter()
            .map(request_view)
            .collect(),
    })
}

/// Records a connector request.
///
/// # Errors
///
/// The database's.
pub async fn add_request(
    port: &dyn ConnectionsCorePort,
    write: &ConnectorRequestWrite,
) -> Result<ConnectorRequestView, PortError> {
    let made = port
        .request_create(
            &PortNewConnectorRequest {
                name: write.name.trim().to_owned(),
                url: trimmed(write.url.as_deref()),
                notes: trimmed(write.notes.as_deref()),
                category: trimmed(write.category.as_deref()),
            },
            port.now(),
        )
        .await?;
    Ok(request_view(&made))
}

/// Withdraws the request `id`.
///
/// # Errors
///
/// [`PortError::NotFound`]; the database's.
pub async fn delete_request(port: &dyn ConnectionsCorePort, id: i64) -> Result<(), PortError> {
    if port.request_delete(id).await? {
        Ok(())
    } else {
        Err(PortError::NotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(id: &str, kind: &str, connector: &str, spaces: &[i64]) -> ConnectionView {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "kind": kind,
            "connector": connector,
            "label": id,
            "spaces": spaces,
            "allSpaces": false,
            "state": "connected",
            "auth": "connected",
            "groups": [],
            "actionsThisWeek": 0,
            "legacy": false,
            "dependents": { "tasks": 0, "steps": 0, "routines": 0 },
        }))
        .unwrap()
    }

    #[test]
    fn the_catalog_holds_every_library_manifest_and_valid_entries() {
        let ids: Vec<&str> = specs().iter().map(|s| s.entry.id.as_str()).collect();
        for id in [
            "gmail",
            "google-calendar",
            "outlook",
            "slack",
            "github",
            "imap",
            "google-drive",
            "mcp",
            "linear",
            "notion",
            "figma",
            "posthog",
            "stripe",
            "sentry",
            "supabase",
            "cloudflare",
            "claude",
            "chrome",
        ] {
            assert!(ids.contains(&id), "{id} is in the catalog");
        }
        let unique: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "ids are unique");
        for spec in specs() {
            let entry = &spec.entry;
            assert!(
                CATEGORIES.contains(&entry.category.as_str()),
                "{}",
                entry.id
            );
            assert!(!entry.auth_modes.is_empty(), "{}", entry.id);
            for companion in spec.companions {
                assert!(ids.contains(companion), "{} → {companion}", entry.id);
            }
            if let Some(url) = &entry.url {
                assert!(url.starts_with("https://"), "{url}");
            }
            // A fixed-core group never starts allowed.
            assert!(
                entry
                    .action_groups
                    .iter()
                    .all(|g| !(g.fixed_core && g.default_policy == GroupPolicy::Allow)),
                "{}",
                entry.id
            );
        }
        let gmail = &specs()[0].entry;
        assert_eq!(gmail.source, "library");
        assert!(
            gmail
                .action_groups
                .iter()
                .any(|g| g.id == "send" && g.fixed_core && g.default_policy == GroupPolicy::Ask),
            "the gate's groups, not a manifest's"
        );
        let drive = specs()
            .iter()
            .find(|s| s.entry.id == "google-drive")
            .unwrap();
        assert_eq!(
            drive.entry.starter_prompts.len(),
            4,
            "the manifest's prompts"
        );
    }

    #[test]
    fn intent_search_matches_every_word_title_first() {
        let entries = with_status(&[], 1);
        let find = |q: &str| -> Vec<String> {
            let words = tokens(q);
            let mut found: Vec<(u32, usize, &CatalogEntry)> = entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| Some((relevance(e, &words)?, i, e)))
                .collect();
            found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            found.iter().map(|(_, _, e)| e.id.clone()).collect()
        };
        assert_eq!(find("linear")[0], "linear");
        assert!(find("failed payments").contains(&"stripe".to_owned()));
        assert!(find("emails").contains(&"gmail".to_owned()));
        assert!(find("pull requests review").contains(&"github".to_owned()));
        assert_eq!(find("zebra quantum"), Vec::<String>::new());
    }

    #[test]
    fn status_is_read_in_the_space_and_curated_servers_claim_their_mcp_connections() {
        let views = [
            view("gmail:work", "app", "gmail", &[2]),
            view("mcp:linear-work", "mcp", "mcp", &[2]),
            view("mcp:internal", "mcp", "mcp", &[2]),
        ];
        let office = with_status(&views, 2);
        let get = |id: &str| office.iter().find(|e| e.id == id).unwrap();
        assert!(get("gmail").connected);
        assert_eq!(get("gmail").connection_ids, ["gmail:work"]);
        assert_eq!(get("linear").connection_ids, ["mcp:linear-work"]);
        assert_eq!(get("mcp").connection_ids, ["mcp:internal"]);
        assert!(!with_status(&views, 1).iter().any(|e| e.connected));
        assert_eq!(spec_id_of_connection("mcp:linear"), Some("linear"));
        assert_eq!(spec_id_of_connection("mcp:other"), Some("mcp"));
        assert_eq!(
            spec_id_of_connection("gmail:a@b.example.com"),
            Some("gmail")
        );
        assert_eq!(spec_id_of_connection("provider:server:claude"), None);
    }

    #[test]
    fn ranking_is_deterministic_refusals_first_then_companions_and_channels() {
        let views = [view("github:work", "app", "github", &[2])];
        let entries = with_status(&views, 2);
        let signals = SpaceSignals {
            refused: BTreeMap::from([("gmail", 3)]),
            used: BTreeMap::from([("github", 4)]),
            rooms: vec!["design-review".to_owned()],
        };
        let ranked = rank(&entries, &signals);
        let ids: Vec<&str> = ranked.iter().map(|s| s.entry.id.as_str()).collect();
        assert_eq!(ids[0], "gmail");
        assert!(ranked[0].reason.contains("3 times"), "{}", ranked[0].reason);
        assert!(!ids.contains(&"github"), "connected: never suggested");
        assert!(ids.contains(&"linear") && ids.contains(&"figma"), "{ids:?}");
        assert_eq!(rank(&entries, &signals), ranked, "the same every time");
        assert!(ranked.len() <= MAX_SUGGESTIONS);
        let fresh = rank(&with_status(&[], 1), &SpaceSignals::default());
        assert_eq!(fresh[0].entry.id, "gmail");
        assert_eq!(fresh[0].reason, "A popular first connection.");
    }

    #[test]
    fn starters_follow_the_space_s_connections() {
        let views = [
            view("gmail:work", "app", "gmail", &[1]),
            view("hands", "device", "hands", &[1]),
            view("slack:acme", "app", "slack", &[2]),
        ];
        let prompts = starters(&views, 1);
        assert_eq!(prompts.len(), 4);
        assert_eq!(prompts[0].connector, "gmail");
        assert_eq!(prompts[0].connection_id, "gmail:work");
        assert!(prompts.iter().all(|p| p.connector != "slack"));
    }
}
