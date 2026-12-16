# 0038. One conversation tree: rooms, task threads, a glass-box trace, and any machine's turns

- Status: Accepted
- Date: 2026-11-30
- Builds on: [ADR 0014](0014-agent-runtime-and-wake-rule.md) (a CLI session per room, the wake
  rule), [ADR 0015](0015-tasks-projects-and-plan.md) (tasks, their tree and runs),
  [ADR 0017](0017-runners-machines-and-accounts.md) (runners, their sessions and the trusted
  path), [ADR 0018](0018-workers-ultra-and-guard-rails.md) (workers and the gate),
  [ADR 0028](0028-agent-model-providers.md) (the model provider), [ADR
  0033](0033-the-runner-in-rust.md) (the runner and its `Engine`), [ADR
  0035](0035-task-plans.md) (task plans) and [ADR 0037](0037-workers-on-the-acp-agent.md)
  (workers on the ACP agent)
- Specified in: nothing yet. Each phase below adds its routes and shapes to
  [api.md](../api.md) as it lands.

Words used here. **Main** is the root room (`RoomId::MAIN`). A **room** is any other room, a
project's or not. A **task thread** is the new kind of room this ADR adds: one task's
conversation, branched from a message in its parent room. It is not a row of `threads`, which
keeps ADR 0013's meaning (a followed coding session). A **hut** is a machine a turn can run on:
the server's own machine (the hut of [ADR 0030](0030-the-hut-inside-the-app.md)) or a machine
with a paired runner. **The brain** is the one server that owns the state.

## Context

Three things make the assistant hard to work with today.

**Everything that acts becomes a background job.** A room's turn runs one CLI session on the
server (ADR 0014). Work that needs a checkout, a worktree or a long run goes to a worker or a
runner session (ADR 0017, 0018), which the room only hears about when it ends. Two habits
follow. The assistant pushes a quick edit or a check into a task so it doesn't block the room,
and the conversation turns into "I started a task, I'll tell you when it's done". Or it does the work
inline, and the room shows a single working line with at most 20 steps
(`opensecond_api::live::MAX_STEPS`). The line disappears when the turn ends
(`LiveEvent::Idle`). Neither way lets the person see which files were read, which commands ran
or what changed. Brainstorming needs a back-and-forth with the agent's work in view, not a
ticket.

**A direct session lives somewhere else.** A session the person opens on a runner (the Sessions
page, `mySessions`) has a live stream and a composer of its own. It has no room, so it knows
nothing of the project's conversation and the project's room knows nothing of it. A task's page
shows the task's runs and plan (ADR 0035) but not the session's conversation, and a reply there
reaches the worker only as its `next`. Following one piece of work means three screens: the
room, the task, the session.

**A room only thinks on the server's machine.** `TalkService` hands every turn to the
`Assistant` (`EngineSwitch`: `ClaudeAssistant` or `AcpAssistant`), and both start their process
through a local spawner on the server's host. The laptop with the project's checkout, the
workstation with a cloud account's credentials or a platform's build tools, the desktop PC with
the GPU: the assistant reaches those only by starting a runner session (`thread_start`), which is
a background job again. A room can't just think where the work is.

## Decision

### Part 1. One conversation tree, and a context graph across it

**The tree.** Every conversation is a node of one tree:

```
Main                          the supervisor: routines, the wake rule, every task's roll-up
├── a project room            a project's conversation (rooms.project)
│   ├── task thread           one task, branched from a message of the room
│   │   └── task thread       a subtask, branched from a message of its parent thread
│   └── task thread
└── a room                    a room with no project
```

- **A task thread is a room.** `rooms` gains `parent` (the room it branched from; Main for
  every existing room), `task` (the task it is the conversation of) and `anchor` (the message
  it branched from). Its messages, live value, model, target, files, history pages and unread
  marks are a room's, so the chat code works unchanged. The switcher lists rooms whose `task`
  is empty. A thread shows under its anchor message (below), and in its task's page.
- **The task stays the record.** The `issues` row keeps status, owner, plan, asks, findings
  and runs (ADR 0015, 0035). The thread is where the work is talked through and watched.
  `TaskStore` creates the thread room in the same transaction as the task when the task is
  branched from a message. A subtask's thread has its parent task's thread as its parent, so the
  task tree and the room tree agree.
