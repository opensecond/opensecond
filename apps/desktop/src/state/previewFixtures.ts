import type { PluginDescriptor } from "@/api/types.ts";
import type {
  Approval,
  ChatMsg,
  OpenSecondState,
  Issue,
  Live,
  PinnedMessage,
  QueuedMessage,
  RoomRow,
  RoomTargetPage,
  RunnerSession,
  WorkRow,
} from "@/api/types.ts";
import {
  PREVIEW_AGENTS,
  PREVIEW_AREAS,
  PREVIEW_AUTH_DEVICES,
  PREVIEW_BROWSER,
  PREVIEW_CHROME,
  PREVIEW_CHROME_PAIRING,
  PREVIEW_EXTRA_PROJECTS,
  PREVIEW_NODE_CARD,
  PREVIEW_NODE_LINKS,
  PREVIEW_REPORT,
  PREVIEW_SCHEDULED,
  PREVIEW_TODOS,
  PREVIEW_USAGE,
} from "@/features/phase4PreviewData.ts";
import { demoCenterMessages } from "@/features/chat/sidebar/demoCenterMessages.ts";
import { buildW1PreviewState, isW1Demo, w1Evening } from "./w1Fixtures.ts";
import { isRightSidebarDemo } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { PREVIEW_ROUND_ARTIFACTS, previewAgentThreads, previewPersonalTasks } from "./previewWork.ts";

