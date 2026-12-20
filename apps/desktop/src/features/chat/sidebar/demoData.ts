import type { Fact, NodeCard, NodeLink, Note } from "@/api/types.ts";
import { w1ContextForRoom, w1SidebarThreads } from "@/state/w1Fixtures.sidebar.ts";
import { isW1SidebarDemo, type RoomPreviewEdits } from "./roomSidebarStore.ts";
import type { ChannelOutputItem, ChannelThreadItem } from "./threadModel.ts";

export { isRightSidebarDemo } from "./roomSidebarStore.ts";

export function demoThreadsForRoom(roomId: number, demoVariant: string | null, edits?: RoomPreviewEdits): ChannelThreadItem[] {
  if (isW1SidebarDemo(demoVariant)) return applyPreviewEdits(roomId, w1SidebarThreads(roomId), edits);
  const isWaitingVariant = demoVariant === "rc3" || demoVariant === "thread-waiting";

  const multiAccount: ChannelThreadItem = isWaitingVariant
    ? {
        id: "task:401",
        kind: "task",
        group: "waiting",
        title: "Multi-account Apps & By-Space",
        subtitle: "Ready to merge PR #419 into main?",
        taskId: 401,
        roomId: 401,
        parentRoomId: roomId,
        prNumber: 419,
        externalUrl: "https://github.com/opensecond/opensecond/pull/419",
        planDone: 7,
        planTotal: 9,
        progressFraction: 7 / 9,
        unread: true,
        updatedAt: "2026-12-20T10:22:00Z",
        timeLabel: "2m",
        repliesCount: 3,
        workerName: "Coding Worker",
        workerPlace: "Linux PC",
        planSummaryNote: "38 tests passed",
        planDurationLabel: "2m 14s",
        planSteps: [
          { id: 1, title: "Audit existing connections table", state: "done" },
          {
            id: 2,
            title: "Add per-space account schema",
            state: "done",
            linkLabel: "diff",
            linkUrl: "https://github.com/opensecond/opensecond/pull/419/files",
          },
          {
            id: 3,
            title: "Wire space switcher fallback",
            state: "done",
            linkLabel: "PR #419",
            linkUrl: "https://github.com/opensecond/opensecond/pull/419",
          },
          { id: 4, title: "Migrate existing Personal apps", state: "done" },
          { id: 5, title: "Persist multi-account routing rules", state: "done" },
          { id: 6, title: "Write integration tests for isolation", state: "done" },
          { id: 7, title: "Run desktop switcher preview check", state: "done" },
          { id: 8, title: "Merge PR #419 into main", state: "doing" },
          { id: 9, title: "Verify Toronto staging rollout", state: "todo" },
        ],
        messages: [
          {
            id: "m-401-1",
            mine: true,
            author: "Alex",
            time: "10:14",
            text: "Wire multi-account Apps & By-Space routing and add integration tests on PR #419.",
          },
          {
            id: "m-401-2",
            mine: false,
            author: "Coding Worker",
            place: "Linux PC",
            time: "just now",
            text: "Implemented per-space app routing on `feat/by-space-app-routing` (+312 -48 across 7 files). All 38 CI checks passed and the desktop switcher preview is verified in Toronto staging.",
            refs: [
              {
                label: "PR #419",
                kind: "pr",
                url: "https://github.com/opensecond/opensecond/pull/419",
                external: true,
              },
              { label: "routing.rs", kind: "file" },
              { label: "space_store.ts", kind: "file" },
              { label: "switcher-preview.png", kind: "link", external: true },
            ],
          },
        ],
        decision: {
          question: "Ready to merge PR #419 into main?",
          context: "Existing Personal space apps migrate automatically. Merging deploys to Toronto staging in ~3 min.",
          refLabel: "PR #419",
          options: ["Approve & merge", "Ask for changes"],
        },
      }
    : {
        id: "task:401",
        kind: "task",
        group: "working",
        title: "Multi-account Apps & By-Space",
        subtitle: "Step 5 of 9 · Running API tests",
        taskId: 401,
        roomId: 401,
        parentRoomId: roomId,
        prNumber: 419,
        externalUrl: "https://github.com/opensecond/opensecond/pull/419",
        planDone: 5,
        planTotal: 9,
        progressFraction: 5 / 9,
        unread: false,
        updatedAt: "2026-12-20T10:19:00Z",
        timeLabel: "2m",
        repliesCount: 2,
        workerName: "Coding Worker",
        workerPlace: "Linux PC",
        planSteps: [
          { id: 1, title: "Audit existing connections table", state: "done" },
          {
            id: 2,
            title: "Add per-space account schema",
            state: "done",
            linkLabel: "diff",
            linkUrl: "https://github.com/opensecond/opensecond/pull/419/files",
          },
          {
            id: 3,
            title: "Wire space switcher fallback",
            state: "done",
            linkLabel: "PR #419",
            linkUrl: "https://github.com/opensecond/opensecond/pull/419",
          },
          {
            id: 4,
            title: "Migrate existing Personal apps",
            state: "done",
            linkLabel: "tests",
            linkUrl: "https://github.com/opensecond/opensecond/pull/419/checks",
          },
          { id: 5, title: "Persist multi-account routing rules", state: "doing" },
          { id: 6, title: "Wire account switcher API handlers", state: "todo" },
          { id: 7, title: "Add multi-space isolation tests", state: "todo" },
          { id: 8, title: "Update desktop preview snapshots", state: "todo" },
          { id: 9, title: "Prepare Toronto staging check", state: "todo" },
        ],
        milestones: [
          {
            id: "ms-1",
            title: "Inspected Doop frames & connections API",
            durationLabel: "14s",
            steps: [
              { id: "ms-1-a", kind: "info", label: "Read connections router and space scoping middleware" },
              { id: "ms-1-b", kind: "command", label: "rg -n by_space apps/desktop/src", passed: true, durationLabel: "0.4s" },
            ],
          },
        ],
        activeHeadline: "Writing routing integration tests…",
        activeToolSteps: [
          { id: "at-1", kind: "edit", label: "Edited routing.rs", added: 64, removed: 12 },
          { id: "at-2", kind: "command", label: "cargo test · 12 passed", passed: true, durationLabel: "3.2s" },
          { id: "at-3", kind: "running", label: "Running multi-space isolation suite…" },
        ],
        messages: [
          {
            id: "m-401-1",
            mine: true,
            author: "Alex",
            time: "10:14",
            text: "Wire multi-account Apps & By-Space routing and add integration tests on PR #419.",
          },
        ],
      };

  const base: ChannelThreadItem[] = [
    {
      id: "task:400",
      kind: "task",
      group: "waiting",
      title: "Workspace SSO & callback URLs",
      subtitle: "Approve updated redirect list before staging deploy",
      taskId: 400,
      roomId: 400,
      parentRoomId: roomId,
      prNumber: 418,
      externalUrl: "https://github.com/opensecond/opensecond/pull/418",
      planDone: 4,
      planTotal: 5,
      progressFraction: 4 / 5,
      unread: true,
      updatedAt: "2026-12-20T10:12:00Z",
      timeLabel: "8m",
      repliesCount: 2,
      workerName: "Release Ops",
      workerPlace: "Toronto staging",
      planSummaryNote: "SSO callback checks passed",
      planDurationLabel: "1m 48s",
      planSteps: [
        { id: 1, title: "Collect callback origins", state: "done" },
        { id: 2, title: "Validate wildcard restrictions", state: "done" },
        { id: 3, title: "Update staging config", state: "done" },
        { id: 4, title: "Run OAuth smoke checks", state: "done" },
        { id: 5, title: "Deploy updated redirect list", state: "todo" },
      ],
      messages: [
        {
          id: "m-400-1",
          mine: false,
          author: "Release Ops",
          place: "Toronto staging",
          time: "8m",
          text: "Staging SSO redirect validation passed across desktop and web callbacks. Ready for final sign-off.",
        },
      ],
      decision: {
        question: "Approve updated redirect list for Toronto staging?",
        context: "Adds desktop loopback and staging callback URLs while dropping the legacy wildcard origin.",
        refLabel: "PR #418",
        options: ["Approve & deploy", "Ask for changes"],
      },
    },
    multiAccount,
    {
      id: "task:403",
      kind: "task",
      group: "working",
      title: "NYC & Toronto payroll export",
      subtitle: "Step 2 of 5 · Validating USD tax rows",
      taskId: 403,
      roomId: 403,
      parentRoomId: roomId,
      prNumber: 421,
      externalUrl: "https://github.com/opensecond/opensecond/pull/421",
      planDone: 2,
      planTotal: 5,
      progressFraction: 2 / 5,
      unread: false,
      updatedAt: "2026-12-20T10:15:00Z",
      timeLabel: "6m",
      repliesCount: 1,
      workerName: "Coding Worker",
      workerPlace: "Workstation",
      planSteps: [
        { id: 1, title: "Parse NYC and Ontario tax brackets", state: "done" },
        { id: 2, title: "Validate USD and CAD rounding rules", state: "doing" },
        { id: 3, title: "Generate CSV export fixtures", state: "todo" },
        { id: 4, title: "Run reconciliation assertions", state: "todo" },
        { id: 5, title: "Publish export preview", state: "todo" },
      ],
      messages: [
        {
          id: "m-403-1",
          mine: true,
          author: "Alex",
          time: "10:10",
          text: "Verify the NYC and Toronto payroll export handles USD rounding cleanly.",
        },
      ],
    },
    {
      id: "room:402",
      kind: "discussion",
      group: "idle",
      title: "Pick a contractor",
      subtitle: "All agree: Northstar Build, $14k · 4 replies",
      roomId: 402,
      parentRoomId: roomId,
      unread: true,
      updatedAt: "2026-12-20T10:39:00Z",
      timeLabel: "",
      repliesCount: 4,
      consensusSummary: "All agree: Northstar Build, $14k",
      planSteps: [],
      messages: [
        {
          id: "m-402-1",
          mine: false,
          author: "OpenSecond",
          role: "Lead",
          time: "10:38",
          text: "Maple Ridge is $3k cheaper ($11k vs $14k) and starts a week earlier. Budget, Research — anything missing?",
        },
        {
          id: "m-402-2",
          mine: false,
          author: "Budget",
          role: "Budget",
          time: "10:38",
          text: "Maple Ridge leaves out Toronto permit fees and drywall patching. Like for like it's only $900 less, and Northstar Build adds a 3-year warranty. I'd pick Northstar.",
        },
        {
          id: "m-402-3",
          mine: false,
          author: "Research Analyst",
          role: "Research",
          time: "10:39",
          text: "Northstar Build is 4.8★ from 64 GTA reviews. Maple Ridge is 4.1★ from 9. Northstar too.",
        },
        {
          id: "m-402-4",
          mine: false,
          author: "OpenSecond",
          role: "Lead",
          time: "10:39",
          text: "Fair call. Switching my pick to Northstar Build.",
        },
      ],
    },
    {
      id: "room:404",
      kind: "discussion",
      group: "idle",
      title: "Q1 desktop onboarding copy",
      subtitle: "Drafted 3 hero variants with Maya · 6 replies",
      roomId: 404,
      parentRoomId: roomId,
      unread: false,
      updatedAt: "2026-12-20T08:15:00Z",
      timeLabel: "2h",
      repliesCount: 6,
      consensusSummary: "Shortlisted variant B for beta users",
      planSteps: [],
      messages: [
        {
          id: "m-404-1",
          mine: false,
          author: "OpenSecond",
          role: "Lead",
          time: "08:02",
          text: "Drafted three concise onboarding headlines with Maya for the Q1 desktop release. Variant B leads with calm monochrome workspaces.",
        },
      ],
    },
    {
      id: "task:395",
      kind: "task",
      group: "resolved",
      title: "SSO redirect validation",
      subtitle: "Merged to main",
      taskId: 395,
      parentRoomId: roomId,
      prNumber: 418,
      updatedAt: "2026-12-20T08:00:00Z",
      timeLabel: "2h",
      repliesCount: 3,
      planDone: 4,
      planTotal: 4,
      planSteps: [],
    },
    {
      id: "task:394",
      kind: "task",
      group: "resolved",
      title: "Space switcher header layout",
      subtitle: "Shipped in desktop build",
      taskId: 394,
      parentRoomId: roomId,
      prNumber: 417,
      updatedAt: "2026-12-19T10:00:00Z",
      timeLabel: "1d",
      repliesCount: 5,
      planDone: 5,
      planTotal: 5,
      planSteps: [],
    },
    {
      id: "task:393",
      kind: "task",
      group: "resolved",
      title: "Toronto staging smoke check",
      subtitle: "All 14 checks green",
      taskId: 393,
      parentRoomId: roomId,
      updatedAt: "2026-12-18T16:00:00Z",
      timeLabel: "2d",
      repliesCount: 2,
      planSteps: [],
    },
    {
      id: "room:392",
      kind: "discussion",
      group: "resolved",
      title: "Q1 roadmap deck outline",
      subtitle: "Shared outline with Maya · 4 replies",
      roomId: 392,
      parentRoomId: roomId,
      updatedAt: "2026-12-17T14:00:00Z",
      timeLabel: "3d",
      repliesCount: 4,
      planSteps: [],
    },
  ];

  return applyPreviewEdits(roomId, base, edits);
}

