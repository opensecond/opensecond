import { useMemo } from "react";
import { OpenSecondApiClient } from "@/api/client.ts";
import type {
  Approval,
  AreaTree,
  Branches,
  Decision,
  FolderListing,
  FolderRoots,
  Issue,
  RunnerSession,
  SessionTranscript,
  TaskPage,
  TaskView,
  WorkRow,
} from "@/api/types.ts";
import { PREVIEW_ROUND_ARTIFACTS } from "@/state/previewWork.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** Returns a memoized API client when connected to a live server, or `null` in preview mode. */
export function usePhase3Client(): OpenSecondApiClient | null {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const accessToken = useWorkspace((s) => s.session?.accessToken ?? null);

  return useMemo(() => {
    if (connectionMode === "preview" || !activeUrl) return null;
    // The workspace's own client renews the session on a 401; a page's copy would keep sending a dead token.
    const shared = store.getState().getClient();
    if (shared && shared.getBaseUrl() === activeUrl.replace(/\/+$/, "")) return shared;
    return new OpenSecondApiClient({ baseUrl: activeUrl, accessToken });
  }, [store, connectionMode, activeUrl, accessToken]);
}

export function isoDayOffset(daysOffset: number, base = new Date()): string {
  const next = new Date(base.getTime());
  next.setUTCHours(12, 0, 0, 0);
  next.setUTCDate(next.getUTCDate() + daysOffset);
  return next.toISOString().slice(0, 10);
}

export function todayIsoDay(now = new Date()): string {
  const yyyy = now.getFullYear();
  const mm = String(now.getMonth() + 1).padStart(2, "0");
  const dd = String(now.getDate()).padStart(2, "0");
  return `${yyyy}-${mm}-${dd}`;
}