export const PREVIEW_REPORT_HTML = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <title>Architecture Benchmark & Memory Profile</title>
  <style>:root{color-scheme:light dark;font-family:sans-serif}body{margin:0;padding:24px;background:#1e1915;color:#f5ede3}.card{padding:14px;border-radius:10px;border:1px solid #3b3027;background:#26201b}p.muted{color:#b7aa99;font-size:13px}html[data-eh-scheme="light"] body{background:#fffdf9;color:#1d1712}html[data-eh-scheme="light"] .card{background:#f6f0e6;border-color:#dfd6c7}table{width:100%;border-collapse:collapse;font-size:13px}th,td{text-align:left;padding:8px;border-bottom:1px solid #44382e}</style>
</head>
<body>
  <h1>Electron + Rust Hut Runtime Profile</h1>
  <p class="muted">Single BrowserWindow shell paired with local opensecond-server sidecar over loopback SSE v3.</p>
  <div class="grid">
    <div class="card"><div class="kpi">1</div><div class="label">BrowserWindow</div></div>
    <div class="card"><div class="kpi">60 fps</div><div class="label">Text Stream Pacing</div></div>
    <div class="card"><div class="kpi">&lt; 10 ms</div><div class="label">SSE Handoff Latency</div></div>
  </div>
  <table>
    <thead><tr><th>Surface</th><th>Mechanism</th><th>Status</th></tr></thead>
    <tbody>
      <tr><td>Timeline</td><td>@tanstack/react-virtual dynamic row measurement</td><td>Verified</td></tr>
      <tr><td>Text Selection</td><td>Native DOM Selection API + quote excerpt pill</td><td>Verified</td></tr>
      <tr><td>Report View</td><td>Sandboxed iframe srcDoc inside resizable SplitPane</td><td>Verified</td></tr>
    </tbody>
  </table>
</body>
</html>`;

export const PREVIEW_ROOMS: readonly RoomRow[] = [
  { id: 1, name: "OpenSecond", unread: 0, needs: 2, busy: false, active: true, goal: 1, visibility: "private", kind: "ongoing" },
  {
    id: 2,
    name: "Desktop Shell",
    unread: 2,
    needs: 1,
    busy: false,
    doing: null,
    active: true,
    goal: 2,
    project: 10,
    visibility: "public",
    kind: "ongoing",
    starred: true,
    lastAt: "2026-12-03T06:41:00Z",
    agents: [
      { agent: "main", mode: "active", lanePolicy: "per_channel", role: "member" },
      { agent: "researcher", name: "Researcher", mode: "mention", lanePolicy: "per_channel", role: "member" },
    ],
    notifications: {
      mode: "important",
      priority: "time_sensitive",
      sound: "chime",
      preview: "full",
      icon: { kind: "geometry", shape: "orbit" },
    },
  },
  {
    id: 3,
    name: "Design System",
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    goal: 4,
    project: 11,
    visibility: "public",
    kind: "ongoing",
    lastAt: "2026-12-02T10:00:00Z",
    notifications: { mode: "all", priority: "normal", sound: "default", preview: "full", icon: { kind: "geometry", shape: "hex" } },
  },
  {
    id: 4,
    name: "Local Runtime",
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    goal: 3,
    project: 12,
    visibility: "private",
    kind: "ongoing",
    lastAt: "2026-12-01T09:00:00Z",
    notifications: {
      mode: "all",
      priority: "normal",
      sound: "default",
      preview: "full",
      icon: { kind: "geometry", shape: "concentric", color: "#3E8A8F" },
    },
  },
  {
    id: 5,
    name: "Release Pipeline",
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    goal: 5,
    project: 13,
    visibility: "private",
    kind: "ongoing",
    notifications: {
      mode: "muted",
      priority: "passive",
      sound: "silent",
      preview: "room_only",
      icon: { kind: "geometry", shape: "prism" },
    },
  },
  {
    id: 6,
    name: "Research Notes",
    unread: 1,
    needs: 0,
    busy: false,
    active: true,
    visibility: "private",
    kind: "ongoing",
    starred: true,
    lastAt: "2026-12-03T05:00:00Z",
    externalConnections: [
      { id: 1, room: 6, address: "lina@example.com", name: "Lina Haddad", role: "member", createdAt: "2026-12-02T08:00:00Z" },
    ],
  },
  {
    id: 7,
    name: "Launch Checklist",
    visibility: "public",
    kind: "ongoing",
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    notifications: {
      mode: "all",
      priority: "normal",
      sound: "default",
      preview: "full",
      icon: { kind: "badge", glyph: "✨", color: "#7C3AED" },
    },
  },
  // An external agent's Space: its own room and the two channels under it.
  { id: 8, name: "Proof", unread: 0, needs: 0, busy: false, active: true },
  { id: 9, name: "content-review", unread: 2, needs: 0, busy: false, active: true, parent: 8 },
  { id: 10, name: "partner-updates", unread: 0, needs: 0, busy: false, active: true, parent: 8 },
];

export const PREVIEW_MESSAGES_BY_ROOM: Record<number, readonly ChatMsg[]> = {
  1: [
    {
      id: 101,
      mine: true,
      time: "09:38",
      at: "2026-12-03T06:38:00Z",
      text: "Compare our virtualized timeline, quoting, pinning, and queue flows before opening PR 2.",
    },
    {
      id: 102,
      mine: false,
      time: "09:39",
      at: "2026-12-03T06:39:00Z",
      pinned: true,
      text: `Flagship chat parity on top of the Phase 1 design system:

- **Virtualized history:** loads via \`GET /api/history\`.
- **Selection quoting & queue:** floating **Quote** pill, pinned bar, and FIFO queue tray.`,
      refs: [
        {
          kind: "report",
          label: "runtime-profile.html",
          title: "Electron + Rust Hut Runtime Profile",
          url: "preview://runtime-profile.html",
        },
        {
          kind: "task",
          label: "E-204",
          title: "Verify SSE v3 authoritative turn handoff",
          task: 204,
        },
      ],
      trace: { steps: 6, files: 4, added: 184, removed: 12, commands: 2 },
      threads: [
        {
          room: 2,
          task: 204,
          key: "E-204",
          title: "Verify SSE v3 authoritative turn handoff",
          status: "working",
          planDone: 4,
          planTotal: 6,
          replies: 2,
          unread: 1,
        },
      ],
    },
    {
      id: 103,
      mine: true,
      time: "09:41",
      at: "2026-12-03T06:41:00Z",
      reply: {
        id: 102,
        mine: false,
        at: "2026-12-03T06:39:00Z",
        text: "Native DOM text-selection quoting: highlight any sentence in prose, lists, tables, or code blocks to surface the floating Quote pill",
        quoted: true,
      },
      text: "Confirmed — clicking the quoted excerpt scrolls back cleanly to message #102 and highlights it.",
    },
  ],
  2: [{ id: 201, mine: true, time: "09:20", at: "2026-12-03T06:20:00Z", text: "Check SplitPane clamping." }],
  3: [{ id: 301, mine: false, time: "Yesterday", at: "2026-12-02T14:10:00Z", text: "Tokens mapped from /api/theme." }],
  4: [{ id: 401, mine: false, time: "Yesterday", at: "2026-12-02T11:05:00Z", text: "Loopback sidecar running." }],
  5: [{ id: 501, mine: false, time: "Yesterday", at: "2026-12-02T10:00:00Z", text: "CI checks passed." }],
  8: [
    { id: 801, mine: true, time: "09:12", at: "2026-12-03T06:12:00Z", text: "Check the Northwind launch page before it goes out." },
    {
      id: 802,
      mine: false,
      time: "09:24",
      at: "2026-12-03T06:24:00Z",
      text: "Checked. Three things were off:\n\n- **Uptime:** the page said 99.99%; the published figure is 99.9%.\n- **Two claims** had no source; both now cite one.\n- **Tone:** shortened the opening paragraph.\n\nMy reply to Northwind is ready and waits for your approval.",
    },
  ],
  9: [
    {
      id: 901,
      mine: false,
      time: "09:05",
      at: "2026-12-03T06:05:00Z",
      text: "Two drafts are in review: the launch page and the pricing FAQ. The FAQ still needs a source for its savings figure.",
    },
  ],
  10: [
    {
      id: 1001,
      mine: false,
      time: "Yesterday",
      at: "2026-12-02T15:30:00Z",
      text: "Northwind confirmed the launch date. Nothing goes out to them without your approval.",
    },
  ],
};

