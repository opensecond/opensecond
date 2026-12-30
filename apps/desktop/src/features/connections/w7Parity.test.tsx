import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

type WorkspaceStore = ReturnType<typeof createWorkspaceStore>;
import { AppAccountsPage } from "./AppAccountsPage.tsx";
import { AppConnectFlow } from "./AppConnectFlow.tsx";
import { ConnectionsPage } from "./ConnectionsPage.tsx";
import { SpacePage } from "@/features/spaces/SpacePage.tsx";

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
});

function mount(store: WorkspaceStore, page: ReactNode) {
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{page}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

function demoStore() {
  window.history.replaceState(null, "", "/?demo=1");
  const store = createWorkspaceStore({ demoMode: "preview" });
  store.setState({ connectionMode: "preview" });
  return store;
}

describe("W7.1 · Apps › Browse with the Add an MCP server drawer (demo)", () => {
  beforeEach(() => window.history.replaceState(null, "", "/?demo=1"));

  it("lists 312 apps by category, the AI cards and the A to Z list, and adds a server in the side drawer", () => {
    const store = demoStore();
    const navigate = vi.spyOn(store.getState(), "navigate");
    mount(store, <ConnectionsPage />);
    fireEvent.click(screen.getByTestId("connections-tab-browse"));

    expect(screen.getByTestId("connections-page").getAttribute("data-look")).toBe("w7.1");
    expect(screen.getByTestId("connections-header")).toHaveTextContent("Browse");
    expect(screen.getByTestId("connections-tab-browse")).toHaveTextContent("Browse 312");
    expect(screen.getByTestId("connections-tab-yours")).toHaveTextContent("Yours 9");
    expect(screen.getByTestId("connections-cat-code")).toHaveTextContent("35");
    expect(screen.getByTestId("connection-tile-claude")).toHaveTextContent("Connected");
    expect(screen.getByTestId("connection-tile-ollama")).toHaveTextContent("Local");
    expect(screen.getByTestId("connection-tile-gemini")).toHaveTextContent("Connect");
    expect(screen.getByTestId("connection-row-gmail")).toHaveTextContent("2 accounts");
    expect(screen.getByTestId("connection-row-spotify")).toHaveTextContent("Paused");
    expect(screen.getByText("A to Z · 312")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("connection-row-airbnb"));
    expect(navigate).toHaveBeenCalledWith({ kind: "appConnect", app: "airbnb" });

    fireEvent.click(screen.getByTestId("connections-add-mcp"));
    const drawer = screen.getByTestId("add-mcp-dialog");
    expect(drawer.tagName).toBe("ASIDE");
    fireEvent.change(within(drawer).getByTestId("add-mcp-address"), { target: { value: "https://mcp.linear.app/sse" } });
    expect(within(drawer).getByText("Found Linear")).toBeInTheDocument();
    expect(drawer).toHaveTextContent("14 tools");
    expect(within(drawer).getByTestId("add-mcp-signin-oauth")).toHaveTextContent("Linear sign-in");
    expect(within(drawer).getByRole("combobox", { name: /Delete issues/ })).toHaveValue("never");
    expect(within(drawer).getByRole("button", { name: "Sign in and add" })).toBeEnabled();
    fireEvent.click(within(drawer).getByRole("button", { name: "Close" }));
    expect(screen.queryByTestId("add-mcp-dialog")).toBeNull();

    fireEvent.click(screen.getByTestId("connections-tab-yours"));
    expect(screen.getByTestId("connections-page").getAttribute("data-look")).toBe("w1");
  });
});

describe("W7.2 · Apps › an app: what it may do, and signing in", () => {
  it("shows the expired sign-in, the abilities with their choices, and finishes after the app's own page says yes (demo)", () => {
    const store = demoStore();
    const navigate = vi.spyOn(store.getState(), "navigate");
    mount(store, <AppConnectFlow app="home-assistant" />);

    expect(screen.getByTestId("app-connect-expired")).toHaveTextContent("Google Calendar's sign-in expired at 6:40 AM");
    expect(screen.getByTestId("app-connect-header")).toHaveTextContent("Home Assistant");
    expect(screen.getByRole("heading", { name: "Connect Home Assistant" })).toBeInTheDocument();
    expect(screen.getByTestId("app-connect-steps")).toHaveTextContent("Step 2 of 3 · Sign in");
    expect(screen.getByRole("combobox", { name: /Lock or unlock the front door/ })).toHaveValue("ask");
    expect(screen.getByRole("combobox", { name: /Change automations/ })).toHaveValue("never");
    expect(screen.getByTestId("app-connect-signin")).toHaveTextContent("homeassistant.local:8123/auth/authorize");

    expect(screen.getByTestId("app-connect-finish")).toBeDisabled();
    fireEvent.click(screen.getByTestId("app-connect-authorize"));
    expect(screen.getByTestId("app-connect-steps")).toHaveTextContent("Step 3 of 3 · Connected");
    fireEvent.click(screen.getByTestId("app-connect-finish"));
    expect(navigate).toHaveBeenCalledWith({ kind: "connections" });

    fireEvent.click(screen.getByTestId("app-connect-remind"));
    expect(screen.queryByTestId("app-connect-expired")).toBeNull();
  });

  it("reads the catalog's action groups and reconnects a lapsed sign-in on a live server", async () => {
    const calls: string[] = [];
    const jsonRes = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });
    const fetchImpl = vi.fn<typeof fetch>((input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      const method = init?.method ?? "GET";
      calls.push(`${method} ${url.pathname}`);
      if (url.pathname === "/api/state") {
        return Promise.resolve(
          jsonRes({
            room: 1,
            rooms: [{ id: 1, name: "Main", active: true, unread: 0, needs: 0, busy: false }],
            on: true,
            busy: false,
            chat: [],
            earlier: false,
          }),
        );
      }
      if (url.pathname === "/api/connections/events") return Promise.resolve(new Response(null, { status: 404 }));
      if (url.pathname === "/api/connections/catalog") {
        return Promise.resolve(
          jsonRes({
            space: 1,
            categories: [{ id: "devices", label: "Home & devices", count: 1 }],
            entries: [
              {
                id: "homeassistant",
                title: "Home Assistant",
                description: "Lights and heating",
                kind: "mcp",
                category: "devices",
                source: "library",
                url: "https://ha.example.com/mcp",
                authModes: ["oauth"],
                capabilities: [],
                actionGroups: [
                  { id: "read", label: "See devices", defaultPolicy: "allow" },
                  { id: "locks", label: "Unlock doors", defaultPolicy: "ask", fixedCore: true },
                ],
                tags: [],
                starterPrompts: [],
                connected: false,
                connectionIds: [],
              },
            ],
          }),
        );
      }
      if (url.pathname === "/api/connections" && method === "GET") {
        return Promise.resolve(
          jsonRes({
            kpis: { connected: 1, needsYou: 1, actionsThisWeek: 0, sentWithoutOk: 0, sentUnderStandingOk: 0 },
            connections: [
              {
                id: "calendar:home",
                kind: "app",
                connector: "google-calendar",
                label: "Google Calendar",
                spaces: [1],
                state: "needs_you",
                auth: "expired",
                groups: [],
                actionsThisWeek: 0,
                impact: {
                  tasks: [{ id: 4, key: "x", title: "Book the plumber for Thursday", status: "waiting" }],
                  steps: [],
                  routines: [{ id: "brief", label: "your morning brief", capability: "read", line: "" }],
                },
              },
            ],
          }),
        );
      }
      if (url.pathname === "/api/spaces") {
        return Promise.resolve(
          jsonRes({ spaces: [{ id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" }] }),
        );
      }
      if (url.pathname === "/api/connections/calendar%3Ahome/reauth" || url.pathname === "/api/connections/calendar:home/reauth") {
        return Promise.resolve(
          jsonRes({
            flowId: "f1",
            connectionId: "calendar:home",
            authorizeUrl: "https://accounts.example.com/o/auth",
            state: "pending",
            startedAt: "2026-12-21T10:00:00Z",
            expiresAt: "2026-12-21T10:10:00Z",
          }),
        );
      }
      return Promise.resolve(jsonRes({}));
    });
    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    mount(store, <AppConnectFlow app="homeassistant" />);

    const banner = await screen.findByTestId("app-connect-expired");
    expect(banner).toHaveTextContent("Google Calendar's sign-in expired");
    expect(banner).toHaveTextContent("your morning brief and “Book the plumber for Thursday”");
    expect(await screen.findByRole("combobox", { name: /See devices/ })).toHaveValue("allow");
    const lock = screen.getByRole("combobox", { name: /Unlock doors/ });
    expect(within(lock).queryByRole("option", { name: "Allow" })).toBeNull();
    expect(screen.getByText("Apps · Home & devices")).toBeInTheDocument();
    expect(screen.getByTestId("app-connect-signin")).toHaveTextContent("ha.example.com/auth/authorize");

    const open = vi.spyOn(window, "open").mockReturnValue(null);
    fireEvent.click(screen.getByTestId("app-connect-reconnect"));
    await waitFor(() => expect(calls.some((c) => c.startsWith("POST /api/connections/calendar") && c.endsWith("/reauth"))).toBe(true));
    await waitFor(() => expect(open).toHaveBeenCalledWith("https://accounts.example.com/o/auth", expect.anything(), expect.anything()));
    open.mockRestore();
  });
});

describe("W7.3 · Apps › Accounts (demo)", () => {
  it("shows Gmail's accounts with the default first, which account it uses, and each Claude plan's usage", () => {
    const store = demoStore();
    mount(store, <AppAccountsPage />);
    expect(screen.getByTestId("app-accounts-mail-personal")).toHaveTextContent("Default");
    expect(screen.getByTestId("app-accounts-mail-personal")).toHaveTextContent("31 actions this week");
    expect(screen.getByTestId("app-accounts-mail-northstar")).toHaveTextContent("alex@northstar.example.com · reads only");
    expect(screen.getByTestId("app-accounts-reply")).toHaveValue("same");
    expect(screen.getByTestId("app-accounts-unsure")).toHaveValue("ask");

    fireEvent.click(screen.getByTestId("app-accounts-mail-northstar"));
    expect(screen.getByTestId("app-accounts-mail-northstar")).toHaveAttribute("aria-pressed", "true");

    const personal = screen.getByTestId("app-accounts-plan-personal");
    expect(within(personal).getByRole("progressbar", { name: "Last 5 hours" })).toHaveAttribute("aria-valuenow", "82");
    expect(personal).toHaveTextContent("resets at 3:40 PM");
    expect(screen.getByTestId("app-accounts-ask")).toHaveTextContent("Start the Seattle hotel search then?");
  });
});

describe("W7.4 · Apps › Spaces › a space (demo)", () => {
  it("shows Calico's accounts, what belongs to it and the privacy wall with Guard, and switches spaces", () => {
    const store = demoStore();
    const navigate = vi.spyOn(store.getState(), "navigate");
    mount(store, <SpacePage spaceId={2} />);
    expect(screen.getByTestId("space-name")).toHaveValue("Calico");
    expect(screen.getByTestId("space-accounts")).toHaveTextContent("alex@calico.example.com");
    expect(screen.getByTestId("space-belongs")).toHaveTextContent("#design");
    const wall = screen.getByTestId("space-privacy-wall");
    expect(within(wall).getByTestId("space-wall-local")).toHaveTextContent("Personal WhatsApp");
    expect(wall).toHaveTextContent("Can reach Calico, if you allow it");
    expect(wall).toHaveTextContent("Personal and Northstar never see Calico");
    expect(within(wall).getByRole("img", { name: /Guard/ })).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("space-tab-3"));
    expect(navigate).toHaveBeenCalledWith({ kind: "space", spaceId: 3 });
  });
});
