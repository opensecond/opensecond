# Desktop Parity Matrix (Electron Cutover)

This matrix inventories every screen, store slice, keyboard shortcut, menu item, deep link, and native capability implemented in `apps/desktop` (`@opensecond/desktop`) across Phases 1–6.

## 1. Primary Views & Secondary Windows

| Historical Module | Surface / Route | Desktop Target | Phase |
| --- | --- | --- | --- |
| `window.rs`, `sidebar.rs`, `sidebar_ember.rs`, `sidebar_places.rs`, `sidebar_agents.rs`, `sidebar_views.rs` | Main window shell, resizable sidebar (`190..420px`, default `260px`), assistant status row, pinned views, rooms, projects, goals, agents, More fold | `WorkspaceShell` + `SplitPane` + sidebar modules | Phase 1 (shell preview) -> Phase 2 (full) |
| `chat/*`, `message.rs`, `message_menu.rs`, `quote.rs`, `prose.rs`, `refs.rs` | Flagship Chat room (`Page::Room`) | Workspace Chat view | Phase 1 (preview) -> Phase 2 (full) |
| `report.rs`, `report/*` | Resizable HTML Report panel (`MIN_PANEL=380`, `MIN_CHAT=360`, `46%` default, expandable full pane) | Sandboxed `<iframe>` report pane inside `SplitPane` | Phase 2 |
| `spotlight.rs` | `Cmd/Ctrl+K` quick jump across rooms, tasks, projects, goals, people, sessions, settings | `SpotlightDialog` | Phase 2 |
| `needs/*` | `Page::Needs` board grouped by urgency / decide-by day + inline decision cards | `NeedsView` | Phase 3 |
| `tasks/*` | `Page::Tasks` list, filter bar, saved views, swipe/quick actions, New Task sheet | `TasksView` | Phase 3 |
| `task_page/*` | `Page::Task(TaskId)` ticket details, interactive plan checklist, runs, files, reply/actions | `TaskDetailView` | Phase 3 |
| `sessions/*`, `track_session.rs` | `Page::Sessions`, `Page::Session(SessionKey)`, New Session sheet, Track as Task sheet | `SessionsView` & `SessionDetailView` | Phase 3 |
| `approvals/*` | `Page::Approvals`, `Page::Approval(ApprovalId)` inbox and payload inspection | `ApprovalsView` & `ApprovalDetailView` | Phase 3 |
| `places/project.rs`, `places/goal.rs`, `places/person.rs` | `Page::Project`, `Page::Goal`, `Page::Person` detail pages | `Places` views | Phase 4 |
| `places/report.rs` | `Page::Report` weekly summary report | `WeeklyReportView` | Phase 4 |
| `machines/*`, `add_hut.rs` | `Page::Machines` servers & runners status + Add machine sheet | `MachinesView` | Phase 4 |
| `working/*` | `Page::Environment`, `Page::Jobs`, `Page::Job` | `WorkingViews` | Phase 4 |
| `scheduled/*` | `Page::Scheduled` cron jobs, check-ins, watches | `ScheduledView` | Phase 4 |
| `chat/node_details.rs` | `Page::NodeDetails` distilled card & sideways links | `NodeDetailsPane` | Phase 4 |
| `settings/*`, `settings_more.rs`, `look.rs`, `qr.rs`, `account/*` | `Page::Settings`, all 13 `SettingsPane` pages (including hosted OIDC/PKCE Apple/Google/GitHub/Email + device-grant sign-in, multi-account switcher, and self-service Delete Account with local vault cleanup) | `SettingsView`, `AccountSignInPanel`, `electron/accountAuth.ts` | Phase 4 -> Phase 6 (cloud OIDC parity) |
| `setup/*`, `sign_in.rs`, `pairing.rs`, `gate.rs` | First-run Setup wizard (optional Account step with Apple/Google/GitHub/Email + Skip to local setup, hosted server sign-in prompt, local/remote pairing), Sign-in / Pairing screen, Connecting gate | `ConnectScreen`, `OnboardingFlow`, `AccountSignInPanel` | Phase 1 / Phase 4 / Phase 6 |
| `browser/*` | `WindowKind::Browser` live remote browser + Take over / Give back (`Cmd/Ctrl+Esc`) | Single-window `BrowserRoute` | Phase 4 |
| `calendar/*` | `WindowKind::Calendar` Day/Week/Month read-only events & deadlines | Single-window `CalendarRoute` | Phase 4 |
| `diary/*` | `WindowKind::Diary` & `WindowKind::QuickNote` daily notes + quick capture modal | `DiaryRoute` & `QuickNoteDialog` | Phase 4 |
| `dark/*` | `WindowKind::Dark` off-the-record room | Hidden for now (`DarkRoomPage` kept, not routed) | Phase 4 |
| `viewer/*`, `inline_video/*`, `heic.rs` | Image zoom (`Cmd+`/`-`/`0`), HEIC/HEIF conversion, multi-page PDF viewer, inline chat video player, download to disk | `FileViewerModal`, `InlineVideoPlayer`, `electron/heic.ts`, `heicClient.ts` | Phase 4 -> Phase 6 |
| `pause.rs`, `branch_task.rs`, `move_to_task.rs`, `x_reply.rs`, `update_dialog.rs`, `update_bar.rs`, `lock.rs`, `toast.rs`, `fallback_bar.rs` | Modal sheets, Branch as task modal, X reply cards, update bar/dialog, Touch ID app lock cover, toast stack, fallback banner | `BranchTaskDialog`, `XReplyCard`, `LockScreen`, `electron/lock.ts`, Design System `Dialog` / `Toast` | Phase 1–6 |