/** Applies optimistic preview edits (created threads, replies, stopped, decisions, resolved). */
function applyPreviewEdits(roomId: number, base: readonly ChannelThreadItem[], edits?: RoomPreviewEdits): ChannelThreadItem[] {
  const created: ChannelThreadItem[] = (edits?.createdThreads ?? []).map((c) => ({
    id: c.id,
    kind: "discussion",
    group: "idle",
    title: c.title,
    subtitle: c.body || "New thread",
    parentRoomId: roomId,
    unread: false,
    updatedAt: c.createdAt,
    timeLabel: "now",
    repliesCount: c.body ? 1 : 0,
    planSteps: [],
    messages: c.body ? [{ id: `${c.id}-m1`, mine: true, author: "Alex", time: "now", text: c.body }] : [],
  }));

  return [...created, ...base].map((item) => {
    if (!edits) return item;
    let next = item;
    const localReplies = edits.repliesByThread[item.id];
    if (localReplies?.length) {
      next = {
        ...next,
        repliesCount: next.repliesCount + localReplies.length,
        messages: [...(next.messages ?? []), ...localReplies.map((r) => ({ ...r }))],
      };
    }
    if (edits.stoppedThreadIds.includes(item.id) && next.group === "working") {
      next = { ...next, group: "idle", subtitle: "Stopped" };
    }
    if (edits.answeredDecisions[item.id] && next.group === "waiting") {
      next = { ...next, group: "resolved", decision: null, subtitle: edits.answeredDecisions[item.id]! };
    }
    if (edits.resolvedThreadIds.includes(item.id)) {
      next = { ...next, group: "resolved" };
    } else if (edits.reopenedThreadIds.includes(item.id) && next.group === "resolved") {
      next = { ...next, group: "idle" };
    }
    return next;
  });
}

