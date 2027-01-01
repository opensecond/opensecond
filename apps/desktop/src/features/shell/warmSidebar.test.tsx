import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Approval, OpenSecondState } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { GreetingStrip } from "@/features/chat/GreetingStrip.tsx";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { greetingFor, pendingApprovalsByAgent, waitingSubtitle, waitingThings } from "./waiting.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetDesktopKernelForTests();
  vi.useRealTimers();
});

function approval(id: number, agent: string, patch: Partial<Approval> = {}): Approval {
  return {
    id,
    agent,
    kind: "send_email",
    target: "someone@example.com",
    summary: "Send the reply",
    payloadHash: `h${id}`,
    approver: "owner",
    state: "pending",
    createdAt: "2026-12-20T09:00:00Z",
    ...patch,
  };
}

/** The preview workspace with what waits on you set exactly. */
function renderWarm(node: React.ReactNode, patch: (s: OpenSecondState) => Partial<OpenSecondState>) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  store.setState((s) => ({ state: { ...s.state!, ...patch(s.state!) } }));
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

const quiet = (s: OpenSecondState): Partial<OpenSecondState> => ({
  rooms: (s.rooms ?? []).map((r) => ({ ...r, needs: 0 })),
  agents: (s.agents ?? []).map((a) => ({ ...a, pendingApprovals: 0 })),
  approvals: [],
  working: [],
  needs: { total: 0, tasks: 0, sessions: 0, approvals: 0, later: 0 },
});

describe("Greeting strip at the top of the Lead's chat", () => {
  it("greets by the time of day and counts what waits for your yes, then opens it", () => {
    resetDesktopKernelForTests();
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 11, 21, 8, 30));
    const store = renderWarm(<GreetingStrip roomId={1} />, (s) => ({
      ...quiet(s),
      needs: { total: 3, tasks: 2, sessions: 0, approvals: 1, later: 0 },
    }));
    const strip = screen.getByTestId("greeting-strip");
    expect(strip).toHaveTextContent("Good morning. Most of it is handled.");
    expect(strip).toHaveTextContent("Three things are waiting for your yes");
    fireEvent.click(within(strip).getByRole("button"));
    expect(store.getState().route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.needsYou });
  });

  it("says one thing in the evening, and disappears when nothing waits", () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 11, 21, 20, 0));
    const store = renderWarm(<GreetingStrip roomId={1} />, (s) => ({
      ...quiet(s),
      needs: { total: 1, tasks: 0, sessions: 0, approvals: 1, later: 0 },
    }));
    expect(screen.getByTestId("greeting-strip")).toHaveTextContent("Good evening.");
    expect(screen.getByTestId("greeting-strip-count")).toHaveTextContent("One thing is waiting for your yes");
    act(() => store.setState((s) => ({ state: { ...s.state!, needs: { total: 0, tasks: 0, sessions: 0, approvals: 0, later: 0 } } })));
    expect(screen.queryByTestId("greeting-strip")).not.toBeInTheDocument();
  });

  it("greets the person by name when it is known on this device", () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 11, 21, 8, 30));
    const store = renderWarm(<GreetingStrip roomId={1} />, (s) => ({
      ...quiet(s),
      needs: { total: 2, tasks: 0, sessions: 0, approvals: 2, later: 0 },
    }));
    act(() => store.setState({ ownerName: "Alex" }));
    expect(screen.getByTestId("greeting-strip")).toHaveTextContent("Good morning, Alex. Most of it is handled.");
    expect(screen.getByTestId("greeting-strip-count")).toHaveTextContent("Two things are waiting for your yes");
  });

  it("shows only in the Lead's chat, never another Channel", () => {
    renderWarm(<GreetingStrip roomId={2} />, (s) => ({ ...quiet(s), needs: { total: 5, tasks: 5, sessions: 0, approvals: 0, later: 0 } }));
    expect(screen.queryByTestId("greeting-strip")).not.toBeInTheDocument();
  });

  it("words the greeting and the counts", () => {
    expect(greetingFor(new Date(2026, 0, 1, 6))).toBe("Good morning");
    expect(greetingFor(new Date(2026, 0, 1, 13))).toBe("Good afternoon");
    expect(greetingFor(new Date(2026, 0, 1, 19))).toBe("Good evening");
    expect(greetingFor(new Date(2026, 0, 1, 2))).toBe("Good evening");
    expect(waitingThings(1)).toBe("1 thing waiting for your yes");
    expect(waitingThings(2)).toBe("2 things waiting for your yes");
    expect(waitingSubtitle(1)).toBe("Waiting for your yes");
    expect(waitingSubtitle(3)).toBe("3 waiting for your yes");
    expect(
      pendingApprovalsByAgent(
        [approval(1, "a"), approval(2, "a"), approval(3, "b", { state: "rejected" })],
        [{ id: "c", pendingApprovals: 2 }],
      ),
    ).toEqual(
      new Map([
        ["a", 2],
        ["c", 2],
      ]),
    );
  });
});
