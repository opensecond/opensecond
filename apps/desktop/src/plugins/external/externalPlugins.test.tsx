import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ExternalPluginRecord, PluginDescriptor } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { clearPluginSlotRegistry } from "@/plugins/registry.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import ExternalPluginsPanel from "./ExternalPluginsPanel.tsx";
import { parseExternalSlotPayload } from "./ExternalSlotView.tsx";

function jsonResp(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function makeExternalRecord(overrides: Partial<ExternalPluginRecord> = {}): ExternalPluginRecord {
  return {
    id: "ext-demo",
    name: "External Demo",
    version: "1.2.0",
    description: "Loopback external plugin card",
    endpointUrl: "http://127.0.0.1:43120/",
    mcpEndpointUrl: "http://127.0.0.1:43120/mcp",
    transport: "loopback_http",
    declaredCapabilities: ["inject_turn_context", "register_routes", "register_tools"],
    approvedCapabilities: [],
    capabilitiesApproved: false,
    enabled: false,
    hooks: ["before_turn_context"],
    uiSlots: [
      {
        slot: "chat.rightRail",
        slotId: "ext-rail",
        title: "External Rail",
        description: "Live status",
        route: "/slots/rail",
        priority: 30,
      },
    ],
    tools: [{ name: "ext_lookup", description: "Lookup", scopes: ["room"] }],
    settingsSchema: null,
    config: {},
    health: {
      status: "disabled",
      message: "Disabled",
      consecutiveFailures: 0,
      totalFailures: 0,
      lastError: null,
      checkedAt: "2026-12-07T10:00:00Z",
    },
    installedAt: "2026-12-07T10:00:00Z",
    approvedAt: null,
    updatedAt: "2026-12-07T10:00:00Z",
    lastProbedAt: "2026-12-07T10:00:00Z",
    ...overrides,
  };
}

function toDescriptor(record: ExternalPluginRecord): PluginDescriptor {
  return {
    id: record.id,
    name: record.name,
    version: record.version,
    description: record.description,
    source: "external",
    enabled: record.enabled,
    defaultEnabled: false,
    capabilities: record.approvedCapabilities,
    hooks: record.hooks,
    migrations: [],
    uiSlots: record.uiSlots,
    routePrefix: (record.approvedCapabilities ?? []).includes("register_routes") ? `/api/plugins/external/${record.id}/proxy` : null,
    settingsSchema: null,
    health: record.health,
  };
}

function createMockExternalFetch(opts: { probeReturnsCircuitOpen?: boolean; malformedSlotProxy?: boolean } = {}) {
  let records: ExternalPluginRecord[] = [];
  const calls: { method: string; path: string; body?: unknown }[] = [];

  const fetchImpl: typeof fetch = (input, init) => {
    const rawUrl = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const url = new URL(rawUrl, "http://127.0.0.1:18990");
    const method = (init?.method ?? "GET").toUpperCase();
    const parsedBody: unknown = typeof init?.body === "string" && init.body.length > 0 ? (JSON.parse(init.body) as unknown) : undefined;
    calls.push({ method, path: url.pathname, body: parsedBody });

    if (url.pathname === "/api/state" && method === "GET") {
      return Promise.resolve(
        jsonResp({
          room: 1,
          rooms: [{ id: 1, name: "OpenSecond", active: true, unread: 0, needs: 0, busy: false }],
          on: true,
          busy: false,
          chat: [],
          earlier: false,
        }),
      );
    }

    if (url.pathname === "/api/plugins" && method === "GET") {
      return Promise.resolve(jsonResp({ plugins: records.map(toDescriptor) }));
    }
    if (url.pathname === "/api/plugins/external" && method === "GET") {
      return Promise.resolve(jsonResp({ plugins: records }));
    }
    if (url.pathname === "/api/plugins/external/install" && method === "POST") {
      const req = (parsedBody ?? {}) as { endpointUrl?: string; mcpEndpointUrl?: string; probeOnly?: boolean };
      const preview = makeExternalRecord({
        endpointUrl: req.endpointUrl ?? "http://127.0.0.1:43120/",
        mcpEndpointUrl: req.mcpEndpointUrl ?? "http://127.0.0.1:43120/mcp",
      });
      if (req.probeOnly) {
        return Promise.resolve(jsonResp({ installed: false, plugin: preview }));
      }
      records = [preview];
      return Promise.resolve(jsonResp({ installed: true, plugin: preview }));
    }
    if (url.pathname === "/api/plugins/external/ext-demo/approve" && method === "POST") {
      records = records.map((r) =>
        r.id === "ext-demo"
          ? {
              ...r,
              approvedCapabilities: [...(r.approvedCapabilities ?? r.declaredCapabilities ?? [])],
              capabilitiesApproved: true,
              approvedAt: "2026-12-07T10:01:00Z",
            }
          : r,
      );
      return Promise.resolve(jsonResp(records[0]));
    }
    if (url.pathname === "/api/plugins/external/ext-demo" && method === "PATCH") {
      const patch = (parsedBody ?? {}) as { enabled?: boolean };
      records = records.map((r) =>
        r.id === "ext-demo"
          ? {
              ...r,
              enabled: patch.enabled ?? r.enabled,
              health: {
                ...r.health,
                status: patch.enabled ? "healthy" : "disabled",
                message: patch.enabled ? "Healthy" : "Disabled",
              },
            }
          : r,
      );
      return Promise.resolve(jsonResp(records[0]));
    }
    if (url.pathname === "/api/plugins/external/ext-demo/probe" && method === "POST") {
      records = records.map((r) =>
        r.id === "ext-demo"
          ? {
              ...r,
              health: opts.probeReturnsCircuitOpen
                ? {
                    status: "circuit_open",
                    message: "Circuit breaker open",
                    consecutiveFailures: 3,
                    totalFailures: 3,
                    lastError: "before_turn_context timed out after 150ms",
                    checkedAt: "2026-12-07T10:02:00Z",
                  }
                : {
                    status: "healthy",
                    message: "Reachable",
                    consecutiveFailures: 0,
                    totalFailures: 0,
                    lastError: null,
                    checkedAt: "2026-12-07T10:02:00Z",
                  },
            }
          : r,
      );
      return Promise.resolve(
        jsonResp({
          plugin: records[0],
          capabilitiesChanged: false,
          reachable: !opts.probeReturnsCircuitOpen,
          latencyMs: 14,
        }),
      );
    }
    if (url.pathname === "/api/plugins/external/ext-demo" && method === "DELETE") {
      records = records.filter((r) => r.id !== "ext-demo");
      return Promise.resolve(jsonResp({ id: "ext-demo", removed: true }));
    }
    if (url.pathname === "/api/plugins/external/ext-demo/proxy" && method === "POST") {
      const proxyReq = (parsedBody ?? {}) as { path?: string };
      if (opts.malformedSlotProxy) {
        return Promise.resolve(
          jsonResp({
            status: 200,
            body: { version: 2, broken: true },
            slotPayload: null,
          }),
        );
      }
      if (proxyReq.path === "/actions/sync") {
        return Promise.resolve(
          jsonResp({
            status: 200,
            body: {},
            slotPayload: {
              version: 1,
              title: "Synced Slot",
              blocks: [{ kind: "notice", tone: "success", text: "Sync completed safely." }],
            },
          }),
        );
      }
      return Promise.resolve(
        jsonResp({
          status: 200,
          body: {},
          slotPayload: {
            version: 1,
            title: "External Insights",
            subtitle: "Declarative slot AST",
            badge: { label: "Live", tone: "success" },
            blocks: [
              { kind: "text", text: "<script>alert(1)</script> Safe escaped text" },
              { kind: "metrics", items: [{ label: "Items", value: "7", tone: "accent" }] },
              { kind: "list", title: "Recent", items: [{ label: "Ticket #12", badge: "Open", tone: "warning" }] },
              { kind: "badges", items: [{ label: "Loopback", tone: "neutral" }] },
              { kind: "action", label: "Sync Now", path: "/actions/sync", method: "POST", capability: "register_routes" },
            ],
          },
        }),
      );
    }
    if (url.pathname === "/api/live") {
      return Promise.resolve(new Response("", { status: 200, headers: { "Content-Type": "text/event-stream" } }));
    }
    return Promise.resolve(jsonResp({}));
  };

  return { fetchImpl, calls };
}

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  clearPluginSlotRegistry();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  clearPluginSlotRegistry();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("ExternalPluginsPanel & Safe Declarative Slot Renderer", () => {
  it("supports probe preview, fail-closed install, explicit capability approval, enable, probe circuit status, and uninstall", async () => {
    const mock = createMockExternalFetch({ probeReturnsCircuitOpen: true });
    const store = createWorkspaceStore({ fetchImpl: mock.fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ExternalPluginsPanel />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const urlInput = await screen.findByTestId("external-plugin-url-input");
    fireEvent.change(urlInput, { target: { value: "http://127.0.0.1:43120" } });

    // 1. Probe preview shows requested capabilities without persisting card
    fireEvent.click(screen.getByTestId("external-plugin-probe-preview-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("external-plugin-preview")).toBeInTheDocument();
    });
    expect(screen.getByTestId("external-plugin-preview")).toHaveTextContent("inject_turn_context");
    expect(screen.queryByTestId("external-plugin-card-ext-demo")).not.toBeInTheDocument();

    // 2. Fail-closed install: card appears with enable toggle disabled until capabilities approved
    fireEvent.click(screen.getByTestId("external-plugin-install-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("external-plugin-card-ext-demo")).toBeInTheDocument();
    });
    expect(screen.getByTestId("external-plugin-approval-ext-demo")).toBeInTheDocument();
    const enableSwitch = screen.getByRole("switch", { name: "Enable external plugin" });
    expect(enableSwitch).toBeDisabled();

    // 3. Approve capabilities unlocks enable switch -> toggle enables plugin
    fireEvent.click(screen.getByTestId("external-plugin-approve-ext-demo"));
    await waitFor(() => {
      expect(screen.queryByTestId("external-plugin-approval-ext-demo")).not.toBeInTheDocument();
    });
    expect(enableSwitch).not.toBeDisabled();

    fireEvent.click(enableSwitch);
    await waitFor(() => {
      expect(mock.calls.some((c) => c.method === "PATCH" && c.path === "/api/plugins/external/ext-demo")).toBe(true);
    });

    // 4. Health probe ("Check now") surfaces circuit_open alert banner
    fireEvent.click(screen.getByRole("button", { name: "Check now" }));
    await waitFor(() => {
      expect(screen.getByTestId("external-plugin-circuit-ext-demo")).toBeInTheDocument();
    });
    expect(screen.getByTestId("external-plugin-circuit-ext-demo")).toHaveTextContent("Circuit breaker open");

    // 5. Uninstall removes plugin card cleanly
    fireEvent.click(screen.getByTestId("external-plugin-uninstall-ext-demo"));
    await waitFor(() => {
      expect(screen.queryByTestId("external-plugin-card-ext-demo")).not.toBeInTheDocument();
    });
  });

  it("validates declarative v1 slot ASTs strictly and rejects traversal paths and unsafe versions", () => {
    expect(
      parseExternalSlotPayload({
        version: 2,
        blocks: [{ kind: "text", text: "nope" }],
      }),
    ).toBeNull();

    expect(
      parseExternalSlotPayload({
        version: 1,
        blocks: [{ kind: "action", label: "Hack", path: "/../escape", method: "POST" }],
      }),
    ).toBeNull();

    expect(
      parseExternalSlotPayload({
        version: 1,
        blocks: [{ kind: "text", text: "valid" }],
      }),
    ).not.toBeNull();
  });

  it("renders external slot via <PluginSlot> with escaped plain text and executes safe proxied action", async () => {
    const mock = createMockExternalFetch();
    const store = createWorkspaceStore({ fetchImpl: mock.fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    store.setState({
      plugins: [toDescriptor(makeExternalRecord({ enabled: true, approvedCapabilities: ["register_routes"], capabilitiesApproved: true }))],
    });

    const { container } = render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("external-slot-ext-demo-ext-rail")).toBeInTheDocument();
      expect(screen.getByText("<script>alert(1)</script> Safe escaped text")).toBeInTheDocument();
    });
    expect(container.querySelectorAll("script")).toHaveLength(0);
    expect(screen.getByText("Ticket #12")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Sync Now" }));
    await waitFor(() => {
      expect(screen.getByText("Sync completed safely.")).toBeInTheDocument();
    });
  });

  it("displays safe error state inside ExternalSlotView when proxy returns malformed slot payload", async () => {
    const mock = createMockExternalFetch({ malformedSlotProxy: true });
    const store = createWorkspaceStore({ fetchImpl: mock.fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    store.setState({
      plugins: [toDescriptor(makeExternalRecord({ enabled: true, approvedCapabilities: ["register_routes"], capabilitiesApproved: true }))],
    });

    render(
      <WorkspaceStoreProvider value={store}>
        <div data-testid="sibling-host">Sibling Host Intact</div>
        <PluginSlot slot="chat.rightRail" />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      expect(screen.getByText("External slot returned an invalid declarative payload.")).toBeInTheDocument();
    });
    expect(screen.getByTestId("sibling-host")).toBeInTheDocument();
  });

  it("renders action-oriented empty state in ExternalPluginsPanel when no external plugins are installed", async () => {
    const mock = createMockExternalFetch();
    const store = createWorkspaceStore({ fetchImpl: mock.fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ExternalPluginsPanel />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(await screen.findByTestId("external-plugins-empty")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh plugin list" })).toBeInTheDocument();
  });
});
