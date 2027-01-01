import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentRow, OpenSecondState } from "@/api/types.ts";
import { App } from "@/app/App.tsx";
import { WorkspaceShell } from "@/app/WorkspaceShell.tsx";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { CALENDAR_PAGE_ROUTE_ID } from "@/plugins/calendar/index.ts";
import { TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
});

const MAIN: AgentRow = { id: "main", name: "Ember", principal: "owner", room: 1, enabled: true, pendingApprovals: 0 };
const PROOF: AgentRow = { id: "proof", name: "Proof", principal: "Northwind", room: 8, enabled: true, pendingApprovals: 1 };

function renderShell(patch: Partial<OpenSecondState> = {}, isMac = false) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState((s) => ({ state: { ...s.state!, agents: [MAIN, PROOF], ...patch } }));
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <WorkspaceShell
            isMac={isMac}
            onStartHut={() => Promise.reject(new Error("unused"))}
            onStopHut={() => Promise.reject(new Error("unused"))}
            onMintLocalPairCode={() => Promise.reject(new Error("unused"))}
            onSaveSession={() => Promise.resolve()}
            onOpenExternal={vi.fn()}
            onSyncServerTheme={vi.fn()}
          />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

const frame = () => screen.getByTestId("workspace-sidebar-frame");
const sidebar = () => screen.getByTestId("workspace-sidebar");
const space = () => screen.getByTestId("workspace-shell").getAttribute("data-space");
const before = (a: HTMLElement, b: HTMLElement) => Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);

describe("One sidebar for every Space (W1)", () => {
  it("is one 272px sidebar with no Spaces rail, that folds away and back", () => {
    const store = renderShell({ agents: [MAIN] });
    expect(screen.queryByTestId("spaces-rail")).not.toBeInTheDocument();
    expect(frame().style.width).toBe("272px");
    expect(screen.getByRole("separator", { name: "Resize workspace sidebar" })).toBeInTheDocument();

    act(() => store.getState().setSidebarOpen(false));
    expect(screen.queryByTestId("workspace-sidebar")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Open sidebar" }));
    expect(store.getState().sidebarOpen).toBe(true);
    expect(sidebar()).toBeInTheDocument();
  });

  it("keeps a width you dragged, and a double-click on the handle goes back to the layout's own", () => {
    renderShell();
    const handle = screen.getByRole("separator", { name: "Resize workspace sidebar" });
    fireEvent.keyDown(handle, { key: "ArrowRight" });
    expect(frame().style.width).toBe("288px");
    fireEvent.doubleClick(handle);
    expect(frame().style.width).toBe("272px");
  });

  it("pins the Lead by name first, with Search above it and Apps and Settings in the footer, and no Needs you entry", () => {
    const store = renderShell({ emberName: { name: "Cinder", custom: true, at: null } });
    const lead = screen.getByTestId("sidebar-row-1");
    expect(lead).toHaveTextContent("Cinder");
    expect(screen.queryByTestId("sidebar-nav-tasks")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-nav-needs")).not.toBeInTheDocument();
    expect(before(screen.getByTestId("sidebar-nav-search"), lead)).toBe(true);
    expect(before(lead, screen.getByTestId("sidebar-nav-connections"))).toBe(true);
    expect(before(screen.getByTestId("sidebar-nav-connections"), screen.getByTestId("sidebar-nav-settings"))).toBe(true);
    // Every row after the Lead's.
    const rows = within(sidebar()).getAllByTestId(/^sidebar-row-\d+$/);
    expect(rows[0]).toBe(lead);

    act(() => store.getState().navigate({ kind: "extension", routeId: TASKS_ROUTE_IDS.tasks }));
    fireEvent.click(lead);
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
  });

  it("marks the Lead working while its chat runs", () => {
    const store = renderShell();
    const patch = (next: Partial<OpenSecondState>) => act(() => store.setState((s) => ({ state: { ...s.state!, ...next } })));
    const rooms = store.getState().state!.rooms;
    patch({ rooms: rooms.map((r) => (r.id === 1 ? { ...r, busy: false, needs: 0 } : r)), approvals: [] });
    expect(screen.getByTestId("sidebar-row-1")).not.toHaveAttribute("data-working");
    patch({ rooms: rooms.map((r) => (r.id === 1 ? { ...r, busy: true, needs: 0 } : r)), approvals: [] });
    expect(screen.getByTestId("sidebar-row-1")).toHaveAttribute("data-working", "true");
  });

  it("marks a teammate with the warm dot only when it waits on you, never for unread messages", () => {
    const store = renderShell({ agents: [MAIN, { ...PROOF, pendingApprovals: 0 }] });
    const patch = (next: Partial<OpenSecondState>) => act(() => store.setState((s) => ({ state: { ...s.state!, ...next } })));
    const rooms = store.getState().state!.rooms;
    const dot = () => screen.queryByTestId("sidebar-row-8-waiting");

    patch({ rooms: rooms.map((r) => (r.id === 8 ? { ...r, unread: 12, needs: 0 } : r)) });
    expect(screen.getByTestId("sidebar-row-8")).toHaveTextContent("Proof");
    expect(dot()).not.toBeInTheDocument();

    patch({ rooms: rooms.map((r) => (r.id === 8 ? { ...r, needs: 1 } : r)) });
    expect(dot()).toBeInTheDocument();
    patch({ rooms: rooms.map((r) => (r.id === 8 ? { ...r, needs: 0 } : r)), agents: [MAIN, PROOF] });
    expect(dot()).toHaveAccessibleName(/waiting for your yes/i);
  });

  it("follows the page: deep links and Back land in the right Space, and Personal's own pages never stay in an agent's", () => {
    const store = renderShell();
    act(() => void store.getState().handleDeepLink("opensecond://chat/10"));
    expect(space()).toBe("proof");
    act(() => store.getState().navigate({ kind: "extension", routeId: CALENDAR_PAGE_ROUTE_ID }));
    expect(space()).toBe("personal");
    act(() => store.getState().navigate({ kind: "extension", routeId: TASKS_ROUTE_IDS.needsYou }));
    expect(space()).toBe("personal");
    act(() => store.getState().goBack());
    act(() => store.getState().goBack());
    expect(space()).toBe("proof");
  });

  it("folds and opens with the keyboard shortcut in the whole app, on the sample workspace", () => {
    render(<App />);
    expect(frame().style.width).toBe("272px");
    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(frame().style.width).toBe("0px");
    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(frame().style.width).toBe("272px");
  });
});
