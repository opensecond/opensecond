# 0045. Spaces, Scopes, Agents and turns: one ontology, two new crates, a static prompt prefix and Slack-style Channels

- Status: Proposed
- Date: 2026-12-14
- Builds on: [ADR 0014](0014-agent-runtime-and-wake-rule.md) (a CLI session per room, the wake
  rule), [ADR 0016](0016-memory-and-recall.md) and [ADR 0034](0034-memory-for-shipping.md)
  (memory, the profile in the prompt), [ADR 0027](0027-agents-and-approvals.md) (configured
  agents), [ADR 0037](0037-workers-on-the-acp-agent.md) (the ACP agent),
  [ADR 0038](0038-conversation-tree-and-hut-execution.md) (the conversation tree, cards, links),
  [ADR 0042](0042-microkernel-plugin-architecture.md) (built-in plugins over zero-I/O crates),
  [ADR 0043](0043-jisr-connector-bridge.md) (Jisr) and
  [ADR 0044](0044-unified-session-execution.md) (one session primitive)
- Supersedes in part: ADR 0038, "The tree" (the tree is rooted at a Space, no longer at
  `RoomId::MAIN`) and "Context flows down" (the context moves out of the system prompt and into
  the session's first user turn, Section 5)
- Reference: Slack's Channels sidebar layout, which Section 6 describes in words

Words used here. **Internal primitive** means a type in the code and the database. **User-facing
word** means what the apps show. The two lists are kept apart on purpose (Section 1). A **lane**
is the key a session runs under (Section 4). A **prefix** is everything the model reads before
the conversation: the tool list and the system prompt (Section 5).

## Context

Four problems share one cause: the code has no clear model of where a conversation lives, who
takes part in it, and what each participant may see.

**1. The vocabulary mixes.** ADR 0038 has Main, rooms, project rooms and task threads. ADR 0013
already uses "thread" for a followed coding session. The desktop calls an external agent's area a
Space (`apps/desktop/src/features/shell/spaces.ts`: "An external agent's Space. Everything
outside one is Personal"). ADR 0044 has sessions. `opensecond_core::rebac` has `org`, `space`,
`room` and `task` objects, and maps a project to a space (`project_space_ref`). None of these
lists match, so every new feature has to pick which one it belongs to.

**2. A room has exactly one assistant.** A room answers through one `RoomAgent` (`Default`,
`Configured` or `Disabled`, `services::claude::agent_room`). A configured agent has its own room,
apart from the owner's rooms. Two agents cannot work in one conversation. An agent cannot be
asked a single question in a room it does not live in.

**3. Visibility only inherits downwards.** The ReBAC schema (`opensecond_core::rebac`,
`hierarchical_namespace`) gives every `room` and `task` its parent's `member` and `viewer`
through `tuple_to_userset(parent, …)`. That makes every room public to everyone in its space.
There is no private channel, and no way to invite someone into one thread without also giving
them its parent.

**4. The system prompt carries changing state, so the prompt cache is lost.** Anthropic's cache,
and the ACP agent's own, is a prefix cache: tools, then system, then messages. A changed byte in
the system prompt makes the model reread the whole conversation without the cache.
`ClaudeAssistant::system_prompt` (`crates/opensecond-server/src/services/claude/mod.rs`) builds,
after the fixed `RULES`:

- `Rooms: you are in …` and the names of every other room, so creating or renaming any room
  changes every room's prompt;
- the owner's rules (`LearningService::rules_text`), which change with each correction;
- the profile (`about`, ADR 0034), which changes as facts change;
- `Conversation context:`, built by `NodeService::assemble_start_context`, which includes the
  room's own card and its parent's, Main's and linked rooms' cards. A room's own `card_set`
  changes its own prompt.

On the CLI engine the live session keeps its first prompt. A changed profile is sent as
`PROFILE_CHANGED` with the next turn. But every restart rebuilds the prompt and resumes the
conversation with `--resume`: after `IDLE` (30 minutes), after `make_room`, after a server
restart, or after an account failover. The resumed session then pays a full cache write for its
whole transcript. On the ACP engine it is worse. `EngineSwitch` (`services::acp::engine`) asks
`default_prompt(room)` for the prompt on every turn,
and `AcpAssistant::respond` compares `fingerprint(prompt, token)` with the session's `made_with`.
Any difference closes the session and resumes it with the new prompt. So a `card_set` in the
room, a card change in a linked room, or a new room anywhere restarts the Gemini session at the
next turn. The comment in `system_prompt` already keeps recent messages out of the prompt for
this reason, but the cards, rules, profile and room list are still in it. The rooms' prompts
also all differ from each other, so no two rooms share a cached prefix.

## Decision

### Section 1. Four internal primitives, and the words the apps use

The code has four primitives and no others for this concern.

| Primitive | What it is | Where it lives |
| --- | --- | --- |
| `Space` | A container for people, agents and Scopes. It is the boundary for membership, external access, memory and billing. The Personal Space always exists. Every external agent's area (today's desktop Space) is a Space too. | `spaces` table; `space:<id>` in ReBAC |
| `Scope` | One conversation: its messages, Card, links, roster and unread state. It is **ongoing** or **bounded**. | `rooms` table (kept as the name in storage); `opensecond_scope::ScopeTree`; `scope:<id>` in ReBAC |
| `Agent` | A participant that takes turns: the owner's assistant (the ember), and every configured agent (ADR 0027). It has its own memory partition. | `opensecond_core::agents::Agent`, `AgentId`; `agent:<id>` in ReBAC |
| `Session` | One model conversation run for one Agent on one lane (Section 4), with a frozen prefix (Section 5). It is ADR 0044's `SessionSpec` together with its lane. | `prefix_ledger` (new), the kept-session settings, the runner's sessions |

A Scope's **lifetime** decides what it is.

- An **ongoing** Scope has no end. It sits directly under its Space. Ongoing Scopes are flat: a
  Channel never nests under another Channel.
- A **bounded** Scope exists to finish something. It always has a parent Scope in the same
  Space, and it may have an anchor message there. A bounded Scope is a **Thread** (a reply
  thread with no task) or a **Task** (a task's conversation, ADR 0038's task thread). A
  **Subtask** is a Task whose parent is a Task.

The apps never show the internal names. This table is the whole mapping.

| User-facing word | Internal primitive | Notes |
| --- | --- | --- |
| Space | `Space` | the switcher on the far-left rail |
| `#` Channel (public) | ongoing `Scope`, `visibility = public` | every Space member can see and join it |
| `🔒` Channel (private) | ongoing `Scope`, `visibility = private` | only its members see that it exists |
| Thread | bounded `Scope`, no task | shown under its anchor message |
| Task, Subtask | bounded `Scope` with a task (`issues` row) | the task stays the record (ADR 0038) |
| Agent | `Agent` in a Scope's roster | Section 4 |
| External connections | `scope#member` or `scope#thread_guest` held by a user from outside the Space | Section 3 |
| Starred | a per-user list of Scopes and Agents (`scope_stars`) | presentation only |
| Focus | the Focus plugin (ADR 0042) over the open Scope | unchanged |

How today's things map:

| Today | From this ADR |
| --- | --- |
| Main (`RoomId::MAIN`) | the Personal Space's **home** Channel: private, its members are the owner and the ember. `RoomId::MAIN` keeps its id and its rules (it can't be pinned to a hut, it gets every task's roll-up). |
| A project room, a room with no project | a Channel in the Personal Space, private by default (the owner is its only human) |
| A task thread (`rooms.task`) | a Task Scope |
| A configured agent's own room | that Agent's direct Channel: private, with the owner and the Agent as its members |
| An external agent's desktop Space | a Space whose default Agent is that agent |
| `room_cards`, `room_links` | Scope Cards and Scope links; same tables, same rules |
| `agentSession:<room>`, the kept session | a Session on the lane `(scope, agent)` |

The word "room" stays in storage, in routes and in `RoomId`, so that no table or route is
renamed. New code says Scope. `ScopeId` in the server is `RoomId`.

### Section 2. Crates and modules

The three library families stay as they are and are used as they are: `opensecond/cognition`
(context and cognition), `opensecond/runtime` (systems, identity, access and durability) and
`opensecond/connectors` (connectors, already wired by ADR 0043). This ADR adds **two** crates. Both are
pure Rust with zero I/O: no filesystem, no network, no clock (time is an argument), no global
state, and deterministic for the same inputs. Their adapters live in OpenSecond.

| Crate | Repository | What it holds | Used by |
| --- | --- | --- | --- |
| `opensecond-scope` (new) | `opensecond/cognition` | the Scope tree, extracted from `crates/opensecond-core/src/tree.rs` and made generic | `opensecond-core::tree` (a thin adapter) |
| `opensecond-agent-turn` (new) | `opensecond/runtime` | multi-agent turn routing: who answers, on which lane, with which slice of messages, and when to stop | `opensecond-server` (a new `services::agent_turns`) |
| `opensecond-rebac` | `opensecond/runtime` | relationship-based access (exists) | `opensecond_core::rebac`, with new relations (Section 3) |
| `opensecond-perceive` | `opensecond/cognition` | the cheap relevance verdict (exists, `opensecond-plugin-perceive`) | `listen` mode's gate (Section 4) |
| `opensecond-mnemonic` | `opensecond/cognition` | memory keyed by `ScopeId` (exists in the repository, not yet a dependency) | memory partitions (Section 3), wired in Phase 5 |
| `opensecond-compact` | `opensecond/cognition` | resume, mask or fresh (exists, `opensecond-plugin-compact`) | uses Scope Cards as cold-reset boundaries (Section 5) |
| `jisr-*` | `opensecond/connectors` | inbound connectors (exists) | unchanged; they stay in Connections (ADR 0041), not in External connections |

**`opensecond-scope`.** This crate takes what `opensecond_core::tree` does today and makes it
independent of OpenSecond's ids.

- It is generic over a Space id and a Scope id: `ScopeTree<Sp, Sc>`, `ScopeNode<Sp, Sc>` with
  `space`, `parent: Parent<Sc>` (`Space` or `Scope(Sc)`), `lifetime` (`Ongoing` or `Bounded`)
  and `anchor`.
- **It is rooted at a Space**, not at a forced `RoomId::MAIN`. An ongoing Scope's parent is
  always `Parent::Space`. A bounded Scope's parent is a Scope in the same Space. A node never
  crosses Spaces, never becomes its own ancestor, and never goes deeper than `MAX_TREE_DEPTH`
  (16).
- It moves these over unchanged: `LinkKind` (`depends_on`, `informs`, `relates_to`), the card
  rules (`CARD_MAX_CHARS` 1 500, `validate_card`), link validation (`LINK_NOTE_MAX_CHARS` 500),
  `may_read` and `readable_nodes` (ancestors, descendants and linked nodes), `rollup_targets`,
  and `Budget` with `assemble_context` (`DEFAULT_BUDGET_CHARS` 8 000, `MAX_LINKED_CARDS` 8,
  `MAX_ANCHOR_REPLY_CHAIN` 8, `MAX_RECENT_MESSAGES` 20).
- `RoomTree::root_room` becomes `top_channel`: a bounded Scope's nearest ongoing ancestor. ADR
  0044's `task_room` keeps its rule on top of it.
- `opensecond-core::tree` keeps its public API (`RoomTree`, `TreeNode`, `assemble_context`,
  `in_switcher`, `switcher_rooms`) as an adapter over `opensecond_scope` with `RoomId` and
  `SpaceId`. Main is the Personal Space's home Channel, so code that asks for
  `RoomId::MAIN` still gets it.
- `may_read` stays structural. Whether an Agent or person may read a node is the structural
  answer **and** ReBAC's (Section 3). The crate does not know about people.

**`opensecond-agent-turn`.** This crate decides turns and nothing else. Its input is the roster, the
incoming message, each Agent's cursor, the open lanes and (for `listen`) the perception verdicts
the server already computed. Its output is a list of decisions: `Start { lane, agent, slice }`,
`Queue { lane }`, or `Skip { agent, reason }`. It never calls a model, a database or
`opensecond-perceive` itself. Section 4 is its contract.

**Both crates ship with their explainer.** Each crate ships with:

- an illustrated explainer on `craftnotes.dev` in English and in right-to-left Arabic:
  `bunyan.craftnotes.dev/scope/` (`site/src/content/modules/scope.mdx` and `scope.ar.mdx` in
  `opensecond/cognition`) and `bayt.craftnotes.dev/agent-turn/` (the same pair in `opensecond/runtime`),
  opening with a worked case before any theory, like the existing modules;
- its glossary terms in both languages (`site/src/content/glossary/*.yaml`), at least *Space*,
  *ongoing Scope*, *bounded Scope*, *Scope Card*, *audience containment*, *lane key*,
  *participation mode*, *unread delta slice*, *single-flight lane* and *hop limit*;
- an entry on each site's index page and a row in the repository README's crate table.

Repository branding stays English only: crate names, READMEs, doc comments and code are
English. Arabic is only on the site's `/ar/` pages.

**Inside `opensecond-server`, not a crate.** `services::session_envelope` (the boot envelope and
the per-turn deltas) and its `prefix_ledger` stay in the server. They read the database and the
profile, so they are I/O by nature, and nothing outside OpenSecond needs them.

### Section 3. Visibility and isolation with `opensecond-rebac`

`opensecond_schema()` gains a `scope` type, and `room:<id>` tuples migrate to `scope:<id>`.
`task:<id>` stays for the task record (approvals, ADR 0027) with its `parent` pointing at its
Scope. Visibility follows these rules.

| Relation | Rewrite | Meaning |
| --- | --- | --- |
| `scope#parent` | direct | the Space (ongoing) or the parent Scope (bounded) |
| `scope#public_in` | direct | written **only** for a `#` Channel, pointing at its Space |
| `scope#bounded_in` | direct | written **only** for a bounded Scope, pointing at its parent Scope |
| `scope#owner` | direct ∪ `parent→owner` | the owner of the hut owns every Scope in it |
| `scope#admin` | direct ∪ `owner` ∪ `parent→admin` | may rename, archive and change the roster; does **not** read |
| `scope#member` | direct ∪ `owner` ∪ `public_in→member` ∪ `bounded_in→member` | may read and post |
| `scope#thread_guest` | direct | a guest in this one bounded Scope |
| `scope#banned` | direct ∪ `parent→banned` | removed, inherited downwards |
| `scope#can_view`, `can_post` | (`member` ∪ `thread_guest`) − `banned` | |
| `scope#can_manage` | `admin` − `banned` | |
| `scope#can_read_ancestors` | `member` − `banned` | guests are left out |

- **`#` public Channels** are visible to `space#member` through `public_in`. Anyone in the
  Space can browse and join them.
- **`🔒` private Channels** have no `public_in` tuple, so membership is **only** its direct
  `scope#member` tuples (plus the owner). A Space member who is not in it does not see that it
  exists: `list_objects` never returns it, and the sidebar never lists it.
- **Threads and Tasks** inherit their parent's members through `bounded_in`. Making a Thread
  never widens who sees it.
- **Thread guests.** `@mention`ing someone outside the Scope in a Thread or Task, or inviting
  them through **+ Add external people**, writes `scope:<thread>#thread_guest@user:<id>` (or
  `@agent:<id>`). A guest can view and post in that one bounded Scope only. Nothing is
  inherited upwards: the guest does not see the parent Channel, its other Threads, the Space's
  Channels, or the Space's memory. The guest is never given a `opensecond-scope` ancestor walk. A
  link for an external person is a `opensecond-rebac` share link (`ShareLedger`: attenuated, expiring,
  revocable), which turns into the `thread_guest` tuple when it is redeemed. Revoking it removes
  the tuple. A `thread_guest` on an ongoing Scope is refused: sharing a whole Channel means making
  someone a member.
- **Agents are members like people.** An Agent in a Scope's roster holds `scope#member@agent:<id>`.
  An Agent `@mention`ed into a Thread it is not a member of becomes a `thread_guest` there.

**Audience containment.** Context for a session is put together from more than one Scope (cards,
anchor chains, `node_read`, recall). A Scope's content may go into another Scope's session only
when everyone who can view the reading Scope can also view the source:
`viewers(source) ⊇ viewers(reader)`. In practice this means:

- a private Channel may read a public Channel's Card, but not the other way round;
- a Thread with no guests reads its parent's Card as before (ADR 0038);
- a Thread **with** a guest gets no ancestor Cards and no Space memory. It gets only its own Card,
  its anchor message (which the guest can see) and its own messages. Its roll-ups still go up to
  the parent, because the parent's members can see the Thread.

`opensecond_scope::readable_nodes` gives the structural set, the server removes the nodes that fail
containment, and only then calls `assemble_context`.

**Memory partitions (`agent#memory_owner`).** Memory is split three ways and keyed in
`opensecond-mnemonic` by a partition id.

| Partition | Holds | Who may read and write |
| --- | --- | --- |
| `Agent(agent)` | the Agent's private facts and its recall over its own sessions | `agent:<id>#memory_owner`: the Agent itself and the hut's owner. Never put into another Agent's session. |
| `Scope(scope)` | the Scope Card, its transcript, and facts about this Channel or Task | `scope#can_view` |
| `Space(space)` | facts for the whole Space (a team's glossary; for the Personal Space, the owner's profile, ADR 0034) | `space#member`; never a `thread_guest` |

A session on lane `(scope, agent)` recalls from `Agent(agent)`, from `Scope(scope)`, from the
ancestors of `scope` that pass containment, and from `Space(space)` when the Scope has no
guests. The owner's facts today (ADR 0016, 0034) become the Personal Space's partition and the
ember's Agent partition. A configured agent's facts (`fact_set` in its room, ADR 0027) become
its Agent partition, which is what ADR 0027 already promised ("Your memory is your facts").

### Section 4. The `opensecond-agent-turn` contract

**Roster and participation modes.** Each Scope has a roster: `scope_agents (scope, agent, mode,
lane_policy, added_by, added_at)`. A mode says when an Agent takes a turn.

| Mode | Takes a turn when | Default for |
| --- | --- | --- |
| `active` | every new message from a person or an event in the Scope | the ember in its home Channel and in Channels the owner creates; an Agent in its direct Channel |
| `listen` | the server's `opensecond-perceive` verdict for that Agent and message is `respond` (the plugin's calibrated threshold), or it is mentioned | Agents added to a busy Channel |
| `mention` | it is `@mention`ed, or it is the Agent that owns the Task the message is in | Agents added to a Channel by default |