- **Rules in the core.** `opensecond_core::tree` holds the rules: a room's ancestors, which nodes
  a node may read, the context budget below. A node is never its own ancestor, and a thread's
  parent is a room or a thread, never a thread of another room's tree.

**Sideways links.** A node may name others outside its own line of the tree. A link is
lightweight and typed:

| Kind | Means | Effect |
| --- | --- | --- |
| `depends_on` | this node waits on that one's outcome | that node's roll-up wakes this node (a `link` event) |
| `informs` | this node's outcomes matter to that one | this node's roll-up is also posted there as an event |
| `relates_to` | the two are about the same thing | each sees the other's card in its context; nothing wakes |

Links are rows of `room_links` (`from`, `to`, `kind`, `note`, `created_at`, who made it). The
assistant manages them with `link_set` and `link_drop`, and the person from the room's details
or by dragging a thread onto another. A link never merges transcripts. It lets one node read the
other's **card**.

**Cards.** Each node has one card (`room_cards`, one row per room): a distilled summary of at
most 1 500 characters covering the goal, where it stands, decisions made, the interfaces it
promises (an endpoint's shape, a file's format, a branch name) and open questions. The node's
own agent writes it with `card_set`. A thread's card is written at least when its task finishes,
blocks or asks. A card is plain text the person can read and edit, and every change is a line in
the node's history (masked like a task's notes, ADR 0018).

**Context flows down.** When a node's session starts, or resumes after a compaction, its prompt
gets, in order and within a budget (`opensecond_core::tree::Budget`, 8 000 characters by default):

1. its parent's card and Main's card (the profile and memory blocks stay as they are, ADR 0034);
2. for a thread, its anchor message and the messages that message replies to;
3. the cards of its linked nodes, `depends_on` first, then the most recently changed. Up to
   eight; the rest are listed by name only.

A node reads more of another node only on purpose: `node_read(room, around?)` returns a page of
messages from a node it may read (its ancestors, its descendants and its linked nodes). This
replaces the same-task memory of ADR 0014, which guessed relevance from task keys in the text.