export const PREVIEW_PINNED_BY_ROOM: Record<number, readonly PinnedMessage[]> = {
  1: [{ id: 102, mine: false, at: "2026-12-03T06:39:00Z", pinnedAt: "2026-12-03T06:40:00Z", text: "Flagship chat parity." }],
};

export const PREVIEW_LIVE_TURN: Live = {
  turn: 14,
  doing: "Running the layout checks",
  thinkingHeading: "Checking plan dock alignment",
  thinking: "Checking header deduplication and compact subagent card layout.",
  startedAt: new Date(Date.now() - 28_000).toISOString(),
  text: "Auditing live stream components:\n\n- **Phase word**: shimmering indicator.\n- **Plan Dock**: step progress above composer.",
  steps: [
    {
      id: "step-1",
      kind: "tool",
      label: "Read SplitPane.tsx",
      status: "done",
      detail: { files: [{ path: "SplitPane.tsx", added: 12, removed: 0 }] },
    },
    { id: "step-2", kind: "tool", label: "Run vitest", status: "running", detail: { command: "pnpm test", exit: 0 } },
  ],
  groups: [
    {
      id: "grp-read",
      kind: "read",
      summary: "Read 3 files",
      status: "done",
      count: 3,
      files: [{ path: "SplitPane.tsx" }, { path: "Markdown.tsx" }],
    },
    { id: "grp-run", kind: "run", summary: "Running tests", status: "running", count: 2 },
  ],
  subagents: [
    {
      id: "sub-1",
      role: "API Verifier",
      model: "claude-sonnet-4-5",
      status: "done",
      currentStep: "Verified pins",
      toolCount: 4,
      recentSteps: ["Checked openapi"],
      startedAt: new Date(Date.now() - 25_000).toISOString(),
      finishedAt: new Date(Date.now() - 12_000).toISOString(),
    },
    {
      id: "sub-2",
      role: "Contrast Auditor",
      model: "claude-sonnet-4-5",
      status: "running",
      currentStep: "Checking focus rings",
      toolCount: 2,
      recentSteps: ["Scanned tokens"],
      startedAt: new Date(Date.now() - 18_000).toISOString(),
    },
  ],
  plan: [
    { id: "p1", title: "Wire OpenAPI & SSE v3 client", status: "done" },
    { id: "p2", title: "Render Chronicle Spine & Plan Dock", status: "in_progress", activeLabel: "Checking subagent cards & pacing" },
    { id: "p3", title: "Verify quoting, pinning, and queue controls", status: "pending" },
  ],
};