**Mention precedence.** These rules are applied in order, and the first that matches decides.

1. A message from an Agent wakes another Agent **only** by `@mention`. `active` and `listen`
   never react to an Agent's message.
2. A message that `@mention`s one or more Agents is answered by exactly those Agents. `active`
   and `listen` Agents who were not mentioned stay quiet for that message (their cursors do not
   move, so they will see it in their next slice).
3. Mentioning an Agent who is not in the roster asks the person `Add <agent> to #<channel>?` in a
   Channel, or makes it a `thread_guest` in a Thread or Task. It never starts a turn silently.
4. With no mention, `active` Agents answer, and `listen` Agents answer when their verdict passes.
5. An Agent never wakes itself.

**Cursors and unread delta slices.** `agent_cursors (scope, agent, last_seen_msg_id)` records the
last message each Agent's session has been shown in each Scope. A turn's input is the **delta
slice**: the messages after `last_seen_msg_id` up to and including the message that triggered
the turn, oldest first.

- It is bounded by `MAX_DELTA_MESSAGES` (40) and `MAX_DELTA_CHARS` (12 000). When it overflows,
  the newest messages are kept and an elision line says how many were skipped and that
  `node_read` reaches them.
- The cursor moves to the trigger only when the turn ends with a reply or `NO_REPLY`. A turn
  that failed or was interrupted leaves the cursor where it was, so nothing is lost and the next
  slice repeats it (at-least-once).
