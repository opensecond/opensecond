import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { renderPhase4Route } from "@/features/phase4Routes.tsx";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { DESKTOP_STORE_TOKEN, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import type { SettingsPane } from "@/app/routes.ts";
import { SettingsPage } from "../SettingsPage.tsx";

const NOOP_HUT = {
  available: true,
  running: false,
  url: "http://127.0.0.1:18990",
  port: 18990,
  binaryPath: null,
  dataDir: "~/.local/share/opensecond/server",
  logPath: "~/.local/state/opensecond/server.log",
  keep: { whenClosed: false, atLogin: false },
  error: null,
};

function renderSettings(opts: { demo?: boolean; pane?: SettingsPane } = {}) {
  window.history.replaceState({}, "", opts.demo ? "/?demo=1" : "/");
  const store = createWorkspaceStore({ demoMode: "preview" });
  getDesktopKernel()?.registerService(DESKTOP_STORE_TOKEN, store);
  return {
    store,
    ...render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SettingsPage
              initialPane={opts.pane}
              isMac={false}
              onStartHut={() => Promise.resolve({ ...NOOP_HUT, running: true })}
              onStopHut={() => Promise.resolve(NOOP_HUT)}
              onMintLocalPairCode={() => Promise.resolve("PAIR-5566")}
              onSyncServerTheme={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

beforeEach(async () => {
  await enableAgentsPluginForTest();
});

afterEach(() => {
  cleanup();
  resetDesktopKernelForTests();
  window.history.replaceState({}, "", "/");
});

describe("Settings frame (W6)", () => {
  it("groups the sections under General, Runtime, System and More, with search", () => {
    renderSettings();
    const rail = screen.getByTestId("settings-rail");
    const order = [...rail.querySelectorAll("[data-testid^='settings-nav-']")].map((b) => b.getAttribute("data-testid"));
    expect(order).toEqual([
      "settings-nav-ember",
      "settings-nav-agents",
      "settings-nav-privacy",
      "settings-nav-account",
      "settings-nav-email",
      "settings-nav-chrome",
      "settings-nav-devices",
      "settings-nav-extensions",
      "settings-nav-activity",
      "settings-nav-where",
      "settings-nav-aboutYou",
      "settings-nav-updates",
      "settings-nav-connections",
      "settings-nav-credentials",
      "settings-nav-sharing",
      "settings-nav-advanced",
    ]);
    for (const g of ["General", "Runtime", "System", "More"]) expect(within(rail).getByText(g)).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText("Search settings"), { target: { value: "pairing" } });
    expect(screen.getByTestId("settings-nav-devices")).toBeInTheDocument();
    expect(screen.queryByTestId("settings-nav-updates")).toBeNull();
    expect(within(rail).queryByText("System")).toBeNull();
  });

  it("names the open section in the trail and lights both halves of a shared page", () => {
    const { store } = renderSettings({ pane: "chrome" });
    expect(screen.getByTestId("settings-crumb-section")).toHaveTextContent("Models & Chrome profiles");
    expect(screen.getByTestId("settings-nav-account")).toHaveAttribute("aria-current", "page");
    expect(screen.getByTestId("settings-nav-chrome")).toHaveAttribute("aria-current", "page");

    fireEvent.click(screen.getByTestId("settings-nav-agents"));
    expect(screen.getByTestId("settings-crumb-section")).toHaveTextContent("Teammates, privacy & notifications");
    expect(store.getState().route).toEqual({ kind: "settings", pane: "agents" });

    fireEvent.click(screen.getByTestId("settings-crumb-root"));
    expect(screen.getByTestId("settings-crumb-section")).toHaveTextContent("Assistant & look");
    expect(store.getState().route).toEqual({ kind: "settings", pane: "ember" });
  });

  it("keeps the sections visible while viewing Where it lives", () => {
    renderSettings({ pane: "where" });
    expect(screen.getByTestId("where-it-lives-pane")).toBeInTheDocument();
    expect(screen.getByTestId("settings-nav-where")).toHaveAttribute("aria-current", "page");
    expect(screen.getByTestId("settings-nav-email")).toBeVisible();
    expect(screen.getByTestId("settings-crumb-section")).toHaveTextContent("Where it lives");
  });

  it("shows the approved frames' own content in the ?demo=1 preview", () => {
    renderSettings({ demo: true, pane: "activity" });
    expect(screen.getByText("Comparing 3 hotels in Seattle")).toBeInTheDocument();
    expect(screen.queryByTestId("w6-more-activity")).toBeNull();

    fireEvent.click(screen.getByTestId("settings-nav-devices"));
    expect(screen.getByTestId("w6-pairing-code")).toHaveTextContent("OS-4821");
    expect(screen.getByText("Office iMac")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("settings-nav-account"));
    expect(screen.getByText("Main model")).toBeInTheDocument();
    expect(screen.getByText("alex@northstar.example.com · Profile 2")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("settings-nav-privacy"));
    expect(within(screen.getByTestId("w6-decisions")).getByText("Sending email")).toBeInTheDocument();
    expect(screen.queryByTestId("w6-more-privacy")).toBeNull();
  });

  it("maps the workspace's own data live and keeps the full panes folded under each page", async () => {
    renderSettings({ pane: "activity" });
    expect(screen.queryByText("Comparing 3 hotels in Seattle")).toBeNull();
    expect(screen.getByTestId("w6-running")).toBeInTheDocument();
    expect(await screen.findByTestId("working-page")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("settings-nav-devices"));
    expect(screen.queryByText("Office iMac")).toBeNull();
    expect(screen.getByTestId("settings-pane-devices")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("w6-show-pairing-code"));
    expect(await screen.findByTestId("w6-pairing-code")).toHaveTextContent("PAIR-5566");

    fireEvent.click(screen.getByTestId("settings-nav-privacy"));
    expect(screen.queryByTestId("w6-decisions")).toBeNull();
    expect(screen.getByTestId("settings-pane-privacy")).toBeInTheDocument();
    expect(screen.getByTestId("settings-pane-agents")).toBeInTheDocument();
  });

  it("opens the Devices, Activity and Scheduled routes inside Settings", async () => {
    window.history.replaceState({}, "", "/");
    const ctx = {
      isMac: false,
      onStartHut: () => Promise.reject(new Error("unused")),
      onStopHut: () => Promise.reject(new Error("unused")),
      onMintLocalPairCode: () => Promise.reject(new Error("unused")),
      onOpenExternal: vi.fn(),
      onSyncServerTheme: vi.fn(),
    };
    const store = createWorkspaceStore({ demoMode: "preview" });
    const view = render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{renderPhase4Route({ kind: "machines" }, ctx)}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(await screen.findByTestId("settings-crumb-section")).toHaveTextContent("Devices & servers");
    view.unmount();

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{renderPhase4Route({ kind: "scheduled" }, ctx)}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(await screen.findByTestId("settings-crumb-section")).toHaveTextContent("Activity & scheduled");
    expect(screen.getByTestId("w6-activity-pill-scheduled")).toHaveAttribute("aria-checked", "true");
  });
});
