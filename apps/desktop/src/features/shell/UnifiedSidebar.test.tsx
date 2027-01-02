import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentRow, RoomRow, SpaceView } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { UnifiedSidebar } from "./UnifiedSidebar.tsx";

beforeEach(async () => {
  await enableAgentsPluginForTest();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
  resetDesktopKernelForTests();
});

const NOW = new Date("2026-12-31T12:00:00Z");

const SPACES: SpaceView[] = [
  { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" },
  { id: 2, name: "Work", kind: "shared", personal: false, createdAt: "2026-12-02T00:00:00Z" },
];

const AGENTS: AgentRow[] = [
  { id: "main", name: "OpenSecond", principal: "owner", room: 1, homeSpace: 1, enabled: true, pendingApprovals: 0 },
  {
    id: "coder",
    name: "Coder",
    principal: "owner",
    room: 11,
    homeSpace: 1,
    enabled: true,
    pendingApprovals: 0,
    lastActiveAt: "2026-12-31T11:30:00Z",
  },
  {
    id: "old-bot",
    name: "Archive Bot",
    principal: "owner",
    room: 12,
    homeSpace: 1,
    enabled: true,
    pendingApprovals: 0,
    lastActiveAt: "2026-12-01T00:00:00Z",
  },
  {
    id: "old-bot-2",
    name: "Metrics Bot",
    principal: "owner",
    room: 13,
    homeSpace: 1,
    enabled: true,
    pendingApprovals: 0,
    lastActiveAt: "2026-12-02T00:00:00Z",
  },
];

const ROOMS: RoomRow[] = [
  { id: 1, name: "OpenSecond", unread: 0, needs: 0, busy: false, active: true, space: 1, project: null, lastAt: "2026-12-31T11:55:00Z" },
  {
    id: 11,
    name: "Coder",
    unread: 0,
    needs: 0,
    busy: true,
    doing: "Running tests",
    active: true,
    space: 1,
    kind: "direct",
    lastAt: "2026-12-31T11:30:00Z",
  },
  {
    id: 12,
    name: "Archive Bot",
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    space: 1,
    kind: "direct",
    last: "All quiet",
    lastAt: "2026-12-01T00:00:00Z",
  },
  {
    id: 13,
    name: "Metrics Bot",
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    space: 1,
    kind: "direct",
    last: "Weekly digest",
    lastAt: "2026-12-02T00:00:00Z",
  },
  {
    id: 20,
    name: "Fix webhook retry",
    unread: 0,
    needs: 1,
    ask: "Retry with exponential backoff?",
    busy: false,
    active: true,
    space: 1,
    kind: "bounded",
    providerDriver: "claude",
    projectName: "acme-billing",
    deviceName: "MacBook",
    prNumber: 412,
    prState: "open",
    lastAt: "2026-12-31T11:35:00Z",
  },
  {
    id: 21,
    name: "Local prompt tuning",
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    space: 2,
    kind: "bounded",
    providerDriver: "ollama",
    projectName: "evals",
    deviceIsCloud: true,
    last: "Saved benchmark report",
    lastAt: "2026-12-31T10:00:00Z",
  },
  {
    id: 22,
    name: "Migrate auth tokens",
    unread: 0,
    needs: 0,
    busy: false,
    active: false,
    settled: true,
    space: 1,
    kind: "bounded",
    providerDriver: "openrouter",
    projectName: "api-server",
    deviceName: "Office PC",
    prNumber: 404,
    prState: "merged",
    last: "Merged and verified",
    lastAt: "2026-12-30T10:00:00Z",
  },
];

function renderUnifiedSidebar() {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW);
  const store = createWorkspaceStore({ demoMode: null });
  store.setState((s) => ({
    spaces: SPACES,
    spacesLoaded: true,
    activeSpaceId: 1,
    state: { ...s.state!, agents: AGENTS, rooms: ROOMS, approvals: [], issues: [], working: [] },
  }));
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <UnifiedSidebar isMac={false} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("UnifiedSidebar unified list (Phase 1B)", () => {
  it("renders All | Personal | Space pills and filters threads by selected pill", () => {
    renderUnifiedSidebar();
    const tabs = screen.getByRole("tablist", { name: "Spaces" });
    expect(within(tabs).getByTestId("space-pill-all")).toHaveTextContent("All");
    expect(within(tabs).getByTestId("space-pill-1")).toHaveTextContent("Personal");
    expect(within(tabs).getByTestId("space-pill-2")).toHaveTextContent("Work");

    // Personal hides Work's direct thread
    expect(screen.getByTestId("sidebar-row-20")).toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-row-21")).not.toBeInTheDocument();

    // All shows both Personal and Work threads
    fireEvent.click(screen.getByTestId("space-pill-all"));
    expect(screen.getByTestId("sidebar-row-20")).toBeInTheDocument();
    expect(screen.getByTestId("sidebar-row-21")).toBeInTheDocument();
    expect(screen.getByTestId("sidebar-model-logo-ollama")).toBeInTheDocument();
    expect(screen.getByTestId("sidebar-row-21")).toHaveTextContent("evals · Cloud");

    // Switching back to Personal hides Work again
    fireEvent.click(screen.getByTestId("space-pill-1"));
    expect(screen.queryByTestId("sidebar-row-21")).not.toBeInTheDocument();
  });

  it("renders New thread button and supports Ctrl+N shortcut", () => {
    const store = renderUnifiedSidebar();
    fireEvent.click(screen.getByTestId("sidebar-new-thread"));
    expect(store.getState().route).toEqual({ kind: "newThread", spaceId: 1 });

    store.getState().navigate({ kind: "room", roomId: 1 });
    fireEvent.keyDown(window, { key: "n", ctrlKey: true });
    expect(store.getState().route).toEqual({ kind: "newThread", spaceId: 1 });
  });

  it("keeps newly created threads visible even when no provider or agent is assigned", () => {
    const store = renderUnifiedSidebar();
    act(() => {
      store.setState((s) => ({
        state: {
          ...s.state!,
          rooms: [
            ...(s.state?.rooms ?? []),
            {
              id: 99,
              name: "Fresh server thread",
              unread: 0,
              needs: 0,
              busy: false,
              active: true,
              space: 1,
              task: 77,
              lastAt: "2026-12-31T11:50:00Z",
            },
          ],
        },
      }));
    });
    expect(screen.getByTestId("sidebar-row-99")).toBeInTheDocument();
  });

  it("renders 3-line unified rows with model logos, status labels, location, and PR pill", () => {
    renderUnifiedSidebar();
    const waitingRow = screen.getByTestId("sidebar-row-20");
    expect(within(waitingRow).getByTestId("sidebar-model-logo-claude")).toBeInTheDocument();
    expect(within(waitingRow).getByTestId("sidebar-row-20-waiting")).toHaveTextContent("Needs you");
    expect(waitingRow).toHaveTextContent("Retry with exponential backoff?");
    expect(waitingRow).toHaveTextContent("acme-billing · MacBook");
    expect(within(waitingRow).getByTestId("sidebar-row-20-pr")).toHaveTextContent("412");

    const workingRow = screen.getByTestId("sidebar-row-11");
    expect(workingRow).toHaveAttribute("data-working", "true");
    expect(workingRow).toHaveTextContent("Working");
    expect(workingRow).toHaveTextContent("Running tests");
  });

  it("folds quiet bots and finished threads inline and expands them on click", () => {
    renderUnifiedSidebar();
    expect(screen.queryByTestId("sidebar-row-12")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-row-22")).not.toBeInTheDocument();

    const quietFold = screen.getByTestId("sidebar-fold-quiet-bots");
    expect(quietFold).toHaveTextContent("2 more bots");
    fireEvent.click(quietFold);
    expect(screen.getByTestId("sidebar-row-12")).toBeInTheDocument();
    expect(screen.getByTestId("sidebar-row-13")).toBeInTheDocument();

    const finishedFold = screen.getByTestId("sidebar-fold-finished");
    expect(finishedFold).toHaveTextContent("Finished (1)");
    fireEvent.click(finishedFold);
    const doneRow = screen.getByTestId("sidebar-row-22");
    expect(within(doneRow).getByTestId("sidebar-model-logo-openrouter")).toBeInTheDocument();
    expect(within(doneRow).getByTestId("sidebar-row-22-pr")).toHaveTextContent("404");
    expect(doneRow).toHaveTextContent("api-server · Office PC");
  });
});
