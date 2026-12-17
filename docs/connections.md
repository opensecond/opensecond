# Connections

OpenSecond connects external apps, MCP tool servers, AI model providers, and local browser or desktop devices through a unified three-layer architecture ([ADR 0046](adr/0046-connections-architecture.md), [architecture](architecture.md), [API reference](api.md), [CLI reference](cli.md)).

## The Three Layers

1. **Catalog, Spaces & State (`ConnectionService`):**
   - `GET /api/connections` merges external apps, MCP servers, AI providers/failover pools, paired Chrome profiles, and the macOS helper into one list, while `GET /api/connections/catalog` (with `/api/connections/suggestions` and `/api/connections/requests`) powers searchable discovery across built-in connectors and curated MCP integrations.
   - `GET /api/connections/{id}` returns connection health, Space bindings, dependent task counts, and live upstream discovery summaries (`discovery`) where supported (`imap`, `google-drive`).
   - **Spaces (ReBAC):** Every connection is bound to one or more Spaces (`/api/spaces`), defaulting to the owner's Personal Space. Rooms and tasks belong to a Space; calls targeting a connection outside the caller's Space are denied (`connection_space_denied`) and logged.

2. **Policy Gate & Action Ledger (`ConnectionGate`):**
   - Each connector defines explicit action groups (`read`, `change`, `send`, `share`, `delete`, `pay`) with per-group policies (`Allow`, `Ask me`, `Never`) updated via `PATCH /api/connections/{id}`.
   - **Fixed-core safety rules:** High-risk groups — such as sending email or chat as the owner (`as_owner`), external file sharing, permanent deletion, or payments — start as `Ask me` or `Never` and cannot be loosened to `Allow` (`409 Conflict`).
   - **Audit trail:** Every gated invocation records an immutable entry in `action_ledger` (`GET /api/connections/{id}/activity`), distinguishing autonomous or standing-permission executions (`sentUnderStandingOk`) from unapproved attempts (`sentWithoutOk`). Disconnecting deletes secrets and Space bindings while preserving ledger history.

3. **Auth Broker & Secret Vault (`opensecond-vault`):**
   - OAuth 2.0 PKCE tokens, refresh tokens, bring-your-own OAuth client secrets, MCP bearer credentials, and app-specific passwords are stored encrypted inside `opensecond-vault` and never appear in `connector_connections.config`, API responses, or logs.

---

## External Apps

| Connector | Prefix / ID | Auth & Setup | Capabilities & Notes |
| --- | --- | --- | --- |
| Gmail | `gmail:<account>` | PKCE OAuth (`POST /api/connections/oauth/start`), BYO Google client supported | Multi-account email reading, triage, and opt-in `send` behind fixed-core `Ask` |
| IMAP / SMTP | `imap:<account>` | `POST /api/connections/imap` with `gmail`, `icloud`, `fastmail`, or `custom` presets | TLS-only (`implicit` or `starttls`), vault-sealed app password, upstream folder discovery, folder `scope` filtering, optional SMTP sending (`as_owner`) |
| Google Calendar | `google-calendar:<account>` | PKCE OAuth via Auth Broker | Multi-account cloud calendar (`read` / `change`); preferred over local helper calendar in bound Spaces |
| Outlook / Microsoft 365 | `outlook:<account>` | Microsoft OAuth via Auth Broker | Graph mail and calendar with opt-in `Mail.Send` |
| Google Drive | `google-drive:<account>` | PKCE OAuth (`drive.readonly` default; opt-in `write: true`), BYO client supported | Pre-sign-in `spaces` & folder `scope` filtering, upstream folder discovery, `gdrive_*` tools (`delete` defaults to `Never`) |
| Slack | `slack:<workspace>` | OAuth / workspace token | Channel reads and owner-attributed sends (`send` fixed-core `Ask`) |
| GitHub | `github:<connection>` | Connector bridge plugin | Issues, PRs, repositories via plugin bridge |
| WhatsApp | `whatsapp:assistant`, `whatsapp:owner` | Linked companion device / Web | Assistant inbox replies vs owner-attributed sends |

