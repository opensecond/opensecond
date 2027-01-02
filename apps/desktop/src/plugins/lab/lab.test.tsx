import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatNumber, isUnit, numberLabel, verdictChoices } from "@opensecond/ext-lab/format";
import { previewReplay, previewScoreboard, previewTrace } from "@opensecond/ext-lab/preview";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg, LabReplay, LabReplayRequest, LabTrace, LabTraceQuery } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { TraceDrawer } from "@/features/chat/TraceDrawer.tsx";
import { SettingsAdvancedPane } from "@/features/settings/SettingsPrivacyUpdatesShortcutsPanes.tsx";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore, readDeveloperMode } from "@/state/workspaceStore.ts";
import { DesktopLabPage } from "./DesktopLabPage.tsx";
import { promptOf } from "./DesktopMathReceipt.tsx";
import { LAB_PAGE_ROUTE_ID, LAB_PLUGIN_ID } from "./index.ts";

type Store = ReturnType<typeof createWorkspaceStore>;

function renderIn(store: Store, ui: React.ReactNode) {
  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

function liveStore(client: Partial<OpenSecondApiClient>, developerMode = true): Store {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({ connectionMode: "live", developerMode, getClient: () => client as unknown as OpenSecondApiClient });
  return store;
}

beforeEach(() => {
  localStorage.clear();
  resetDesktopKernelForTests();
});
afterEach(() => {
  cleanup();
  resetDesktopKernelForTests();
});

describe("Developer Mode", () => {
  it("is off by default, and turning it on in Advanced persists and leaves the Lab when turned off", () => {
    expect(readDeveloperMode()).toBe(false);
    const store = createWorkspaceStore({ demoMode: null });
    expect(store.getState().developerMode).toBe(false);
    renderIn(store, <SettingsAdvancedPane isMac={false} />);

    fireEvent.click(screen.getByRole("switch", { name: "Show the Lab" }));
    expect(store.getState().developerMode).toBe(true);
    expect(readDeveloperMode()).toBe(true);
    act(() => store.getState().navigate({ kind: "extension", routeId: LAB_PAGE_ROUTE_ID }));
    expect(store.getState().route).toEqual({ kind: "extension", routeId: LAB_PAGE_ROUTE_ID });

    // Turning it off leaves the Lab and forgets the choice.
    fireEvent.click(screen.getByRole("switch", { name: "Show the Lab" }));
    expect(store.getState().route).not.toEqual({ kind: "extension", routeId: LAB_PAGE_ROUTE_ID });
    expect(localStorage.getItem("opensecond:developer-mode")).toBeNull();
  });
});

describe("Lab", () => {
  it("lists real receipts with their math and keeps a one-click label", async () => {
    const trace: LabTrace = previewTrace({});
    const getLabTrace = vi.fn().mockResolvedValue(trace);
    const labelLabReceipt = vi.fn().mockResolvedValue({ receiptId: trace.receipts[0]!.id, verdict: "right", at: 1 });
    renderIn(liveStore({ getLabTrace, labelLabReceipt }), <DesktopLabPage />);

    const first = await screen.findByTestId(`lab-receipt-${trace.receipts[0]!.id}`);
    expect(getLabTrace).toHaveBeenCalledWith({ days: 7, decisions: true }, expect.any(AbortSignal));
    expect(screen.getByText(`${trace.total} matching · last 7 days`)).toBeInTheDocument();
    // The newest receipt opens with its numbers.
    expect(first).toHaveTextContent(/Perceive|Focus|Revision/);

    const right = first.querySelector("button[aria-pressed]") as HTMLButtonElement;
    fireEvent.click(right);
    await waitFor(() => expect(labelLabReceipt).toHaveBeenCalledWith({ receiptId: trace.receipts[0]!.id, verdict: "right" }));
    await waitFor(() => expect(right).toHaveAttribute("aria-pressed", "true"));
  });

  it("asks the server for anomalies in the Breakage Queue and replays on a slider move", async () => {
    const getLabTrace = vi.fn().mockImplementation((q: { anomalies?: boolean }) => Promise.resolve(previewTrace(q)));
    const replayLab = vi.fn().mockImplementation((req: LabReplayRequest) => Promise.resolve<LabReplay>(previewReplay(req)));
    renderIn(liveStore({ getLabTrace, replayLab }), <DesktopLabPage />);

    fireEvent.click(screen.getByRole("tab", { name: "Breakage Queue" }));
    await waitFor(() => expect(getLabTrace).toHaveBeenCalledWith({ days: 7, anomalies: true, unlabeled: true }, expect.any(AbortSignal)));

    fireEvent.click(screen.getByRole("tab", { name: "7-Day Replay" }));
    await waitFor(() => expect(replayLab).toHaveBeenCalledWith({ days: 7 }));
    const tauHigh = await screen.findByRole("slider", { name: "τ high" });
    await waitFor(() => expect(tauHigh).not.toBeDisabled());
    fireEvent.change(tauHigh, { target: { value: "0.6" } });
    await waitFor(() => expect(replayLab).toHaveBeenLastCalledWith(expect.objectContaining({ tauHigh: 0.6, days: 7 })));
    expect(await screen.findByText(/receipts decided differently/)).toBeInTheDocument();
  });

  it("filters Compact receipts, formats compact numbers, and renders the Context compaction scoreboard", async () => {
    const getLabTrace = vi.fn().mockImplementation((q: LabTraceQuery) => Promise.resolve(previewTrace(q)));
    const getLabScoreboard = vi.fn().mockResolvedValue(previewScoreboard(7));
    renderIn(liveStore({ getLabTrace, getLabScoreboard }), <DesktopLabPage />);

    await screen.findByTestId(`lab-receipt-${previewTrace({}).receipts[0]!.id}`);
    fireEvent.click(screen.getByRole("radio", { name: "Compact" }));
    await waitFor(() =>
      expect(getLabTrace).toHaveBeenCalledWith(expect.objectContaining({ days: 7, stage: "compact" }), expect.any(AbortSignal)),
    );
    expect(await screen.findByTestId("lab-receipt-compact:preview-c1")).toBeInTheDocument();

    expect(isUnit({ key: "actual_cache_hit_rate", value: 0.89 })).toBe(true);
    expect(isUnit({ key: "net_saving_usd", value: 0.48 })).toBe(false);
    expect(formatNumber({ key: "net_saving_usd", value: -0.05 })).toBe("-$0.050");
    expect(formatNumber({ key: "tokens_before", value: 142_000 })).toBe("142,000");

    fireEvent.click(screen.getByRole("tab", { name: "Scoreboard" }));
    expect(await screen.findByText("Context compaction")).toBeInTheDocument();
    expect(screen.getByText("$0.840")).toBeInTheDocument();
  });

  it("gates DesktopLabPage when Developer Mode is off and gates TraceDrawer MathReceipt on Lab plugin enablement", async () => {
    const storeOff = liveStore({}, false);
    renderIn(storeOff, <DesktopLabPage />);
    expect(screen.getByTestId("lab-developer-mode-off")).toBeInTheDocument();
    cleanup();

    const kernel = resetDesktopKernelForTests();
    const storeOn = liveStore({}, true);
    storeOn.setState({ traceDrawer: { messageId: 12, loading: false, error: null, trace: null } });
    renderIn(storeOn, <TraceDrawer />);
    expect(await screen.findByTestId("math-receipt")).toBeInTheDocument();

    act(() => {
      kernel.disablePlugin(LAB_PLUGIN_ID);
    });
    await waitFor(() => {
      expect(screen.queryByTestId("math-receipt")).not.toBeInTheDocument();
    });
  });
});

describe("Lab formatting", () => {
  it("names and formats the gates' numbers", () => {
    expect(numberLabel("posterior:task-12")).toBe("P(task-12)");
    expect(numberLabel("calibrated_confidence")).toBe("Calibrated confidence");
    expect(formatNumber({ key: "latency_ms", value: 212.4 })).toBe("212 ms");
    expect(formatNumber({ key: "mutated_claims", value: 2 })).toBe("2");
    expect(isUnit({ key: "calibrated_confidence", value: 0.4 })).toBe(true);
    expect(isUnit({ key: "stickiness_kappa", value: 0.4 })).toBe(false);
    expect(verdictChoices("focus").map((c) => c.verdict)).not.toContain("wrong_revision");
    expect(verdictChoices("perceive").map((c) => c.verdict)).not.toContain("wrong_cluster");
    expect(verdictChoices("revision").map((c) => c.verdict)).toContain("wrong_revision");
  });

  it("finds the message a reply answered", () => {
    const chat = [
      { id: 1, mine: true },
      { id: 2, mine: false },
      { id: 3, mine: true },
      { id: 4, mine: false },
    ] as ChatMsg[];
    expect(promptOf(chat, 4)).toBe(3);
    expect(promptOf(chat, 2)).toBe(1);
    expect(promptOf(undefined, 4)).toBeNull();
  });
});