- A message the Agent skipped (`mention` mode, a failed `listen` verdict) is not lost. It is in
  the next slice that Agent gets.

**Lanes.** A lane is the key one Session runs under. The roster's `lane_policy` and the Scope's
lifetime choose it.

| Lane | Key | When |
| --- | --- | --- |
| `per_channel` | `(scope_id, agent_id)` | the default for every Channel |
| `per_agent` | `(space_id, agent_id)` | an Agent opted in to one Session across Channels. Allowed only across Channels with the **same** audience, which in practice means public Channels of one Space. It is never allowed for a private Channel, a Thread, a Task or a Scope with guests. |
| `task` | `(task_scope_id, agent_id)` | **always** for Task and Subtask work. It is never shared, never `per_agent`, and the policy cannot change it |

A Thread with no task uses its parent Channel's lane only when it has no guests. Otherwise it
gets its own `per_channel` lane keyed by the Thread. Task work on an isolated lane is what lets
ADR 0044's one-task-one-session rule and the guard rails stay as they are.

**Single-flight lanes.** At most one turn runs on a lane at a time. Messages that arrive while it
runs are not queued one by one. The lane keeps one **pending** mark (a queue of depth 1). When
the turn ends, if the routing rules still say to answer, one new turn starts with the delta slice
from the moved cursor, which covers every message that arrived. This replaces the per-room
`busy` sets (`Rooms.busy` in `services::claude` and in `services::acp`) with a per-lane one.
Different Agents in one Channel run in parallel on their own lanes.

