import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentRow, RoomRow } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { TeamDrawer } from "./TeamDrawer.tsx";
import { unifiedRows } from "./UnifiedSidebar.tsx";

afterEach(() => {
  cleanup();
  localStorage.clear();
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

describe("Calm Home filtering and TeamDrawer", () => {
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

  it("renders calm Your team list, opens unified teammate view, and dispatches friendly updates and actions", async () => {
    const updateAgentSupervision = vi.fn(() => Promise.resolve({ agent: { id: "qa-bot" }, policies: [] }));
    const agentSupervisionAction = vi.fn(() =>
      Promise.resolve({ agent: { agent: { id: "qa-bot" }, policies: [] }, wakesHuman: true, lineage: [] }),
    );
    const store = createWorkspaceStore({ demoMode: "preview" });
    const fakeClient = { updateAgentSupervision, agentSupervisionAction };
    store.setState((s) => ({
      getClient: () => fakeClient as never,
      refreshRoomState: vi.fn(() => Promise.resolve(undefined)),
      state: {
        ...s.state!,
        agents: [
          agent("main", "Main", 1, { surface: "home_direct", roleTier: "chief" }),
          agent("eng-lead", "Eng Lead", 2, {
            surface: "home_direct",
            roleTier: "lead",
            budgetLimitCents: 1000,
            budgetSpentCents: 200,
            budget: { limitCents: 1000, ownSpentCents: 200, subtreeSpentCents: 800, utilizationPct: 80, brake: "soft_warn" },
          }),
          agent("qa-bot", "QA Bot", 3, {
            reportsTo: "eng-lead",
            surface: "team_drawer",
            drawerLead: "eng-lead",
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
            <TeamDrawer open onOpenChange={vi.fn()} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const dialog = screen.getByTestId("team-drawer-dialog");
    expect(dialog).toHaveTextContent("Your team");
    expect(dialog).toHaveTextContent("Teammates who work for you. Direct teammates appear on Home.");
    expect(dialog).toHaveTextContent("Works directly with you");
    expect(dialog).toHaveTextContent("Works under Eng Lead");
    expect(dialog).not.toHaveTextContent("Chief");
    expect(dialog).not.toHaveTextContent("Reports to Owner");
    expect(dialog).not.toHaveTextContent("Manage");
    expect(dialog).not.toHaveTextContent("Details");

    expect(screen.getByTestId("org-budget-eng-lead")).toHaveTextContent("$8.00 of $10.00 (80%)");
    expect(screen.getByTestId("org-budget-qa-bot")).toHaveTextContent("$6.00 of $6.00 (100%)");

    // Tap the card to open the unified Teammate view.
    fireEvent.click(screen.getByTestId("team-card-qa-bot"));
    expect(screen.getByTestId("team-detail-qa-bot")).toBeInTheDocument();
    expect(screen.queryByTestId("team-advanced-body-qa-bot")).not.toBeInTheDocument();

    // Quick-pick monthly limit preset & custom amount.
    fireEvent.click(screen.getByTestId("org-budget-preset-qa-bot-2500"));
    await waitFor(() => expect(updateAgentSupervision).toHaveBeenCalledWith("qa-bot", { budgetLimitCents: 2500 }));

    fireEvent.change(screen.getByTestId("org-budget-input-qa-bot"), { target: { value: "12.50" } });
    fireEvent.click(screen.getByTestId("org-budget-save-qa-bot"));
    await waitFor(() => expect(updateAgentSupervision).toHaveBeenCalledWith("qa-bot", { budgetLimitCents: 1250 }));

    // Pause & ask me toggle.
    fireEvent.click(within(screen.getByTestId("org-pause-on-limit-qa-bot")).getByRole("switch"));
    await waitFor(() => expect(updateAgentSupervision).toHaveBeenCalledWith("qa-bot", { escalationPolicy: "manager_only" }));

    // Instant Active/Paused toggle & Move to Home action.
    fireEvent.click(within(screen.getByTestId("org-toggle-qa-bot")).getByRole("switch"));
    await waitFor(() => expect(agentSupervisionAction).toHaveBeenCalledWith("qa-bot", { action: "pause" }));

    fireEvent.click(screen.getByTestId("org-takeover-qa-bot"));
    await waitFor(() => expect(agentSupervisionAction).toHaveBeenCalledWith("qa-bot", { action: "takeover" }));

    // Expand AI & Speed (Advanced) to reveal visibility controls and internal Agent ID.
    const advToggle = screen.getByTestId("team-advanced-toggle-qa-bot");
    expect(advToggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(advToggle);
    expect(advToggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("team-agent-id-qa-bot")).toHaveTextContent("qa-bot");

    fireEvent.click(screen.getByTestId("org-vis-qa-bot-home_direct"));
    await waitFor(() => expect(updateAgentSupervision).toHaveBeenCalledWith("qa-bot", { visibilityMode: "home_direct" }));
  });
});