export function formatRelativeTime(iso: string | null | undefined, nowMs = Date.now()): string {
  if (!iso) return "";
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return iso;
  const diffSec = Math.round((nowMs - ts) / 1000);
  if (diffSec < 0) {
    const absSec = Math.abs(diffSec);
    if (absSec < 60) return "in <1m";
    if (absSec < 3600) return `in ${Math.round(absSec / 60)}m`;
    if (absSec < 86_400) return `in ${Math.round(absSec / 3600)}h`;
    return `in ${Math.round(absSec / 86_400)}d`;
  }
  if (diffSec < 45) return "just now";
  if (diffSec < 3600) return `${Math.floor(diffSec / 60)}m ago`;
  if (diffSec < 86_400) return `${Math.floor(diffSec / 3600)}h ago`;
  const days = Math.floor(diffSec / 86_400);
  if (days < 14) return `${days}d ago`;
  return new Date(ts).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

export function formatDayLabel(day: string | null | undefined, today = todayIsoDay()): string {
  if (!day) return "";
  if (day === today) return "Today";
  const a = Date.parse(`${day}T12:00:00Z`);
  const b = Date.parse(`${today}T12:00:00Z`);
  if (Number.isFinite(a) && Number.isFinite(b)) {
    const deltaDays = Math.round((a - b) / 86_400_000);
    if (deltaDays === -1) return "Yesterday";
    if (deltaDays === 1) return "Tomorrow";
    if (deltaDays < -1) return `${Math.abs(deltaDays)}d overdue`;
    if (deltaDays <= 7) return `In ${deltaDays}d`;
  }
  return day;
}

export function formatElapsedSince(iso: string | null | undefined, nowMs = Date.now()): string {
  if (!iso) return "0s";
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return "0s";
  const sec = Math.max(0, Math.floor((nowMs - ts) / 1000));
  if (sec < 60) return `${sec}s`;
  const min = Math.floor(sec / 60);
  const remSec = sec % 60;
  if (min < 60) return `${min}m ${String(remSec).padStart(2, "0")}s`;
  const hr = Math.floor(min / 60);
  return `${hr}h ${min % 60}m`;
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return "Unknown size";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function formatCurrency(cents: number | null | undefined, currency?: string | null): string | null {
  if (cents === null || cents === undefined || !Number.isFinite(cents)) return null;
  const code = (currency ?? "USD").toUpperCase();
  try {
    return new Intl.NumberFormat(undefined, { style: "currency", currency: code }).format(cents / 100);
  } catch {
    return `${(cents / 100).toFixed(2)} ${code}`;
  }
}

export function shortSha(sha256: string | null | undefined): string {
  if (!sha256) return "";
  return sha256.length <= 14 ? sha256 : `${sha256.slice(0, 12)}…`;
}

export function goalDotVar(goalId: number | null | undefined): string {
  if (!goalId || goalId < 1) return "var(--eh-text-faint)";
  const idx = ((goalId - 1) % 7) + 1;
  return `var(--eh-goal-${idx})`;
}

export async function copyToClipboard(text: string): Promise<boolean> {
  const clipboard = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
  if (!clipboard?.writeText) return false;
  try {
    await clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

/** Attaches a `.catch` handler to optional async event actions so callbacks never float unhandled rejections. */
export function fireAndForget(task: Promise<unknown> | void): void {
  if (task instanceof Promise) {
    task.catch(() => undefined);
  }
}

// ---------------------------------------------------------------------------
// Public-safe Phase 3 Preview Fixtures (used seamlessly when connectionMode === "preview")
// ---------------------------------------------------------------------------

const DAY_TODAY = isoDayOffset(0);
const DAY_OVERDUE = isoDayOffset(-1);
const DAY_WEEK = isoDayOffset(3);
const DAY_MONTH = isoDayOffset(18);
const DAY_LATER = isoDayOffset(45);

export const PREVIEW_DECISIONS_BY_TASK: Record<number, Decision> = {
  205: {
    question: "Pick the BusySendMode composer interaction while an assistant turn is active.",
    kind: "choose",
    context: "User testing on desktop compared Queue-by-default against Interrupt-by-default.",
    brief: [
      "Preserving typed messages in a FIFO tray prevents accidental context cuts.",
      "Interrupt mode remains one click away in the composer segmented pill.",
    ],
    recommend: 0,
    asked: new Date(Date.now() - 25 * 60_000).toISOString(),
    options: ["Queue by default (FIFO tray)", "Interrupt current turn immediately", "Prompt on every send"],
    notes: [
      "Matches server default and exposes Run now / Cancel per queued bubble.",
      "Cancels active streaming turn whenever the user hits Enter.",
      "Adds extra confirmation friction during rapid follow-ups.",
    ],
    choices: [
      {
        label: "A · Recommended",
        title: "Queue by default + inline tray",
        badge: "Low friction",
        summary: "Buffers outgoing prompts into a visible FIFO tray above the composer with Run now & Cancel actions.",
        fields: [
          { k: "Server API", v: "busySendMode: queue" },
          { k: "Latency", v: "0ms turn disruption" },
          { k: "Override", v: "1-click Interrupt toggle" },
        ],
        why: "Avoids truncating multi-step tool turns while keeping urgent steers accessible.",
        then: "Updates workspace defaults and closes E-205.",
      },
      {
        label: "B · Steer first",
        title: "Interrupt current turn on Enter",
        badge: "Aggressive",
        summary: "Calls /api/rooms/{id}/steer on every outgoing message when the assistant is busy.",
        fields: [
          { k: "Server API", v: "busySendMode: interrupt" },
          { k: "Risk", v: "Aborts partial tool work" },
          { k: "Override", v: "Switch back in header" },
        ],
        why: "Best for rapid course corrections, noisier for long autonomous runs.",
        then: "Sets Interrupt as the workspace default.",
      },
    ],
  },
  206: {
    question: "Send the v0.2 Electron preview changelog note to the beta testers channel?",
    kind: "approve",
    context: "All 27 Foundation + Chat checks are green and artifact binaries are signed.",
    asked: new Date(Date.now() - 55 * 60_000).toISOString(),
    recommend: 0,
    options: ["Send release note", "Hold for next build"],
    draft:
      "OpenSecond Desktop Electron preview (build 0.2.0) is ready for testing:\n- Flagship streaming chat with Chronicle Spine and live plan dock\n- Native text-selection quoting, pinned messages, and message queue\n- Productivity views for Needs You, Tasks, Sessions, and Approvals",
  },
  207: {
    question: "Confirm code-signing keychain profile name on the macOS build runner.",
    kind: "do",
    context: "Phase 5 notarization pipeline needs the Team ID and notarization profile alias.",
    brief: ["Found the Team ID in your developer account and drafted the runner config with the profile alias."],
    asked: new Date(Date.now() - 3 * 3600_000).toISOString(),
    options: ["Set keychain profile to opensecond-notary", "Keep dry-run unsigned packaging for now"],
  },
  208: {
    question: "Choose default retention window for offline SQLite frame snapshots.",
    kind: "choose",
    asked: new Date(Date.now() - 2 * 86_400_000).toISOString(),
    recommend: 1,
    options: ["7 days", "30 days", "90 days"],
    notes: ["Small disk footprint (~40 MB).", "Balanced search recall (~140 MB).", "Long-horizon archive (~410 MB)."],
  },
  211: {
    question: "Schedule Q2 design token audit when onboarding theme editor resumes?",
    kind: "choose",
    asked: new Date(Date.now() - 6 * 86_400_000).toISOString(),
    options: ["Keep deferred in paused project", "Activate now"],
  },
};

export const PREVIEW_NEEDS_WORK: WorkRow[] = [
  {
    id: "work-205",
    kind: "task",
    task: 205,
    title: "Confirm BusySendMode composer interaction while busy",
    pid: 11,
    area: 102,
    who: "owner",
    state: "needs_you",
    need: "choose",
    action: PREVIEW_DECISIONS_BY_TASK[205]!.question,
    ask: PREVIEW_DECISIONS_BY_TASK[205]!.question,
    options: PREVIEW_DECISIONS_BY_TASK[205]!.options,
    asked: PREVIEW_DECISIONS_BY_TASK[205]!.asked,
    decideBy: DAY_OVERDUE,
    hardBy: true,
    paused: false,
  },
  {
    id: "work-206",
    kind: "task",
    task: 206,
    title: "Approve beta tester changelog announcement for Desktop v0.2",
    pid: 10,
    area: 101,
    who: "owner",
    state: "needs_you",
    need: "approve",
    draft: true,
    action: PREVIEW_DECISIONS_BY_TASK[206]!.question,
    ask: PREVIEW_DECISIONS_BY_TASK[206]!.question,
    options: PREVIEW_DECISIONS_BY_TASK[206]!.options,
    asked: PREVIEW_DECISIONS_BY_TASK[206]!.asked,
    decideBy: DAY_TODAY,
    hardBy: false,
    paused: false,
  },
  {
    id: "work-207",
    kind: "task",
    task: 207,
    title: "Provide macOS notarization keychain profile for release CI",
    pid: 12,
    area: 103,
    who: "owner",
    state: "needs_you",
    need: "do",
    action: PREVIEW_DECISIONS_BY_TASK[207]!.question,
    ask: PREVIEW_DECISIONS_BY_TASK[207]!.question,
    options: PREVIEW_DECISIONS_BY_TASK[207]!.options,
    asked: PREVIEW_DECISIONS_BY_TASK[207]!.asked,
    decideBy: DAY_WEEK,
    hardBy: false,
    paused: false,
  },
  {
    id: "work-208",
    kind: "task",
    task: 208,
    title: "Set offline frame cache retention policy",
    pid: 12,
    area: 103,
    who: "owner",
    state: "needs_you",
    need: "choose",
    action: PREVIEW_DECISIONS_BY_TASK[208]!.question,
    ask: PREVIEW_DECISIONS_BY_TASK[208]!.question,
    options: PREVIEW_DECISIONS_BY_TASK[208]!.options,
    asked: PREVIEW_DECISIONS_BY_TASK[208]!.asked,
    decideBy: DAY_MONTH,
    hardBy: false,
    paused: false,
  },
  {
    id: "work-211",
    kind: "task",
    task: 211,
    title: "Defer custom theme editor token export review",
    pid: 13,
    area: null,
    who: "owner",
    state: "needs_you",
    need: "choose",
    action: PREVIEW_DECISIONS_BY_TASK[211]!.question,
    ask: PREVIEW_DECISIONS_BY_TASK[211]!.question,
    options: PREVIEW_DECISIONS_BY_TASK[211]!.options,
    asked: PREVIEW_DECISIONS_BY_TASK[211]!.asked,
    decideBy: DAY_LATER,
    hardBy: false,
    paused: true,
  },
];

export const PREVIEW_ISSUES: Issue[] = [
  {
    id: 204,
    key: "E-204",
    title: "Verify SSE v3 authoritative turn handoff",
    body: "Ensure incoming `chat_message` frames atomically replace active streaming bubbles and reconcile pending queue items.",
    owner: "assistant",
    status: "working",
    section: "running",
    goal: 1,
    pid: 10,
    area: 101,
    project: "Desktop Shell",
    priority: 1,
    size: "M",
    today: true,
    deadline: DAY_WEEK,
    ultra: true,
    model: "claude-sonnet-4-5",
    updated: new Date(Date.now() - 8 * 60_000).toISOString(),
    threadRoom: 2,
    plan: {
      done: 4,
      total: 6,
      current: { id: 42, title: "Connect Done / Not now / Archive keyboard shortcuts", state: "doing" },
      eta: "about 35 minutes",
      updated: new Date(Date.now() - 4 * 60_000).toISOString(),
    },
    sub: { done: 1, total: 2, waiting: [] },
    live: {
      state: "running",
      since: new Date(Date.now() - 12 * 60_000).toISOString(),
      alarm: false,
      run: {
        machine: "workstation-1",
        place: "Workstation",
        thread: "r-demo01",
        title: "Port core productivity views",
        worker: true,
        session: "r-demo01",
      },
    },
  },
  {
    id: 205,
    key: "E-205",
    title: "Confirm BusySendMode composer interaction while busy",
    body: "Decide default composer queuing behavior and expose a clean Run now / Cancel tray above the input.",
    owner: "owner",
    status: "waiting",
    section: "needs_you",
    goal: 2,
    pid: 11,
    area: 102,
    project: "Design System",
    priority: 1,
    size: "S",
    today: true,
    decideBy: DAY_OVERDUE,
    hardDeadline: true,
    action: PREVIEW_DECISIONS_BY_TASK[205]!.question,
    decision: PREVIEW_DECISIONS_BY_TASK[205],
    updated: new Date(Date.now() - 25 * 60_000).toISOString(),
    threadRoom: 3,
    artifacts: PREVIEW_ROUND_ARTIFACTS,
  },
  {
    id: 206,
    key: "E-206",
    title: "Approve beta tester changelog announcement for Desktop v0.2",
    body: "Prepared summary covering chat streaming, quoting, pins, and message queue parity.",
    owner: "owner",
    status: "waiting",
    section: "needs_you",
    goal: 1,
    pid: 10,
    area: 101,
    project: "Desktop Shell",
    priority: 1,
    size: "S",
    today: true,
    decideBy: DAY_TODAY,
    action: PREVIEW_DECISIONS_BY_TASK[206]!.question,
    decision: PREVIEW_DECISIONS_BY_TASK[206],
    updated: new Date(Date.now() - 55 * 60_000).toISOString(),
    threadRoom: 1,
  },
  {
    id: 207,
    key: "E-207",
    title: "Provide macOS notarization keychain profile for release CI",
    body: "Unblock DMG signing workflow before Phase 5 packaging cutover.",
    owner: "owner",
    status: "waiting",
    section: "blocked",
    goal: 1,
    pid: 12,
    area: 103,
    project: "Local Hut Runtime",
    priority: 2,
    size: "S",
    today: false,
    decideBy: DAY_WEEK,
    action: PREVIEW_DECISIONS_BY_TASK[207]!.question,
    decision: PREVIEW_DECISIONS_BY_TASK[207],
    updated: new Date(Date.now() - 3 * 3600_000).toISOString(),
  },
  {
    id: 208,
    key: "E-208",
    title: "Set offline frame cache retention policy",
    body: "Configure automatic eviction threshold for cached thumbnails and local history snapshots.",
    owner: "owner",
    status: "waiting",
    section: "needs_you",
    goal: 1,
    pid: 12,
    area: 103,
    project: "Local Hut Runtime",
    priority: 3,
    size: "S",
    today: false,
    decideBy: DAY_MONTH,
    decision: PREVIEW_DECISIONS_BY_TASK[208],
    updated: new Date(Date.now() - 2 * 86_400_000).toISOString(),
  },
  {
    id: 209,
    key: "E-209",
    title: "Add virtualized scrolling benchmarks for 5k timeline messages",
    body: "Measure dynamic row sizing and frame times at 1440x900 across Paper Light & Dark.",
    owner: "assistant",
    status: "todo",
    section: "not_started",
    goal: 1,
    pid: 10,
    area: 101,
    project: "Desktop Shell",
    priority: 2,
    size: "M",
    today: false,
    deadline: DAY_MONTH,
    updated: new Date(Date.now() - 4 * 3600_000).toISOString(),
  },
  {
    id: 210,
    key: "E-210",
    title: "Establish WCAG AA contrast checks for Paper Light & Dark",
    body: "Verify 4.5:1 ratio across surface text, muted labels, status badges, and bubble tints.",
    owner: "assistant",
    status: "done",
    section: "done",
    goal: 2,
    pid: 11,
    area: 102,
    project: "Design System",
    priority: 1,
    size: "M",
    today: false,
    updated: new Date(Date.now() - 6 * 3600_000).toISOString(),
    doneAt: new Date(Date.now() - 5 * 3600_000).toISOString(),
    history: [
      { at: new Date(Date.now() - 5 * 3600_000 - 18 * 60_000).toISOString(), who: "assistant", text: "Started on the contrast checks." },
      {
        at: new Date(Date.now() - 5 * 3600_000).toISOString(),
        who: "assistant",
        text: "Every pair passes 4.5:1 in both themes. Two muted labels were raised a step to get there.",
      },
    ],
    plan: { done: 4, total: 4 },
    // The page reads a sample plan off the issue (resolvePreviewTaskPage); Issue itself has no plan.
    ...{
      fullPlan: {
        summary: { done: 4, total: 4 },
        steps: [
          { id: 1, title: "List every text and surface pair", state: "done" },
          { id: 2, title: "Measure contrast in Paper Light", state: "done" },
          { id: 3, title: "Measure contrast in Dark", state: "done" },
          { id: 4, title: "Raise the pairs below 4.5:1", state: "done" },
        ],
      },
    },
  },
  {
    id: 212,
    key: "E-212",
    title: "Eliminate double horizontal scrollbar in split report preview",
    owner: "assistant",
    status: "done",
    section: "done",
    parent: 204,
    pid: 10,
    area: 101,
    project: "Desktop Shell",
    priority: 2,
    size: "S",
    today: false,
    updated: new Date(Date.now() - 2 * 3600_000).toISOString(),
    doneAt: new Date(Date.now() - 2 * 3600_000).toISOString(),
  },
  {
    id: 213,
    key: "E-213",
    title: "Clamp wide metric grids inside 420px report column",
    owner: "assistant",
    status: "working",
    section: "running",
    parent: 204,
    pid: 10,
    area: 101,
    project: "Desktop Shell",
    priority: 2,
    size: "S",
    today: true,
    updated: new Date(Date.now() - 40 * 60_000).toISOString(),
  },
];

export const PREVIEW_AREAS: AreaTree[] = [
  {
    id: 101,
    pid: 10,
    name: "Workspace Shell & Streaming",
    status: "active",
    goal: "Desktop chat & productivity workspace",
    about: "Covers main workspace routing, virtualized timelines, SSE state stores, and split panels.",
    state: "working",
    counts: { done: 1, working: 2, needsYou: 1, notStarted: 1 },
    questions: [
      {
        id: 206,
        title: "Approve beta tester changelog announcement for Desktop v0.2",
        owner: "owner",
        status: "waiting",
        state: "needs_you",
        action: PREVIEW_DECISIONS_BY_TASK[206]!.question,
        kids: [],
      },
    ],
    findings: {
      total: 3,
      landed: 2,
      partly: 0,
      notLanded: 1,
      superseded: 0,
      unchecked: 0,
      unlanded: [
        {
          id: 302,
          title: "Verify session stream reconnect jitter backoff under packet loss",
          landed: "not_landed",
          scan: 204,
          scanTitle: "SSE v3 reconnect reliability audit",
          fixedBy: 213,
          fixedByTitle: "Clamp wide metric grids inside 420px report column",
          fixedByStatus: "working",
        },
      ],
    },
    tree: [
      {
        id: 204,
        title: "Verify SSE v3 authoritative turn handoff",
        owner: "assistant",
        status: "working",
        state: "working",
        findings: { total: 3, open: 1 },
        kids: [
          {
            id: 212,
            title: "Eliminate double horizontal scrollbar in split report preview",
            owner: "assistant",
            status: "done",
            state: "done",
            kids: [],
          },
          {
            id: 213,
            title: "Clamp wide metric grids inside 420px report column",
            owner: "assistant",
            status: "working",
            state: "working",
            kids: [],
          },
        ],
      },
    ],
  },
  {
    id: 102,
    pid: 11,
    name: "Theme Tokens & Primitives",
    status: "active",
    goal: "Tokenized warm Paper Dark/Light surfaces with zero hex literals",
    state: "needs_you",
    counts: { done: 1, working: 0, needsYou: 1, notStarted: 0 },
    questions: [],
    findings: {
      total: 1,
      landed: 1,
      partly: 0,
      notLanded: 0,
      superseded: 0,
      unchecked: 0,
      unlanded: [],
    },
    tree: [
      {
        id: 205,
        title: "Confirm BusySendMode composer interaction while busy",
        owner: "owner",
        status: "waiting",
        state: "needs_you",
        action: PREVIEW_DECISIONS_BY_TASK[205]!.question,
        kids: [],
      },
      {
        id: 210,
        title: "Establish WCAG AA contrast checks for Paper Light & Dark",
        owner: "assistant",
        status: "done",
        state: "done",
        kids: [],
      },
    ],
  },
  {
    id: 103,
    pid: 12,
    name: "Sidecar & Release Signing",
    status: "active",
    goal: "Zero-config local opensecond-server spawn & clean shutdown",
    state: "needs_you",
    counts: { done: 0, working: 0, needsYou: 2, notStarted: 0 },
    questions: [],
    findings: {
      total: 0,
      landed: 0,
      partly: 0,
      notLanded: 0,
      superseded: 0,
      unchecked: 0,
      unlanded: [],
    },
    tree: [],
  },
];

export const PREVIEW_TASK_VIEWS: TaskView[] = [
  {
    id: "builtin-open",
    name: "All open",
    builtin: true,
    pinned: true,
    position: 0,
    filter: {
      text: "",
      facets: [{ facet: "state", values: ["needs_you", "blocked", "running", "waiting_others", "idle", "not_started"] }],
    },
    sort: "board",
    count: 7,
  },
  {
    id: "builtin-needs",
    name: "Needs you",
    builtin: true,
    pinned: true,
    position: 1,
    filter: { text: "", facets: [{ facet: "state", values: ["needs_you", "blocked"] }] },
    sort: "deadline",
    count: 4,
  },
  {
    id: "builtin-working",
    name: "Working",
    builtin: true,
    pinned: true,
    position: 2,
    filter: { text: "", facets: [{ facet: "state", values: ["running"] }] },
    sort: "updated",
    count: 2,
  },
  {
    id: "builtin-mine",
    name: "Owner asks",
    builtin: true,
    pinned: false,
    position: 3,
    filter: { text: "", facets: [{ facet: "owner", values: ["owner"] }] },
    sort: "priority",
    count: 4,
  },
  {
    id: "builtin-done",
    name: "Done",
    builtin: true,
    pinned: false,
    position: 4,
    filter: { text: "", facets: [{ facet: "state", values: ["done"] }] },
    sort: "updated",
    count: 2,
  },
  {
    id: "view-release",
    name: "Desktop Shell",
    builtin: false,
    pinned: true,
    position: 5,
    filter: { text: "", facets: [{ facet: "project", values: ["10"] }] },
    sort: "priority",
    count: 5,
  },
];

export const PREVIEW_SESSIONS: RunnerSession[] = [
  {
    id: "r-demo01",
    machine: "workstation-1",
    place: "Workstation",
    title: "Port core productivity views",
    project: "Desktop Shell",
    status: "running",
    updatedAt: new Date(Date.now() - 45_000).toISOString(),
    doing: "Implementing Task Detail Plan",
    account: "primary",
    accountName: "Work Account",
    cwd: "~/workspace/opensecond",
    branch: "feat/desktop-views",
    ask: null,
    last: "Verified Vitest grouping rules",
    statusLine: "Editing TaskPlanChecklist.tsx",
    since: new Date(Date.now() - 9 * 60_000).toISOString(),
    direct: false,
    model: "claude-sonnet-4-5",
    effort: "high",
    question: null,
    tasks: [204],
    room: 2,
  },
  {
    id: "r-demo02",
    machine: "workstation-1",
    place: "Workstation",
    title: "Audit badge contrast",
    project: "Design System",
    status: "idle",
    updatedAt: new Date(Date.now() - 28 * 60_000).toISOString(),
    doing: null,
    account: "backup",
    accountName: "Research Account",
    cwd: "~/workspace/opensecond",
    branch: "main",
    ask: null,
    last: "AA contrast passed",
    statusLine: "Ready",
    since: null,
    direct: true,
    model: "claude-opus-4-5",
    effort: "xhigh",
    question: null,
    tasks: [],
    room: 3,
  },
];

export const PREVIEW_TASK_PAGES: Record<number, TaskPage> = {
  204: {
    ...PREVIEW_ISSUES[0]!,
    thread: { room: 2, parent: 1, parentName: "General", task: 204, anchor: 102, running: true },
    subtasks: [PREVIEW_ISSUES[7]!, PREVIEW_ISSUES[8]!],
    findings: [
      {
        id: 301,
        key: "F-301",
        title: "Ensure streaming delta clears cleanly on chat_message turn handoff",
        owner: "assistant",
        status: "done",
        priority: 1,
        today: false,
        landed: "landed",
        fixedBy: 212,
        updated: new Date(Date.now() - 2 * 3600_000).toISOString(),
      },
      {
        id: 302,
        key: "F-302",
        title: "Clamp wide metric grids inside 420px report split column",
        owner: "assistant",
        status: "working",
        priority: 2,
        today: true,
        landed: "not_landed",
        fixedBy: 213,
        updated: new Date(Date.now() - 40 * 60_000).toISOString(),
      },
    ],
    artifacts: [
      {
        id: 501,
        kind: "report",
        name: "sse-handoff-trace.json",
        caption: "SSE trace",
        url: "https://opensecond.ai/docs/desktop-sse-v3",
        at: new Date(Date.now() - 30 * 60_000).toISOString(),
      },
    ],
    runs: [
      {
        id: 1,
        kind: "coding",
        machine: "workstation-1",
        thread: "r-demo01",
        title: "Port productivity views",
        asked: "Build Phase 3 views.",
        answer: null,
        status: "running",
        requested: new Date(Date.now() - 12 * 60_000).toISOString(),
        started: new Date(Date.now() - 11 * 60_000).toISOString(),
        ended: null,
        outcome: null,
        account: "Work Account",
        live: true,
        session: "r-demo01",
      },
    ],
    sessions: [PREVIEW_SESSIONS[0]!, PREVIEW_SESSIONS[1]!],
    history: [{ at: new Date(Date.now() - 8 * 60_000).toISOString(), who: "assistant", text: "Building Task Plan checklist." }],
    fullPlan: {
      summary: {
        done: 4,
        total: 6,
        current: { id: 42, title: "Connect Done / Not now / Archive keyboard shortcuts", state: "doing" },
        eta: "about 35 minutes",
        updated: new Date(Date.now() - 4 * 60_000).toISOString(),
      },
      steps: [
        {
          id: 1,
          title: "Define typed Phase 3 route registry and preview fixtures",
          state: "done",
          note: "Zero edits under Phase 4 directories",
          finished: new Date(Date.now() - 90 * 60_000).toISOString(),
          updated: new Date(Date.now() - 90 * 60_000).toISOString(),
        },
        {
          id: 2,
          title: "Implement Needs You urgency & project board",
          state: "done",
          note: "Supports comparison DecisionChoice cards & editable draft",
          finished: new Date(Date.now() - 60 * 60_000).toISOString(),
          updated: new Date(Date.now() - 60 * 60_000).toISOString(),
        },
        {
          id: 3,
          title: "Build Project > Area > Task hierarchy tree",
          state: "done",
          updated: new Date(Date.now() - 35 * 60_000).toISOString(),
        },
        {
          id: 4,
          title: "Build Task Plan checklist & Detail actions",
          state: "doing",
          note: "Wiring findings table, artifact cards & inline thread steering",
          started: new Date(Date.now() - 12 * 60_000).toISOString(),
          updated: new Date(Date.now() - 4 * 60_000).toISOString(),
        },
        {
          id: 41,
          parent: 4,
          title: "Render nested substeps and blocked callouts",
          state: "done",
          updated: new Date(Date.now() - 8 * 60_000).toISOString(),
        },
        {
          id: 42,
          parent: 4,
          title: "Connect Done / Not now / Archive keyboard shortcuts",
          state: "doing",
          note: "Cmd/Ctrl+D, Cmd/Ctrl+L, Ctrl+Cmd+A",
          updated: new Date(Date.now() - 3 * 60_000).toISOString(),
        },
        {
          id: 5,
          title: "Run Vitest and headless Playwright verification",
          state: "todo",
          link: "https://opensecond.ai/docs/testing",
          updated: new Date(Date.now() - 12 * 60_000).toISOString(),
        },
        {
          id: 6,
          title: "Skip redundant legacy mirror patch",
          state: "skipped",
          note: "Legacy desktop client retired after cutover",
          updated: new Date(Date.now() - 12 * 60_000).toISOString(),
        },
      ],
    },
    ultraRun: {
      on: true,
      state: "running",
      parallel: 2,
      budget: 50_000,
      spent: 22_530,
      cost: null,
      leadTokens: 18_420,
      account: "Work Account",
      plan: null,
      done: 1,
      total: 2,
      running: 1,
      agents: [
        {
          id: 1,
          name: "Contrast Auditor",
          kind: "verify",
          part: 1,
          state: "running",
          last: "Checking contrast",
          tokens: 4110,
          tools: 5,
          account: "primary",
          accountName: "Work Account",
          machine: "workstation-1",
          run: "r-demo01",
          started: new Date(Date.now() - 4 * 60_000).toISOString(),
          ended: null,
          workflow: false,
          viewer: "r-demo01",
          parent: "Lead",
        },
      ],
      lead: {
        viewer: "r-demo01",
        name: "Lead Builder",
        place: "Workstation",
        state: "running",
        running: true,
        doing: "TaskDetailPage",
        started: new Date(Date.now() - 11 * 60_000).toISOString(),
        ended: null,
        tokens: 18_420,
        cost: null,
      },
    },
  },
  205: {
    ...PREVIEW_ISSUES[1]!,
    subtasks: [],
    findings: [],
    artifacts: [],
    history: [{ at: new Date(Date.now() - 25 * 60_000).toISOString(), who: "assistant", text: "Prepared options." }],
    fullPlan: {
      summary: { done: 2, total: 3, current: { id: 3, title: "Confirm send behavior", state: "blocked" }, blocker: "Owner choice" },
      steps: [
        { id: 1, title: "QueuedMessagesTray", state: "done", updated: new Date(Date.now() - 90 * 60_000).toISOString() },
        { id: 2, title: "BusySendMode toggle", state: "done", updated: new Date(Date.now() - 45 * 60_000).toISOString() },
        { id: 3, title: "Confirm send behavior", state: "blocked", updated: new Date(Date.now() - 25 * 60_000).toISOString() },
      ],
    },
  },
};

export const PREVIEW_SESSION_TRANSCRIPTS: Record<string, SessionTranscript> = {
  "r-demo01": {
    session: {
      id: "r-demo01",
      title: "Port core productivity views",
      status: "running",
      running: true,
      cwd: "~/workspace/opensecond",
      project: "Desktop Shell",
      account: "primary",
      accountName: "Work Account",
      branch: "feat/desktop-views",
      model: "claude-sonnet-4-5",
      effort: "high",
      place: "Workstation",
      tasks: [204],
      doing: "Checking diff rendering and tool execution cards",
      since: new Date(Date.now() - 9 * 60_000).toISOString(),
      tokens: 18_420,
      queued: 1,
      threadRoom: 2,
      agents: [
        {
          id: "sub-verify",
          description: "Contrast Auditor",
          tokens: 4110,
          tools: 5,
          last: "Verified AA contrast",
          running: false,
          started: new Date(Date.now() - 6 * 60_000).toISOString(),
        },
      ],
    },
    events: [
      {
        seq: 1,
        turn: "turn-1",
        at: new Date(Date.now() - 8 * 60_000).toISOString(),
        kind: "user",
        text: "Build Needs You, Tasks, Sessions, and Approvals views.",
      },
      {
        seq: 2,
        turn: "turn-1",
        at: new Date(Date.now() - 7 * 60_000).toISOString(),
        kind: "tool",
        name: "Edit",
        summary: "Updated RouteOutlet.tsx",
        ms: 140,
        diff: '--- a/RouteOutlet.tsx\n+++ b/RouteOutlet.tsx\n@@ -70,2 +70,3 @@\n+    case "sessions":\n+      return renderPhase3Route(route);',
        files: [{ name: "RouteOutlet.tsx", url: "", kind: "file" }],
      },
      {
        seq: 3,
        turn: "turn-1",
        at: new Date(Date.now() - 5 * 60_000).toISOString(),
        kind: "tool",
        name: "TodoWrite",
        summary: "Updated session checklist (3 of 4 complete)",
        todos: [
          { id: "t1", content: "Needs You board", status: "completed" },
          { id: "t2", content: "Tasks tree", status: "completed" },
          { id: "t3", content: "Live Session stream", status: "in_progress", activeForm: "Verifying SSE delta handoff" },
          { id: "t4", content: "Approvals inbox", status: "completed" },
        ],
      },
      {
        seq: 4,
        turn: "turn-1",
        at: new Date(Date.now() - 3 * 60_000).toISOString(),
        kind: "tool",
        name: "Bash",
        summary: "pnpm test",
        input: "pnpm test",
        outcome: "Passed",
        ms: 2140,
        error: false,
      },
      {
        seq: 5,
        turn: "turn-1",
        at: new Date(Date.now() - 90_000).toISOString(),
        kind: "assistant",
        text: "Mounted Phase 3 views in `phase3Routes.tsx`.",
      },
    ],
  },
  "r-demo02": {
    session: {
      id: "r-demo02",
      title: "Paper Light contrast audit",
      status: "idle",
      running: false,
      cwd: "~/workspace/opensecond",
      project: "Design System",
      account: "backup",
      accountName: "Research Account",
      branch: "main",
      model: "claude-opus-4-5",
      effort: "xhigh",
      meta: { direct: true },
      place: "Workstation",
      tasks: [],
      tokens: 6_310,
      queued: 0,
      room: 3,
      agents: [],
    } as SessionTranscript["session"],
    events: [
      { seq: 1, turn: "turn-a", at: new Date(Date.now() - 32 * 60_000).toISOString(), kind: "user", text: "Verify badge contrast." },
      {
        seq: 2,
        turn: "turn-a",
        at: new Date(Date.now() - 28 * 60_000).toISOString(),
        kind: "assistant",
        text: "All variants meet >= 4.5:1 contrast.",
      },
    ],
  },
};

export const PREVIEW_APPROVALS: Approval[] = [
  {
    id: 401,
    agent: "release-bot",
    agentName: "Release Coordinator",
    kind: "send",
    target: "#desktop-beta-testers (Release Channel)",
    summary: "Post v0.2 Electron preview release notes and download checksums",
    text: `OpenSecond Desktop Electron v0.2.0 (macOS arm64 / Linux AppImage) is ready for preview testing.\n\nHighlights:\n- Chronicle Spine streaming & live Plan Dock\n- Text-selection quoting, Pinned Messages, and FIFO Queue / Interrupt controls\n- Needs You board, Tasks hierarchy, Live Sessions, and Approvals inbox`,
    files: [
      {
        name: "opensecond-desktop-0.2.0-arm64.dmg",
        size: 84_934_656,
        sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
      },
      {
        name: "SHA256SUMS.asc",
        size: 1_420,
        sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
      },
    ],
    payloadHash: "sha256:7d865e959b2466918c9863afca942d0fb89d7c9ac0c99bafc3749504ded97730",
    approver: "owner",
    approverName: "Workspace Owner",
    approvers: ["owner"],
    approverNames: ["Workspace Owner"],
    waitsOnOwner: true,
    task: 206,
    state: "pending",
    createdAt: new Date(Date.now() - 18 * 60_000).toISOString(),
    expiresAt: new Date(Date.now() + 22 * 3600_000).toISOString(),
  },
  {
    id: 402,
    agent: "billing-guard",
    agentName: "Infrastructure Billing",
    kind: "payment",
    target: "macOS Runner Cluster · Tier Upgrade",
    summary: "Authorize monthly dedicated M4 runner capacity upgrade",
    text: "Upgrade build-box pool from 2 shared workers to 4 dedicated arm64 runners for universal notarized Desktop releases.",
    payloadHash: "sha256:4a7d1ed414474e4033ac29ccb8653d9b12014c99aa99e2d88f235f8c7b881a11",
    approver: "owner",
    approverName: "Workspace Owner",
    waitsOnOwner: true,
    amountCents: 14_900,
    amountCurrency: "USD",
    task: 207,
    state: "pending",
    createdAt: new Date(Date.now() - 42 * 60_000).toISOString(),
    expiresAt: new Date(Date.now() + 48 * 3600_000).toISOString(),
  },
  {
    id: 403,
    agent: "release-bot",
    agentName: "Release Coordinator",
    kind: "deploy",
    target: "channels/alpha.json",
    summary: "Promote alpha manifest",
    text: '{"version":"0.2.0-alpha.2"}',
    payloadHash: "sha256:2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
    approver: "ops-lead",
    approverName: "Release Ops",
    waitsOnOwner: false,
    task: 204,
    state: "pending",
    createdAt: new Date(Date.now() - 2 * 3600_000).toISOString(),
  },
  {
    id: 404,
    agent: "proof",
    agentName: "Proof",
    kind: "send",
    target: "#partner-updates",
    summary: "Reply to Northwind with the checked launch copy",
    text: "The launch page is checked: two claims now cite their source, and the uptime figure is the published 99.9%.",
    payloadHash: "sha256:b5bb9d8014a0f9b1d61e21e796d78dccdf1352f23cd32812f4850b878ae4944c",
    approver: "owner",
    approverName: "Workspace Owner",
    waitsOnOwner: true,
    state: "pending",
    createdAt: new Date(Date.now() - 9 * 60_000).toISOString(),
  },
];

export const PREVIEW_FOLDERS: FolderRoots = {
  machine: "workstation-1",
  home: "~/workspace",
  documents: "~/Documents",
  recent: [{ path: "~/workspace/opensecond", name: "opensecond", git: true, used: new Date(Date.now() - 10 * 60_000).toISOString() }],
  projects: [{ name: "opensecond", path: "~/workspace/opensecond" }],
};

export const PREVIEW_FOLDER_LISTING: FolderListing = {
  machine: "workstation-1",
  home: "~/workspace",
  path: "~/workspace",
  git: false,
  folders: [{ path: "~/workspace/opensecond", name: "opensecond", git: true }],
};

export const PREVIEW_BRANCHES: Branches = {
  repo: "~/workspace/opensecond",
  current: "main",
  branches: ["main", "feat/desktop-views"],
};

export function resolvePreviewTaskPage(taskId: number, issues: readonly Issue[], sessions: readonly RunnerSession[]): TaskPage | null {
  const cached = PREVIEW_TASK_PAGES[taskId];
  const base = issues.find((t) => t.id === taskId) ?? cached;
  if (!base) return null;
  if (cached) {
    const subtasks = issues.filter((t) => t.parent === taskId);
    return {
      ...cached,
      ...base,
      subtasks: subtasks.length > 0 ? subtasks : cached.subtasks,
    };
  }
  const linkedSessions = sessions.filter((s) => s.tasks.includes(taskId));
  return {
    ...base,
    subtasks: issues.filter((t) => t.parent === taskId),
    findings: [],
    artifacts: base.artifacts ?? [],
    runs: [],
    sessions: linkedSessions,
    history: base.history ?? [{ at: base.updated, who: base.owner, text: `Task ${base.key} opened.` }],
    fullPlan: (base as TaskPage).fullPlan
      ? (base as TaskPage).fullPlan
      : base.decision
        ? {
            summary: {
              done: 1,
              total: 2,
              current: { id: 2, title: "Waiting on user decision", state: "blocked" },
              blocker: base.action ?? base.decision.question,
            },
            steps: [
              { id: 1, title: "Prepare context & options", state: "done", updated: base.updated },
              { id: 2, title: "Resolve open decision", state: "blocked", note: base.decision.question, updated: base.updated },
            ],
          }
        : undefined,
  };
}
