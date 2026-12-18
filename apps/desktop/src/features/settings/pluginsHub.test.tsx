import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { parseDeepLink } from "@/app/routes.ts";
import { ThemeProvider, ToastProvider, builtInTheme } from "@/design-system/index.ts";
import { WorkspaceStoreProvider, useWorkspace } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { SettingsPage } from "./SettingsPage.tsx";
import { SettingsConnectionsPane } from "./SettingsConnectionsAndChromePanes.tsx";
import { CANONICAL_MCP_IDS } from "./pluginsCatalog.ts";

afterEach(() => {
  vi.useRealTimers();
  cleanup();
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

interface MockServerOptions {
  waState?: {
    on?: boolean;
    state?: string;
    number?: string | null;
    error?: string | null;
    linking?: boolean;
    chats?: Array<{
      id: string;
      kind: string;
      name: string;
      status: string;
      room: string;
      topics?: string | null;
      task?: string | null;
    }>;
  };
  waPollToOpenAfter?: number;
  waQrError?: string | null;
  waLinkNeedPhone?: boolean;
  mcpServers?: Array<{
    name: string;
    state: "connected" | "failed" | "needs-auth" | "pending" | "disabled" | "off" | "unknown";
    error: string | null;
    source: string | null;
    kind: string | null;
    on: boolean;
    fixed: boolean;
    note: string | null;
  }>;
}

function createMockHubFetch(opts: MockServerOptions = {}) {
  const waActions: Array<Record<string, unknown>> = [];
  const talkPrompts: string[] = [];
  const switchActions: Array<Record<string, unknown>> = [];
  let waGetCalls = 0;

  let waOn = opts.waState?.on ?? true;
  let waConnState = opts.waState?.state ?? "unlinked";
  let waNumber = opts.waState?.number ?? null;
  let waLinking = opts.waState?.linking ?? false;
  const waChats = opts.waState?.chats ?? [];
  let switchesMcp = opts.mcpServers ?? [
    {
      name: "opensecond",
      state: "connected" as const,
      error: null,
      source: "built-in",
      kind: "http",
      on: true,
      fixed: true,
      note: "Built-in Hut MCP",
    },
  ];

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
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      );
    }

    if (pathname === "/api/theme") {
      return Promise.resolve(new Response(JSON.stringify(builtInTheme), { status: 200, headers: { "Content-Type": "application/json" } }));
    }

    if (pathname === "/api/setup") {
      return Promise.resolve(
        new Response(
          JSON.stringify({
            items: [
              { id: "gmail", title: "Gmail", state: "missing", detail: "Sign in with Google OAuth." },
              { id: "slack", title: "Slack", state: "missing", detail: "Save workspace tokens." },
              {
                id: "whatsapp",
                title: "WhatsApp",
                state: waConnState === "open" ? "ready" : "missing",
                detail: waConnState === "open" ? "Connected" : "Needs QR or phone pairing.",
              },
            ],
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      );
    }

    if (pathname === "/api/environments") {
      return Promise.resolve(
        new Response(
          JSON.stringify({
            at: new Date().toISOString(),
            summary: { ok: 1, warn: 0, down: 0 },
            groups: [],
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      );
    }

    if (pathname === "/api/switches" && method === "GET") {
      return Promise.resolve(
        new Response(
          JSON.stringify({
            at: new Date().toISOString(),
            account: "Default",
            live: true,
            mcp: switchesMcp,
            skills: [],
            note: null,
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      );
    }

    if (pathname === "/api/switches" && method === "POST") {
      const body = JSON.parse(typeof init?.body === "string" ? init.body : "{}") as {
        kind?: string;
        name?: string;
        on?: boolean;
      };
      switchActions.push(body);
      switchesMcp = switchesMcp.map((srv) => {
        if (srv.name !== body.name) return srv;
        if (body.kind === "reconnect") {
          return { ...srv, state: "connected", error: null, on: true };
        }
        return { ...srv, on: Boolean(body.on), state: body.on ? "connected" : "off" };
      });
      return Promise.resolve(
        new Response(
          JSON.stringify({
            at: new Date().toISOString(),
            account: "Default",
            live: true,
            mcp: switchesMcp,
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

    if (pathname === "/api/mac") {
      return Promise.resolve(
        new Response(JSON.stringify({ online: false }), { status: 200, headers: { "Content-Type": "application/json" } }),
      );
    }

    if (pathname === "/api/whatsapp" && method === "GET") {
      waGetCalls += 1;
      if (opts.waPollToOpenAfter && waGetCalls >= opts.waPollToOpenAfter) {
        waConnState = "open";
        waNumber = waNumber ?? "+15550100199";
        waLinking = false;
      }
      return Promise.resolve(
        new Response(
          JSON.stringify({
            on: waOn,
            state: waConnState,
            number: waNumber,
            error: opts.waState?.error ?? null,
            linking: waLinking,
            chats: waChats,
            sent: [],
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      );
    }

    if (pathname === "/api/whatsapp" && method === "POST") {
      const body = JSON.parse(typeof init?.body === "string" ? init.body : "{}") as {
        kind?: string;
        phone?: string;
        by?: string;
      };
      waActions.push(body);
      if (body.kind === "on" || body.kind === "off") {
        waOn = body.kind === "on";
        return Promise.resolve(
          new Response(JSON.stringify({ ok: true, text: waOn ? "WhatsApp replies enabled." : "WhatsApp replies paused." }), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
        );
      }
      if (body.kind === "qr") {
        if (opts.waQrError) {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                error: opts.waQrError,
                text: `Couldn't start linking: ${opts.waQrError}`,
              }),
              { status: 200, headers: { "Content-Type": "application/json" } },
            ),
          );
        }
        waLinking = true;
        return Promise.resolve(
          new Response(
            JSON.stringify({
              qr: "http://127.0.0.1:18990/wa/live-qr-token",
              text: "QR page: http://127.0.0.1:18990/wa/live-qr-token (one use, 10 minutes).",
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (body.kind === "link") {
        if (opts.waLinkNeedPhone) {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                need: "phone",
                text: "Need the assistant's number first (with its country code).",
              }),
              { status: 200, headers: { "Content-Type": "application/json" } },
            ),
          );
        }
        waLinking = true;
        return Promise.resolve(
          new Response(
            JSON.stringify({
              code: "ABCD-1234",
              text: `Pairing code for ${body.phone ?? "+15550100101"}: ABCD-1234`,
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
    }

    if (pathname === "/api/plugins/external" && method === "GET") {
      return Promise.resolve(
        new Response(JSON.stringify({ plugins: [] }), { status: 200, headers: { "Content-Type": "application/json" } }),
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

  return { fetchImpl, waActions, talkPrompts, switchActions, getWaGetCalls: () => waGetCalls };
}

function RoutedSettingsHarness() {
  const route = useWorkspace((s) => s.route);
  const initialPane = route.kind === "settings" ? route.pane : undefined;
  const initialPluginId = route.kind === "settings" ? route.pluginId : undefined;
  return (
    <SettingsPage
      initialPane={initialPane}
      initialPluginId={initialPluginId}
      isMac={false}
      onStartHut={() => Promise.resolve({ ...NOOP_HUT, running: true })}
      onStopHut={() => Promise.resolve(NOOP_HUT)}
      onMintLocalPairCode={() => Promise.resolve("PAIR-1122")}
      onSyncServerTheme={vi.fn()}
    />
  );
}

describe("Plugins & Connections Hub, 1-Click WhatsApp QR, MCP Catalog & Deep Links", () => {
  it("filters instantly by search query ('whatsapp', 'postgres') and category tabs ('All', 'Built-in', 'MCP Plugins')", async () => {
    const mock = createMockHubFetch();
    const store = createWorkspaceStore({ fetchImpl: mock.fetchImpl });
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
      expect(screen.getByTestId("connection-row-whatsapp")).toBeInTheDocument();
    });

    // Verify all 8 curated MCP cards exist under All
    expect(screen.getByTestId("mcp-plugins-section")).toBeInTheDocument();
    for (const id of CANONICAL_MCP_IDS) {
      expect(screen.getByTestId(`mcp-plugin-card-${id}`)).toBeInTheDocument();
    }
    expect(screen.getByTestId("connection-action-whatsapp")).toHaveTextContent("Connect WhatsApp (Scan QR)");

    // Typing "whatsapp" surfaces strictly the WhatsApp card
    const searchInput = screen.getByTestId("plugins-search-input");
    fireEvent.change(searchInput, { target: { value: "whatsapp" } });

    expect(screen.getByTestId("connection-row-whatsapp")).toBeInTheDocument();
    expect(screen.queryByTestId("connection-row-gmail")).not.toBeInTheDocument();
    expect(screen.queryByTestId("connection-row-slack")).not.toBeInTheDocument();
    expect(screen.queryByTestId("mcp-plugins-section")).not.toBeInTheDocument();

    // Clear search and test Built-in vs MCP Plugins category tabs
    fireEvent.click(screen.getByRole("button", { name: "Clear input" }));
    expect(screen.getByTestId("mcp-plugins-section")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("radio", { name: "Built-in" }));
    expect(screen.queryByTestId("mcp-plugins-section")).not.toBeInTheDocument();
    expect(screen.getByTestId("connection-row-gmail")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("radio", { name: "MCP Plugins" }));
    expect(screen.queryByTestId("connection-row-whatsapp")).not.toBeInTheDocument();
    expect(screen.getByTestId("mcp-plugin-card-postgres")).toBeInTheDocument();

    fireEvent.change(searchInput, { target: { value: "postgres" } });
    expect(screen.getByTestId("mcp-plugin-card-postgres")).toBeInTheDocument();
    expect(screen.queryByTestId("mcp-plugin-card-github")).not.toBeInTheDocument();

    // Unmatched query renders empty state with Clear search action
    fireEvent.change(searchInput, { target: { value: "nonexistent-plugin-xyz" } });
    expect(screen.getByTestId("plugins-empty-state")).toBeInTheDocument();
    fireEvent.click(within(screen.getByTestId("plugins-empty-state")).getByRole("button", { name: "Clear search" }));
    expect(screen.getByTestId("connection-row-whatsapp")).toBeInTheDocument();

    store.getState().dispose();
  });

  it("opens 1-click WhatsApp QR modal via POST /api/whatsapp kind='qr', supports phone pairing fallback, kill switch, chats & live polling", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });

    const mock = createMockHubFetch({
      waPollToOpenAfter: 3,
      waState: {
        on: true,
        state: "unlinked",
        chats: [
          {
            id: "1203630001@g.us",
            kind: "group",
            name: "Core Team",
            status: "allowed",
            room: "OpenSecond",
            topics: "releases",
          },
        ],
      },
    });
    const store = createWorkspaceStore({ fetchImpl: mock.fetchImpl });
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
      expect(screen.getByTestId("connection-action-whatsapp")).toHaveTextContent("Connect WhatsApp (Scan QR)");
    });

    // Clicking Connect opens modal and automatically invokes { kind: "qr" } without touching /api/talk
    fireEvent.click(screen.getByTestId("connection-action-whatsapp"));
    expect(await screen.findByTestId("whatsapp-setup-modal")).toBeInTheDocument();

    await waitFor(() => {
      expect(screen.getByTestId("whatsapp-link-result")).toHaveTextContent("http://127.0.0.1:18990/wa/live-qr-token");
    });
    expect(within(screen.getByTestId("whatsapp-setup-modal")).getByTestId("qr-matrix-svg")).toBeInTheDocument();
    expect(mock.waActions.some((a) => a.kind === "qr")).toBe(true);
    expect(mock.talkPrompts).toHaveLength(0);

    // Linked chats list renders real WhatsApp chats
    expect(screen.getByTestId("whatsapp-linked-chats")).toHaveTextContent("Core Team");
    expect(screen.getByTestId("whatsapp-linked-chats")).toHaveTextContent("allowed");

    // Phone pairing fallback tab sends { kind: "link", phone }
    fireEvent.click(screen.getByRole("tab", { name: "Phone Pairing Code" }));
    fireEvent.change(screen.getByLabelText("Assistant WhatsApp number (with country code)"), {
      target: { value: "+15550100101" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Get pairing code" }));

    await waitFor(() => {
      expect(screen.getByTestId("whatsapp-pairing-code")).toHaveTextContent("ABCD-1234");
    });
    expect(mock.waActions.some((a) => a.kind === "link" && a.phone === "+15550100101")).toBe(true);

    // Kill switch sends { kind: "off", by: "desktop" }
    fireEvent.click(screen.getByRole("switch", { name: "Allow WhatsApp replies" }));
    await waitFor(() => {
      expect(mock.waActions.some((a) => a.kind === "off" && a.by === "desktop")).toBe(true);
    });

    // Live GET /api/whatsapp polling transitions modal status and hub card to Connected / Manage
    await vi.advanceTimersByTimeAsync(3_100);
    await waitFor(() => {
      expect(screen.getByTestId("whatsapp-modal-status")).toHaveTextContent("Connected · +15550100199");
    });
    expect(screen.getByTestId("connection-action-whatsapp")).toHaveTextContent("Manage");

    store.getState().dispose();
  });

  it("handles WhatsApp error responses cleanly with retry and phone-code fallback controls", async () => {
    const mock = createMockHubFetch({ waQrError: "the WhatsApp daemon isn't running" });
    const store = createWorkspaceStore({ fetchImpl: mock.fetchImpl });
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
      expect(screen.getByTestId("connection-action-whatsapp")).toBeInTheDocument();
    });

    fireEvent.click(screen.getByTestId("connection-action-whatsapp"));
    await waitFor(() => {
      expect(screen.getByTestId("whatsapp-link-error")).toHaveTextContent("the WhatsApp daemon isn't running");
    });
    expect(screen.getByTestId("whatsapp-daemon-guidance")).toHaveTextContent("OPENSECOND_WHATSAPP_URL");

    fireEvent.click(within(screen.getByTestId("whatsapp-link-error")).getByRole("button", { name: "Use phone pairing code" }));
    expect(screen.getByLabelText("Assistant WhatsApp number (with country code)")).toBeInTheDocument();

    store.getState().dispose();
  });

  it("opens curated MCP setup modal, updates custom-mcp JSON live, toggles real switches, and sends Room 1 prompt", async () => {
    const mock = createMockHubFetch({
      mcpServers: [
        {
          name: "github",
          state: "connected",
          error: null,
          source: "config",
          kind: "stdio",
          on: true,
          fixed: false,
          note: "GitHub tools",
        },
      ],
    });
    const store = createWorkspaceStore({ fetchImpl: mock.fetchImpl });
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
      expect(screen.getByTestId("mcp-plugin-card-github")).toHaveTextContent("Connected");
    });

    fireEvent.click(screen.getByTestId("mcp-plugin-action-github"));
    const modal = await screen.findByTestId("mcp-plugin-setup-modal");
    expect(modal).toHaveTextContent("GITHUB_PERSONAL_ACCESS_TOKEN");
    expect(modal).toHaveTextContent("@modelcontextprotocol/server-github");

    // Live switch inside modal toggles real POST /api/switches
    fireEvent.click(within(modal).getByRole("switch", { name: "Enable GitHub MCP server" }));
    await waitFor(() => {
      expect(mock.switchActions).toContainEqual({ kind: "mcp", name: "github", on: false });
    });

    // Send guided Room 1 setup prompt
    fireEvent.click(screen.getByTestId("mcp-send-setup-prompt"));
    await waitFor(() => {
      expect(screen.getByTestId("mcp-prompt-sent")).toBeInTheDocument();
    });
    expect(mock.talkPrompts.some((p) => p.includes("GITHUB_PERSONAL_ACCESS_TOKEN") && p.includes("mcpServers"))).toBe(true);

    // Close and open Custom MCP Server to verify live HTTP endpoint JSON generation
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    fireEvent.click(screen.getByTestId("mcp-plugin-action-custom-mcp"));
    const customModal = await screen.findByTestId("mcp-plugin-setup-modal");
    fireEvent.click(within(customModal).getByRole("radio", { name: "HTTP endpoint" }));
    fireEvent.change(within(customModal).getByLabelText("Server key"), { target: { value: "analytics-mcp" } });
    fireEvent.change(within(customModal).getByLabelText("Streamable HTTP MCP URL"), {
      target: { value: "https://analytics.example.com/mcp" },
    });
    expect(customModal).toHaveTextContent('"analytics-mcp"');
    expect(customModal).toHaveTextContent("https://analytics.example.com/mcp");

    store.getState().dispose();
  });

  it("parses opensecond://plugins and opensecond://plugin/<id> without breaking opensecond://connect?code=...", async () => {
    expect(parseDeepLink("opensecond://plugins")).toEqual({ route: { kind: "connections" } });
    expect(parseDeepLink("opensecond://plugin/whatsapp")).toEqual({
      route: { kind: "settings", pane: "connections", pluginId: "whatsapp" },
    });
    expect(parseDeepLink("opensecond://plugin/github")).toEqual({
      route: { kind: "settings", pane: "connections", pluginId: "github" },
    });
    expect(parseDeepLink("opensecond://plugin/brave-search")).toEqual({
      route: { kind: "settings", pane: "connections", pluginId: "brave-search" },
    });
    expect(parseDeepLink("opensecond://plugin/custom-mcp")).toEqual({
      route: { kind: "settings", pane: "connections", pluginId: "custom-mcp" },
    });
    expect(parseDeepLink("opensecond://settings/plugins/linear")).toEqual({
      route: { kind: "settings", pane: "connections", pluginId: "linear" },
    });
    expect(parseDeepLink("opensecond://connect?code=PAIR-1234")).toEqual({
      route: { kind: "connect" },
    });

    const mock = createMockHubFetch();
    const store = createWorkspaceStore({ fetchImpl: mock.fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <RoutedSettingsHarness />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    // Trigger opensecond://plugin/whatsapp deep link -> Settings -> Plugins & Connections -> WhatsApp QR modal
    expect(store.getState().handleDeepLink("opensecond://plugin/whatsapp")).toBe(true);
    expect(store.getState().route).toEqual({ kind: "settings", pane: "connections", pluginId: "whatsapp" });

    expect(await screen.findByTestId("settings-pane-connections")).toBeInTheDocument();
    expect(await screen.findByTestId("whatsapp-setup-modal")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByTestId("whatsapp-link-result")).toHaveTextContent("http://127.0.0.1:18990/wa/live-qr-token");
    });

    // Close and trigger warm re-entry of the exact same deep link
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => {
      expect(screen.queryByTestId("whatsapp-setup-modal")).not.toBeInTheDocument();
    });
    expect(store.getState().handleDeepLink("opensecond://plugin/whatsapp")).toBe(true);
    expect(await screen.findByTestId("whatsapp-setup-modal")).toBeInTheDocument();

    // Trigger opensecond://plugin/github -> auto-opens GitHub MCP setup modal
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(store.getState().handleDeepLink("opensecond://plugin/github")).toBe(true);
    expect(await screen.findByTestId("mcp-plugin-setup-modal")).toBeInTheDocument();
    expect(screen.getByRole("dialog")).toHaveTextContent("GitHub · MCP Plugin Setup");

    store.getState().dispose();
  });
});