/** `?demo=approval`: a pending approval that asks in the main room. */
export const PREVIEW_INLINE_APPROVAL: Approval = {
  id: 7101,
  agent: "ember",
  agentName: "Ember",
  kind: "post",
  target: "#design-review",
  summary: "Post the release notes to #design-review",
  text: "Shares alpha 14 notes.",
  payloadHash: "sha256:5a1c0b7e2f9d4c3a8b6e1f0d2c4b6a8e9f1d3c5b7a9e0f2d4c6b8a0e1f3d5c7b",
  approver: "owner",
  state: "pending",
  createdAt: "2026-12-03T06:40:00Z",
};

export const PREVIEW_RECAP_REPLY: ChatMsg = {
  id: 104,
  mine: false,
  time: "09:42",
  at: "2026-12-03T06:42:04Z",
  text: "# Alpha 14\n\nRelease notes drafted. Approval required below.",
  trace: { steps: 5, files: 3, added: 96, removed: 14, commands: 2 },
};

/** `?demo=proposals` (dev builds only): a reply that offers work as cards to start or set aside. */
export const PREVIEW_PROPOSAL_REPLY: ChatMsg = {
  id: 105,
  mine: false,
  time: "09:43",
  at: "2026-12-03T06:43:00Z",
  text: "Two things would close this out. I can take either one in its own thread.",
  proposals: [
    {
      id: 1,
      kind: "task",
      title: "Tidy the alpha 14 release notes",
      summary: "Group the fixes by area.",
      scope: "Docs only · about 20 minutes",
      state: "proposed",
    },
    {
      id: 2,
      kind: "routine",
      title: "Weekly dependency check",
      summary: "Look over outdated crates.",
      scope: "Mondays at 9:00 · reports only",
      state: "proposed",
    },
  ],
};

/** `?demo=quick-replies` (dev builds only): an older answer whose chips stay hidden, then a question with one-tap answers. */
export const PREVIEW_QUICK_REPLIES: ChatMsg[] = [
  {
    id: 106,
    mine: false,
    time: "09:44",
    at: "2026-12-03T06:44:00Z",
    text: "The build is green. Want the changelog grouped by area?",
    suggestedReplies: [{ label: "Yes" }, { label: "No" }],
  },
  { id: 107, mine: true, time: "09:45", at: "2026-12-03T06:45:00Z", text: "Yes" },
  {
    id: 108,
    mine: false,
    time: "09:46",
    at: "2026-12-03T06:46:00Z",
    text: "Grouped. The fix for the sign-in loop is ready too. **Ship it in today's build?**",
    suggestedReplies: [
      { label: "Yes, ship it" },
      { label: "Not yet", message: "Not yet, hold it for the next build" },
      { label: "Show me the diff first" },
    ],
  },
];

/** `?demo=question`: a task that asks the owner to pick between options. */
export const PREVIEW_INLINE_QUESTION: WorkRow = {
  id: "task-7201",
  kind: "task",
  task: 7201,
  title: "Choose the composer placeholder",
  who: "Ember",
  state: "needs_you",
  ask: "Which placeholder should the Ask Home composer use?",
  options: ["Work on anything", "What's on your mind?", "Ask, plan or hand off a task"],
  need: "choose",
  asked: "2026-12-03T06:41:00Z",
};

export const PREVIEW_QUEUED: readonly QueuedMessage[] = [
  {
    id: 901,
    text: "Check dark-mode contrast on queued tray.",
    fullText: "Check dark-mode contrast on queued tray.",
    at: "2026-12-03T06:42:10Z",
  },
  {
    id: 902,
    text: "Open runtime-profile.html.",
    fullText: "Open runtime-profile.html.",
    at: "2026-12-03T06:42:28Z",
  },
];

export const PREVIEW_ROOM_TARGET: RoomTargetPage = {
  room: 1,
  target: "auto",
  current: { label: "Server (auto)", online: true, own: false, machine: null, folder: null },
  pinnable: true,
  huts: [
    { machine: "workstation-1", label: "Workstation", online: true, acp: false },
    { machine: "home-pc", label: "Home PC", online: true, acp: true },
    { machine: "build-box", label: "Build Box", online: false },
  ],
  unavailable: [
    {
      model: "gemini-4-neon",
      why: "Gemini isn't set up on Workstation yet",
      missingEngine: "acp",
      machine: "workstation-1",
      deviceLabel: "Workstation",
      canAutoSetup: true,
      fallbackMachine: "home-pc",
      fallbackLabel: "Home PC",
    },
  ],
};

