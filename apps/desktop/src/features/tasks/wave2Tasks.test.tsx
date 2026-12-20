import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ComputePreviewResponse, ConnectionView, SpaceView, TaskPage } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { HandoffDialog } from "./HandoffDialog.tsx";
import { RunOnDeviceDialog } from "./RunOnDeviceDialog.tsx";
import { TaskDetailPage } from "./TaskDetailPage.tsx";
import { TasksPage } from "./TasksPage.tsx";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function renderWithStore(ui: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  return {
    store,
    ...render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

const SPACES: SpaceView[] = [
  { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" },
  { id: 2, name: "Engineering", kind: "shared", personal: false, createdAt: "2026-12-02T00:00:00Z" },
];

const COMPUTE_PREVIEW: ComputePreviewResponse = {
  selected: {
    device: "server",
    instanceId: "codex-1",
    driver: "codex",
    continuationFamily: "codex:gpt",
    model: "gpt-5.4",
    costClass: "included_quota",
    supportsNativeSwarm: false,
    supportsGuardedGate: true,
  },
  score: 0.92,
  sameFamilyAsCurrent: false,
  requiresCrossEngineHandoff: true,
  swarm: {
    mode: { mode: "single", downgradeReason: "native_swarm_unsupported" },
    requiresOwnerApproval: false,
    reason: "Single lane",
  },
  directive: {
    directiveId: "dir-1",
    spaceId: 2,
    actor: { kind: "task_worker", profile: "coding", taskId: 401 },
    target: {
      device: "server",
      instanceId: "codex-1",
      driver: "codex",
      continuationFamily: "codex:gpt",
      model: "gpt-5.4",
    },
    handoff: {
      userTurnEnvelope: "[Handoff] continuing work",
      branch: "feat/test",
      fromTarget: ["server", "claude-1"],
      toTarget: ["server", "codex-1"],
    },
    strictDirective: true,
  },
};

const PAUSED_CONN: ConnectionView = {
  id: "gmail:work",
  kind: "app",
  connector: "gmail",
  label: "Work Gmail",
  spaces: [2],
  state: "paused",
  auth: "ok",
  groups: [],
  actionsThisWeek: 4,
  dependents: { tasks: 1, steps: 1, routines: 0 },
  impact: {
    tasks: [{ id: 88, key: "T-88", title: "Send release digest", status: "working" }],
    steps: [{ task: 88, step: 2, title: "Email subscribers", state: "blocked", blocked: true }],
    routines: [],
  },
};

const BLOCKED_TASK: TaskPage = {
  id: 88,
  key: "T-88",
  title: "Send release digest",
  owner: "assistant",
  status: "waiting",
  priority: 1,
  today: true,
  spaceId: 2,
  channelId: 20,
  updated: "2026-12-20T12:00:00Z",
  plan: { done: 1, total: 2, blocker: "Paused on Work Gmail" },
  fullPlan: {
    summary: { done: 1, total: 2, blocker: "Paused on Work Gmail" },
    steps: [
      { id: 1, title: "Draft changelog", state: "done", updated: "2026-12-20T11:50:00Z" },
      {
        id: 2,
        title: "Email subscribers",
        state: "blocked",
        note: "Work Gmail is paused",
        blockedReason: "connection:gmail:work",
        updated: "2026-12-20T12:00:00Z",
      },
    ],
  },
};

describe("Wave 2 tasks, outage pause/resume, and compute handoff", () => {
  it("filters TasksPage by activeSpaceId and shows outage banner with one-click resume", async () => {
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    let resumed = false;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        const body: unknown = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        calls.push({ method: init?.method ?? "GET", url: `${u.pathname}${u.search}`, body });
        if (u.pathname === "/api/state") {
          return Promise.resolve(
            new Response(JSON.stringify({ room: 1, on: true, busy: false, unread: false, pending: 0, chat: [], earlier: false }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/spaces") {
          return Promise.resolve(
            new Response(JSON.stringify({ spaces: SPACES }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/tasks") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                tasks: [
                  {
                    id: 50,
                    key: "T-50",
                    title: "Eng checklist",
                    owner: "owner",
                    status: "todo",
                    priority: 1,
                    today: true,
                    spaceId: 2,
                    channelId: 20,
                    updated: "2026-12-20T12:00:00Z",
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (u.pathname === "/api/connections/gmail%3Awork" && init?.method === "PATCH") {
          resumed = true;
          return Promise.resolve(
            new Response(JSON.stringify({ ...PAUSED_CONN, state: "connected" }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/connections") {
          return Promise.resolve(
            new Response(JSON.stringify({ connections: [resumed ? { ...PAUSED_CONN, state: "connected" } : PAUSED_CONN], kpis: {} }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
      }),
    );

    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:8787" });
    store.setState({
      connectionMode: "live",
      spaces: SPACES,
      activeSpaceId: 2,
      connectionsCache: [PAUSED_CONN],
      state: {
        ...baseState,
        rooms: [{ id: 20, name: "eng-general", unread: 0, needs: 0, busy: false, active: true, space: 2, project: 200 }],
      },
    });

    renderWithStore(<TasksPage initialViewId="today" />, store);
    await waitFor(() => {
      expect(calls.some((c) => c.url.includes("/api/tasks?") && c.url.includes("spaceId=2"))).toBe(true);
    });
    expect(screen.getByTestId("tasks-outage-banner")).toHaveTextContent("Work Gmail");
    expect(screen.getByTestId("personal-task-channel-50")).toHaveTextContent("eng-general");

    fireEvent.click(screen.getByTestId("tasks-resume-connection-gmail:work"));
    await waitFor(() => {
      expect(calls.some((c) => c.method === "PATCH" && c.url === "/api/connections/gmail%3Awork")).toBe(true);
    });
    store.getState().dispose();
  });

  it("renders connection blocker banner, exact-resume, and cross-engine handoff status on TaskDetailPage", async () => {
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    let resumed = false;
    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        const body: unknown = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        calls.push({ method: init?.method ?? "GET", url: `${u.pathname}${u.search}`, body });
        if (u.pathname === "/api/state") {
          return Promise.resolve(
            new Response(JSON.stringify({ room: 1, on: true, busy: false, unread: false, pending: 0, chat: [], earlier: false }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/spaces") {
          return Promise.resolve(
            new Response(JSON.stringify({ spaces: SPACES }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/tasks/88") {
          return Promise.resolve(
            new Response(JSON.stringify(BLOCKED_TASK), { status: 200, headers: { "content-type": "application/json" } }),
          );
        }
        if (u.pathname === "/api/runner/sessions") {
          return Promise.resolve(
            new Response(JSON.stringify({ sessions: [] }), { status: 200, headers: { "content-type": "application/json" } }),
          );
        }
        if (u.pathname === "/api/compute/preview") {
          return Promise.resolve(
            new Response(JSON.stringify(COMPUTE_PREVIEW), { status: 200, headers: { "content-type": "application/json" } }),
          );
        }
        if (u.pathname === "/api/failover/history") {
          return Promise.resolve(
            new Response(JSON.stringify({ events: [], hasMore: false }), { status: 200, headers: { "content-type": "application/json" } }),
          );
        }
        if (u.pathname === "/api/connections/gmail%3Awork" && init?.method === "PATCH") {
          resumed = true;
          return Promise.resolve(
            new Response(JSON.stringify({ ...PAUSED_CONN, state: "connected" }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/connections") {
          return Promise.resolve(
            new Response(JSON.stringify({ connections: [resumed ? { ...PAUSED_CONN, state: "connected" } : PAUSED_CONN], kpis: {} }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
      }),
    );

    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:8787" });
    store.setState({
      connectionMode: "live",
      spaces: SPACES,
      activeSpaceId: 2,
      connectionsCache: [PAUSED_CONN],
      state: {
        ...baseState,
        rooms: [{ id: 20, name: "eng-general", unread: 0, needs: 0, busy: false, active: true, space: 2, project: 200 }],
      },
    });

    renderWithStore(<TaskDetailPage taskId={88} isMac={false} onOpenExternal={vi.fn()} />, store);
    expect(await screen.findByTestId("task-connection-blocker")).toHaveTextContent("Paused on Work Gmail");
    expect(screen.getByTestId("plan-step-blocker-2")).toHaveTextContent("Paused on Work Gmail");
    expect(await screen.findByTestId("task-compute-status")).toHaveTextContent("codex · gpt-5.4");
    expect(screen.getByTestId("task-handoff-status")).toHaveTextContent("Lossless cross-engine handoff");

    fireEvent.click(screen.getByTestId("task-resume-connection-gmail:work"));
    await waitFor(() => {
      expect(
        calls.some(
          (c) => c.method === "PATCH" && c.url === "/api/connections/gmail%3Awork" && (c.body as { paused?: boolean })?.paused === false,
        ),
      ).toBe(true);
    });
    store.getState().dispose();
  });

  it("shows compute routing preview in RunOnDeviceDialog and HandoffDialog", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        if (u.pathname === "/api/state") {
          return Promise.resolve(
            new Response(JSON.stringify({ room: 1, on: true, busy: false, unread: false, pending: 0, chat: [], earlier: false }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/compute/preview") {
          return Promise.resolve(
            new Response(JSON.stringify(COMPUTE_PREVIEW), { status: 200, headers: { "content-type": "application/json" } }),
          );
        }
        if (u.pathname === "/api/runners") {
          return Promise.resolve(
            new Response(JSON.stringify({ runners: [] }), { status: 200, headers: { "content-type": "application/json" } }),
          );
        }
        if (u.pathname === "/api/spaces") {
          return Promise.resolve(
            new Response(JSON.stringify({ spaces: SPACES }), { status: 200, headers: { "content-type": "application/json" } }),
          );
        }
        if (u.pathname === "/api/runner/folders") {
          return Promise.resolve(
            new Response(JSON.stringify({ path: "/tmp/repo", folders: [], git: false }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
      }),
    );

    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:8787" });
    store.setState({
      connectionMode: "live",
      spaces: SPACES,
      activeSpaceId: 2,
      state: {
        ...baseState,
        rooms: [{ id: 20, name: "eng-general", unread: 0, needs: 0, busy: false, active: true, space: 2, project: 200 }],
      },
    });

    renderWithStore(<RunOnDeviceDialog open onOpenChange={vi.fn()} />, store);
    expect(await screen.findByTestId("run-compute-preview")).toHaveTextContent("Lossless cross-engine handoff");
    cleanup();

    renderWithStore(
      <HandoffDialog
        task={{ id: 50, key: "T-50", title: "Eng task", body: null, pid: null, spaceId: 2, channelId: 20 }}
        onClose={vi.fn()}
      />,
      store,
    );
    expect(await screen.findByTestId("handoff-compute-preview")).toHaveTextContent("codex · gpt-5.4");
    store.getState().dispose();
  });
});