## 2. Flagship Chat Capabilities

- **Streaming & LiveTurnV3 (`store/live.rs`, `ui/chat/streaming.rs`, `working.rs`, `plan_dock.rs`, `pacer.rs`):**
  - `GET /api/live?room=<id>&v=3` SSE stream handling `snapshot`, `delta`, `think`, `step`, `plan`, `subagent`, `chat_message`, `turn_end`, `approvals`, and legacy v1 frames.
  - Authoritative turn handoff: `chat_message` for the active turn clears streaming state atomically and records `lastEndedTurn`, preventing duplicate bubbles and stripping stale `/api/state` `live`/`busy` values.
  - Chronicle Spine (thinking summary tail + grouped activity cards + tool/subagent steps), expandable subagent cards, bottom-docked live plan checklist, elapsed timer, and frame-paced text reveal.
- **Pinned Messages (`feat/pinned-messages`):**
  - Pin/unpin messages per room from message actions, pinned message banner/drawer above chat timeline, and jump-to-message scroll highlight.
- **Text-Selection Quoting (`feat/quote-text-selection`):**
  - Native DOM selection inside message markdown/code blocks surfaces an anchored `"Quote"` action pill that pre-fills a quoted excerpt reply above the composer, alongside full-message reply quoting (`ui/quote.rs`) and jump-to-original.
- **Message Queue & Queue/Interrupt Setting (`feat/message-queue-and-interrupt-setting`):**
  - Sending while a turn is active either queues the message visibly in a queued-bubble / pending strip or interrupts/steers (`POST /api/rooms/{id}/steer`) depending on the user's configurable Queue vs Interrupt mode setting, with edit/cancel/send-now controls for queued items.
- **Composer, Attachments & Runtime Controls (`composer.rs`, `attachments.rs`, `drop.rs`, `paste.rs`, `dictation.rs`, `runtime_capsule.rs`, `runtime_popover.rs`, `target_picker.rs`, `thread_bar.rs`):**
  - Auto-growing 1–6 line textarea (`Enter` sends, `Shift+Enter` / `Alt+Enter` inserts newline, `Cmd+Enter` sends).
  - Per-room draft persistence across room switches.
  - File picker (`+` menu), clipboard image/file paste, drag-and-drop overlay across the chat pane.
  - Microphone voice dictation (`WAV` capture -> server transcription -> append to composer).
  - Unified room header Runtime Capsule (`Model`, `Account & Usage`, `Target` picker, offline server fallback action) and Task Thread header bar + parent/child rollups.
  - Message context menu (`Quote selection`, `Reply`, `Copy`, `Copy Link`, `Explain simply`, `Pin`, `Branch as task…`), full step trace drawer (`GET /api/messages/{id}/trace`), inline video player (`InlineVideoPlayer.tsx`), HEIC photo previews (`electron/heic.ts` + `heicClient.ts`), interactive X reply cards (`XReplyCard.tsx`), and artifact/ref chips.

## 3. Store & Data Architecture Mapping (`src/state/` & `src/api/`)