export const PREVIEW_ACCOUNT_PICKER_MESSAGES: readonly ChatMsg[] = [
  {
    id: 941,
    mine: true,
    text: "Email the kitchen contractor and ask if they can start on the 12th instead",
    time: "just now",
    at: "2026-12-20T12:00:00Z",
  },
  {
    id: 942,
    mine: false,
    text: "I wrote the email. You have written to them from both accounts before, so I want to check which one to use.",
    time: "just now",
    at: "2026-12-20T12:00:05Z",
    blocks: [
      {
        kind: "account_picker",
        payload: {
          requestId: "preview-gmail-kitchen",
          connector: "gmail",
          connectorLabel: "Gmail",
          question: "Send from which account?",
          summary: 'To: Marco Costa, Costa Renovações · "Can you start on the 12th?"',
          actionVerb: "Send from",
          previewLabel: "Show the email",
          previewBody:
            "Subject: Kitchen start date\n\nHi Marco,\n\nCould your team start on the 12th instead? Let me know if that works for you.\n\nThanks!",
          projectKey: "Kitchen project",
          projectLabel: "Kitchen",
          options: [
            {
              connectionId: "gmail:personal",
              label: "Personal",
              account: "personal@example.com",
              reason: "The quote came here",
              recommended: true,
            },
            {
              connectionId: "gmail:work",
              label: "Work",
              account: "work@example.com",
              reason: "Last 2 emails were from here",
              recommended: false,
            },
          ],
        },
      },
    ],
  },
];

export function buildPreviewState(roomId = 1, demoMode: string | null = null): OpenSecondState {
  const state = buildBasePreviewState(roomId, demoMode);
  return isW1Demo(demoMode) ? buildW1PreviewState(roomId, state, w1Evening()) : state;
}

