# 0046. Connections: connectors own integrations, the runtime owns authority, the server composes

- Status: Proposed
- Date: 2026-12-16
- Builds on: [ADR 0007](0007-connectivity.md) (account sign-in), [ADR 0009](0009-mcp-settings-and-state-groundwork.md)
  (the MCP endpoint), [ADR 0020](0020-messaging.md) (messaging and sending behind an OK),
  [ADR 0021](0021-browser-chrome-and-mac-tools.md) and [ADR 0024](0024-mac-helper.md) (Chrome
  profiles, Hands), [ADR 0027](0027-agents-and-approvals.md) (one approval mechanism, the fixed
  core), [ADR 0028](0028-agent-model-providers.md) (model providers), [ADR 0041](0041-three-plane-infrastructure-ux.md)
  (the Connections plane), [ADR 0042](0042-microkernel-plugin-architecture.md) (built-in plugins),
  ADR 0043 (the GitHub bridge plugin) and
  [ADR 0045](0045-spaces-scopes-agents-and-turns.md) (Spaces and Scopes)
- Supersedes in part: ADR 0043, "Storage Split" (the bridge's connection rows move into the
  shared connection store, Section 2) and "Strictly inbound-only" (outbound actions are allowed,
  but only through the gate in Section 4)

## Context

The Connections screen shows one list: apps, MCP servers, AI accounts, browsers and computers,
each with a state (Connected, Needs you, Read only, Paused), its health ("Tried again 3 times",
"Last worked 6:40 AM"), its Space, what it may do (Allow, Ask me, Never), how many actions it
took this week, and which tasks wait on it. The server cannot answer any of this today, because a
connection does not exist as an object. Nine subsystems each keep their own record, their own
idea of "enabled" and their own health shape:

| Subsystem | Its record | Its on/off | Its health |
| --- | --- | --- | --- |
| Gmail (`services/messaging/gmail.rs`) | `gmail-<account>-refresh` secrets | none | an error string on the account |
| Slack (`services/messaging/slack*`) | one per workspace | none | none |
| WhatsApp, the assistant's number | daemon config | kill switch | none |
| Calendar (`services/calendar.rs`) | the Mac helper's EventKit | none | the helper's state |
| Chrome profiles (`services/chrome.rs`) | `chrome_devices` | owner pause, 10 minutes at most | `connected`, `seen` |
| Hands (`services/mac.rs`, `services/hands.rs`) | one helper URL in operator config | none | locked or idle |
| AI providers and pools (`/api/providers`, `/api/pools`) | provider instances | `enabled` | `health.auth`, `checked_at` |
| GitHub bridge (ADR 0043) | the plugin's own connections table | `enabled` | full `ConnectionHealth` |
| Loopback plugins and MCP switches (`/api/plugins/external`, `/api/switches`) | plugin rows, session-reported servers | `enabled`, a switch | none |

The closest thing to a combined view is the 11-item setup checklist (`GET /api/setup`). There is
no shared id space, no event stream, no per-connection policy (approvals key on agent and
`ActionKind`, not connection), no structured log of actions (`services/activity.rs` writes free
text), no `never` (fixed-core kinds mean "always ask", not "refuse"), and no Space isolation
(the `spaces` table exists, but the server never reads it, and nothing carries a `space_id`).

Adding a `connections` table plus OAuth, an MCP client, a policy engine and health tracking
inside `opensecond-server` would build all of this a second time. The two library families
already own those primitives, pinned in `Cargo.toml`:

- `opensecond/connectors` already has `opensecond-connector-core` (`TenantKey`, `ScopeId`,
  `ConnectorManifest`, `ConnectionHealth`, the `IngestConnector`, `ActionConnector`,
  `StateStore` and `SecretStore` traits), `-runtime` (leases, backoff, `AuthExpired`
  quarantine), `-sqlite`, `-mcp` (a Streamable HTTP client with SSE responses), `-oauth`
  (PKCE, refresh locks, `OAuthTokenStore`), `-gmail`, `-google-calendar`, `-outlook`, `-slack`
  and `-github`.
