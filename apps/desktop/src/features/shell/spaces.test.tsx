import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentRow, OpenSecondState } from "@/api/types.ts";
import { App } from "@/app/App.tsx";
import { WorkspaceShell } from "@/app/WorkspaceShell.tsx";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { resetWorkStrip } from "@/features/workStrip/workStripStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetWorkStrip();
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

describe("One Space", () => {
  it("has no Spaces rail: a 248px sidebar that folds to its own 52px icon rail and back, remembering the choice", async () => {
    const store = renderShell({ agents: [MAIN] });
    expect(screen.queryByTestId("spaces-rail")).not.toBeInTheDocument();
    expect(frame().style.width).toBe("248px");
    expect(screen.getByRole("separator", { name: "Resize workspace sidebar" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Collapse sidebar" }));
    expect(localStorage.getItem("opensecond:sidebar-open")).toBe("false");
    expect(frame()).toHaveAttribute("data-state", "rail");
    expect(frame().style.width).toBe("52px");
    expect(screen.queryByTestId("workspace-sidebar")).not.toBeInTheDocument();

    const rail = await screen.findByTestId("workspace-rail");
    for (const label of ["Search", "Chat", "Tasks", "Settings"]) {
      expect(within(rail).getByRole("button", { name: new RegExp(`^${label}`) })).toBeInTheDocument();
    }
    // No Needs You target: the Lead's Chat carries the warm dot and says what waits.
    expect(within(rail).queryByRole("button", { name: /^Needs You/ })).not.toBeInTheDocument();
    expect(within(rail).getByTestId("rail-nav-home")).toHaveAccessibleName(/^Chat · \d+ things? waiting for your yes$/);
    fireEvent.click(within(rail).getByRole("button", { name: /^Tasks/ }));
    expect(store.getState().route).toEqual({ kind: "tasks" });

    fireEvent.click(screen.getByTestId("rail-open-sidebar"));
    expect(localStorage.getItem("opensecond:sidebar-open")).toBe("true");
    expect(sidebar()).toBeInTheDocument();
  });
});

describe("Two or more Spaces", () => {
  it("shows the 46px rail beside a 248px sidebar, and drops it again when the last external agent goes", () => {
    const store = renderShell();
    expect(screen.getByTestId("spaces-rail").style.width).toBe("46px");
    expect(frame().style.width).toBe("248px");
    expect(screen.getByTestId("space-personal")).toHaveAttribute("aria-current", "true");
    expect(screen.getByTestId("space-proof")).toHaveTextContent("P");

    act(() => store.setState((s) => ({ state: { ...s.state!, agents: [MAIN] } })));
    expect(screen.queryByTestId("spaces-rail")).not.toBeInTheDocument();
    expect(frame().style.width).toBe("248px");
  });

  it("keeps a width you dragged, and a double-click on the handle goes back to the layout's own", () => {
    renderShell();
    const handle = screen.getByRole("separator", { name: "Resize workspace sidebar" });
    fireEvent.keyDown(handle, { key: "ArrowRight" });
    expect(frame().style.width).toBe("264px");
    fireEvent.doubleClick(handle);
    expect(frame().style.width).toBe("248px");
  });

  it("has no Needs you entry in Personal: the assistant by name under Agents, then Channels, with Search above Apps in footer", () => {
    const store = renderShell({ emberName: { name: "Cinder", custom: true, at: null } });
    const home = screen.getByTestId("sidebar-nav-home");
    expect(home).toHaveTextContent("Cinder");
    expect(screen.queryByTestId("sidebar-nav-tasks")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-nav-needs")).not.toBeInTheDocument();
    expect(before(home, screen.getByTestId("sidebar-channels-section"))).toBe(true);
    expect(before(screen.getByTestId("sidebar-channels-section"), screen.getByTestId("sidebar-nav-search"))).toBe(true);
    expect(before(screen.getByTestId("sidebar-nav-search"), screen.getByTestId("sidebar-nav-connections"))).toBe(true);
    expect(within(screen.getByTestId("sidebar-agents-section")).getByTestId("sidebar-nav-home")).toBe(home);
    for (const gone of ["Chat", "External Agents", "Proof", "content-review"]) {
      expect(within(sidebar()).queryByText(gone)).not.toBeInTheDocument();
    }

    act(() => store.getState().navigate({ kind: "tasks" }));
    fireEvent.click(home);
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
  });

  it("says the assistant is working while its chat or one of its tasks runs, and never for an external agent's task", () => {
    const store = renderShell();
    const patch = (next: Partial<OpenSecondState>) => act(() => store.setState((s) => ({ state: { ...s.state!, ...next } })));
    const home = screen.getByTestId("sidebar-nav-home");
    const running = store.getState().state!.issues!.find((i) => i.id === 301)!;
    const rooms = store.getState().state!.rooms!;
    expect(home).toHaveAttribute("data-working", "true");

    patch({ issues: [], sessions: [], mySessions: [], executions: null });
    expect(home).not.toHaveAttribute("data-working");
    patch({ issues: [{ ...running, threadRoom: 8 }] });
    expect(home).not.toHaveAttribute("data-working");
    patch({ issues: [{ ...running, threadRoom: 3 }] });
    expect(home).toHaveAttribute("data-working", "true");
    patch({ issues: [], rooms: rooms.map((r) => (r.id === 1 ? { ...r, busy: true, doing: "Reading the plan" } : r)) });
    expect(home).toHaveAttribute("title", "Reading the plan");
    expect(home).toHaveTextContent("yours");
  });

  it("marks an agent with one dot only when it needs you or is blocked, never for unread messages", () => {
    const store = renderShell({ agents: [MAIN, { ...PROOF, pendingApprovals: 0 }] });
    const patch = (next: Partial<OpenSecondState>) => act(() => store.setState((s) => ({ state: { ...s.state!, ...next } })));
    const rooms = store.getState().state!.rooms!;
    const dot = () => screen.queryByTestId("space-proof-alert");

    patch({ rooms: rooms.map((r) => (r.id === 8 ? { ...r, unread: 12 } : r)) });
    expect(dot()).not.toBeInTheDocument();
    expect(screen.getByTestId("space-proof")).toHaveTextContent(/^P$/);

    patch({ rooms: rooms.map((r) => (r.id === 9 ? { ...r, needs: 1 } : r)) });
    expect(dot()).toBeInTheDocument();
    patch({ rooms, agents: [MAIN, PROOF] });
    expect(screen.getByTestId("space-proof")).toHaveAccessibleName("Proof, needs you");

    patch({ agents: [MAIN, { ...PROOF, pendingApprovals: 0 }] });
    expect(dot()).not.toBeInTheDocument();
    const task = store.getState().state!.issues![0]!;
    patch({ issues: [{ ...task, id: 900, owner: "assistant", status: "working", section: "blocked", threadRoom: 8 }] });
    expect(dot()).toBeInTheDocument();
  });

  it("switches to an agent's isolated Space in one click, and back to where you were in Personal", async () => {
    const store = renderShell();
    act(() => store.getState().navigate({ kind: "tasks" }));
    fireEvent.click(screen.getByTestId("space-proof"));
    expect(store.getState().route).toEqual({ kind: "room", roomId: 8 });
    expect(space()).toBe("proof");
    expect(screen.getByTestId("space-proof")).toHaveAttribute("aria-current", "true");
    expect(screen.getByTestId("space-name")).toHaveTextContent("Proof");
    expect(within(sidebar()).getByText("External")).toBeInTheDocument();
    expect(screen.getByTestId("space-nav-chat")).toHaveAttribute("aria-current", "page");

    for (const gone of ["Ember", "Tasks", "Rooms", "Desktop Shell", "Design System", "Work", "Tools"]) {
      expect(within(sidebar()).queryByText(gone)).not.toBeInTheDocument();
    }
    expect(screen.queryByTestId("live-agent-pill")).not.toBeInTheDocument();

    // Its channels stay inside the Space, and speak as the agent.
    fireEvent.click(screen.getByTestId("space-room-9"));
    expect(store.getState().route).toEqual({ kind: "room", roomId: 9 });
    expect(space()).toBe("proof");

    fireEvent.click(screen.getByTestId("space-personal"));
    expect(space()).toBe("personal");
    expect(store.getState().route).toEqual({ kind: "tasks" });
    expect(await screen.findByTestId("tasks-page")).toBeInTheDocument();
  });

  it("scopes Needs You and Approvals to the agent, and Governance opens its policies and the activity pane", async () => {
    const store = renderShell();
    fireEvent.click(screen.getByTestId("space-proof"));

    fireEvent.click(screen.getByTestId("space-nav-needs"));
    const needs = screen.getByTestId("needs-you-page");
    expect(within(needs).getAllByText("Reply to Northwind with the checked launch copy").length).toBeGreaterThan(0);
    expect(within(needs).getByText("1 active")).toBeInTheDocument();
    expect(within(needs).queryByText(/Ember/)).not.toBeInTheDocument();
    expect(space()).toBe("proof");

    fireEvent.click(screen.getByTestId("space-nav-approvals"));
    expect(await screen.findByTestId("approval-row-404")).toBeInTheDocument();
    expect(screen.queryByTestId("approval-row-401")).not.toBeInTheDocument();
    expect(space()).toBe("proof");

    fireEvent.click(screen.getByTestId("space-nav-policies"));
    const pane = await screen.findByTestId("settings-pane-agents");
    expect(within(pane).getByRole("switch", { name: "Enable Proof" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("settings-overlay")).not.toBeInTheDocument());
    expect(space()).toBe("proof");

    fireEvent.click(screen.getByTestId("space-nav-activity"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "activity" });
  });

  it("follows the page: deep links and Back land in the right Space, and Personal's own pages never stay in an agent's", () => {
    const store = renderShell();
    act(() => void store.getState().handleDeepLink("opensecond://chat/10"));
    expect(space()).toBe("proof");
    act(() => store.getState().navigate({ kind: "calendar" }));
    expect(space()).toBe("personal");
    act(() => store.getState().navigate({ kind: "needs" }));
    expect(space()).toBe("personal");
    act(() => store.getState().goBack());
    act(() => store.getState().goBack());
    expect(space()).toBe("proof");
  });

  it("opens Agents & Approvals from the rail's +", () => {
    const store = renderShell();
    fireEvent.click(screen.getByTestId("space-add"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "agents" });
    expect(screen.getByTestId("spaces-rail")).toHaveAttribute("inert");
  });

  it("folds to the 46px rail alone; the Space you are in or the strip's button opens the sidebar, another Space only switches", () => {
    const store = renderShell({}, true);
    expect(screen.queryByTestId("strip-open-sidebar")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Collapse sidebar" }));
    expect(frame().style.width).toBe("0px");
    expect(within(frame()).queryAllByRole("button")).toHaveLength(0);
    expect(screen.getByTestId("spaces-rail").style.width).toBe("46px");
    expect(screen.queryByTestId("workspace-rail")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("space-proof"));
    expect(space()).toBe("proof");
    expect(store.getState().sidebarOpen).toBe(false);
    fireEvent.click(screen.getByTestId("space-proof"));
    expect(screen.getByTestId("space-name")).toHaveTextContent("Proof");

    fireEvent.click(screen.getByRole("button", { name: "Collapse sidebar" }));
    fireEvent.click(screen.getByTestId("strip-open-sidebar"));
    expect(frame().style.width).toBe("248px");
  });

  it("folds and opens with the keyboard shortcut in the whole app, on the sample workspace", () => {
    render(<App />);
    expect(screen.getByTestId("space-proof")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(frame().style.width).toBe("0px");
    expect(screen.getByTestId("spaces-rail")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "b", ctrlKey: true });
    expect(frame().style.width).toBe("248px");
  });
});