export interface DemoContextData {
  card: NodeCard;
  folder: string;
  device: string;
  mode: string;
  spaceName: string;
  apps: string[];
  facts: Fact[];
  notes: Note[];
  outputs: ChannelOutputItem[];
  agents: { id: string; name: string; mode: "active" | "listen" | "mention" }[];
  links: NodeLink[];
  /** Connector keys of the apps, shown as their marks. */
  appMarks?: string[];
  /** Pinned files shown before anything is pinned in the preview. */
  pinned?: { id: string; name: string; meta?: string }[];
  /** How many files there are in all, when only the latest are listed. */
  filesTotal?: number;
}

export function demoContextForRoom(roomId: number, demoVariant?: string | null): DemoContextData {
  if (isW1SidebarDemo(demoVariant)) return w1ContextForRoom(roomId);
  return {
    card: {
      room: roomId,
      summary: "Keep desktop UI strictly monochrome; prefer Rust for backend services.",
      updatedAt: "2026-12-20T09:00:00Z",
    },
    folder: "opensecond",
    device: "This computer",
    mode: "Default",
    spaceName: "Personal space",
    apps: ["GitHub", "Doop", "Gmail (Work)"],
    facts: [
      {
        id: "demo-usd",
        category: "preferences",
        title: "Demo currency and examples",
        text: "Default to USD ($) and US/Canada examples in product demos.",
        source: "You said it · today",
        updated: "2026-12-20T09:30:00Z",
      },
      {
        id: "demo-routing",
        category: "architecture",
        title: "By-Space fallback rule",
        text: "By-Space app routing falls back to Personal when unset.",
        source: "Saved from PR #418",
        updated: "2026-12-19T14:20:00Z",
      },
    ],
    notes: [
      {
        uid: "note-1",
        who: "assistant",
        day: "2026-12-20",
        at: "2026-12-20T08:40:00Z",
        text: "Toronto staging deploys take roughly 3 minutes after merge.",
        created: "2026-12-20T08:40:00Z",
        updated: "2026-12-20T08:40:00Z",
      },
      {
        uid: "note-2",
        who: "assistant",
        day: "2026-12-19",
        at: "2026-12-19T17:15:00Z",
        text: "Keep desktop bundle checks green with lazy-loaded inspector panes.",
        created: "2026-12-19T17:15:00Z",
        updated: "2026-12-19T17:15:00Z",
      },
      {
        uid: "note-3",
        who: "assistant",
        day: "2026-12-18",
        at: "2026-12-18T11:00:00Z",
        text: "Northstar Build quote includes Toronto permit fees and a 3-year warranty.",
        created: "2026-12-18T11:00:00Z",
        updated: "2026-12-18T11:00:00Z",
      },
    ],
    outputs: [
      {
        id: "demo-out-1",
        kind: "pr",
        title: "PR #418 · SSO redirect rules",
        url: "https://github.com/opensecond/opensecond/pull/418",
        updatedAt: "2026-12-20T08:15:00Z",
        timeLabel: "2h ago",
      },
      {
        id: "demo-out-2",
        kind: "pr",
        title: "PR #417 · Space switcher header",
        url: "https://github.com/opensecond/opensecond/pull/417",
        updatedAt: "2026-12-19T10:00:00Z",
        timeLabel: "1d ago",
      },
      {
        id: "demo-out-3",
        kind: "image",
        title: "sidebar-redesign.png",
        url: "preview://sidebar-redesign.png",
        file: { name: "sidebar-redesign.png", url: "preview://sidebar-redesign.png", kind: "image" },
        updatedAt: "2026-12-19T09:00:00Z",
        timeLabel: "1d ago",
      },
      {
        id: "demo-out-4",
        kind: "html",
        title: "architecture-brief.html",
        url: "preview://runtime-profile.html",
        updatedAt: "2026-12-17T12:00:00Z",
        timeLabel: "3d ago",
      },
    ],
    agents: [
      { id: "orchestrator", name: "Orchestrator", mode: "active" },
      { id: "release-ops", name: "Release Ops", mode: "mention" },
    ],
    links: [
      {
        id: 701,
        from: roomId,
        to: 3,
        peer: 3,
        peerName: "Design",
        kind: "informs",
        direction: "incoming",
        note: "Reads from #Design",
        createdAt: "2026-12-18T10:00:00Z",
        updatedAt: "2026-12-18T10:00:00Z",
      },
    ],
  };
}