| Legacy Store Slice | Responsibility | Target Phase |
| --- | --- | --- |
| `live.rs`, `poll.rs`, `reconnect.rs` | SSE v3 stream, ETag polling, failover/reconnect | Phase 1 (SSE + client), Phase 2 (full poll/reconnect) |
| `theme.rs`, `view_file.rs` | Theme sync, sidebar width, rooms fold, agents placement | Phase 1 (theme + sidebar width), Phase 2 (persisted layout) |
| `credentials.rs`, `sign_in.rs`, `huts_add.rs` | Device session vault (`safeStorage`), pairing, server onboarding | Phase 1 (vault + connect), Phase 4 (full multi-step setup) |
| `chats.rs`, `composer.rs`, `sending.rs`, `in_flight.rs`, `attachments.rs`, `pasted.rs`, `replying.rs`, `reading.rs`, `read_marks.rs`, `retention.rs` | Room history pagination, drafts, optimistic/queued sends, attachments, replies, unread read marks | Phase 2 |
| `rooms.rs`, `room_actions.rs`, `room_line.rs`, `presence.rs`, `catch_up.rs` | Room switcher order, pause/archive, unread badges, active window presence | Phase 2 |
| `needs.rs`, `needs_view.rs`, `need_card.rs`, `asks.rs`, `ask_text.rs`, `answers.rs`, `decision.rs`, `put_away.rs` | Needs you board, inline asks, decision drafts & submission | Phase 3 |
| `tasks.rs`, `task_threads.rs`, `lookup.rs` | Open/done tasks, saved views, filters, task threads | Phase 3 |
| `sessions/*`, `traces.rs` | Runner sessions, external threads, live session stream, traces | Phase 3 |
| `approvals/*` | Pending approvals, policy context, approve/deny mutations | Phase 3 |
| `projects.rs`, `goals.rs`, `reports.rs`, `machines.rs`, `working/*`, `scheduled/*`, `nodes.rs` | Projects, goals, weekly reports, machines, environments, jobs, scheduled watches, node cards | Phase 4 |
| `calendar/*`, `diary/*`, `dark.rs`, `browser/*`, `x_posts.rs` | Calendar layout, diary notes, dark room, remote browser frames, X reply cards (Needs You, Task Detail, Chat) | Phase 4 & Phase 6 |
| `settings/*`, `devices.rs`, `files/*`, `images.rs`, `stills.rs`, `updates.rs`, `gate.rs`, `fallback.rs`, `disk.rs`, `on_disk.rs`, `metrics.rs` | All settings feeds, device management, file/image/video/HEIC decoding, updater, owner-only (`0600`) cold-start disk cache & live reconciliation | Phase 4–6 |
| `lock/*`, `account/*` | Biometric Touch ID / idle / cover app lock, OIDC PKCE (Apple/Google/GitHub/Email) + RFC 8628 device grant + `safeStorage` multi-account vault + self-service account deletion + directory switching | Phase 6 |

## 4. Keyboard Shortcuts & Native Menu Parity