- `opensecond/runtime` already has `opensecond-capability` (`ReferenceMonitor` with
  `Decision::{Allow, Deny, Elevate}`, `PolicyTable` with a fixed core that cannot be loosened,
  single-use elevations bound to a payload digest), `opensecond-rebac` (relationship-based access)
  and `opensecond-vault` (sealed secrets).

A second copy in the server would drift from the libraries, would be untestable outside it, and
would tie every connector fix to an app release. The libraries need a few more pieces (Section
2), and the server needs a thin layer that joins them to the product's own ideas: Spaces, tasks,
approvals, Needs you and the morning brief.

## Decision

Connections are built in three layers. Each layer owns a fixed set of responsibilities and knows
nothing about the layer above it.

```
+---------------------------------------------------------------------------+
| Layer 3  opensecond-server: product composition only                      |
|   /api/connections (composite view + SSE)   /api/spaces   /mcp/external    |
|   ConnectionGate: lifecycle -> Space -> policy -> execute -> action_ledger |
|   AuthExpired -> Needs you; dependency_links; pause and resume of steps   |
+-------------------+-------------------------------+-----------------------+
                    | uses                          | uses
+-------------------v-------------+   +-------------v-----------------------+
| Layer 1  opensecond/connectors  |   | Layer 2  opensecond/runtime         |
|  apps + MCP, lifecycle, health, |   |  opensecond-capability  (policy)    |
|  OAuth 2.1 + DCR, catalog,      |   |  opensecond-rebac       (Spaces)    |
|  tool-group classification      |   |  opensecond-vault       (secrets)   |
+---------------------------------+   +-------------------------------------+
        Layers 1 and 2 never depend on each other or on Layer 3.
```

### Section 1. Layer 1: `opensecond/connectors` owns every external app and MCP server

**What it owns.** Every integration with something outside the owner's devices:
`opensecond-connector-{core, runtime, sqlite, mcp, oauth, gmail, google-calendar, outlook, slack,
github}`. A new app becomes a new crate there, never a module in the server.

