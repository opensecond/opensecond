import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentRow, RoomRow } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { TeamDrawer } from "./TeamDrawer.tsx";
import { unifiedRows } from "./UnifiedSidebar.tsx";

beforeEach(async () => {
  await enableAgentsPluginForTest();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetDesktopKernelForTests();
});

function room(id: number, name: string): RoomRow {
  return { id, name, unread: 0, needs: 0, busy: false, active: true, space: 1 };
}

function agent(id: string, name: string, roomId: number, patch: Partial<AgentRow> = {}): AgentRow {
  return {
    id,
    name,
    principal: "owner",
    room: roomId,
    homeSpace: 1,
    principalKind: "internal_specialist",
    enabled: true,
    pendingApprovals: 0,
    ...patch,
  };
}

describe("Calm Home filtering and Space-native TeamDrawer", () => {
  it("hides tucked specialists from unified Home rows and surfaces escalated or hard-brake agents", () => {
    const rooms = [room(1, "Main"), room(2, "Eng Lead"), room(3, "QA Bot"), room(4, "Lint Bot")];
    const agents = [
      agent("main", "Main", 1, { surface: "home_direct", roleTier: "chief" }),
      agent("eng-lead", "Eng Lead", 2, {
        surface: "home_direct",
        roleTier: "lead",
        workSummary: { needsYou: 0, homeDirect: 1, teamDrawer: 0, escalated: 0, active: 1, directReports: 2, descendants: 2 },
      }),
      agent("qa-bot", "QA Bot", 3, {
        reportsTo: "eng-lead",
        surface: "team_drawer",
        drawerLead: "eng-lead",
      }),
      agent("lint-bot", "Lint Bot", 4, {
        reportsTo: "eng-lead",
        surface: "needs_you",
        escalationNote: "Budget brake reached",
        budget: { limitCents: 500, ownSpentCents: 500, subtreeSpentCents: 500, utilizationPct: 100, brake: "hard_brake" },
      }),
    ];

    const rows = unifiedRows(rooms, agents, 1, new Map(), "Main", false);
    const labels = rows.map((r) => r.label);
    expect(labels).toContain("Main");
    expect(labels).toContain("Eng Lead");
    expect(labels).not.toContain("QA Bot");
    expect(labels).toContain("Lint Bot");

    const lintRow = rows.find((r) => r.label === "Lint Bot")!;
    expect(lintRow.waiting).toBeGreaterThan(0);
    expect(lintRow.subtitle).toBe("Budget brake reached");

    const leadRow = rows.find((r) => r.label === "Eng Lead")!;
    expect(leadRow.subtitle).toContain("2 reports · 1 active");
  });

  it("renders Space-native list, calm profile, monthly limit, and advanced supervision actions", async () => {
    const updateAgentSupervision = vi.fn(() =>
      Promise.resolve({
        agent: { id: "qa-bot", name: "QA Bot", room: 3, reportsTo: "main", enabled: true, pendingApprovals: 0, principal: "owner" },
        policies: [],
      }),
    );
    const agentSupervisionAction = vi.fn(() =>
      Promise.resolve({
        agent: {
          agent: { id: "qa-bot", name: "QA Bot", room: 3, reportsTo: "main", enabled: false, pendingApprovals: 0, principal: "owner" },
          policies: [],
        },
        wakesHuman: true,
        lineage: [],
      }),
    );
    const onOpenChange = vi.fn();
    const store = createWorkspaceStore({ demoMode: "preview" });
    const fakeClient = {
      listAgents: vi.fn(() =>
        Promise.resolve([
          agent("main", "Ember", 1, { surface: "home_direct", roleTier: "chief" }),
          agent("qa-bot", "QA Bot", 3, {
            reportsTo: "main",
            surface: "team_drawer",
            budgetLimitCents: 600,
            budgetSpentCents: 600,
            budget: { limitCents: 600, ownSpentCents: 600, subtreeSpentCents: 600, utilizationPct: 100, brake: "hard_brake" },
          }),
        ]),
      ),
      getAgent: vi.fn(() => Promise.resolve({ agent: agent("qa-bot", "QA Bot", 3), policies: [] })),
      updateAgentSupervision,
      agentSupervisionAction,
    };
    store.setState((s) => ({
      connectionMode: "live",
      activeSpaceId: 1,
      getClient: () => fakeClient as never,
      refreshRoomState: vi.fn(() => Promise.resolve(undefined)),
      state: {
        ...s.state!,
        agents: [
          agent("main", "Ember", 1, { surface: "home_direct", roleTier: "chief" }),
          agent("qa-bot", "QA Bot", 3, {
            reportsTo: "main",
            surface: "team_drawer",
            budgetLimitCents: 600,
            budgetSpentCents: 600,
            budget: { limitCents: 600, ownSpentCents: 600, subtreeSpentCents: 600, utilizationPct: 100, brake: "hard_brake" },
          }),
        ],
      },
    }));

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <TeamDrawer open onOpenChange={onOpenChange} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const row = await screen.findByTestId("teammate-row-qa-bot");
    expect(row).toHaveTextContent("Monthly limit reached");
    expect(screen.queryByTestId("org-budget-qa-bot")).not.toBeInTheDocument();

    fireEvent.click(row);
    expect(screen.getByTestId("teammate-profile")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("teammate-open-limit"));
    fireEvent.click(screen.getByTestId("limit-preset-2500"));
    fireEvent.click(screen.getByTestId("teammate-limit-save"));
    await waitFor(() => expect(updateAgentSupervision).toHaveBeenCalledWith("qa-bot", { budgetLimitCents: 2500 }));

    fireEvent.click(screen.getByTestId("teammate-open-advanced"));
    fireEvent.click(await screen.findByTestId("org-vis-qa-bot-home_direct"));
    await waitFor(() => expect(updateAgentSupervision).toHaveBeenCalledWith("qa-bot", { visibilityMode: "home_direct" }));

    fireEvent.click(screen.getByTestId("org-toggle-qa-bot"));
    await waitFor(() => expect(agentSupervisionAction).toHaveBeenCalledWith("qa-bot", { action: "pause" }));

    fireEvent.click(screen.getByTestId("org-takeover-qa-bot"));
    await waitFor(() => expect(agentSupervisionAction).toHaveBeenCalledWith("qa-bot", { action: "takeover" }));

    fireEvent.click(screen.getByRole("button", { name: /Back to QA Bot/ }));
    fireEvent.click(screen.getByTestId("teammate-adjust-btn"));
    expect(store.getState().drafts[1]).toBe("Adjust QA Bot: ");
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });
});
