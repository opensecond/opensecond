# Architecture decision records

One file per decision, numbered. Once accepted, a decision is never rewritten: a later ADR
supersedes an earlier one and says so. Until the first release, wording and naming fixes to an
accepted ADR are allowed; a changed decision still needs a new ADR. Format:
[MADR](https://adr.github.io/madr/) light: Context, Decision, Consequences.

| ADR | Title | Status |
| --- | --- | --- |
| [0001](0001-workspace-and-quality-bar.md) | Workspace layout and quality bar | Accepted |
| [0002](0002-rust-server.md) | The server: axum, SeaORM on SQLite, opaque device tokens | Proposed; superseded in part by 0036 |
| [0003](0003-monorepo-layout.md) | Monorepo layout: Rust, mobile, web and shared packages | Accepted |
| [0005](0005-releases-and-updates.md) | Releases and updates: semver and build, signed on the Mac, a private feed | Proposed; superseded in part by 0032 |
| [0006](0006-report-webview.md) | Reports in a web view: gpui-webview, on macOS only | Superseded by 0040 |
| [0007](0007-connectivity.md) | Connectivity: direct routes first, our relay last, and account sign-in | Accepted; superseded in part by 0048 |
| [0008](0008-end-to-end-encryption.md) | End-to-end encryption: sealed sessions between devices and machines | Proposed; superseded in part by 0048 |
| [0009](0009-mcp-settings-and-state-groundwork.md) | The MCP endpoint, the settings actions and the state's sections: one registry each | Proposed |
| [0010](0010-chat-files-history-and-health.md) | The chat's files, history pages, and the server's health | Proposed; superseded in part by 0048 |
| [0011](0011-push-sign-in-status-and-secret-links.md) | Push, the sign-in status and secret links; no Sign in with Apple | Proposed |
| [0012](0012-mac-helper-backup-and-builds.md) | The Mac helper, the backup and the newest builds; no Sparkle feed | Proposed |
| [0013](0013-coding-thread-app.md) | The coding-thread app: followed over MCP, polled into the threads table | Proposed |
| [0014](0014-agent-runtime-and-wake-rule.md) | The agent runtime: a CLI session per room, the wake rule, and the assistant's own tools | Proposed |
| [0015](0015-tasks-projects-and-plan.md) | Tasks, projects, areas and the plan: one transaction per change, rules in the core | Proposed |
| [0016](0016-memory-and-recall.md) | Memory: facts in files, quick notes, learning from corrections, and recall over FTS5 and vectors | Proposed |
| [0017](0017-runners-machines-and-accounts.md) | Runners on other machines: their sessions, machines, accounts and jobs | Proposed; superseded in part by 0047 |
| [0018](0018-workers-ultra-and-guard-rails.md) | Workers, ultra runs and the guard rails: a CLI session per task, a gate per step, one OK per job | Proposed; superseded in part by 0047 |
| [0019](0019-calls-voice-calendar-and-health.md) | Calls, voice, the calendar, and health from the owner's devices | Proposed |
| [0020](0020-messaging.md) | Messaging: Slack, Gmail, voice notes, the assistant's own WhatsApp number, and sending as the owner behind an OK | Proposed |
| [0021](0021-browser-chrome-and-mac-tools.md) | The browser the assistant drives, the owner's Chrome profiles and the Mac tools | Proposed |
| [0022](0022-side-apps.md) | The side apps: parties, the off-the-record room and family members' rooms | Proposed |
| [0023](0023-browser-extension.md) | The browser extension: in the repository, in TypeScript, its own protocol, updated from the owner's server | Proposed |
| [0024](0024-mac-helper.md) | OpenSecond Hands: the Mac helper as its own app, in Rust over objc2 | Proposed |
| [0027](0027-agents-and-approvals.md) | Agents and approvals: configured assistants, one approval mechanism, and a fixed core | Proposed |
| [0028](0028-agent-model-providers.md) | The agent's model provider: chosen from the apps, handed to the CLI in its environment | Proposed; superseded in part by 0047 |
| [0029](0029-openai-bridge.md) | The OpenAI bridge: Anthropic's Messages API on loopback, answered by a Chat Completions endpoint | Proposed |
| [0030](0030-the-hut-inside-the-app.md) | The server inside the app: the desktop app runs the server on its own computer | Proposed |
| [0031](0031-extension-on-the-chrome-web-store.md) | The browser extension on the Chrome Web Store: one listing every server pairs with | Proposed |
| [0032](0032-github-releases.md) | GitHub releases: built in CI, signed for macOS on the Mac, versions from the tag | Accepted; superseded in part by 0039 |
| [0033](0033-the-runner-in-rust.md) | The runner in Rust, driving Claude Code through its command line | Proposed |
| [0034](0034-memory-for-shipping.md) | Memory for shipping: a profile in the prompt, facts with provenance and time, trusted writes, real forgetting and an eval | Proposed |
| [0035](0035-task-plans.md) | Task plans: a task's steps, ticked by its agent as it goes, a row per step | Proposed; superseded in part by 0044 |
| [0036](0036-restarts-keep-turns.md) | Restarts keep the person's turns: drain on shutdown, mark and replay | Proposed |
| [0037](0037-workers-on-the-acp-agent.md) | Workers on the ACP agent: the same worker, the same steps, the same gate | Proposed; superseded in part by 0047 |
| [0038](0038-conversation-tree-and-hut-execution.md) | One conversation tree: rooms, task threads, a glass-box trace, and any machine's turns | Accepted; superseded in part by 0045 |
| [0039](0039-static-release-feeds.md) | Static release feeds on opensecond.ai | Accepted |
| [0040](0040-electron-desktop-and-design-system.md) | Electron desktop and foundational Design System | Accepted |
| [0041](0041-three-plane-infrastructure-ux.md) | Three-plane desktop infrastructure UX: Machines, Activity, Connections, and System Health | Accepted |
| [0042](0042-microkernel-plugin-architecture.md) | Microkernel and built-in plugin architecture (with Focus as inaugural plugin) | Proposed |
| [0043](0043-jisr-connector-bridge.md) | Jisr external connector bridge (`opensecond-plugin-connectors`) | Proposed |
| [0044](0044-unified-session-execution.md) | One session primitive: a device, a workspace and a policy, and one list of the work going on | Proposed |
| [0045](0045-spaces-scopes-agents-and-turns.md) | Spaces, Scopes, Agents and turns: one ontology, `opensecond-scope` and `opensecond-agent-turn`, a static prompt prefix, and Slack-style Channels | Proposed |
| [0046](0046-connections-architecture.md) | Connections: connectors own integrations, the runtime owns authority, the server composes | Proposed |
| [0047](0047-compute-routing-and-space-scoped-agents.md) | Compute routing and Space-scoped Agents: Team Leads, unified Task Workers, opensecond-compute and quota-aware swarming | Proposed |
| [0048](0048-local-first-mirror-and-5g-transport.md) | Local-First Client Mirror, Cursor Delta Sync, and 5G Transport Architecture | Proposed |
| [0049](0049-client-microkernel-and-modular-packages.md) | Client Microkernel and Modular TypeScript Packages | Proposed |
| [0050](0050-client-engine-modularization.md) | Client Engine Modularization: 4-Layer DAG, Port Interfaces, Lazy Chunking, and Preloading | Accepted |
| [0051](0051-client-extension-host-sdk.md) | Client Extension Host SDK and Vertical-Slice Extensions | Accepted |
