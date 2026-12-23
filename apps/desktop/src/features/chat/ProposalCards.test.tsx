import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg, TaskProposal } from "@/api/types.ts";
import { ToastProvider, ThemeProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { ProposalCards } from "./ProposalCards.tsx";
import { resetRoomSidebar, roomSidebarStore } from "./sidebar/roomSidebarStore.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetRoomSidebar();
});

const proposals: TaskProposal[] = [
  { id: 1, kind: "task", title: "Tidy the notes", summary: "Group the fixes.", scope: "Docs only", state: "proposed" },
  { id: 2, kind: "routine", title: "Weekly check", summary: "Look over the week.", state: "proposed" },
];
const answer: ChatMsg = { id: 50, mine: false, text: "Two things.", time: "now", at: "2026-12-03T09:00:00Z", proposals };

function setup() {
  const settleProposal = vi.fn((_room: number, id: number, action: "start" | "dismiss") => {
    const p = proposals.find((q) => q.id === id)!;
    return Promise.resolve({
      ok: true,
      proposal: action === "start" ? { ...p, state: "started", taskId: 42, taskKey: "E-42", threadRoom: 9 } : { ...p, state: "dismissed" },
    });
  });
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    roomMessages: { 3: [answer] },
    getClient: () => ({ settleProposal }) as unknown as OpenSecondApiClient,
  });
  const onNavigate = vi.fn();
  const view = () => (
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <ProposalCards message={store.getState().roomMessages[3]![0]!} roomId={3} onNavigate={onNavigate} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>
  );
  const { rerender } = render(view());
  return { store, settleProposal, onNavigate, refresh: () => rerender(view()) };
}

describe("ProposalCards", () => {
  it("shows each proposal with its label, title, scope or summary, Not now and Start", () => {
    setup();
    expect(screen.getByText("Proposed thread")).toBeInTheDocument();
    expect(screen.getByText("Proposed routine")).toBeInTheDocument();
    expect(screen.getByText("Docs only")).toBeInTheDocument();
    expect(screen.getByText("Look over the week.")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Not now" })).toHaveLength(2);
    expect(screen.getAllByRole("button", { name: "Start" })).toHaveLength(2);
  });

  it("starts in its room and morphs into Started · View thread opening ThreadPane; Not now folds to Skipped", async () => {
    const { store, settleProposal, onNavigate, refresh } = setup();
    fireEvent.click(screen.getAllByRole("button", { name: "Start" })[0]!);
    await waitFor(() => expect(store.getState().roomMessages[3]![0]!.proposals![0]!.state).toBe("started"));
    expect(settleProposal).toHaveBeenCalledWith(3, 1, "start");
    refresh();
    fireEvent.click(screen.getByRole("button", { name: /Started · View thread/ }));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:42");
    expect(onNavigate).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(store.getState().roomMessages[3]![0]!.proposals![1]!.state).toBe("dismissed"));
    expect(settleProposal).toHaveBeenCalledWith(3, 2, "dismiss");
    refresh();
    expect(screen.getByText("Skipped · Weekly check")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Start" })).not.toBeInTheDocument();
  });
});