**Outcomes roll up.** When a task thread's task finishes, blocks, asks or changes its plan's
current step, a **roll-up** is posted into the parent room. It works like Slack's "Also send to
channel". The roll-up is one message whose text is the thread's card (or the task's decision, for
an ask), with a `thread` chip that opens the thread. It is an event line, so it wakes the parent
room's assistant under the wake rule like any event. The room's own messages are never rewritten.
`informs` links get the same roll-up as a `link` event in the linked node. Main gets every
finished or asking task as it does today (ADR 0015's events). This rule changes only where
those events are shown.

### Part 2. Foreground chat with a glass-box trace; background work as task threads

**Rooms default to foreground chat.** The room's own assistant answers in the room and does
quick work there: reading, searching, a small edit, a test run. It doesn't spin up a task for
work it can finish in the turn.

**The trace.** Every answer that used tools carries its **trace**, collapsed by default under the
answer. A trace is one line, `▸ 9 steps · 3 files changed +42 −9 · 2 commands`. Opened, it lists
the steps in order: files read, searches, commands with their exit codes, helper agents, and each
edited file with its diff.

- **The live value grows.** `LiveStep` gains an optional `detail`: the files a step touched
  (`path`, lines added and removed), its command and exit code, and for an edit its diff. The
  stream still sends only the latest `MAX_STEPS`, without diffs. The desktop's `working` trail
  and the phone's `Working` become the open trace while the turn runs.
- **The trace outlives the turn.** At the end of a turn the server keeps its steps on the answer
  (`message_traces`: one JSON list per answer, like `message_refs`). The list holds at most 200
  steps, 16 KiB of diff per step and 256 KiB per turn. Past those limits the trace says so and
  links to the session's transcript. A message in the chat carries a summary (`trace: { steps,
  files, added, removed, commands }`), so the collapsed line renders without a fetch.
  `GET /api/messages/{id}/trace` returns the whole trace when it is opened.
- **Both engines fill it.** `services::live_steps::Activity` already reads both engines' tool
  calls into steps. It also reads each call's input and result into `detail`. An edit's diff
  comes from its input (old and new text, or a written file's content) or from the structured
  patch the agent reports when it has one. A command's output is not stored, only its last
  4 KiB, which is enough to see why it failed.
- **Nothing secret in a trace.** Commands, outputs and diffs go through the guard's key masking
  (ADR 0018) before they are kept or sent. A step on a private path
  (`services::private::PrivatePaths`, or the runner's own set on a hut) keeps its label and
  drops its detail.

**When to stay in the room and when to branch.** The assistant's system prompt states the rule,
and the person can override it either way.

| Stay in the room | Branch into a task thread |
| --- | --- |
| discussion, brainstorming, a design back-and-forth | work that needs its own worktree, branch or pull request |
| a quick check: read, search, run one test, look at a log | multi-step work expected to take more than about ten minutes or forty tool calls |
| a small edit the person watches happen | work that must be tracked: CI, an approval gate, a deadline, a follow-up on a schedule |
| a question about earlier work in the room | anything the person asked to branch ("Branch as task" on a message) |

The assistant may offer a branch (a `Branch as task?` chip on its answer). It branches without
asking only when the work can't happen in the room, for example when it needs a worktree. A turn
that runs past the threshold keeps running and ends with that offer. It is never moved halfway.

**Branch as task.** Any message (the person's or the assistant's) has "Branch as task". It makes
the task, with a brief made from the message and the room's card, and its thread anchored to that
message in one transaction. The thread inherits the room's model and target (Part 3) unless set
otherwise, and its worker starts. The anchor message shows the thread as one line, `↳ Fix the
login redirect · running · 3/7 · 12 replies`, which opens it.

**Stepping into a task thread.** Opening a task opens its thread. A task is not a separate ticket
world:

- the plan's steps sit at the top, ticked live (ADR 0035), then the thread's conversation: the
  brief, the worker's answers with their traces, its asks as cards, and the files it changed;
- the composer sits at the bottom. A message there goes to the task's worker: queued as its next
  input while it works (the agent reads it at its next step), or starting it again on the same
  session when it has ended (the worker's `next`, ADR 0015). The stop button interrupts the
  worker as it interrupts a room's turn;
- the supervisor keeps tracking. Main and the parent room still get the task's roll-ups, the
  stale-ask tick still runs, and `task_done` still ends the task. Steering from the thread
  doesn't take the task away from its owner.

A worker's run today is written to its task's turn file and read into steps (ADR 0018, 0037).
From Phase 2 the worker's answers and traces are also written as the thread's messages, so the
thread and the task page read the same run.

**Promoting a direct session.** A session the person opened on a hut (Sessions, `mySessions`)
is a conversation with no node. "Track as task" on it creates a task linked to the session (the
link a session of the assistant's already gets from its meta, ADR 0035) and a thread whose
anchor is a new line in the room the person picks, `Started from a session on the workstation`.
The session's turns from then on are the thread's messages. The session keeps its id, hut,
folder and account. Nothing restarts. The Sessions page becomes a filter over threads plus the
sessions not yet tracked.

### Part 3. One brain, any hut

**One brain, not several.** The state stays on one server, and execution goes to the huts. We
considered Active-Active, with several servers each answering turns and sharing the state, and
rejected it. The brain is where side effects are decided, and side effects are not idempotent:

- one messaging number or bot connection may have only one live session, and two brains each
  answering a WhatsApp or Slack message send two replies (ADR 0020);
- routines, check-ins and the wake rule's hourly ceiling would fire on each brain unless the
  brains agreed on a clock and a leader, and a morning brief sent twice is a bug the owner sees;
- a task's change is one `BEGIN IMMEDIATE` transaction across its tree (ADR 0015), and two
  writers would need consensus or merge rules for every table, not only for tasks;
- two brains could each start a worker on the same task and push to the same branch.

Making that safe would take a replicated log with a leader, and a log with a leader is one brain
again. What a second machine is really wanted for is to work near its own files, credentials and
tools, and that needs no second brain: the turn runs there and the decisions stay here. A
standby, with the state replicated encrypted to a second machine that takes over only after the
primary's lease has lapsed (Active-Passive), is a separate question about availability. It
changes nothing here and would get its own ADR.

**The target.** Every room and thread has an **execution target** beside its model:

- `auto`: the project's default hut (a project may name one, with a folder), else the server's
  own machine. Rooms without a project use the server's machine.
- pinned: `{ machine, cwd, worktree? }`, a runner's machine and a folder on it. `worktree` asks
  for a worktree of the room's own (a thread's default when its parent is pinned to a git
  checkout).

Main can't be pinned. It is the supervisor: its routines and the wake rule must not stall on a
laptop that is asleep. An agent's room (ADR 0027) and a family member's room (ADR 0022) stay on
the server's machine, where their setup and their tool sets are.

The header gets a **target chip** beside the model chip. It says `Server` or the hut's name and
the folder's last part (`workstation · api`), with a dot when the room chose it and the warning
look while that hut is offline. Its picker lists `Auto (…)`, then each hut with its online state
and its recent folders (the runner's `GET /folders`), and a folder field. Choosing a target saves
it for the room. A thread follows its parent until it has its own. The model chip lists the models
the target can run: the hut's accounts' Claude models, and the ACP agent's models when that hut's
runner has the ACP engine (ADR 0033, 0037). A model the hut can't run is greyed with why, as an
unavailable model is today.

**How a turn runs on a hut: (a) the room's session runs there.** We compared two mechanisms on top
of today's protocol.

- **(a) Run the room's turn on the hut's runner.** The room's CLI session runs on the hut as a
  runner session: the hut's own Claude Code (or ACP agent) in the room's folder, on the hut's
  accounts, with the room's system prompt and the server's MCP endpoint for the room's tools.
  The server keeps the room: the chat, the wake rule, the live value, the trace.
- **(b) Keep the session on the server and send its tool calls to the hut.** The CLI runs on the
  server with its file and shell tools turned off, and the server offers MCP tools (`hut_read`,
  `hut_edit`, `hut_bash`, ...) that the runner executes.

**We choose (a).** Under (b) the agent works in a filesystem it can't see. Its own `Read`, `Edit`
and `Bash`, with their file-state checks and edit semantics, are replaced by look-alikes. It loses
the checkout's `CLAUDE.md`, skills, hooks and local MCP servers, its credential helpers and its
helper agents. Each call makes an extra round trip through the server, and the agent's working
folder and git state would be the server's. Every engine would also need its tools remapped. (a)
is what a runner already does for its own sessions (ADR 0033). The agent runs where the files are,
and the only new things are a kind of session and a token. The cost of (a) is that a room's
conversation can't move between machines with its CLI session (below).

**The deltas.**

- **API (`opensecond-api`).**
  - `RoomTarget` (`auto`, or `{ machine, cwd, worktree }`) and its badge in the state
    (`roomTarget`: label, machine, folder, online, own), beside the composer picker selection
    (`/api/rooms/{id}/picker`).
    `GET`/`POST /api/rooms/{id}/target` read and set it. Setting it needs a signed-in device in
    either auth mode, as opening a runner session does (ADR 0017).
  - `NewSession` gains `kind` (`room`; absent is today's session), `room`, `system` (appended
    to the agent's system prompt), `mcp` (the server's MCP entry: URL and header names, no
    token), `token` (the room token, set by the runner in the agent's environment as
    `OPENSECOND_MCP_TOKEN`, never on its command line or in the config it writes), `resume` (the
    room's session id on that hut) and `permission` (`ask` for the owner's turns, `dontAsk` for
    unattended ones). `SendToSession` gains `token` so that a token issued after a server
    restart reaches the session.
  - `LiveStep` gains `detail`; `Message` gains `trace`, the summary. `GET
    /api/messages/{id}/trace`.
- **Database (`opensecond-db`).** Migrations: `rooms.parent`, `rooms.task`, `rooms.anchor`;
  `room_links`; `room_cards`; `message_traces`. The target and the room's hut session are
  settings, as the model and the session already are: `roomTarget:<room>`, and
  `agentSession:<room>` holds `{ machine, session }` for a room on a hut.
- **Server (`opensecond-server`).**
  - `services::hut_turns::HutAssistant` implements `Assistant`, and `EngineSwitch` chooses it
    for a room whose target is a hut. A turn starts the room's runner session the first time,
    or sends to it, through `LinkedRunners` (the runner's own connection first, ADR 0017). It
    follows the session's live stream (`GET /sessions/{id}/live`) into the room's `LiveSink`
    through the same `Activity`, interrupts with `POST /sessions/{id}/interrupt`, and takes the
    answer from the turn's end step. The answer is written once per runner turn id (the
    message's `turn` state, ADR 0036), so a stream that dropped and a transcript read after
    reconnecting don't write it twice.
  - A token kind of its own on its own path, `/mcp/hut`, as rooms, workers and runner sessions
    each have one (ADR 0035). It is made per room and per hut and kept in memory as a hash. It
    serves the room endpoint's tools for that room, and it dies when the runner is forgotten,
    the room's target changes, or the server restarts. `send_file` from a hut session names a
    path on the hut, which the server pulls through the runner's `GET /files` (the `pulls` of ADR
    0017) under the runner's private-path refusals.
  - The idle rule of ADR 0014 holds: a room session on a hut that has been idle for 30 minutes is
    stopped and resumed with its next turn. Sessions on a hut count against that hut's capacity
    (the `machines` rules), not against the server's cap.
- **Runner (`opensecond-runner`).** A `room` session is a session like any other, run by the same
  `Engine`, with three differences: it takes its system prompt, MCP entry and token from the
  request (the `Launch` already has `append_system_prompt`, `mcp_servers` and `set_env`); with
  `ask` its questions and permission prompts go to the app through the owner's-session path
  (`--permission-prompt-tool=stdio`, ADR 0033); and it reports with `kind: room`, so it is shown
  in its room and not in Sessions. A send whose `token` differs from the one the process started
  with closes the process and resumes it with the new token. Account failover is the runner's, as
  for every session it runs.

**Offline, asleep, gone.** The target never falls back silently. A turn on the server's machine
would run in another folder, with other credentials, and possibly against another branch.

- **Offline when a message arrives.** A hut is offline when it has neither a live connection nor a
  reachable address, and its last sample is older than a minute. The message is stored and waits
  (the `waiting` turn state, ADR 0036). The room says `Waiting for the workstation to come online`
  and offers `Answer from the server this time` and `Change target`. When the hut reconnects,
  waiting messages are answered in order, once each.
- **Unattended turns** (events, check-ins, roll-ups) of a room on an offline hut wait in the events
  table, as they do while the assistant is paused. They are never answered elsewhere. After an hour
  of waiting, Main gets one event saying which rooms wait on which hut.
- **Gone mid-turn.** The session keeps running on the hut; only the server's view of it stopped.
  The room shows `The workstation dropped off; its turn carries on there`. When the connection
  returns, the server reads the transcript after its last step and writes the answer. A hut that
  slept or restarted cuts its turn off, and the runner resumes it with the note it already writes
  (`The runner restarted`).
- **Asleep.** Waking a machine (wake-on-LAN, a phone's nudge) is a runner feature for later. This
  ADR only says the room waits.

**Security and account boundaries.**

- **The hut's credentials stay on the hut.** A room on a hut runs on that runner's accounts and on
  whatever logins and cloud credentials its user has. The server's saved provider and its keys are
  never sent there (ADR 0028). A person who pins a room to a hut is choosing that hut's
  credentials for the room.
- **What crosses to the hut** is what the room's session needs: the system prompt, each turn's
  prompt (the message, the cards and the context above), the room token and the files sent with a
  message. The token goes over the trusted path of ADR 0017, either the runner's connection or its
  configured address, and never through the relay until runners pin the machine's key. The hut's
  agent reaches `/mcp/hut` at the server address it already reports to.
- **What the token can do** is what the room's own session can do, in that room only. Outward steps
  (a message sent as the owner, a post) still need their approval (ADR 0027), because the tools
  check approvals, not the caller. A hut that misbehaves can act only in the rooms pinned to it.
- **Permissions.** The owner's turns run with `ask`: anything the agent's mode would ask about comes
  to the app as a card. Unattended turns run with `dontAsk` unless the hut's owner turned
  `Unattended work on this hut` on in Machines. With that switch on they run with the room
  session's usual mode, and shell commands go through the workers' gate (ADR 0018), as a worker's
  do.
- **Who can change a target.** Only a signed-in device. The assistant can't move a room to a hut
  with a tool. It can suggest a move as a chip the person taps.

**Changing a room's target** starts a new CLI session on the new hut. Claude Code's session lives
in the machine's own configuration folder and can't move with the room. The new session's first
prompt hands over the room's card and its last twenty messages, like a resume after compaction,
and the chat gets an event line, `Now running on the workstation, in api`, as a model change puts
one in today. Switching back resumes the earlier hut's session if it is still there.

### Phases

Each phase ships on its own, behind no flag. A server and apps a phase apart still work: the new
fields are optional, and an older app shows a task's page and ignores the target and the trace.

1. **The room's hut target and the inline trace.**
   - `opensecond-api`: `RoomTarget`, the state's `roomTarget`, `NewSession`'s room fields,
     `LiveStep.detail`, `Message.trace`.
   - `opensecond-db`: `message_traces`.
   - `opensecond-core`: the target's rules (`auto`, offline).
   - `opensecond-server`: `HutAssistant`, `/mcp/hut`, the trace's persistence and masking.
   - `opensecond-runner`: `room` sessions.
   - `apps/desktop` and `apps/mobile`: the target chip and picker, and the collapsible trace
     under answers.
   - Rooms only; threads don't exist yet.
2. **Task threads, and steering inside them.**
   - `opensecond-db`: `rooms.parent`, `task` and `anchor`.
   - `opensecond-server`: `TaskStore` creating the thread, workers writing their answers and traces
     into it, the thread's composer reaching the worker, "Branch as task" and "Track as task".
   - Apps: the anchor's thread line, the thread view (plan on top, trace, composer), the task
     page opening its thread, Sessions as a filter.
   - Threads inherit their parent's target, so a worker can run on a hut through the same
     `room` session.
3. **Sideways links, cards and roll-ups.**
   - `opensecond-db`: `room_links` and `room_cards`.
   - `opensecond-core::tree`: who reads what, and the budget.
   - `opensecond-server`: the context assembled at a session's start, `card_set`, `link_set`,
     `link_drop` and `node_read`, roll-up messages and `link` events, and same-task memory
     retired.
   - Apps: a node's card and links in its details, and roll-ups with their thread chip.

## Consequences

- A room behaves like a working session with the person in it. Quick work stays in the
  conversation and is visible, and background work has a place in that conversation instead of
  in another screen.
- A hut-pinned room needs that hut online to answer. This is intended: an answer from another
  machine would be wrong in ways the person can't see. The cost is a room that waits while a
  laptop sleeps, with the room saying so and offering one tap to answer from the server.
- Two places can hold a room's session, so `agentSession:<room>` names its machine, and moving a
  room loses the CLI's own memory of the conversation beyond the handover. The card makes that
  handover good enough, and moving a room is rare.
- The room's system prompt and conversation reach the hut. A hut is one of the owner's machines,
  trusted like the runners already are, but a stolen laptop now holds rooms' conversations as well
  as sessions' transcripts. Forgetting the runner revokes its `/mcp/hut` tokens at once.
- Traces add storage: at most 256 KiB per answer, in the database and so in the backup and the
  export. Diffs are masked, but masking is pattern-based. A secret it misses is kept, just as it is
  in a session's transcript today.
- Rooms become a tree, and `rooms` grows by one row per task thread. The switcher, the unread
  counts and the morning brief's "what each room said" read only top-level rooms, and a thread's
  unread rolls up to its anchor's line.
- The `threads` table (ADR 0013) and task threads share a word but not a table. The code names
  task threads `rooms` with a `task`, and the docs say "task thread".
- The wake rule gains a `link` event kind, and Main stays the only node that every task's news
  reaches. Cards and roll-ups depend on agents writing good cards. A thread that finishes without
  one gets its task's final note as its card, which is weaker but never empty.
- Active-Active stays out on purpose. An owner who wants the brain to survive the loss of its
  machine waits for the standby ADR. Huts give more places to run, not more brains.