**Loop guard.** Every message carries `hop`. A person's message or an event has `hop = 0`. An
Agent's reply to a slice whose newest trigger had hop `h` has hop `h + 1`. An Agent's message can
wake another Agent only while `hop < MAX_AGENT_HOPS` (3). At the limit, `opensecond-agent-turn` returns
`Skip { reason: HopLimit }`, and the Scope shows one line, `Agents paused here: reply to go on`.
A person's next message resets the count. Also, no more than `MAX_AGENT_TURNS_PER_TRIGGER` (8)
Agent turns are started from one person's message across all hops.

**What stays.** The wake rule (ADR 0014), `NO_REPLY`, roll-ups (ADR 0038) and the hourly ceiling
are applied by the server before `opensecond-agent-turn` is asked. An event addressed to a Scope wakes
its `active` Agents like a message with hop 0.

### Section 5. The static-prefix caching law

**The law.** *A session's system prompt is static, and it is frozen for the life of its
`session_id`. Everything that changes reaches the model as user-turn content that is only ever
appended.*

**What stays in the system prompt.** Only text that is the same for every Scope run by one Agent
on one engine and one build:

- for the ember: `RULES`, `tasks::ASSISTANT_RULE` when `--task-plans` is on, the ember's name
  (`ember_name::told`) and the installation's configured prompt (`config.prompt`);