### Example: Adding a Scoped IMAP Mailbox

`POST /api/connections/imap` validates credentials over TLS before sealing the password in the vault:

```json
{
  "preset": "fastmail",
  "username": "alex@example.com",
  "appPassword": "app-specific-password-here",
  "label": "Work Receipts",
  "spaces": [1],
  "scope": { "folders": ["INBOX", "Receipts"] }
}
```

You can narrow or update `scope`, pause state, Space bindings, or Needs-you snooze later via `PATCH /api/connections/{id}`.

---

## Outbound MCP Client Host & Inbound Gateway

- **Outbound MCP Client Host:** Probe any remote HTTPS MCP server (`POST /api/connections/mcp/probe`) and register it (`POST /api/connections/mcp`). OpenSecond discovers upstream tools, hashes and classifies them into gate groups, handles OAuth Dynamic Client Registration / PKCE or API keys in the vault, and gates local `stdio` commands behind owner installation approval. All agent calls flow through `mcp_call` and the policy gate.
- **Inbound MCP Gateway (`/mcp/external`):** Exposes OpenSecond safely to external MCP clients with RFC 9728 OAuth protected-resource discovery (`/.well-known/oauth-protected-resource` and `/.well-known/oauth-protected-resource/mcp/external`) and per-client revocable bearer grants (`/api/connections/inbound`, `DELETE /api/connections/inbound/{id}`).

---

## Model providers

Configured coding-agent and model providers (`Claude`, `Codex`, `Antigravity`, `OpenAI`, `DeepSeek`, `OpenRouter`, `Ollama`) and multi-account failover pools (`/api/pools`) are managed through `/api/providers`, `/api/agent/provider`, `/api/runners/{machine}/setup-engine`, and `/api/pools`, appearing as `ai` connections (`provider:<device>:<id>` and `pool:<id>`) in the unified view.

---

## Local Devices (`Chrome` & `Hands`)

- **Chrome Profiles (`chrome:<profile id>`):** Pair real browser sessions using the OpenSecond Chrome extension (`/api/chrome`, `/api/chrome/ws`, `/chrome/pair`).
- **Chrome `Local State` Profile Discovery (`GET /api/chrome/discovered`):** Reads Chromium-family `Local State` (`profile.info_cache`) read-only across the server host and connected runners (`GET /chrome/profiles` for Chrome, Chromium, Brave, and Arc on macOS, Linux, and Windows). Only safe metadata — browser kind, profile directory key (`Default`, `Profile 1`), display name, signed-in Google email if present, and active/default markers — is parsed; cookies, tokens, passwords, and encryption keys are never inspected. Discovered entries are cross-referenced with paired `chrome_devices` rows (`paired`, `profileId`, `connectionId`) so clients can offer one-click pairing without guessing profile names.
- **Hands / Mac Helper (`hands`):** Local macOS desktop helper ([mac-helper](mac-helper.md), `/api/mac`) providing macOS Calendar/Reminders fallback and keeping local browser extension builds synchronized.

---

## Dependencies, Health & Auto-Resume

- **Dependency Links:** Active tasks and scheduled routines record their connection dependencies in `dependency_links` (`GET /api/connections/{id}/dependencies`, included in `GET /api/connections/{id}` `impact`).
- **Auth Expiry, Snooze & Recovery:** When an upstream call fails with `AuthExpired`, the connection transitions to `expired`, emits a **Needs you** alert (snoozable via `snoozedUntil` on `PATCH /api/connections/{id}`), and automatically pauses dependent tasks. Reconnecting (`POST /api/connections/{id}/reauth`, `GET /api/connections/oauth/callback`, or updating credentials) marks the connection healthy, emits lifecycle events on `/api/connections/events`, and resumes waiting work.