| Shortcut (macOS) | Shortcut (Windows / Linux) | Action | Phase |
| --- | --- | --- | --- |
| `Cmd+0` .. `Cmd+9` | `Ctrl+0` .. `Ctrl+9` | Switch to Main (`0`) or listed rooms `1..9` | Phase 2 |
| `Ctrl+Cmd+S` | `Ctrl+Shift+S` | Toggle sidebar | Phase 1 |
| `Cmd+K` | `Ctrl+K` | Open Spotlight command/jump dialog | Phase 2 |
| `Cmd+,` | `Ctrl+,` | Open Settings | Phase 2 / Phase 4 |
| `Cmd+[` | `Ctrl+[` | Go back in side column | Phase 2 |
| `Cmd+Shift+Enter` | `Ctrl+Shift+Enter` | Expand / restore HTML report panel | Phase 2 |
| `Cmd+Shift+L` | `Ctrl+Shift+L` | Lock OpenSecond immediately (privacy cover + Touch ID / unlock) | Phase 6 |
| `Cmd+.` | `Ctrl+.` | Toggle Runtime Capsule popover (or Stop Turn in Sessions) | Phase 2 / Phase 3 |
| `Esc` | `Esc` | Layered dismiss: popover/modal -> expanded report -> report panel -> side column | Phase 1–2 |
| `Cmd+D` / `Cmd+L` / `Ctrl+Cmd+A` | `Ctrl+D` / `Ctrl+L` / `Ctrl+Alt+A` | Task primary action / Not now / Archive | Phase 3 |
| `Shift+Cmd+N` / `Shift+Cmd+T` | `Ctrl+Shift+N` / `Ctrl+Shift+T` | Quick Note / Open Tasks | Phase 3 |
| `Cmd+Shift+Y` | `Ctrl+Shift+Y` | Open Calendar | Phase 4 |
| `Cmd+T` / `Cmd+Left` / `Cmd+Right` | `Ctrl+T` / `Ctrl+Left` / `Ctrl+Right` | Calendar Today / Previous / Next | Phase 4 |
| `Cmd+S` / `Cmd+=` / `Cmd+-` / `Cmd+0` | `Ctrl+S` / `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | File viewer Save / Zoom In / Zoom Out / Fit | Phase 4 |
| `Cmd+Esc` | `Ctrl+Esc` | Browser Give back | Phase 4 |
| `Up` / `Down` (sidebar focus) | `Up` / `Down` (sidebar focus) | Step through sidebar items | Phase 2 |

Native macOS menu bar items (`apps/desktop/electron/main.ts`):
- **OpenSecond**: About, Check for Updates…, Settings…, Lock OpenSecond (`Cmd+Shift+L`), Services, Hide, Hide Others, Show All, Quit.
- **File**: New Window (`Cmd+N` focuses/resets workspace in single-window architecture or opens route), Quick Note, Diary, Calendar, Close.
- **Edit**: Undo, Redo, Cut, Copy, Paste, Delete, Select All.
- **View**: Hide/Show Sidebar (`Ctrl+Cmd+S`), active assistant room (`Cmd+0`), Needs you, Tasks, Machines, Back, Search… (`Cmd+K`), Full Screen.
- **Task**: Main Action, Not Now, Archive, Back.
- **Window**: Minimize, Zoom, Bring All to Front, Your Tasks.
- **Help**: OpenSecond Help (`https://opensecond.ai`), Use your assistant from the terminal (`docs/cli.md`).

## 5. Deep Links (`opensecond://`) & Native Capabilities

- **Deep links (`apps/desktop/electron/main.ts`):**
  - `opensecond://chat`, `opensecond://chat?room=N`, `opensecond://chat?text=...` (pre-fills composer up to `10_000` chars)
  - `opensecond://task/N`, `opensecond://needs`, `opensecond://tasks`, `opensecond://machines`, `opensecond://settings`, `opensecond://scheduled`, `opensecond://approvals`, `opensecond://approval/N`
  - `opensecond://browser`, `opensecond://calendar`, `opensecond://sessions`, `opensecond://dark` (opens Main chat; the Dark room is hidden), `opensecond://diary`, `opensecond://note`
- **Native capabilities:**
  - Local `opensecond-server` sidecar lifecycle (spawn, port scan `18990..19010`, `/api/connect/probe` verification, `pair --json`, `hut.json`, `SIGTERM` drain, launchd/systemd keep-running management).
  - Encrypted device & cloud account vaults via Electron `safeStorage` (owner-only `0600` backing files, multi-account OIDC PKCE & device-grant sign-in, directory lookup).
  - App Lock with macOS `systemPreferences.promptTouchID`, idle/hide/sleep locking, and full-window privacy cover (`electron/lock.ts`, `LockScreen.tsx`).
  - Owner-only (`0600`) atomic on-disk cold-start snapshot cache (`electron/snapshotCache.ts`, `src/state/offlineCache.ts`) with instant startup hydration, live `/api/state` reconciliation, and cache clearing on sign-out / server switch.
  - Native HEIC/HEIF to PNG image conversion (`sips` on macOS with cross-platform fallback in `electron/heic.ts`) for chat thumbnails and `FileViewerModal`.
  - Frameless native window chrome (`hiddenInset` + `trafficLightPosition` on macOS, `titleBarOverlay` + Aero Snap on Windows, native frame on Linux), background color sync to eliminate resize flash.
  - Native file open dialog (`dialog.showOpenDialog`), OS notifications (`Notification`), external URL allowlist (`https:`, `http:`, `mailto:`), dictation audio capture (Web Audio / MediaRecorder -> WAV upload), and static release feed auto-updater.