function buildBasePreviewState(roomId: number, demoMode: string | null): OpenSecondState {
  const showLiveDemo = demoMode === "live" || demoMode === "queue";
  // `?demo=idle`: nothing of the assistant's is running, so the live pill stays away.
  const idle = demoMode === "idle";
  const baseChat =
    demoMode === "ask"
      ? []
      : isRightSidebarDemo(demoMode) && roomId === 1
        ? demoCenterMessages(demoMode)
        : [
            ...(PREVIEW_MESSAGES_BY_ROOM[roomId] ?? []),
            ...(demoMode === "approval" && roomId === 1 ? [PREVIEW_RECAP_REPLY] : []),
            ...(demoMode === "account-picker" && roomId === 1 ? PREVIEW_ACCOUNT_PICKER_MESSAGES : []),
            ...(import.meta.env.DEV && demoMode === "proposals" && roomId === 1 ? [PREVIEW_PROPOSAL_REPLY] : []),
            ...(import.meta.env.DEV && demoMode === "quick-replies" && roomId === 1 ? PREVIEW_QUICK_REPLIES : []),
          ];
  return {
    on: true,
    busy: showLiveDemo,
    live: showLiveDemo ? PREVIEW_LIVE_TURN : null,
    unread: false,
    pending: 0,
    room: roomId,
    rooms: [...PREVIEW_ROOMS],
    starred: PREVIEW_ROOMS.filter((r) => r.starred).map((r) => r.id),
    externalConnections: PREVIEW_ROOMS.flatMap((r) => r.externalConnections ?? []),
    chat: baseChat,
    earlier: roomId === 1,
    pinned: [...(PREVIEW_PINNED_BY_ROOM[roomId] ?? [])],
    queued: demoMode === "queue" ? [...PREVIEW_QUEUED] : [],
    busySendMode: "queue",
    showContextIndicator: true,
    roomContext: {
      usedTokens: 48_200,
      maxTokens: 200_000,
      percent: 24,
      inputTokens: 3_200,
      cacheReadTokens: 42_000,
      cacheWriteTokens: 3_000,
      model: roomId === 2 ? "claude-opus-4-5" : "claude-sonnet-4-5",
      estimated: false,
      updatedAt: "2026-12-03T06:38:00Z",
    },
    emberName: { name: "Ember", custom: false, at: null },
    roomTarget: PREVIEW_ROOM_TARGET.current,
    roomNotifications: PREVIEW_ROOMS.find((r) => r.id === roomId)?.notifications ?? null,
    voice: true,
    needs: { total: 3, tasks: 2, sessions: 0, approvals: 1, later: 1 },
    ...(demoMode === "approval" ? { approvals: [PREVIEW_INLINE_APPROVAL] } : {}),
    ...(demoMode === "question" ? { working: [PREVIEW_INLINE_QUESTION] } : {}),
    projects: [...PREVIEW_EXTRA_PROJECTS],
    areas: [...PREVIEW_AREAS],
    todos: [...PREVIEW_TODOS],
    report: PREVIEW_REPORT,
    usage: [...PREVIEW_USAGE],
    auth: { mode: "report", bound: true, devices: [...PREVIEW_AUTH_DEVICES] },
    chrome: [...PREVIEW_CHROME],
    chromePairing: [...PREVIEW_CHROME_PAIRING],
    agents: PREVIEW_AGENTS.map((a) => ({
      id: a.id,
      name: a.name,
      principal: a.principal,
      room: a.room ?? 1,
      enabled: a.enabled,
      pendingApprovals: a.pendingApprovals,
    })),
    nodeCard: PREVIEW_NODE_CARD,
    nodeLinks: [...PREVIEW_NODE_LINKS],
    browser: PREVIEW_BROWSER,
    watches: PREVIEW_SCHEDULED.items
      .filter((s) => s.watch)
      .map((s) => ({
        id: s.watch!,
        title: s.title,
        what: s.title,
        every: 900,
        until: s.nextAt ?? new Date().toISOString(),
        nextAt: s.nextAt ?? new Date().toISOString(),
        note: s.note ?? "",
        noteAt: s.noteAt,
      })),
    checkins: PREVIEW_SCHEDULED.items
      .filter((s) => s.checkin)
      .map((s) => ({
        at: s.checkin!,
        why: s.title,
      })),
    goals: [
      {
        id: 1,
        title: "Ship Electron Desktop",
        why: "Cross-platform speed and native design system",
        rank: 1,
        short: "Electron",
        week: { owner: 2, assistant: 9 },
      },
      {
        id: 2,
        title: "Design Craftsmanship",
        why: "Accessible, crisp, distraction-free workspace",
        rank: 2,
        short: "Design",
        week: { owner: 1, assistant: 5 },
      },
    ],
    issues: [
      {
        id: 204,
        key: "E-204",
        title: "Verify SSE v3 authoritative turn handoff",
        owner: "assistant",
        status: "working",
        project: "Desktop Shell",
        priority: 1,
        today: true,
        updated: "2026-12-03T06:35:00Z",
      },
      {
        id: 205,
        key: "E-205",
        title: "Review quoted-reply and message-queue UX polish",
        owner: "owner",
        status: "waiting",
        project: "Design System",
        priority: 1,
        today: true,
        action: "Confirm BusySendMode pill placement",
        updated: "2026-12-03T06:30:00Z",
      },
      {
        id: 240,
        key: "E-240",
        title: "Redesign the search screen so it feels simple again",
        owner: "owner",
        status: "waiting",
        project: "Research",
        priority: 1,
        today: true,
        action: "Pick a direction: keep Round 5, or ask for changes.",
        updated: new Date(Date.now() - 2 * 60_000).toISOString(),
        artifacts: PREVIEW_ROUND_ARTIFACTS,
        plan: { done: 2, total: 3 },
        ...{
          history: [
            {
              at: new Date(Date.now() - 26 * 3_600_000).toISOString(),
              who: "owner",
              kind: "message",
              text: "Hard to deal with. Keep it simple.",
            },
            {
              at: new Date(Date.now() - 3_600_000).toISOString(),
              who: "assistant",
              kind: "checkpoint",
              round: 5,
              text: "Round 5 is a plain search box, with people as faces on top and an answer above the results. Four screens, click any to see it full size.",
            },
          ],
        },
        // The page reads a sample plan off the issue (resolvePreviewTaskPage); Issue itself has no plan.
        ...{
          fullPlan: {
            summary: { done: 2, total: 3, current: { id: 3, title: "You pick one", state: "blocked" } },
            steps: [
              { id: 1, title: "Read the current search and the feedback", state: "done" },
              { id: 2, title: "Design rounds until it feels right", state: "done" },
              { id: 3, title: "You pick one", state: "blocked" },
            ],
          },
        },
      },
      ...previewPersonalTasks(),
      ...previewAgentThreads(new Date(), idle),
      ...(import.meta.env.DEV && demoMode === "sessions" ? [PREVIEW_SESSION_TASK] : []),
    ],
    sessions: [
      {
        id: "r-demo01",
        machine: "workstation-1",
        place: "Workstation",
        title: "Port flagship chat & SSE v3",
        project: "Desktop Shell",
        status: idle ? "idle" : "running",
        updatedAt: "2026-12-03T06:38:00Z",
        doing: "Testing quoting & message queue",
        account: "primary",
        accountName: "Work Account",
        cwd: "~/Documents/opensecond",
        branch: "feat/electron-desktop-phase2-chat",
        ask: null,
        last: "Passing 27/27 Phase 1 checks",
        statusLine: "Running Vitest",
        since: new Date(Date.now() - 37 * 60_000).toISOString(),
        direct: false,
        model: "claude-sonnet-4-5",
        effort: "high",
        question: null,
        tasks: [204],
        room: 1,
      },
      ...(import.meta.env.DEV && demoMode === "sessions" ? previewDeviceSessions() : []),
    ],
  };
}

