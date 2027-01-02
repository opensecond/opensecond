import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PluginDescriptor } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { SettingsExtensionsPane } from "./SettingsExtensionsPane.tsx";

afterEach(() => {
  cleanup();
});

function makePlugin(overrides: Partial<PluginDescriptor> & Pick<PluginDescriptor, "id" | "name">): PluginDescriptor {
  const enabled = overrides.enabled ?? false;
  return {
    version: "0.1.0",
    description: `${overrides.name} extension description`,
    source: "builtin",
    enabled,
    defaultEnabled: overrides.defaultEnabled ?? false,
    capabilities: [],
    hooks: [],
    migrations: [],
    uiSlots: [],
    routePrefix: enabled ? `/api/plugins/${overrides.id}` : null,
    settingsSchema: null,
    health: {
      status: enabled ? "healthy" : "disabled",
      consecutiveFailures: 0,
      totalFailures: 0,
    },
    ...overrides,
  };
}

describe("SettingsExtensionsPane", () => {
  it("lists built-in extensions by category, filters by search/category, and toggles live via PATCH /api/plugins/builtin/{id}", async () => {
    let plugins: PluginDescriptor[] = [
      makePlugin({ id: "memory", name: "Memory", enabled: true, defaultEnabled: true }),
      makePlugin({ id: "onboarding", name: "Onboarding", enabled: true, defaultEnabled: true }),
      makePlugin({ id: "tasks", name: "Tasks", enabled: false, description: "Tasks, issues, projects, and goals." }),
      makePlugin({ id: "calendar", name: "Calendar", enabled: false, description: "Daily schedule and meetings." }),
    ];

    const calls: Array<{ method: string; path: string; body?: unknown }> = [];
    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
      const method = (init?.method ?? "GET").toUpperCase();
      const rawBody = typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
      calls.push({ method, path: url.pathname, body: rawBody });

      if (url.pathname === "/api/plugins" && method === "GET") {
        return Promise.resolve(new Response(JSON.stringify({ plugins }), { status: 200, headers: { "content-type": "application/json" } }));
      }
      if (url.pathname.startsWith("/api/plugins/builtin/") && method === "PATCH") {
        const id = decodeURIComponent(url.pathname.slice("/api/plugins/builtin/".length));
        const desired = Boolean((rawBody as { enabled?: boolean } | undefined)?.enabled);
        plugins = plugins.map((p) =>
          p.id === id
            ? {
                ...p,
                enabled: desired,
                routePrefix: desired ? `/api/${id}` : null,
                health: { ...p.health, status: desired ? "healthy" : "disabled" },
              }
            : p,
        );
        const updated = plugins.find((p) => p.id === id);
        return Promise.resolve(
          new Response(JSON.stringify({ plugin: updated, plugins }), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
        );
      }
      if (url.pathname === "/api/state" && method === "GET") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              room: 1,
              on: true,
              busy: false,
              earlier: false,
              chat: [],
              rooms: [{ id: 1, name: "Ember", unread: 0, needs: 0, busy: false, active: true }],
            }),
            {
              status: 200,
              headers: { "content-type": "application/json" },
            },
          ),
        );
      }
      return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    store.setState({ plugins, pluginsLoaded: true });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SettingsExtensionsPane />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.getByTestId("extensions-enabled-count").textContent).toContain("2 of 4 enabled");
    expect(screen.getByTestId("extension-row-tasks")).toBeTruthy();
    expect(screen.getByTestId("extension-row-memory")).toBeTruthy();

    // Filter to Enabled only -> Tasks disappears.
    fireEvent.click(screen.getByTestId("extensions-filter-enabled"));
    expect(screen.queryByTestId("extension-row-tasks")).toBeNull();
    expect(screen.getByTestId("extension-row-memory")).toBeTruthy();

    // Back to All and search for "calendar".
    fireEvent.click(screen.getByTestId("extensions-filter-all"));
    fireEvent.change(screen.getByTestId("extensions-search-input"), { target: { value: "calendar" } });
    expect(screen.getByTestId("extension-row-calendar")).toBeTruthy();
    expect(screen.queryByTestId("extension-row-tasks")).toBeNull();

    // Clear search and enable Tasks live.
    fireEvent.change(screen.getByTestId("extensions-search-input"), { target: { value: "" } });
    const tasksRow = screen.getByTestId("extension-row-tasks");
    const tasksSwitch = within(tasksRow).getByRole("switch", { name: "Toggle Tasks" });
    expect(tasksSwitch.getAttribute("aria-checked")).toBe("false");

    fireEvent.click(tasksSwitch);

    await waitFor(() => {
      expect(screen.getByTestId("extensions-enabled-count").textContent).toContain("3 of 4 enabled");
    });
    expect(
      calls.some(
        (c) =>
          c.method === "PATCH" &&
          c.path === "/api/plugins/builtin/tasks" &&
          (c.body as { enabled?: boolean } | undefined)?.enabled === true,
      ),
    ).toBe(true);
    expect(store.getState().plugins.find((p) => p.id === "tasks")?.enabled).toBe(true);
  });
});