- for a configured agent: its `AgentSetup.prompt` and `FIXED_CORE` (already static; a change
  already gives it a new fingerprint, `agent_room`).

The same bytes are then a cached prefix shared by every room of that Agent, and not only by one
room's resumes.

**What moves out.** `ClaudeAssistant::system_prompt` no longer appends the room list, the
owner's rules (`rules_text`), the profile (`about`) or `Conversation context:`. They go to the
new `services::session_envelope`:

- **Turn 1: the boot envelope.** This is the first user turn of a new `session_id`, put before
  the person's or event's text in one `[Session]` block. It holds: the Space and Scope (name,
  kind, `#` or `🔒`, the Agents in the roster and their modes); the Channels this Agent can see in
  the Space (by ReBAC, not "every room"); the owner's rules; the profile (only when the
  `Space` partition passes containment); and the ancestor and linked Scope Cards from
  `assemble_context` with `max_recents = 0`, after containment.
- **Turn N: deltas.** Before each later turn, `session_envelope` compares what the session has
  been shown (in the ledger) with the current state, and puts what changed before the turn's text
  as labeled blocks: `PROFILE_CHANGED` (the existing text), `RULES_CHANGED`, `CARD_CHANGED`
  (the Scope, and its new Card), `CHANNELS_CHANGED` (added, renamed or left), then
  `[Plugin Context]` (the hook bus's existing `format_context_frames`). A delta is never
  withdrawn or rewritten. Earlier turns stay byte for byte the same, so the cache stays valid.
- **The delta slice** (Section 4) follows the deltas when the lane is shared, and is the turn's
  text.

**The prefix ledger.** `prefix_ledger (session_id PRIMARY KEY, engine, agent, lane, prefix_sha256,
prefix_text, seen_profile, seen_rules, seen_channels, seen_cards, created_at, updated_at)`.

- On a new session the server stores the exact prefix bytes. On every restart of that
  `session_id` (`--resume` after `IDLE`, `make_room`, a server restart, a failover to another
  account; ACP `session/resume`) it sends the **stored** bytes, not newly built ones. A build
  that changes `RULES` therefore applies to new sessions only, and a kept session keeps its
  cache.
- A security or correctness change to the static text bumps `PREFIX_EPOCH`. A session made under
  an older epoch is retired at its next turn: a new `session_id` with a boot envelope, plus the
  Scope's Card and its messages since that Card as the handover, as a compaction does today.
- `seen_*` records hashes (and, for cards, `scope → updated_at`), so a delta is sent once.
- `Session.profile` in `services::claude` is replaced by `seen_profile`.

**The ACP engine stops restarting between turns.** `EngineSwitch` passes the frozen static prefix
from the ledger instead of `default_prompt(room)` per turn. `fingerprint(prompt, token)` then
changes only when the token changes (a server restart issues a new one), and in that case the
session is resumed with the same prompt bytes. A card, rule, profile or room change is a delta
on the next `session/prompt` and never closes the session.

**`opensecond-compact` resets at Cards.** The compact plugin's `fresh` action starts a new
`session_id` whose prefix is the same static bytes (a cache hit at once). Its boot envelope
holds the Scope Card as the checkpoint's head and only the messages after the Card's
`updated_at` from `compile_session_checkpoint`. A Card is the clean boundary: nothing older than
it is replayed. `DEFAULT_BASE_TOKENS` becomes the ledger's measured prefix size.

**Done when.** In the compact plugin's Lab Inspector numbers, turns after the first in a resumed
session read at least 90% of their input from the cache on both engines. Tests pin that a profile
change, a rules change, a room rename, a `card_set` and a linked Card change each leave the system
prompt byte for byte the same and produce exactly one delta block. A test also pins that the ACP
session is not closed in any of those cases.

### Section 6. Slack-style Channels and Agent management

The reference is Slack's Channels sidebar layout. Its look and behaviour, as the apps adopt
them:

**Sidebar, top to bottom, inside one Space** (desktop: `WorkspaceSidebar`, with `SpacesRail`
for the Spaces and `AgentSpaceSidebar` merged into it; mobile: `RoomsScreen` as grouped
sections). The surface is dark, rows are one line, and icons sit in one column with names
left-aligned after them.

1. **`Starred`**, with an outline star. When nothing is starred it is one muted row. Starred
   Channels, Threads, Tasks and Agents are listed under it in the order they were starred. Star
   and unstar from a row's menu or the Scope's header. Stars are per user (`scope_stars`) and
   sync between devices.
2. **`External connections`**, with a building icon, and under it, indented, **`+ Add external
   people`**. Under the heading are the people from outside the Space and the Scopes they are in
   (as `scope#member` of a shared Channel, or `thread_guest`). **`+ Add external people`** opens
   one sheet: choose the Thread, Task or Channel (the open one first), choose the person or type
   an address, and get a share link (Section 3). Connectors (Jisr, Slack, WhatsApp) are not
   listed here. They stay in Connections (ADR 0041).
3. **`Channels`** heading, with a `▾` disclosure triangle. Clicking it folds or unfolds the
   section, and that state is kept per user per Space. On hover the heading row gets a raised
   background and shows three right-aligned icon buttons:
   - **`+`**: create a Channel. The fields are its name (lowercase, words joined with `-`), a
     **Public `#` / Private `🔒`** switch (Private by default in the Personal Space, Public by
     default in a shared Space), and the Agents to add, each with a mode.
   - **Filter** (lines with a magnifier): an inline field that filters the list by name as the
     person types. Esc clears it. Its last row is `Browse channels`, which lists public Channels
     the person is not in, with Join.
   - **`⋮`**: Sort (A→Z, the default, or Recent activity), Show (All, or Unread only), Browse
     channels, Manage Agents.
   Rows: a 16 px icon, **`#`** for public and **`🔒`** for private, then the name. A long name is
   cut with an ellipsis on one line. Rows are listed A→Z, public and private mixed. **Unread** is
   shown as bold, full-contrast text and icon. Read rows are muted. An unread count badge is shown
   only for messages that `@mention` the person. The open row gets the accent background. A muted
   Channel never turns bold. Threads and Tasks are not rows here. They show under their anchor
   message and in the room island (ADR 0044's `executions`), and a Thread's unread rolls up to
   its Channel (ADR 0038).
4. **`Agents`** (OpenSecond's own section, not in Slack's layout), with the same heading
   behaviour: `+` adds an Agent to the Space, `⋮` opens Manage Agents. Each row is the Agent's
   avatar with a presence dot (the living ember dot while a turn runs, plain when idle, hollow
   when disabled) and its name. A row opens the Agent's direct Channel. The ember's direct Channel
   is Main.

**The Agent roster in a Channel.** The Channel header shows the Agents in it as an avatar stack.
Clicking it opens the roster sheet: each Agent with its mode (`Active`, `Listen`,
`Mention only`), its lane (`This channel` or `Shared across channels`; the second is greyed with
the reason on a private Channel), Remove, and `+ Add agent`.

**`@mention` in the composer.** Typing `@` opens a typeahead: first the people and Agents in the
Scope, then the Space's other Agents (choosing one asks `Add <agent> to #<channel>?`, or invites
it as a guest in a Thread), and in a Thread, `Invite someone outside…`. A mention is shown as a
chip. An Agent's reply shows `replying to @<person>` when it was mentioned.

### Delivery: six phases

Each phase ships on its own. A server and apps one phase apart still work: new fields are
optional, and an older app shows Channels as rooms.

| Phase | What ships |
| --- | --- |
| 1 | This ADR. |
| 2 | The static prefix in the server: `services::session_envelope` with the boot envelope and the deltas, the `prefix_ledger` table, the slimmed `ClaudeAssistant::system_prompt`, frozen bytes on `--resume` and ACP `session/resume`, and the ACP fingerprint over the frozen prefix and token only, with the tests in Section 5. It needs nothing else from this ADR and ships first, because it saves the most. |
| 3 | `opensecond-scope` in `opensecond/cognition`, with its `craftnotes.dev` explainer (EN and AR), glossary terms and index entry. `opensecond-core::tree` becomes its adapter, with no change in behaviour: every existing `tree.rs` test passes against it. The `spaces` table, with the Personal Space and Main as its home Channel. |
| 4 | `opensecond-agent-turn` in `opensecond/runtime`, with its explainer, glossary terms and index entry, and property tests for the precedence rules, the cursor's at-least-once behaviour, single flight and the hop limit. |
| 5 | Server wiring: SQLite migrations (`rooms.space`, `rooms.visibility`, `scope_agents`, `agent_cursors`, `scope_stars`), the `scope` type and relations in `opensecond_schema()`, `services::agent_turns` over `opensecond-agent-turn`, lanes in place of one session per room, audience containment in context assembly, `opensecond-mnemonic` partitions, and `listen` mode through the Perceive plugin. |
| 6 | Desktop and mobile: the Channels sidebar (Starred, External connections with `+ Add external people`, Channels with `+`, filter and `⋮`, `#` and `🔒`, bold unread), the Agents section, the Channel roster sheet, and the `@mention` typeahead. |

## Consequences

- One vocabulary. Code says `Space`, `Scope`, `Agent` and `Session`. The apps say Space,
  Channel, Thread, Task, Agent, External connections and Starred. New features pick from the two
  lists instead of adding words.
- Several Agents can work in one Channel, each on its own lane, without loops. A Task always has
  its own lane, so ADR 0044's claim rule and the worker gate do not change.
- Private Channels and thread guests are real access rules, enforced by `opensecond-rebac` and by
  audience containment in every context path. The cost is that each context assembly does one
  more ReBAC check per candidate Scope. This is bounded by `MAX_LINKED_CARDS` and the ancestor
  depth.
- The prompt cache survives restarts, idle closes, card writes and profile changes. Every room
  of an Agent shares one cached prefix. The cost: a session started under an old build keeps the
  old static text until it ends or `PREFIX_EPOCH` is bumped, and `prefix_ledger` stores one
  prefix per live session (a few kilobytes each, in the backup).
- Moving rules, profile and cards into user turns means the model reads them as context, not as
  system instructions. `RULES` keeps the sentence that says what the `[Session]` and delta blocks
  are and that they come from the server. The person's own text is never put inside those blocks.
- Two new crates follow the bunyan and bayt pattern: zero I/O, an adapter in OpenSecond, and an
  explainer in two languages. That is extra writing per crate, and it is what keeps them usable
  outside OpenSecond.
- `rooms`, `RoomId` and the routes keep their names, so nothing in the API breaks. The price is
  that the storage name (room) and the domain name (Scope) differ. This ADR is where that is
  written down.
- `opensecond-mnemonic` becomes a dependency in Phase 5. Until then, memory works as ADR 0016 and
  ADR 0034 describe, with the profile delivered by the boot envelope from Phase 2 on.
