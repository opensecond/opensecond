import type { Issue, RunnerSession, TaskPage } from "@/api/types.ts";
import { PREVIEW_SESSIONS } from "./previewSessionsFixtures.ts";
import { PREVIEW_ISSUES } from "./previewTasksFixtures.ts";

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
        doing: "ThreadPane",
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
  const linkedSessions = sessions.filter((s) => (s.tasks ?? []).includes(taskId));
  return {
    ...base,
    subtasks: issues.filter((t) => t.parent === taskId),
    findings: [],
    artifacts: base.artifacts ?? [],
    runs: [],
    sessions: linkedSessions,
    history: (base as TaskPage).history ?? [{ at: base.updated, who: base.owner, text: `Task ${base.key} opened.` }],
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
