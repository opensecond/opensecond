import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { SessionDetailPage } from "./SessionDetailPage.tsx";
import { createInitialSessionState, decodeSessionLiveEvent, reduceSessionStream } from "./sessionStream.ts";

afterEach(() => {
  cleanup();
});

function renderWithProviders(ui: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  const result = render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...result, store };
}

describe("Session SSE event decoder & stream reducer", () => {
  it("decodes head, step, delta, think, and tokens events cleanly and hands off without duplicate text", () => {
    const headEvt = decodeSessionLiveEvent(
      "message",
      JSON.stringify({ type: "head", session: { id: "r-1", title: "Live fix", status: "running", running: true } }),
    );
    const thinkEvt = decodeSessionLiveEvent("think", JSON.stringify({ turn: "t1", text: "Checking failing test", start: true }));
    const delta1 = decodeSessionLiveEvent("delta", JSON.stringify({ turn: "t1", text: "Found ", start: true }));
    const delta2 = decodeSessionLiveEvent("delta", JSON.stringify({ turn: "t1", text: "root cause." }));
    const tokEvt = decodeSessionLiveEvent("tokens", JSON.stringify({ turn: "t1", tokens: 950 }));
    const stepEvt = decodeSessionLiveEvent(
      "step",
      JSON.stringify({ step: { seq: 1, turn: "t1", at: "2026-12-03T08:00:00Z", kind: "assistant", text: "Found root cause." } }),
    );

    let st = createInitialSessionState(null, []);
    if (headEvt) st = reduceSessionStream(st, headEvt);
    if (thinkEvt) st = reduceSessionStream(st, thinkEvt);
    if (delta1) st = reduceSessionStream(st, delta1);
    if (delta2) st = reduceSessionStream(st, delta2);
    if (tokEvt) st = reduceSessionStream(st, tokEvt);

    expect(st.thinkingText).toBe("Checking failing test");
    expect(st.streamingText).toBe("Found root cause.");
    expect(st.tokens).toBe(950);

    // Authoritative step arrival clears transient streaming & thinking buffers
    if (stepEvt) st = reduceSessionStream(st, stepEvt);
    expect(st.steps).toHaveLength(1);
    expect(st.streamingText).toBe("");
    expect(st.thinkingText).toBe("");
  });
});

describe("SessionDetailPage: a run on a device, reached by an old link", () => {
  it("opens the task a linked run belongs to, with no history entry for the old page", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const before = store.getState().history.length;
    renderWithProviders(<SessionDetailPage sessionId="r-demo01" isMac={false} onOpenExternal={() => undefined} />, store);

    await waitFor(() => {
      expect(store.getState().route).toEqual({ kind: "task", taskId: 204 });
    });
    expect(store.getState().history.length).toBe(before);
  });

  it("offers a 1-click Attach to Task for a run that has no task", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(<SessionDetailPage sessionId="r-demo02" isMac={false} onOpenExternal={() => undefined} />, store);

    expect(screen.getByTestId("session-legacy-banner")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("session-attach-to-task"));
    expect(await screen.findByRole("radio", { name: /Existing task/i })).toBeInTheDocument();
  });

  it("renders tool diffs, todo steps, subagent filters, interrupt, and sends messages in SessionDetailPage", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(<SessionDetailPage sessionId="r-demo01" transcript isMac={false} onOpenExternal={() => undefined} />, store);

    expect(screen.getByTestId("session-detail-r-demo01")).toBeInTheDocument();
    expect(screen.getByTestId("session-tool-2")).toBeInTheDocument();
    expect(screen.getAllByText(/RouteOutlet\.tsx/).length).toBeGreaterThan(0);

    // Each call is one line; a to-do list opens into its items.
    expect(screen.getByTestId("session-tool-3")).toHaveTextContent("Updated the to-do list · 3 of 4 done");
    expect(screen.queryByTestId("session-tool-todo-loader")).toBeNull();
    fireEvent.click(screen.getByTestId("session-tool-3"));
    const todoLoader = screen.getByTestId("session-tool-todo-loader");
    expect(todoLoader).toHaveTextContent("Verifying SSE delta handoff");
    expect(todoLoader.querySelector(".animate-spin")).toBeNull();

    const activeLoader = screen.getByTestId("session-active-loader");
    expect(activeLoader).toHaveTextContent("Checking diff rendering and tool execution cards");

    // Send a new message in preview session
    const input = screen.getByLabelText("Send message to session");
    fireEvent.change(input, { target: { value: "Run Playwright contrast check next" } });
    fireEvent.click(screen.getByTestId("send-message-button"));

    await waitFor(() => {
      expect(screen.getByText("Run Playwright contrast check next")).toBeInTheDocument();
    });

    // Interrupt running session
    fireEvent.click(screen.getByRole("button", { name: /Interrupt/i }));
    expect(screen.getByText("interrupted")).toBeInTheDocument();
    expect(screen.queryByTestId("session-active-loader")).toBeNull();

    // 1-click navigation to parent Task Thread from SessionDetailPage
    fireEvent.click(screen.getByTestId("session-open-task-thread"));
    expect(store.getState().route).toEqual({ kind: "task", taskId: 204 });
  });
});
