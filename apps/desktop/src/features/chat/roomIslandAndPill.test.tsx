import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { LiveAgentPill, LiveAgentRailDot } from "@/features/shell/LiveAgentPill.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { QueuedMessagesTray } from "./QueuedMessagesTray.tsx";
import { RoomIsland } from "./RoomIsland.tsx";
import { resetIslands } from "./roomIslandStore.ts";

afterEach(() => {
  cleanup();
  resetIslands();
});

function withProviders(ui: React.ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  return render(
    <ThemeProvider initialAppearance="light">
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

describe("P2 motion polish: QueuedMessagesTray, RoomIsland & LiveAgentPill", () => {
  it("wraps QueuedMessagesTray in smooth eh-tray-grid collapse/expand container", () => {
    withProviders(
      <QueuedMessagesTray
        queued={[{ id: 1, text: "Check Seattle invoice totals", at: "2026-12-23T14:00:00Z" }]}
        onRunNow={vi.fn(() => Promise.resolve(undefined))}
        onCancel={vi.fn(() => Promise.resolve(undefined))}
        onEdit={vi.fn(() => Promise.resolve(undefined))}
      />,
    );
    const grid = document.querySelector(".eh-tray-grid");
    expect(grid).not.toBeNull();
    expect(grid).toHaveAttribute("data-open", "true");
    expect(screen.getByTestId("queued-item-1")).toHaveTextContent("Check Seattle invoice totals");
  });

  it("renders amber --eh-sun waiting dot, N live · M needs you copy, and suppresses duplicate LiveAgentPill", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const base = store.getState().state!;
    store.setState({
      route: { kind: "room", roomId: 1 },
      state: {
        ...base,
        sessions: [],
        rooms: [{ id: 1, name: "General", project: 10, active: true, busy: false, needs: 0, unread: 0 }],
        issues: [
          {
            id: 501,
            key: "item-501",
            title: "Audit Toronto lease",
            owner: "assistant",
            status: "working",
            pid: 10,
            priority: 1,
            today: true,
            updated: "2026-12-23T14:00:00Z",
            live: { state: "running", alarm: false, run: { machine: "mac", thread: "run-501", worker: true }, doing: "Reading PDF" },
          },
          {
            id: 502,
            key: "item-502",
            title: "Approve New York venue deposit",
            owner: "assistant",
            status: "waiting",
            pid: 10,
            priority: 1,
            today: true,
            updated: "2026-12-23T14:01:00Z",
          },
        ],
      },
    });

    withProviders(
      <>
        <RoomIsland roomId={1} roomName="General" />
        <LiveAgentPill />
        <LiveAgentRailDot />
      </>,
      store,
    );

    const more = screen.getByTestId("room-island-more");
    expect(more.querySelector('[data-tone="waiting"]')).toHaveClass("bg-[var(--eh-sun)]");

    // LiveAgentPill & RailDot are deduplicated while RoomIsland covers every live item in room 1.
    expect(screen.queryByTestId("live-agent-pill")).not.toBeInTheDocument();
    expect(screen.queryByTestId("rail-live-agent")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("room-island-pill"));
    expect(screen.getByTestId("room-island-summary")).toHaveTextContent("1 live · 1 needs you");
  });
});