**Connection lifecycle metadata (Library Track 1A).** `opensecond-connector-core` gains one record
per configured connection, stored by the existing `StateStore` family (`-sqlite` schema v2, and
the server's `sqlx` adapter from ADR 0043):

```rust
pub struct ConnectionRecord {
    pub key: TenantKey,                     // opaque scope + connection_id, e.g. "gmail:work"
    pub connector_id: String,               // manifest id: "gmail", "mcp", "slack", ...
    pub account: Option<String>,            // "jordan@northwind.example.com", a workspace name
    pub label: Option<String>,              // "Work", "Personal"
    pub scope: ResourceScope,               // which folders, labels, channels or repos it reads
    pub auth: AuthState,                    // Connected | Expired { since } | NeedsSetup
    pub paused_at: Option<Timestamp>,
    pub paused_by: Option<String>,          // opaque principal id
    pub snoozed_until: Option<Timestamp>,   // "Remind me tonight"
    pub health: ConnectionHealth,           // the existing struct, now for every connector
    pub tool_groups: Vec<ToolGroupBinding>, // tool name -> group, see below
}
```

`opensecond-connector-runtime` already quarantines a connection on `AuthExpired`. It now also
writes `auth = Expired` and emits a `LifecycleEvent` (`AuthExpired`, `Recovered`,
`HealthChanged`, `Paused`, `Resumed`) through a `LifecycleSink` trait. A paused connection gets
no polling, no webhooks and no action calls from the runtime. Signing in again replaces only the
token: the record, its groups and the policy that Layer 2 holds for it stay.

**Discovery and catalog.** An optional `DiscoveryConnector` trait returns
`DiscoverySummary { groups: Vec<ResourceGroup { kind, count, sample }> }` ("12 devices in 5
rooms", "Documents and Receipts folders"). `ConnectorManifest` gains `category`,
`auth_modes` (`OAuth`, `ApiKey`, `None`, `LocalHandoff`), `action_groups` (id, label, kind,
default policy) and `starter_prompts`. A `catalog()` function lists every manifest plus curated
entries for known remote MCP servers.

**MCP client.** `opensecond-connector-mcp` already speaks Streamable HTTP with SSE responses. It
gains:

- a local `stdio` transport behind a `ProcessLauncher` trait, so the caller (the server) decides
  how and where the process runs;
- MCP authorization: protected-resource metadata (RFC 9728), authorization-server metadata (RFC
  8414), dynamic client registration (RFC 7591), then the authorization-code flow with PKCE
  `S256` and a resource indicator (RFC 8707) through `opensecond-connector-oauth`;
- `classify_tool(&McpToolDefinition) -> ToolGroup`, deterministic from the annotations:
  `readOnlyHint == true` (and no `destructiveHint == true`) → `Read`; `destructiveHint == true` →
  `Delete`; anything else, missing annotations included → `Change`. The group's default policy is
  `Allow` for `Read` and `Ask` for `Change` and `Delete`. The tool-list hash that the crate
  already computes triggers reclassification whenever the server's tools change.

**What it never knows.** `TenantKey` and `ScopeId` stay opaque strings. The library has no idea of
Spaces, Scopes, tasks, approvals, Needs you, AI providers, Chrome or Hands. It never decides
whether an action is allowed. It reports what a tool does (its group) and runs it when asked.

### Section 2. Layer 2: `opensecond/runtime` owns authority, isolation and secrets

These rules apply in the same way to every engine that runs a turn (Claude Code, Codex and the
ACP agent, ADR 0028 and 0037). No engine can call a connection's tool without passing them.

**`opensecond-capability` (Library Track 1B).** Policy becomes explicit per connection and group:

```rust
pub enum GroupPolicy { Allow, Ask, Never }
pub struct ConnectionRule { pub connection: String, pub group: String, pub policy: GroupPolicy }
```

`PolicyTable` takes `ConnectionRule`s next to its `EffectClass` rules, and `EffectRequest`
carries `connection` and `group`. `ReferenceMonitor::evaluate` maps `Allow` to
`Decision::Allow`, `Ask` to `Decision::Elevate` (the existing single-use elevation bound to the
payload digest) and `Never` to `Decision::Deny(DenyReason::Never)`, a new variant. The fixed core
is not bypassable. A connection rule may make a fixed-core effect stricter (`Never`) but never
looser: `PolicyTable::validate` rejects `Allow` on payments, sending as the owner, credentials and
installs, so a tampered table cannot deserialize. An owner's standing OK (today's
`sendWithoutOk`) stays an explicit `CapabilityGrant` with a use limit, never a rule.

**`opensecond-rebac`.** The schema gains `connection`, `chrome_profile`, `device` and
`provider_account` types, each with a `space` relation and a computed `usable_from = space`.
Binding a connection to the Work Space writes `connection:gmail:work#space@space:work`. "All
Spaces" is an explicit tuple per Space, not a wildcard, so creating a Space never widens anything.
Space bindings live here only, never as a column in the connectors store or in the server.

**`opensecond-vault`.** It seals every connection secret: OAuth refresh and access tokens, MCP
client registrations and API keys. The server implements the connectors' `SecretStore` and
`OAuthTokenStore` traits over it in a thin adapter, so `opensecond-connector-oauth`'s own
envelope cipher is not used and the vault is the one key hierarchy.

### Section 3. Layer 3: `opensecond-server` composes and adds nothing else

The server owns no connector table, no OAuth code and no policy logic. It owns four things.

**1. The composite view.** `services::connections` merges three sources into one list. It reads
them and keeps no copy:

| Source | Read from | `kind` |
| --- | --- | --- |
| Apps and MCP servers | the connectors store (Section 1) | `app`, `mcp` |
| AI accounts and failover pools | `services::providers`, `/api/pools` data | `ai` |
| Local devices | Chrome profiles, the Mac helper and Hands | `device` |

A state is computed in one place: `paused_at` set → `paused`; `auth = Expired` or health `Down`
→ `needs_you`; every write group on `Never` → `read_only`; a device seen in the last hour but not
connected → `asleep`; otherwise `connected`. Pause for providers and devices is stored by their
own subsystem (provider `enabled`, a Chrome pause with no 10-minute cap), and the view shows it
the same way.

**2. One dispatch gate.** Every MCP tool call that touches a connection (connector and MCP tools,
Chrome, Hands, `slack_send`, `whatsapp_send`) goes through `ConnectionGate::dispatch`, in this
order, with no other path:

1. **Lifecycle.** Paused → refused with `connection_paused`. Auth expired → refused with
   `connection_auth_expired`, and a Needs-you item exists (item 3).
2. **Space.** `opensecond-rebac` checks `usable_from` for the Space of the calling Scope (ADR
   0045). A Work room never reaches a Personal Gmail or Chrome profile.
3. **Policy.** `ReferenceMonitor::evaluate`. `Elevate` becomes an approval in Needs you
   (ADR 0027), and the call resumes when it is granted. `Deny` is final.
4. **Execute** through the connector, the MCP client or the device.
5. **Ledger.** An append-only `action_ledger` row for every decision, refusals included.

**3. Workflow glue.** `LifecycleEvent::AuthExpired` creates one Needs-you item per connection
(`kind = connection_auth`, snoozable through `snoozed_until`). `dependency_links` record which
tasks, plan steps and routines need which connection. When a connection goes down, the server
blocks the dependent steps with a structured reason, projects the impact on the next morning brief
("will skip your meetings"), and on `Recovered` resumes exactly the steps it blocked.

**4. The inbound gateway.** `/mcp/external` lets outside AI apps (Claude, ChatGPT, Cursor) use
the assistant. It publishes protected-resource metadata that names the account directory
(Clerk-anchored, ADR 0007) as its authorization server, accepts only tokens whose audience is this
resource, and sends every tool call through the same gate and ledger with `inbound_client` set.

### Section 4. Contracts

**HTTP.** All bodies are camelCase JSON, as in `opensecond-api`.

| Route | Purpose |
| --- | --- |
| `GET /api/connections?space=&kind=` | the composite list and the KPIs |
| `GET /api/connections/events` | SSE: `connection.changed`, `connection.removed`, `connection.flow`, `connection.auth_expired`, `connection.recovered` |
| `GET /api/connections/{id}` | one connection, with `groups`, `discovery` and `impact` |
| `PATCH /api/connections/{id}` | `label`, `paused`, `snoozedUntil`, `spaces`, `scope`, `groups` |
| `DELETE /api/connections/{id}` | disconnect: revoke at the provider when it supports that, delete the secrets, keep the ledger |
| `POST /api/connections/{id}/reauth` | start a sign-in flow: `{ flowId, authorizeUrl }` |
| `GET /api/connections/{id}/activity?before=` | that connection's ledger rows, newest first |
| `POST /api/connections/mcp/probe` | `{ url }` or `{ command, args, env }`: metadata and tools, nothing saved |
| `POST /api/connections/mcp` | add an MCP server: `201` with the view, or `202` with a flow |
| `GET, POST /api/spaces`, `PATCH, DELETE /api/spaces/{id}` | Spaces; the Personal Space cannot be deleted |

```json
{
  "connections": [{
    "id": "gmail:work", "kind": "app", "connector": "gmail",
    "label": "Work", "account": "jordan@northwind.example.com", "spaces": ["work"],
    "state": "needs_you", "auth": "expired", "paused": null, "snoozedUntil": null,
    "health": { "status": "down", "lastOkAt": "2026-12-16T06:40:00-05:00",
                "consecutiveFailures": 3, "nextRetryAt": null, "lastError": "invalid_grant" },
    "groups": [{ "id": "read", "label": "Search and read", "policy": "allow", "tools": 6 }],
    "scope": ["label:Receipts"], "actionsThisWeek": 41,
    "dependents": { "tasks": 2, "steps": 1, "routines": 1 }
  }],
  "kpis": { "connected": 9, "needsYou": 1, "actionsThisWeek": 214,
            "sentWithoutOk": 0, "sentUnderStandingOk": 3 }
}
```

`PATCH` answers `409 fixed_core` when a group of a fixed-core effect is set to `allow`, and `422`
for an unknown group. A probe of a remote URL requires `https` and refuses private and link-local
addresses. A `stdio` command is an install, so it always asks the owner. A probe answers
`{ serverInfo: { name, version }, auth: "oauth" | "api_key" | "none", tools: [{ name, group }],
groups: [{ id, tools, defaultPolicy }] }`.

**`action_ledger`.** Append-only: `BEFORE UPDATE` and `BEFORE DELETE` triggers abort. An Ask
writes an `asked` row, and its execution writes a second row.

```sql
CREATE TABLE action_ledger (
  id             INTEGER PRIMARY KEY,
  at_ms          INTEGER NOT NULL,
  connection_id  TEXT    NOT NULL,
  kind           TEXT    NOT NULL CHECK (kind IN ('app','mcp','ai','device')),
  action_group   TEXT    NOT NULL,              -- read, change, delete, send, pay
  tool           TEXT    NOT NULL,
  space_id       TEXT    NOT NULL,
  scope_id       TEXT,
  task_id        TEXT,
  agent_id       TEXT    NOT NULL,
  inbound_client TEXT,                          -- set for /mcp/external calls
  decision       TEXT    NOT NULL CHECK (decision IN
                   ('allowed','asked','approved','declined','never','paused','auth_expired','space_denied')),
  approval_id    TEXT,
  standing_ok    INTEGER NOT NULL DEFAULT 0,
  as_owner       INTEGER NOT NULL DEFAULT 0,    -- sent in the owner's name
  outcome        TEXT    CHECK (outcome IN ('ok','error')),
  error          TEXT,
  payload_digest BLOB                           -- SHA-256 of the canonical payload, never the payload
);
CREATE INDEX action_ledger_by_connection ON action_ledger (connection_id, at_ms);
CREATE INDEX action_ledger_by_time ON action_ledger (at_ms);
```

`sentWithoutOk` counts `as_owner = 1 AND decision = 'allowed' AND standing_ok = 0`, and
`sentUnderStandingOk` counts the same rows with `standing_ok = 1`. The strip shows both, so the
standing-OK sends are never hidden behind a zero.

**`dependency_links`.**

```sql
CREATE TABLE dependency_links (
  subject_kind    TEXT    NOT NULL CHECK (subject_kind IN ('task','plan_step','routine')),
  subject_id      TEXT    NOT NULL,
  connection_id   TEXT    NOT NULL,
  capability      TEXT    NOT NULL,             -- an action group or a plugin capability (ReadCalendar)
  origin          TEXT    NOT NULL CHECK (origin IN ('declared','observed')),
  created_at_ms   INTEGER NOT NULL,
  last_used_at_ms INTEGER,
  PRIMARY KEY (subject_kind, subject_id, connection_id, capability)
);
CREATE INDEX dependency_links_by_connection ON dependency_links (connection_id);
```

The gate writes `observed` links when a call that succeeded carries a task or plan step. Routines
`declare` theirs from plugin capabilities (the briefings plugin's `ReadCalendar` links to the
calendar connections in its Space). A step the gate blocks gets `blocked_reason =
connection:<id>`. `Recovered` resumes only steps whose reason is still that value.

### Section 5. Moving today's integrations

- **Gmail.** `services/messaging/gmail.rs` is replaced by `opensecond-connector-gmail`. A one-time
  migration moves each `gmail-<account>-refresh` secret into the vault-backed `OAuthTokenStore`
  under `gmail:<account>`, and the history id into the connector cursor table. The scope stays
  `gmail.readonly`, and the tool names stay the same. The old module is deleted in the same PR.
- **Slack.** The same move onto `opensecond-connector-slack`, one connection per workspace.
- **Calendar.** The Mac helper's EventKit calendar stays a capability of the Hands `device` row,
  labeled "through your Mac". Google Calendar and Outlook are new `app` connections
  (`-google-calendar`, `-outlook`). The calendar tools take a connection, and the Mac is used only
  when none is bound in the Space. No data moves.
- **`whatsapp_send`.** The assistant's own number stays a server-side executor, but its
  connection record (`whatsapp:assistant`, groups `read` and `send`) lives in the connectors
  store under a manifest the server registers. Every send passes the gate. `send` is a fixed-core
  effect, so `Ask` is its loosest rule, and standing OKs show up as `standing_ok` rows. Sending as
  the owner through WhatsApp Web stays off (`NoWhatsAppWeb`), and the row shows `read_only`. A
  library connector can later replace the executor without changing the connection id.
- **The GitHub bridge (ADR 0043).** Its connection rows move into the shared store, and its routes
  stay as aliases for one release.

### Section 6. Rollout

| Step | Where | What lands |
| --- | --- | --- |
| Library Track 1A | `opensecond/connectors` | `ConnectionRecord`, `LifecycleSink`, `DiscoveryConnector`, manifest catalog fields, MCP `stdio`, RFC 9728/8414/7591 auth, `classify_tool` |
| Library Track 1B | `opensecond/runtime` | `GroupPolicy` and `ConnectionRule`, `DenyReason::Never`, fixed-core validation, ReBAC `connection`/`device` types |
| Server PR 1: Foundation | this repository | pin bumps; `services::connections` and `GET/PATCH /api/connections` with SSE; `/api/spaces`; vault-backed stores; `ConnectionGate` on Chrome, Hands, `slack_send`, `whatsapp_send` and the GitHub bridge; `action_ledger` and KPIs; `AuthExpired` → Needs you with snooze |
| Server PR 2: MCP, native connectors, Codex sign-in | this repository | MCP probe and add (remote and `stdio`), sign-in flows as jobs, per-group policy; Gmail and Slack moved onto the library; Google Calendar and Outlook; `SetupEngine::Codex` running `codex login` with typed errors, and picking a Space before any sign-in |
| Server PR 3: Dependency links | this repository | `dependency_links`, blocking and resuming steps, brief impact, `dependents` and `impact` in the view |
| Server PR 4: Inbound MCP and catalog | this repository | `/mcp/external` with protected-resource metadata and per-client revocable tokens; the Browse catalog, "Requested by you", suggestions ranked from the ledger, "Try asking" starters |

Each server PR waits for the library revisions it pins, and each one deletes the code it replaces
in the same PR.

## Consequences

### Positive

- One id, one state and one health shape for every connection, so each badge, KPI and Needs-you
  item comes from data the server already holds.
- One choke point. A tool cannot reach an outside system without lifecycle, Space and policy
  checks, and every decision leaves a ledger row. The honest "sent without your OK" number comes
  straight from that ledger.
- Connector, OAuth and MCP fixes ship in the libraries and are tested there, with no app release.
  Other hosts of the libraries get the same behavior.

### Negative

- Two library tracks must land before the server can start, and every server PR depends on a pin
  bump.
- The composite view reads three sources on each request. The SSE stream and a short in-memory
  cache keep this cheap, but there is no single SQL query for the list.
- MCP annotations are hints from the remote server. A server that marks a write as read-only
  gets `Allow` by default. The owner chose to add that server, the Space check still applies, the
  ledger records the call, and the owner can set every group to `Ask`.

### Risks and guardrails

1. **Policy drift between engines.** Policy is checked only in the gate, never in an engine's own
   permission mode, and a test lists every connection-bound tool and asserts it is routed through
   `ConnectionGate`.
2. **Ledger growth.** Rows hold digests, not payloads, so a row is a few hundred bytes. The table
   stays strictly append-only; retention, if it is ever needed, is a later ADR.
3. **Resuming the wrong step.** Only steps whose structured reason is still `connection:<id>`
   resume. A step the owner changed in the meantime stays as the owner left it.
