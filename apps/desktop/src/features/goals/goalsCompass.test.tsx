import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { GoalCompass } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { GoalDetailPage } from "./GoalDetailPage.tsx";
import { GoalsPage } from "./GoalsPage.tsx";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const COMPASS: GoalCompass = {
  ultimateConcern: { title: "Ship calm software", why: "Keep focus on real outcomes" },
  weekStart: "2026-12-14T00:00:00Z",
  goals: [
    {
      id: 1,
      rank: 1,
      title: "Launch Wave 2",
      why: "Connect desktop to live backend",
      deadline: "2026-12-31",
      openTasksCount: 4,
      links: [
        { targetKind: "space", targetId: "2", name: "Engineering", spaceId: 2 },
        { targetKind: "channel", targetId: "20", name: "eng-general", spaceId: 2 },
      ],
      momentum: {
        doneThisWeek: 0,
        doneLastWeek: 0,
        weeklyTrend: [1, 2, 1, 0, 0, 0, 0, 0],
        weekStarts: [],
        health: "drifting",
      },
    },
  ],
  nudges: [
    {
      goalId: 1,
      reason: "No steps completed this week while work moved elsewhere.",
      suggestedAction: "Pick one small task in Engineering today.",
      canSnooze: true,
    },
  ],
};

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

describe("Goals Compass", () => {
  it("renders links, momentum health/sparkline, drift nudge, and snoozes via POST /api/goals/{id}/nudge/snooze", async () => {
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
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
        if (u.pathname === "/api/goals/compass") {
          const snoozed = calls.some((c) => c.url === "/api/goals/1/nudge/snooze");
          return Promise.resolve(
            new Response(JSON.stringify(snoozed ? { ...COMPASS, nudges: [] } : COMPASS), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/goals/1/nudge/snooze") {
          return Promise.resolve(
            new Response(JSON.stringify({ id: 1, title: "Launch Wave 2", why: "", rank: 1, week: { owner: 0, assistant: 0 } }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
      }),
    );

    const store = createWorkspaceStore({ demoMode: null });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:8787" });
    store.setState({ connectionMode: "live" });

    renderWithStore(<GoalsPage />, store);
    expect(await screen.findByTestId("goals-drift-nudges")).toHaveTextContent("No steps completed this week");
    expect(screen.getByTestId("goal-momentum-1")).toHaveTextContent("Drifting");
    expect(screen.getByTestId("goal-links-1")).toHaveTextContent("Engineering");
    expect(screen.getByTestId("goal-links-1")).toHaveTextContent("eng-general");

    fireEvent.click(screen.getByTestId("snooze-nudge-1"));
    await waitFor(() => {
      expect(calls.some((c) => c.method === "POST" && c.url === "/api/goals/1/nudge/snooze")).toBe(true);
    });
    store.getState().dispose();
  });

  it("adds and removes links on GoalDetailPage", async () => {
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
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
        if (u.pathname === "/api/goals/compass") {
          return Promise.resolve(new Response(JSON.stringify(COMPASS), { status: 200, headers: { "content-type": "application/json" } }));
        }
        if (u.pathname === "/api/spaces") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                spaces: [
                  { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" },
                  { id: 3, name: "Research", kind: "shared", personal: false, createdAt: "2026-12-02T00:00:00Z" },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (u.pathname === "/api/goals/1/links" && init?.method === "POST") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                goalId: 1,
                links: [...COMPASS.goals[0]!.links!, { targetKind: "space", targetId: "3", name: "Research" }],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (u.pathname === "/api/goals/1/links" && init?.method === "DELETE") {
          return Promise.resolve(
            new Response(JSON.stringify({ goalId: 1, links: [COMPASS.goals[0]!.links![1]!] }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/goals/1/links") {
          return Promise.resolve(
            new Response(JSON.stringify({ goalId: 1, links: COMPASS.goals[0]!.links }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
      }),
    );

    const store = createWorkspaceStore({ demoMode: null });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:8787" });
    store.setState({
      connectionMode: "live",
      spaces: [
        { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" },
        { id: 3, name: "Research", kind: "shared", personal: false, createdAt: "2026-12-02T00:00:00Z" },
      ],
    });

    renderWithStore(<GoalDetailPage goalId={1} />, store);
    expect(await screen.findByTestId("goal-detail-links")).toHaveTextContent("Engineering");
    expect(screen.getByTestId("goal-detail-nudge")).toHaveTextContent("No steps completed this week");

    fireEvent.click(screen.getByTestId("remove-goal-link-space-2"));
    await waitFor(() => {
      expect(calls.some((c) => c.method === "DELETE" && c.url === "/api/goals/1/links?targetKind=space&targetId=2")).toBe(true);
    });

    fireEvent.click(screen.getByTestId("goal-add-link-submit"));
    await waitFor(() => {
      expect(calls.some((c) => c.method === "POST" && c.url === "/api/goals/1/links")).toBe(true);
    });
    store.getState().dispose();
  });
});
