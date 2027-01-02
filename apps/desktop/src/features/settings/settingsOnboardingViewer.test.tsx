import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { parseDeepLink } from "@/app/routes.ts";
import { builtInTheme, ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { FileViewerHost } from "@/features/fileViewer/FileViewerModal.tsx";
import { OnboardingFlow } from "@/features/onboarding/OnboardingFlow.tsx";
import { PREVIEW_SAMPLE_FILES } from "@/features/phase4PreviewData.ts";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { BROWSER_PAGE_ROUTE_ID } from "@/plugins/browser/index.ts";
import { CALENDAR_PAGE_ROUTE_ID } from "@/plugins/calendar/index.ts";
import { DIARY_PAGE_ROUTE_ID, DIARY_QUICK_NOTE_ROUTE_ID } from "@/plugins/diary/index.ts";
import { DESKTOP_STORE_TOKEN, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { LAB_PAGE_ROUTE_ID } from "@/plugins/lab/index.ts";
import { MEMORY_PAGE_ROUTE_ID } from "@/plugins/memory/index.ts";
import { ONBOARDING_PAGE_ROUTE_ID } from "@/plugins/onboarding/index.ts";
import { TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { SettingsAppearancePane, SettingsEmberPane } from "./SettingsEmberAndAppearancePanes.tsx";
import { SettingsConnectionsPane } from "./SettingsConnectionsAndChromePanes.tsx";
import { SettingsDevicesPane } from "./SettingsDevicesAndHutPanes.tsx";
import { SettingsPage } from "./SettingsPage.tsx";
import { resolveMachineRole } from "./hutRole.ts";

afterEach(() => {
  cleanup();
  resetDesktopKernelForTests();
});

const NOOP_HUT = {
  available: true,
  running: false,
  url: "http://127.0.0.1:18990",
  port: 18990,
  binaryPath: null,
  dataDir: "~/.local/share/opensecond/hut",
  logPath: "~/.local/state/opensecond/hut.log",
  keep: { whenClosed: false, atLogin: false },
  error: null,
};

function renderInApp(node: React.ReactNode, customize?: (store: ReturnType<typeof createWorkspaceStore>) => void) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  customize?.(store);
  const kernel = resetDesktopKernelForTests();
  kernel.registerService(DESKTOP_STORE_TOKEN, store);
  return {
    store,
    ...render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

describe("Settings, Onboarding, File Viewer & Deep Links", () => {
  it("switches SettingsPage across Ember, Appearance, Devices/Logs, and Shortcuts", async () => {
    const { store } = renderInApp(
      <SettingsPage
        isMac={false}
        onStartHut={() => Promise.resolve({ ...NOOP_HUT, running: true })}
        onStopHut={() => Promise.resolve(NOOP_HUT)}
        onMintLocalPairCode={() => Promise.resolve("PAIR-1122")}
        onSyncServerTheme={vi.fn()}
      />,
    );
    // Settings opens on Assistant & look; the W1 look overview (privacy wall, where it lives) folds under it.
    expect(screen.getByTestId("settings-crumb-section")).toHaveTextContent("Assistant & look");
    expect(screen.getByTestId("settings-look-overview")).toBeInTheDocument();
    expect(screen.getByTestId("privacy-wall")).toHaveTextContent("Local only");
    expect(screen.getByTestId("settings-where-it-lives")).toHaveTextContent("OpenSecond Cloud");
    fireEvent.click(screen.getByTestId("settings-nav-ember"));

    expect(screen.getByTestId("settings-pane-ember")).toBeInTheDocument();
    fireEvent.click(within(screen.getByTestId("settings-pane-ember")).getByText("Interrupt now"));
    expect(store.getState().busySendMode).toBe("interrupt");

    const ctxSwitch = screen.getByRole("switch", { name: "Context usage indicator" });
    expect(ctxSwitch).toHaveAttribute("aria-checked", "true");
    fireEvent.click(ctxSwitch);
    expect(store.getState().showContextIndicator).toBe(false);
    fireEvent.click(ctxSwitch);
    expect(store.getState().showContextIndicator).toBe(true);

    // Look shares the Assistant & look page.
    expect(screen.queryByTestId("settings-nav-appearance")).toBeNull();
    expect(screen.getByTestId("settings-pane-appearance")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("settings-nav-devices"));
    expect(screen.getByTestId("settings-pane-devices")).toBeInTheDocument();
    expect(screen.getByTestId("hut-logs-viewer")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Generate pairing code/i }));
    expect(await screen.findByTestId("pairing-code-value")).toHaveTextContent("PAIR-1122");
    expect(screen.getByTestId("qr-matrix-svg")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("settings-nav-advanced"));
    expect(screen.getByTestId("settings-pane-advanced")).toBeInTheDocument();
    expect(screen.getByText("Open Spotlight command palette")).toBeInTheDocument();
  });

  it("holds what left the sidebar: Devices, Connections, Teammates & approvals, Memory, and Activity & scheduled", async () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    await enableAgentsPluginForTest(store);
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SettingsPage
              isMac={false}
              onStartHut={() => Promise.resolve({ ...NOOP_HUT, running: true })}
              onStopHut={() => Promise.resolve(NOOP_HUT)}
              onMintLocalPairCode={() => Promise.resolve("PAIR-1122")}
              onSyncServerTheme={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    for (const pane of ["devices", "connections", "agents", "aboutYou", "activity"]) {
      expect(screen.getByTestId(`settings-nav-${pane}`)).toBeInTheDocument();
    }
    expect(screen.getByTestId("settings-nav-activity")).toHaveTextContent("Activity & scheduled");

    fireEvent.click(screen.getByTestId("settings-nav-activity"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "activity" });
    const activity = await screen.findByTestId("working-page");
    expect(screen.getByRole("tab", { name: /Scheduled/ })).toBeInTheDocument();
    // Embedded: the pane header names it, so the page drops its own title.
    expect(activity.querySelector("h1")).toBeNull();

    fireEvent.click(screen.getByTestId("settings-nav-agents"));
    fireEvent.click(await screen.findByTestId("settings-agents-approval-history"));
    expect(store.getState().route).toEqual({ kind: "approvals" });
  });

  it("opens the Weekly Report and Goals from Settings › Assistant & chat", () => {
    const { store } = renderInApp(
      <SettingsPage
        isMac={false}
        onStartHut={() => Promise.resolve({ ...NOOP_HUT, running: true })}
        onStopHut={() => Promise.resolve(NOOP_HUT)}
        onMintLocalPairCode={() => Promise.resolve("PAIR-1122")}
        onSyncServerTheme={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByTestId("settings-nav-ember"));
    expect(screen.getByTestId("settings-weekly-review")).toHaveTextContent("Weekly Review & Goals");
    fireEvent.click(screen.getByTestId("settings-open-weekly-report"));
    expect(store.getState().route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.weekly });
    fireEvent.click(screen.getByTestId("settings-open-goals"));
    expect(store.getState().route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.goals });

    // Searching Settings for the report finds the pane that holds it.
    fireEvent.change(screen.getByLabelText("Search settings"), { target: { value: "weekly report" } });
    expect(screen.getByTestId("settings-nav-ember")).toBeInTheDocument();
  });

  it("walks Flow B: Get started, Ollama on this computer, then Room 1 with the First Chat", async () => {
    const { store } = renderInApp(
      <OnboardingFlow
        onStartHut={() => Promise.resolve({ ...NOOP_HUT, running: true })}
        onMintLocalPairCode={() => Promise.resolve("PAIR-3344")}
        onSaveSession={() => Promise.resolve()}
        onSyncServerTheme={vi.fn()}
      />,
    );

    expect(screen.getByTestId("onboarding-step-welcome")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("onboarding-get-started"));
    fireEvent.click(await screen.findByTestId("onboarding-continue"));
    expect(await screen.findByTestId("onboarding-step-ai")).toBeInTheDocument();
    expect(screen.queryByTestId("onboarding-step-ready")).toBeNull();
    fireEvent.click(screen.getByTestId("onboarding-choice-ollama"));
    fireEvent.click(screen.getByRole("button", { name: /Save & start chatting/i }));
    // Minimal Core default (`agents` disabled): skips the optional Teammates step straight to Apps.
    expect(screen.queryByTestId("onboarding-step-teammates")).toBeNull();
    await screen.findByTestId("onboarding-step-apps");
    fireEvent.click(screen.getByTestId("onboarding-continue"));
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "room", roomId: 1 }));
    expect(window.localStorage.getItem("opensecond.firstChat")).toBe("1");
    window.localStorage.removeItem("opensecond.firstChat");
  });

  it("renders FileViewerHost for image/code/executable-warning files and toggles modal <-> split pane", () => {
    renderInApp(
      <FileViewerHost>
        <div>workspace-child</div>
      </FileViewerHost>,
      (st) => {
        st.getState().openFileViewer(PREVIEW_SAMPLE_FILES[0]!, "modal");
      },
    );

    expect(screen.getByTestId("file-viewer-panel")).toBeInTheDocument();
    expect(screen.getByTestId("viewer-image-stage")).toBeInTheDocument();

    // Switch preview tab to shell script and verify program safety notice appears
    fireEvent.click(screen.getByText("deploy-bundle.sh"));
    expect(screen.getByText("Program guard")).toBeInTheDocument();

    // Toggle modal -> split pane
    fireEvent.click(screen.getByLabelText("Dock to split pane"));
    expect(screen.getByTestId("file-viewer-panel")).toBeInTheDocument();
  });

  it("parses all Phase 4 opensecond:// deep links cleanly", () => {
    resetDesktopKernelForTests();
    expect(parseDeepLink("opensecond://projects")?.route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.projects });
    expect(parseDeepLink("opensecond://project/10")?.route).toEqual({
      kind: "extension",
      routeId: TASKS_ROUTE_IDS.projectDetail,
      params: { projectId: "10" },
    });
    expect(parseDeepLink("opensecond://goals")?.route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.goals });
    expect(parseDeepLink("opensecond://goal/2")?.route).toEqual({
      kind: "extension",
      routeId: TASKS_ROUTE_IDS.goalDetail,
      params: { goalId: "2" },
    });
    expect(parseDeepLink("opensecond://people")?.route).toEqual({ kind: "people" });
    expect(parseDeepLink("opensecond://person/alex")?.route).toEqual({ kind: "person", personId: "alex" });
    expect(parseDeepLink("opensecond://report")?.route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.weekly });
    expect(parseDeepLink("opensecond://weekly")?.route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.weekly });
    expect(parseDeepLink("opensecond://machines")?.route).toEqual({ kind: "machines" });
    expect(parseDeepLink("opensecond://huts")?.route).toEqual({ kind: "machines" });
    expect(parseDeepLink("opensecond://environment/env-local")?.route).toEqual({ kind: "environment", environmentId: "env-local" });
    expect(parseDeepLink("opensecond://jobs")?.route).toEqual({ kind: "jobs" });
    expect(parseDeepLink("opensecond://working")?.route).toEqual({ kind: "jobs" });
    expect(parseDeepLink("opensecond://job/job-1")?.route).toEqual({ kind: "job", jobId: "job-1" });
    expect(parseDeepLink("opensecond://scheduled")?.route).toEqual({ kind: "scheduled" });
    expect(parseDeepLink("opensecond://node/4")?.route).toEqual({ kind: "nodeDetails", roomId: 4 });
    expect(parseDeepLink("opensecond://settings/devices")?.route).toEqual({ kind: "settings", pane: "devices" });
    expect(parseDeepLink("opensecond://calendar")?.route).toEqual({ kind: "extension", routeId: CALENDAR_PAGE_ROUTE_ID });
    expect(parseDeepLink("opensecond://diary")?.route).toEqual({ kind: "extension", routeId: DIARY_PAGE_ROUTE_ID });
    expect(parseDeepLink("opensecond://note")?.route).toEqual({ kind: "extension", routeId: DIARY_QUICK_NOTE_ROUTE_ID });
    expect(parseDeepLink("opensecond://dark")?.route).toEqual({ kind: "room", roomId: 1 });
    expect(parseDeepLink("opensecond://browser")?.route).toEqual({ kind: "extension", routeId: BROWSER_PAGE_ROUTE_ID });
    expect(parseDeepLink("opensecond://lab")?.route).toEqual({ kind: "extension", routeId: LAB_PAGE_ROUTE_ID });
    expect(parseDeepLink("opensecond://memory")?.route).toEqual({ kind: "extension", routeId: MEMORY_PAGE_ROUTE_ID });
    expect(parseDeepLink("opensecond://onboarding")?.route).toEqual({ kind: "extension", routeId: ONBOARDING_PAGE_ROUTE_ID });
    expect(parseDeepLink("opensecond://setup")?.route).toEqual({ kind: "extension", routeId: ONBOARDING_PAGE_ROUTE_ID });
    expect(parseDeepLink("opensecond://connect")?.route).toEqual({ kind: "connect" });
    expect(parseDeepLink("opensecond://gallery")?.route).toEqual({ kind: "gallery" });
  });

  it("renders the Appearance pane, updates DOM tokens live, and posts partial ThemeChange payloads", async () => {
    const postBodies: unknown[] = [];
    const fetchImpl: typeof fetch = (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const pathname = new URL(url).pathname;
      if (pathname === "/api/state") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              room: 1,
              rooms: [{ id: 1, name: "OpenSecond", active: true, unread: 0, needs: 0, busy: false }],
              on: true,
              busy: false,
              chat: [],
              earlier: false,
              theme: { ...builtInTheme.choice, at: "2026-12-03T18:00:00Z" },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/theme") {
        if ((init?.method ?? "GET").toUpperCase() === "POST") {
          const rawBody = typeof init?.body === "string" ? init.body : "{}";
          const parsed = JSON.parse(rawBody) as Record<string, unknown>;
          postBodies.push(parsed);
          return Promise.resolve(
            new Response(
              JSON.stringify({
                ...builtInTheme,
                choice: { ...builtInTheme.choice, ...parsed, at: "2026-12-03T18:01:00Z" },
              }),
              { status: 200, headers: { "Content-Type": "application/json" } },
            ),
          );
        }
        return Promise.resolve(
          new Response(JSON.stringify(builtInTheme), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      }
      if (pathname === "/api/live/turn" || pathname === "/api/runner/status") {
        return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "Content-Type": "application/json" } }));
      }
      return Promise.resolve(new Response(JSON.stringify({ ok: true }), { status: 200, headers: { "Content-Type": "application/json" } }));
    };

    const onThemeSync = vi.fn();
    const store = createWorkspaceStore({ fetchImpl, onThemeSync });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SettingsAppearancePane onSyncServerTheme={onThemeSync} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    for (const id of ["light", "dark", "system"]) {
      expect(screen.getByTestId(`theme-option-${id}`)).toBeInTheDocument();
    }
    expect(screen.getByTestId("theme-option-system")).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(screen.getByTestId("theme-option-dark"));
    expect(document.documentElement.getAttribute("data-scheme")).toBe("dark");
    expect(document.documentElement.style.getPropertyValue("--eh-bg")).toBe("#121110");
    expect(screen.getByTestId("theme-option-dark")).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(screen.getByTestId("theme-option-light"));
    expect(document.documentElement.style.getPropertyValue("--eh-bg")).toBe("#FFFFFF");
    expect(document.documentElement.style.getPropertyValue("--eh-cta")).toBe("#1B1712");

    fireEvent.click(screen.getByRole("radio", { name: "Compact" }));
    expect(document.documentElement.getAttribute("data-density")).toBe("compact");
    expect(document.documentElement.style.getPropertyValue("--eh-font-size-base")).toBe("13px");

    fireEvent.click(screen.getByRole("radio", { name: "Sharp" }));
    expect(document.documentElement.getAttribute("data-radius")).toBe("sharp");
    expect(document.documentElement.style.getPropertyValue("--eh-radius-md")).toBe("6px");

    fireEvent.click(screen.getByRole("radio", { name: "High" }));
    expect(document.documentElement.getAttribute("data-contrast")).toBe("high");

    fireEvent.click(screen.getByRole("radio", { name: "Bubbles" }));
    expect(document.documentElement.getAttribute("data-chat-style")).toBe("bubbles");

    await waitFor(() => expect(postBodies.length).toBeGreaterThanOrEqual(6));
    expect(postBodies).toEqual(
      expect.arrayContaining([
        { appearance: "dark" },
        { density: "compact" },
        { radius: "sharp" },
        { contrast: "high" },
        { chatStyle: "bubbles" },
      ]),
    );
    store.getState().dispose();
  });

  it("refetches /api/theme when polled state reports a newer theme.at timestamp", async () => {
    let themeFetches = 0;
    let stateCall = 0;
    const updatedPage = {
      ...builtInTheme,
      choice: { ...builtInTheme.choice, density: "spacious", chatStyle: "bubbles", at: "2026-12-03T19:00:00Z" },
    };

    const fetchImpl: typeof fetch = (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const pathname = new URL(url).pathname;
      if (pathname === "/api/state") {
        stateCall += 1;
        const themeAt = stateCall === 1 ? "2026-12-03T18:00:00Z" : "2026-12-03T19:00:00Z";
        return Promise.resolve(
          new Response(
            JSON.stringify({
              room: 1,
              rooms: [{ id: 1, name: "OpenSecond", active: true, unread: 0, needs: 0, busy: false }],
              on: true,
              busy: false,
              chat: [],
              earlier: false,
              theme: { ...builtInTheme.choice, at: themeAt },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/theme") {
        themeFetches += 1;
        const body = themeFetches === 1 ? { ...builtInTheme, choice: { ...builtInTheme.choice, at: "2026-12-03T18:00:00Z" } } : updatedPage;
        return Promise.resolve(new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } }));
      }
      return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "Content-Type": "application/json" } }));
    };

    const onThemeSync = vi.fn();
    const store = createWorkspaceStore({ fetchImpl, onThemeSync });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    expect(themeFetches).toBe(1);

    await store.getState().refreshRoomState(1);
    await waitFor(() => expect(themeFetches).toBe(2));
    expect(onThemeSync).toHaveBeenLastCalledWith(updatedPage);
    store.getState().dispose();
  });

  it("removes Central Hut wizard jargon and keeps pairing by code as the second way into an existing server", () => {
    renderInApp(
      <OnboardingFlow
        onStartHut={() => Promise.resolve({ ...NOOP_HUT, running: true })}
        onMintLocalPairCode={() => Promise.resolve("PAIR-3344")}
        onSaveSession={() => Promise.resolve()}
        onSyncServerTheme={vi.fn()}
      />,
    );

    expect(screen.queryByText(/Central Hut/i)).toBeNull();
    fireEvent.click(screen.getByTestId("onboarding-connect-link"));
    expect(screen.getByTestId("onboarding-step-connect")).toHaveTextContent("Settings › Devices");
    expect(screen.getByLabelText("Server address")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("onboarding-back"));
    expect(screen.getByTestId("onboarding-step-welcome")).toBeInTheDocument();
  });

  it("resolves Home and remote device roles, hides single-device clutter but keeps Switch Device, and opens pairing in SettingsDevicesPane", async () => {
    expect(
      resolveMachineRole({
        connectionMode: "live",
        activeUrl: "http://127.0.0.1:18990",
        primaryUrl: "http://127.0.0.1:18990",
        hutStatus: { ...NOOP_HUT, running: true },
        runners: [],
      }).badge,
    ).toBe("Home");

    expect(
      resolveMachineRole({
        connectionMode: "live",
        activeUrl: "http://127.0.0.1:18990",
        primaryUrl: "http://127.0.0.1:18990",
        hutStatus: { ...NOOP_HUT, running: true },
        runners: [{ name: "runner", place: "This computer", source: "local", url: "", platform: "linux", connected: true }],
      }).badge,
    ).toBe("Home");

    expect(
      resolveMachineRole({
        connectionMode: "live",
        activeUrl: "https://hut.example.com",
        primaryUrl: "https://hut.example.com",
        hutStatus: NOOP_HUT,
        runners: [],
      }).badge,
    ).toBe("Connected to hut.example.com");

    const fetchImpl: typeof fetch = (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const pathname = new URL(url).pathname;
      if (pathname === "/api/state") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              room: 1,
              rooms: [{ id: 1, name: "OpenSecond", active: true, unread: 0, needs: 0, busy: false }],
              on: true,
              busy: false,
              chat: [],
              earlier: false,
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/theme") {
        return Promise.resolve(
          new Response(JSON.stringify(builtInTheme), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      }
      if (pathname === "/api/runners") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              runners: [{ name: "runner", place: "This computer", platform: "linux", version: "0.1.0", connected: true }],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/machines") {
        return Promise.resolve(
          new Response(JSON.stringify({ at: new Date().toISOString(), thresholds: {}, machines: [] }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
        );
      }
      if (pathname === "/api/runners/codes") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              code: "PAIR-7788",
              expiresAt: new Date(Date.now() + 600_000).toISOString(),
              server: "http://127.0.0.1:18990",
              reachable: true,
              install: {
                command: "opensecond-runner pair --server http://127.0.0.1:18990 --code PAIR-7788",
                shell: "curl -fsSL https://opensecond.ai/install.sh | sh && opensecond-runner pair --code PAIR-7788",
                powershell: "irm https://opensecond.ai/install.ps1 | iex; opensecond-runner pair --code PAIR-7788",
              },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "Content-Type": "application/json" } }));
    };

    const store = createWorkspaceStore({ fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SettingsDevicesPane
              onStartHut={() => Promise.resolve({ ...NOOP_HUT, running: true })}
              onStopHut={() => Promise.resolve(NOOP_HUT)}
              onMintLocalPairCode={() => Promise.resolve("PAIR-1122")}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId("machine-role-card")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByTestId("machine-role-badge")).toHaveTextContent("Home");
    });
    expect(screen.getByTestId("pair-runner-guidance")).toHaveTextContent("Add another computer");
    expect(screen.queryByText(/Failover/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("settings-pair-runner-btn"));
    expect(await screen.findByText("PAIR-7788")).toBeInTheDocument();

    // With only this computer, Switch Device still shows: the way to another Home without a shortcut.
    fireEvent.click(screen.getByTestId("settings-switch-hut"));
    expect(store.getState().route).toEqual({ kind: "connect" });
    store.getState().dispose();
  });

  it("toggles Show all sidebar sections in SettingsEmberPane and persists to localStorage", () => {
    const { store } = renderInApp(<SettingsEmberPane />);
    const toggle = screen.getByRole("switch", { name: "Show all sidebar sections" });
    expect(toggle).toHaveAttribute("aria-checked", "false");
    fireEvent.click(toggle);
    expect(store.getState().showAllSidebarSections).toBe(true);
    expect(localStorage.getItem("opensecond:sidebar-show-all")).toBe("true");
    localStorage.clear();
  });

  it("renders Connections Hub live statuses, tool unlock descriptions, and interactive inline connect flows", async () => {
    const talkPrompts: string[] = [];
    let waEnabled = true;

    const fetchImpl: typeof fetch = (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const pathname = new URL(url).pathname;
      const method = (init?.method ?? "GET").toUpperCase();

      if (pathname === "/api/state") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              room: 1,
              rooms: [{ id: 1, name: "OpenSecond", active: true, unread: 0, needs: 0, busy: false }],
              on: true,
              busy: false,
              chat: [],
              earlier: false,
              chrome: [],
              chromePairing: [],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/theme") {
        return Promise.resolve(
          new Response(JSON.stringify(builtInTheme), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      }
      if (pathname === "/api/setup") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              items: [
                {
                  id: "gmail",
                  state: "missing",
                  detail: "The server's Google OAuth client isn't saved (secrets gmail-client-id and gmail-client-secret).",
                },
                { id: "slack", state: "missing", detail: "No Slack token is saved." },
                { id: "whatsapp", state: "missing", detail: "The assistant's number isn't linked (unlinked)." },
                { id: "chrome", state: "ready", detail: "1 profile paired, 1 online." },
                { id: "mac", state: "off", detail: "No Mac helper is set up (OPENSECOND_MAC_HELPER_URL)." },
              ],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/environments") {
        return Promise.resolve(
          new Response(JSON.stringify({ at: new Date().toISOString(), summary: { ok: 0, warn: 0, down: 0 }, groups: [] }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
        );
      }
      if (pathname === "/api/switches") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              at: new Date().toISOString(),
              account: null,
              live: true,
              mcp: [
                {
                  name: "opensecond",
                  state: "connected",
                  error: null,
                  source: "builtin",
                  kind: "http",
                  on: true,
                  fixed: true,
                  note: "Built-in tools",
                },
              ],
              skills: [],
              note: null,
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/runners") {
        return Promise.resolve(
          new Response(JSON.stringify({ runners: [] }), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      }
      if (pathname === "/api/runners/codes" && method === "POST") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              code: "PAIR-5511",
              expiresAt: new Date(Date.now() + 600_000).toISOString(),
              server: "http://127.0.0.1:18990",
              reachable: true,
              install: {
                command: "opensecond-runner pair --server http://127.0.0.1:18990 --code PAIR-5511",
                shell: "curl -fsSL https://opensecond.ai/install.sh | sh && opensecond-runner pair --code PAIR-5511",
                powershell: "irm https://opensecond.ai/install.ps1 | iex; opensecond-runner pair --code PAIR-5511",
              },
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/mac") {
        return Promise.resolve(
          new Response(JSON.stringify({ online: false }), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      }
      if (pathname === "/api/whatsapp" && method === "GET") {
        return Promise.resolve(
          new Response(
            JSON.stringify({ on: waEnabled, state: "unlinked", number: null, error: null, linking: false, chats: [], sent: [] }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/whatsapp" && method === "POST") {
        const body = JSON.parse(typeof init?.body === "string" ? init.body : "{}") as { kind?: string };
        if (body.kind === "off") {
          waEnabled = false;
          return Promise.resolve(
            new Response(JSON.stringify({ ok: true, text: "WhatsApp replies paused." }), {
              status: 200,
              headers: { "Content-Type": "application/json" },
            }),
          );
        }
        if (body.kind === "qr") {
          return Promise.resolve(
            new Response(JSON.stringify({ qr: "http://127.0.0.1:18990/wa/tok123", text: "Scan this QR page to link WhatsApp." }), {
              status: 200,
              headers: { "Content-Type": "application/json" },
            }),
          );
        }
      }
      if (pathname === "/api/chrome" && method === "POST") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              ok: true,
              pairing: {
                code: "CHRM-9001",
                link: "http://127.0.0.1:18990/chrome/pair#CHRM-9001",
                label: "Work Chrome",
                name: "work-chrome",
                device: null,
                until: new Date(Date.now() + 600_000).toISOString(),
                paired: false,
              },
              chromePairing: [
                {
                  code: "CHRM-9001",
                  link: "http://127.0.0.1:18990/chrome/pair#CHRM-9001",
                  label: "Work Chrome",
                  name: "work-chrome",
                  device: null,
                  until: new Date(Date.now() + 600_000).toISOString(),
                  paired: false,
                },
              ],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/talk" && method === "POST") {
        const body = JSON.parse(typeof init?.body === "string" ? init.body : "{}") as { text?: string };
        if (body.text) talkPrompts.push(body.text);
        return Promise.resolve(
          new Response(JSON.stringify({ ok: true, started: true }), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      }
      return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "Content-Type": "application/json" } }));
    };

    const store = createWorkspaceStore({ fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SettingsConnectionsPane />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("connection-status-chrome")).toHaveTextContent("Connected");
    });
    expect(screen.getByTestId("connection-status-gmail")).toHaveTextContent("Needs setup");
    expect(screen.getByTestId("connection-status-slack")).toHaveTextContent("Needs setup");
    expect(screen.getByTestId("connection-status-whatsapp")).toHaveTextContent("Needs setup");
    expect(screen.getByTestId("connection-status-mac")).toHaveTextContent("Not configured");
    expect(screen.getByTestId("connection-status-runners")).toHaveTextContent("Not configured");
    expect(screen.getByTestId("connection-status-mcp")).toHaveTextContent("Connected");
    expect(screen.getByTestId("connection-row-gmail")).toHaveTextContent("read-only");
    expect(screen.getByTestId("connection-row-slack")).toHaveTextContent("explicit OK");

    // Gmail inline flow (shows OAuth client credentials step + sends gmail_connect prompt)
    fireEvent.click(screen.getByTestId("connection-action-gmail"));
    expect(screen.getByTestId("gmail-oauth-client-step")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Start Google OAuth sign-in/i }));
    await waitFor(() => {
      expect(screen.getByTestId("gmail-prompt-sent")).toBeInTheDocument();
    });
    expect(talkPrompts.some((p) => p.includes("gmail_connect"))).toBe(true);

    // Slack inline flow (computes slack-<ws>-user & slack-<ws>-app and sends secret_link prompt)
    fireEvent.click(screen.getByTestId("connection-action-slack"));
    fireEvent.change(screen.getByLabelText("Workspace slug"), { target: { value: "Acme HQ" } });
    expect(screen.getByTestId("connection-panel-slack")).toHaveTextContent("slack-acme-hq-user, slack-acme-hq-app");
    fireEvent.click(screen.getByRole("button", { name: /Open one-time token form in chat/i }));
    await waitFor(() => {
      expect(screen.getByTestId("slack-prompt-sent")).toBeInTheDocument();
    });
    expect(talkPrompts.some((p) => p.includes("slack-acme-hq-user") && p.includes("slack-acme-hq-app"))).toBe(true);

    // WhatsApp 1-click QR setup modal & kill switch
    fireEvent.click(screen.getByTestId("connection-action-whatsapp"));
    expect(await screen.findByTestId("whatsapp-setup-modal")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByTestId("whatsapp-link-result")).toHaveTextContent("Scan this QR page to link WhatsApp.");
    });
    const waSwitch = screen.getByRole("switch", { name: "Allow WhatsApp replies" });
    fireEvent.click(waSwitch);
    await waitFor(() => expect(waEnabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Close" }));

    // Chrome quick pairing link
    fireEvent.click(screen.getByTestId("connection-action-chrome"));
    fireEvent.change(screen.getByLabelText("Browser profile label"), { target: { value: "Work Chrome" } });
    fireEvent.click(screen.getByRole("button", { name: /Generate pairing link/i }));
    await waitFor(() => {
      expect(screen.getByTestId("chrome-hub-pairings")).toHaveTextContent("CHRM-9001");
    });

    // Runner install command generation
    fireEvent.click(screen.getByTestId("connection-action-runners"));
    fireEvent.click(screen.getByRole("button", { name: /Generate Runner install command/i }));
    await waitFor(() => {
      expect(screen.getByTestId("runner-install-snippets")).toHaveTextContent("PAIR-5511");
    });

    store.getState().dispose();
  });

  it("renders Connections hub, Connection Diagnostics button, and Connections nav label without legacy accounts card", () => {
    const { store } = renderInApp(
      <SettingsPage
        initialPane="connections"
        isMac={false}
        onStartHut={() => Promise.resolve({ ...NOOP_HUT, running: true })}
        onStopHut={() => Promise.resolve(NOOP_HUT)}
        onMintLocalPairCode={() => Promise.resolve("PAIR-1122")}
        onSyncServerTheme={vi.fn()}
      />,
    );

    expect(screen.getByTestId("settings-nav-connections")).toHaveTextContent("Apps & connections");
    expect(screen.getByTestId("settings-pane-connections")).toBeInTheDocument();
    expect(screen.queryByTestId("connections-accounts-card")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("connections-diagnostics-btn"));
    expect(store.getState().route).toEqual({ kind: "environment" });
  });
});