/** `?demo=sessions` (dev builds only): an agent task a coding session on the workstation works on. */
const PREVIEW_SESSION_TASK: Issue = {
  id: 306,
  key: "E-306",
  title: "Audit dark-mode contrast",
  owner: "assistant",
  status: "working",
  section: "running",
  priority: 1,
  today: false,
  pid: 11,
  project: "Design System",
  updated: new Date(Date.now() - 60_000).toISOString(),
  live: {
    state: "running",
    alarm: false,
    since: new Date(Date.now() - 9 * 60_000).toISOString(),
    run: { machine: "workstation-1", place: "Workstation", thread: "r-demo03", title: null, worker: false, session: "r-demo03" },
  },
  plan: { done: 2, total: 5, current: { id: 3, title: "Check text on raised surfaces", state: "doing" } },
};

/**
 * `?demo=sessions` (dev builds only): beside the worker in Design System, the coding session working on E-306 (shown once,
 * as that task) and the person's own session in the same room.
 */
function previewDeviceSessions(): RunnerSession[] {
  const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
  const base = {
    project: "Design System",
    account: "primary",
    accountName: "Work Account",
    ask: null,
    last: null,
    statusLine: null,
    model: "claude-sonnet-4-5",
    effort: "high",
    question: null,
    branch: null,
  };
  return [
    {
      ...base,
      id: "r-demo03",
      machine: "workstation-1",
      place: "Workstation",
      title: "Audit dark-mode contrast",
      status: "running",
      updatedAt: ago(1),
      doing: "Running: pnpm test contrast",
      cwd: "~/Documents/opensecond",
      since: ago(9),
      direct: false,
      tasks: [306],
      room: 1,
    },
    {
      ...base,
      id: "r-demo02",
      machine: "macbook",
      place: "MacBook Pro",
      title: "Try a softer focus ring",
      status: "running",
      updatedAt: ago(3),
      doing: "Editing tokens.css",
      cwd: "~/code/opensecond",
      since: ago(5),
      direct: true,
      tasks: [],
      room: 3,
    },
  ];
}

/** `?demo=focus`: the built-in Focus plugin, enabled, so the chat's Focus rail can open in Preview Mode. */
export const PREVIEW_FOCUS_PLUGIN: PluginDescriptor = {
  id: "focus",
  name: "Focus",
  version: "1.0.0",
  description: "A stack of what you are focused on, beside the chat.",
  source: "builtin",
  enabled: true,
  defaultEnabled: true,
  capabilities: [],
  hooks: [],
  migrations: [],
  uiSlots: [
    { slot: "chat.rightRail", slotId: "focus-stack-rail", title: "Focus Stack", priority: 10 },
    { slot: "settings.panel", slotId: "focus-settings", title: "Focus", priority: 10 },
  ],
  health: { status: "healthy", consecutiveFailures: 0, totalFailures: 0 },
};
