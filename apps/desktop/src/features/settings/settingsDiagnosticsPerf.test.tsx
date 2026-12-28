import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { desktopPerf, getDesktopPerfSnapshot } from "@/state/clientPerf.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { SettingsAdvancedPane } from "./SettingsPrivacyUpdatesShortcutsPanes.tsx";

beforeEach(() => {
  desktopPerf.clear();
});

afterEach(() => {
  cleanup();
  desktopPerf.clear();
  vi.restoreAllMocks();
});

function renderAdvanced() {
  const store = createWorkspaceStore({ demoMode: "preview" });
  return {
    store,
    ...render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SettingsAdvancedPane isMac={false} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

describe("SettingsAdvancedPane Client Performance diagnostics", () => {
  it("renders the empty state cleanly when no client spans or counters exist", () => {
    renderAdvanced();

    expect(screen.getByTestId("settings-client-perf-card")).toBeInTheDocument();
    expect(screen.getByTestId("client-perf-capacity")).toHaveTextContent("0 / 256 spans");
    expect(screen.getByTestId("client-perf-empty")).toHaveTextContent("No client spans recorded yet.");
    expect(screen.queryByTestId("client-perf-summary-table")).not.toBeInTheDocument();
    expect(screen.queryByTestId("client-perf-counters")).not.toBeInTheDocument();
  });

  it("refreshes and displays exact summary metrics and counters after recording", () => {
    renderAdvanced();

    expect(screen.getByTestId("client-perf-empty")).toBeInTheDocument();

    desktopPerf.recordSpan("cold_boot", 120);
    desktopPerf.recordSpan("cold_boot", 180);
    desktopPerf.recordSpan("room_switch", 8);
    desktopPerf.recordSpan("room_switch", 14);
    desktopPerf.recordSpan("room_switch", 45);
    desktopPerf.recordSpan("send_optimistic", 2);
    desktopPerf.incrementCounter("sse_reconnect", 3);
    desktopPerf.incrementCounter("plugin_error", 1);

    fireEvent.click(screen.getByTestId("client-perf-refresh"));

    expect(screen.getByTestId("client-perf-capacity")).toHaveTextContent("6 / 256 spans");
    expect(screen.queryByTestId("client-perf-empty")).not.toBeInTheDocument();
    expect(screen.getByTestId("client-perf-summary-table")).toBeInTheDocument();

    const expectedRows = [
      ["cold_boot", "2", "120 ms", "180 ms", "180 ms"],
      ["room_switch", "3", "14 ms", "45 ms", "45 ms"],
      ["send_optimistic", "1", "2 ms", "2 ms", "2 ms"],
    ];
    for (const [name, count, p50, p95, max] of expectedRows) {
      const row = screen.getByTestId(`client-perf-row-${name}`);
      const cells = within(row).getAllByRole("cell");
      expect(cells.map((cell) => cell.textContent)).toEqual([name, count, p50, p95, max]);
    }

    expect(screen.getByTestId("client-perf-counters")).toBeInTheDocument();
    expect(screen.getByTestId("client-perf-counter-sse_reconnect")).toHaveTextContent("sse_reconnect: 3");
    expect(screen.getByTestId("client-perf-counter-plugin_error")).toHaveTextContent("plugin_error: 1");
  });

  it("clears desktopPerf and returns to the empty state when Clear is clicked", () => {
    desktopPerf.recordSpan("cold_boot", 95);
    desktopPerf.incrementCounter("sse_reconnect", 2);
    const clearSpy = vi.spyOn(desktopPerf, "clear");

    renderAdvanced();

    expect(screen.getByTestId("client-perf-capacity")).toHaveTextContent("1 / 256 spans");
    expect(screen.getByTestId("client-perf-summary-table")).toBeInTheDocument();
    expect(screen.getByTestId("client-perf-counter-sse_reconnect")).toHaveTextContent("sse_reconnect: 2");

    fireEvent.click(screen.getByTestId("client-perf-clear"));

    expect(clearSpy).toHaveBeenCalledTimes(1);
    expect(getDesktopPerfSnapshot().spans).toHaveLength(0);
    expect(getDesktopPerfSnapshot().counters).toEqual({});
    expect(screen.getByTestId("client-perf-capacity")).toHaveTextContent("0 / 256 spans");
    expect(screen.getByTestId("client-perf-empty")).toHaveTextContent("No client spans recorded yet.");
    expect(screen.queryByTestId("client-perf-summary-table")).not.toBeInTheDocument();
    expect(screen.queryByTestId("client-perf-counters")).not.toBeInTheDocument();
  });
});
