import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { parseDeepLink } from "@/app/routes.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { readServerAddress } from "./AddMcpServerDialog.tsx";
import EmailAccountsPane from "../settings/EmailAccountsPane.tsx";
import { ConnectionsPage } from "./ConnectionsPage.tsx";

afterEach(cleanup);

function renderPage(mode: "preview" | "offline" = "preview") {
  const store = createWorkspaceStore({ demoMode: "preview" });
  store.setState({ connectionMode: mode });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <ConnectionsPage />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("Connections · Yours", () => {
  it("shows what is set up, with the one that needs you first and in the banner, under the Apps heading", async () => {
    renderPage();
    expect(screen.getByRole("heading", { name: "Apps" })).toBeInTheDocument();
    expect(screen.getByRole("tablist", { name: "Apps" })).toBeInTheDocument();
    const banner = await screen.findByTestId("connections-needs-banner");
    expect(within(banner).getByText("slack-socket")).toBeTruthy();
    expect(screen.getByTestId("connection-tile-gmail").getAttribute("data-state")).toBe("connected");
    expect(screen.getByTestId("connection-tile-mcp:slack-socket").getAttribute("data-state")).toBe("attention");
    await waitFor(() => expect(screen.getByTestId("connection-tile-claude").getAttribute("data-state")).toBe("connected"));
  });

  it("opens a connected app on its own page with an Apps breadcrumb, and its full setup one click away", async () => {
    const store = renderPage();
    const navigate = vi.spyOn(store.getState(), "navigate");
    fireEvent.click(await screen.findByTestId("connection-tile-gmail"));
    expect(screen.getByTestId("multi-account-view-gmail")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Open Personal account" }));
    const page = screen.getByTestId("connection-detail");
    expect(screen.getByTestId("connection-detail-back")).toHaveTextContent("Apps");
    expect(screen.getByTestId("connection-detail-back-connector")).toHaveTextContent("Gmail");
    expect(page).toHaveTextContent("Personal");
    expect(page).toHaveTextContent("Connected");
    expect(page).toHaveTextContent("What your assistant may do");
    expect(navigate).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("connection-detail-settings"));
    expect(navigate).toHaveBeenCalledWith({ kind: "settings", pane: "connections", pluginId: "gmail" });
  });

  it("filters by search", async () => {
    renderPage();
    fireEvent.change(await screen.findByTestId("connections-search"), { target: { value: "drive" } });
    expect(screen.getByTestId("connection-tile-googledrive")).toBeTruthy();
    expect(screen.queryByTestId("connection-tile-gmail")).toBeNull();
  });

  it("lists your own machines under Your computer, not with the apps", async () => {
    renderPage();
    const computer = await screen.findByTestId("connections-computer");
    expect(within(computer).getByText("Chrome · Work profile")).toBeTruthy();
    expect(within(computer).getByText("OpenSecond Hands · your Mac")).toBeTruthy();
    expect(screen.queryByTestId("connection-tile-chrome")).toBeNull();
  });

  it("a connection that needs you opens its own page, and Sign in again opens its setup", async () => {
    const store = renderPage();
    const navigate = vi.spyOn(store.getState(), "navigate");
    fireEvent.click(within(await screen.findByTestId("connections-needs-banner")).getByRole("button", { name: "Fix" }));
    const detail = screen.getByTestId("connection-detail");
    expect(within(detail).getByText("Waiting on this")).toBeTruthy();
    fireEvent.click(screen.getByTestId("connection-detail-signin"));
    expect(navigate).toHaveBeenCalledWith({ kind: "settings", pane: "connections", pluginId: "mcp" });
    fireEvent.click(screen.getByTestId("connection-detail-back"));
    expect(screen.getByTestId("connections-page")).toBeTruthy();
  });
});

describe("Connections · Browse", () => {
  it("lists every app A to Z, and a category narrows it", async () => {
    renderPage();
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    expect(screen.getByTestId("connection-row-linear")).toBeTruthy();
    expect(screen.getByTestId("connection-row-gmail").textContent).toContain("Connected");
    fireEvent.click(screen.getByTestId("connections-cat-code"));
    expect(screen.getByTestId("connection-row-github")).toBeTruthy();
    expect(screen.queryByTestId("connection-row-gmail")).toBeNull();
  });

  it("AI assistants: connected ones to manage, the rest to connect, in the AI providers page", async () => {
    const store = renderPage();
    const navigate = vi.spyOn(store.getState(), "navigate");
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    fireEvent.click(screen.getByTestId("connections-cat-ai"));
    const gemini = within(screen.getByTestId("connections-ai")).getByTestId("connection-ai-gemini");
    fireEvent.click(within(gemini).getByRole("button", { name: "Connect" }));
    expect(navigate).toHaveBeenCalledWith({ kind: "settings", pane: "account" });
  });

  it("Add an MCP server: a known app signs in on its own site, and each tool's choice goes to the assistant", async () => {
    const store = renderPage();
    const sendPrompt = vi.spyOn(store.getState(), "sendPrompt").mockResolvedValue(true);
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    fireEvent.click(screen.getByTestId("connections-add-mcp"));
    const submit = screen.getByTestId("add-mcp-submit");
    expect((submit as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByTestId("add-mcp-address"), { target: { value: "https://mcp.linear.app/sse" } });
    expect(screen.getByText("Found Linear")).toBeTruthy();
    expect(screen.getByTestId("add-mcp-signin-oauth").getAttribute("aria-checked")).toBe("true");
    expect(within(screen.getByTestId("add-mcp-tools")).getByText("Delete issues")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Sign in and add" }));
    await waitFor(() => expect(sendPrompt).toHaveBeenCalledTimes(1));
    const [room, prompt] = sendPrompt.mock.calls[0]!;
    expect(room).toBe(1);
    expect(prompt).toContain('"url": "https://mcp.linear.app/sse"');
    expect(prompt).toContain("OAuth on Linear");
    expect(prompt).toContain("Delete issues (delete_issue, archive_project): Never.");
  });

  it("an unknown server keeps the key out of chat", async () => {
    const store = renderPage();
    const sendPrompt = vi.spyOn(store.getState(), "sendPrompt").mockResolvedValue(true);
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    fireEvent.click(screen.getByTestId("connections-add-mcp"));
    fireEvent.change(screen.getByTestId("add-mcp-address"), { target: { value: "https://mcp.acme.dev/sse" } });
    expect(screen.queryByTestId("add-mcp-signin-oauth")).toBeNull();
    fireEvent.click(screen.getByTestId("add-mcp-submit"));
    await waitFor(() => expect(sendPrompt).toHaveBeenCalledTimes(1));
    expect(sendPrompt.mock.calls[0]![1]).toContain("ACME_API_KEY");
    expect(sendPrompt.mock.calls[0]![1]).toContain("secret_link");
  });

  it("connecting an app: choose what it may do, sign in, then what it can do now (preview)", async () => {
    renderPage();
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));
    fireEvent.click(screen.getByTestId("connection-row-homeassistant"));
    expect(within(screen.getByTestId("connect-step-choose")).getByText("Lock or unlock the front door")).toBeTruthy();
    fireEvent.click(screen.getByTestId("connect-continue"));
    expect(screen.getByText("Sign in on Home Assistant")).toBeTruthy();
    expect(await screen.findByText("Home Assistant is connected", undefined, { timeout: 4000 })).toBeTruthy();
  });
});

describe("on a real server", () => {
  it("with nothing connected, shows the first-time page", async () => {
    renderPage("offline");
    expect(await screen.findByTestId("connections-first-time")).toBeTruthy();
    expect(screen.getByText("Nothing connected yet")).toBeTruthy();
    expect(screen.getByTestId("connections-browse-all")).toHaveTextContent("Browse all apps");
    fireEvent.click(screen.getByTestId("connections-browse-all"));
    expect(screen.getByTestId("connection-row-airbnb")).toBeTruthy();
  });

  it("connecting an app hands the setup to the assistant with your choices, and never claims it's connected", async () => {
    const store = renderPage("offline");
    const sendPrompt = vi.spyOn(store.getState(), "sendPrompt").mockResolvedValue(true);
    fireEvent.click(await screen.findByTestId("connections-browse-all"));
    fireEvent.click(screen.getByTestId("connection-row-homeassistant"));
    fireEvent.click(screen.getByTestId("connect-continue"));
    await screen.findByTestId("connect-step-handed-off");
    expect(sendPrompt).toHaveBeenCalledWith(1, expect.stringContaining("Lock or unlock the front door: Ask me"));
    expect(screen.queryByText("Home Assistant is connected")).toBeNull();
  });
});

describe("numbers the server can't report yet", () => {
  it("show sample values in preview only", async () => {
    renderPage();
    expect((await screen.findByTestId("connections-stat-unapproved")).textContent).toBe("0sent without your OK");
    expect(screen.getAllByText("Read only").length).toBeGreaterThan(0);
  });
});

describe("server addresses", () => {
  it("reads a URL as a remote server and a command as one on this computer", () => {
    expect(readServerAddress("https://mcp.linear.app/sse")).toMatchObject({ transport: "http", key: "linear" });
    expect(readServerAddress("npx -y @acme/mcp-server-notes")).toMatchObject({ transport: "stdio", key: "notes", command: "npx" });
    expect(readServerAddress("  ")).toBeNull();
  });
});

describe("links", () => {
  it("opensecond://connections and opensecond://apps open the Apps page; with an app it opens that app's setup", () => {
    expect(parseDeepLink("opensecond://connections")?.route).toEqual({ kind: "connections" });
    expect(parseDeepLink("opensecond://apps")?.route).toEqual({ kind: "connections" });
    expect(parseDeepLink("opensecond://connections/gmail")?.route).toEqual({ kind: "settings", pane: "connections", pluginId: "gmail" });
  });
});

describe("Connections · live server", () => {
  const jsonRes = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });

  async function renderLivePage(emailSettings = false, outlookScopes?: string) {
    const calls: Array<{ method: string; path: string; search: string; body?: unknown }> = [];
    let flowPolls = 0;
    let reauthPolls = 0;
    const spaces = [
      { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" },
      { id: 2, name: "Work", kind: "shared", personal: false, createdAt: "2026-12-02T00:00:00Z" },
    ];
    let connections = [
      {
        id: "gmail:work",
        kind: "app",
        connector: "gmail",
        label: "Work Gmail",
        account: "alex@example.com",
        spaces: [2],
        allSpaces: false,
        state: "needs_you",
        auth: "expired",
        health: { status: "down", lastError: "Sign-in expired", consecutiveFailures: 2 },
        groups: [
          { id: "read", label: "Read emails", policy: "allow", defaultPolicy: "allow", fixedCore: false },
          { id: "send", label: "Send emails", policy: "ask", defaultPolicy: "ask", fixedCore: true },
        ],
        actionsThisWeek: 18,
        legacy: false,
        dependents: { tasks: 1, steps: 1, routines: 1 },
        alert: {
          kind: "connection_auth",
          connection: "gmail:work",
          task: 9,
          title: "Sign in to Work Gmail again",
          snoozed: false,
          action: "reauth",
          reauth: "/api/connections/gmail:work/reauth",
        },
        impact: {
          tasks: [{ id: 9, key: "T-9", title: "Send weekly update", status: "waiting" }],
          steps: [{ task: 9, step: 2, title: "Check inbox replies", state: "blocked", blocked: true }],
          routines: [{ id: "morning_brief", label: "Morning brief", capability: "read_mail", line: "Skips mail check until signed in" }],
        },
      },
      {
        id: "chrome:1",
        kind: "device",
        connector: "chrome",
        label: "Chrome · Work",
        account: "alex@example.com",
        spaces: [2],
        allSpaces: false,
        state: "connected",
        auth: "connected",
        groups: [],
        actionsThisWeek: 4,
        legacy: false,
      },
    ];
    let requests = [{ id: 1, name: "Strava", status: "requested", createdAt: "2026-12-18T00:00:00Z", updatedAt: "2026-12-18T00:00:00Z" }];
    let inboundClients = [
      { id: 10, name: "Desk AI", clientId: "inb_desk", spaces: [1], scopes: ["mcp:read"], createdAt: "2026-12-19T00:00:00Z", active: true },
    ];
    let inboundMemory = { externalMemoryEnabled: false, allowedSpaces: [] as number[] };
    let nextInboundId = 11;
    const catalogEntries = [
      {
        id: "gmail",
        title: "Gmail",
        description: "Read and draft email",
        kind: "app",
        category: "mail_calendar",
        source: "library",
        authModes: ["oauth"],
        capabilities: ["read", "act"],
        actionGroups: [{ id: "read", label: "Read mail", defaultPolicy: "allow", fixedCore: false }],
        tags: ["mail"],
        starterPrompts: ["Summarize unread mail"],
        connected: false,
        connectionIds: [],
      },
      {
        id: "imap",
        title: "IMAP Mail",
        description: "Connect any mailbox with an app password",
        kind: "app",
        category: "mail_calendar",
        source: "library",
        authModes: ["api_key"],
        capabilities: ["read"],
        actionGroups: [{ id: "read", label: "Read mail", defaultPolicy: "allow", fixedCore: false }],
        tags: ["imap"],
        starterPrompts: [],
        connected: false,
        connectionIds: [],
      },
      {
        id: "codex",
        title: "Codex",
        description: "OpenAI Codex CLI",
        kind: "ai",
        category: "ai_models",
        source: "builtin",
        authModes: ["local_handoff"],
        capabilities: ["act"],
        actionGroups: [],
        tags: ["ai"],
        starterPrompts: [],
        connected: false,
        connectionIds: [],
      },
      {
        id: "slack",
        title: "Slack",
        description: "Channels and threads",
        kind: "app",
        category: "messaging",
        source: "library",
        authModes: ["oauth"],
        capabilities: ["read", "act"],
        actionGroups: [{ id: "read", label: "Read messages", defaultPolicy: "allow", fixedCore: false }],
        tags: ["chat"],
        starterPrompts: [],
        connected: false,
        connectionIds: [],
      },
      ...(outlookScopes
        ? [
            {
              id: "outlook",
              title: "Outlook",
              kind: "app",
              category: "mail_calendar",
              source: "library",
              authModes: ["oauth"],
              capabilities: ["read", "act"],
              actionGroups: [
                { id: "read", label: "Read mail and calendar", defaultPolicy: "allow" },
                { id: "change", label: "Add and change events", defaultPolicy: "ask" },
                { id: "send", label: "Send mail as you", defaultPolicy: "ask", fixedCore: true },
              ],
              tags: ["mail"],
              starterPrompts: [],
              connected: false,
              connectionIds: [],
            },
          ]
        : []),
    ];

    const fetchImpl = vi.fn<typeof fetch>((input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
      const method = (init?.method ?? "GET").toUpperCase();
      const body: unknown = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      calls.push({ method, path: url.pathname, search: url.search, body });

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
      if (url.pathname === "/api/spaces") return Promise.resolve(jsonRes({ spaces }));
      if (url.pathname === "/api/connections/events") return Promise.resolve(new Response(null, { status: 404 }));
      if (url.pathname === "/api/connections" && method === "GET") {
        const spaceFilter = url.searchParams.get("space");
        const list = spaceFilter ? connections.filter((c) => c.allSpaces || c.spaces.includes(Number(spaceFilter))) : connections;
        return Promise.resolve(
          jsonRes({
            connections: list,
            kpis: { connected: 1, needsYou: 1, actionsThisWeek: 22, sentWithoutOk: 0, sentUnderStandingOk: 1 },
          }),
        );
      }
      if (url.pathname === "/api/connections/catalog") {
        return Promise.resolve(
          jsonRes({
            space: Number(url.searchParams.get("space") ?? 1),
            categories: [
              { id: "mail_calendar", label: "Mail and calendar", count: 2 },
              { id: "messaging", label: "Messaging", count: 1 },
              { id: "ai_models", label: "AI models", count: 1 },
            ],
            entries: catalogEntries,
          }),
        );
      }
      if (url.pathname === "/api/connections/suggestions") {
        return Promise.resolve(
          jsonRes({
            space: 1,
            recommendedConnectors: [{ entry: catalogEntries[3], reason: "3 refused messaging lookups this week", score: 90 }],
            starterPrompts: [{ prompt: "Summarize unread mail", connector: "gmail", connectionId: "gmail:work" }],
          }),
        );
      }
      if (url.pathname === "/api/chrome/discovered") {
        return Promise.resolve(
          jsonRes({
            profiles: [
              {
                browser: "chrome",
                browserLabel: "Chrome",
                profileDir: "Profile 2",
                name: "Side Project",
                gaiaEmail: "side@example.com",
                paired: false,
              },
            ],
          }),
        );
      }
      if (url.pathname === "/api/chrome" && method === "POST") {
        return Promise.resolve(
          jsonRes({
            ok: true,
            profiles: [],
            pairing: {
              code: "CHRM-1",
              link: "https://example.test/pair",
              label: "Side Project",
              name: "side",
              until: "2026-12-20T15:00:00Z",
              paired: false,
            },
          }),
        );
      }
      if (url.pathname === "/api/connections/requests" && method === "GET") return Promise.resolve(jsonRes({ requests }));
      if (url.pathname === "/api/connections/requests" && method === "POST") {
        const b = body as { name: string };
        const row = { id: 2, name: b.name, status: "requested", createdAt: "2026-12-20T10:00:00Z", updatedAt: "2026-12-20T10:00:00Z" };
        requests = [row, ...requests];
        return Promise.resolve(jsonRes(row, 201));
      }
      if (url.pathname.startsWith("/api/connections/requests/") && method === "DELETE") {
        const id = Number(url.pathname.split("/").pop());
        requests = requests.filter((r) => r.id !== id);
        return Promise.resolve(new Response(null, { status: 204 }));
      }
      if (url.pathname === "/api/connections/inbound" && method === "GET") {
        return Promise.resolve(jsonRes({ clients: inboundClients, resource: "https://box.example.test/mcp/external" }));
      }
      if (url.pathname === "/api/connections/inbound/memory" && method === "GET") {
        return Promise.resolve(jsonRes(inboundMemory));
      }
      if (url.pathname === "/api/connections/inbound/memory" && method === "PUT") {
        const b = body as { externalMemoryEnabled: boolean; allowedSpaces: number[] };
        inboundMemory = { externalMemoryEnabled: b.externalMemoryEnabled, allowedSpaces: [...b.allowedSpaces] };
        return Promise.resolve(jsonRes(inboundMemory));
      }
      if (url.pathname === "/api/connections/inbound" && method === "POST") {
        const b = body as { name: string; spaces: number[]; scopes?: string[] };
        const created = {
          id: nextInboundId++,
          name: b.name,
          clientId: "inb_new",
          spaces: b.spaces,
          scopes: b.scopes ?? ["mcp:read"],
          createdAt: "2026-12-20T10:00:00Z",
          active: true,
        };
        inboundClients = [...inboundClients, created];
        return Promise.resolve(
          jsonRes({ client: created, token: "os_live_secret_once", resource: "https://box.example.test/mcp/external" }, 201),
        );
      }
      if (url.pathname.startsWith("/api/connections/inbound/") && method === "DELETE") {
        const id = Number(url.pathname.split("/").pop());
        inboundClients = inboundClients.map((c) => (c.id === id ? { ...c, active: false } : c));
        return Promise.resolve(new Response(null, { status: 204 }));
      }
      if (url.pathname === "/api/connections/gmail%3Awork" && method === "GET") {
        return Promise.resolve(jsonRes(connections[0]));
      }
      if (url.pathname === "/api/connections/gmail%3Awork" && method === "PATCH") {
        const patch = body as { paused?: boolean; spaces?: number[]; groups?: Record<string, string>; snoozedUntil?: string };
        const base = connections[0]!;
        const updated = {
          ...base,
          ...(patch.paused !== undefined ? { state: patch.paused ? "paused" : "connected" } : {}),
          ...(patch.spaces ? { spaces: patch.spaces } : {}),
          ...(patch.snoozedUntil !== undefined ? { snoozedUntil: patch.snoozedUntil || null } : {}),
          ...(patch.groups
            ? {
                groups: (base.groups ?? []).map((g) => (patch.groups?.[g.id] ? { ...g, policy: patch.groups[g.id]! } : g)),
              }
            : {}),
        } as (typeof connections)[number];
        connections = [updated, ...connections.slice(1)];
        return Promise.resolve(jsonRes(updated));
      }
      if (url.pathname === "/api/connections/gmail%3Awork" && method === "DELETE") {
        connections = connections.filter((c) => c.id !== "gmail:work");
        return Promise.resolve(new Response(null, { status: 204 }));
      }
      if (url.pathname === "/api/connections/gmail%3Awork/activity") {
        return Promise.resolve(
          jsonRes({
            rows: [
              {
                id: 1,
                at: "2026-12-20T09:00:00Z",
                group: "read",
                tool: "list_messages",
                space: "Work",
                decision: "allowed",
                agent: "Main",
                inboundClient: "inb_desk",
                standingOk: true,
              },
            ],
          }),
        );
      }
      if (url.pathname === "/api/connections/gmail%3Awork/dependencies") {
        return Promise.resolve(
          jsonRes({
            links: [
              {
                subjectKind: "routine",
                subjectId: "morning_brief",
                connection: "gmail:work",
                capability: "read_mail",
                origin: "declared",
                createdAt: "2026-12-01T00:00:00Z",
              },
            ],
          }),
        );
      }
      if (url.pathname === "/api/connections/gmail%3Awork/reauth" && method === "POST") {
        return Promise.resolve(
          jsonRes({
            flowId: "reauth-1",
            connectionId: "gmail:work",
            authorizeUrl: "https://accounts.example.test/reauth",
            state: "pending",
            startedAt: "2026-12-20T10:00:00Z",
            expiresAt: "2026-12-20T10:10:00Z",
          }),
        );
      }
      if (url.pathname === "/api/connections/flows/reauth-1") {
        reauthPolls += 1;
        return Promise.resolve(
          jsonRes({
            flowId: "reauth-1",
            connectionId: "gmail:work",
            authorizeUrl: "https://accounts.example.test/reauth",
            state: reauthPolls >= 2 ? "completed" : "pending",
            startedAt: "2026-12-20T10:00:00Z",
            expiresAt: "2026-12-20T10:10:00Z",
          }),
        );
      }
      if (url.pathname === "/api/connections/oauth/start" && method === "POST") {
        return Promise.resolve(
          jsonRes(
            {
              flowId: "oauth-1",
              connectionId: "slack:main",
              authorizeUrl: outlookScopes
                ? "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?scope=" + encodeURIComponent(outlookScopes)
                : "https://slack.example.test/oauth",
              state: "pending",
              startedAt: "2026-12-20T10:00:00Z",
              expiresAt: "2026-12-20T10:10:00Z",
            },
            202,
          ),
        );
      }
      if (url.pathname === "/api/connections/flows/oauth-1") {
        flowPolls += 1;
        return Promise.resolve(
          jsonRes({
            flowId: "oauth-1",
            connectionId: "slack:main",
            authorizeUrl: "https://slack.example.test/oauth",
            state: flowPolls >= 1 ? "completed" : "pending",
            startedAt: "2026-12-20T10:00:00Z",
            expiresAt: "2026-12-20T10:10:00Z",
          }),
        );
      }
      if (url.pathname === "/api/connections/imap" && method === "POST") {
        return Promise.resolve(
          jsonRes(
            {
              id: "imap:main",
              kind: "app",
              connector: "imap",
              label: "IMAP Mail",
              spaces: [1],
              state: "connected",
              auth: "connected",
              groups: [],
              actionsThisWeek: 0,
              discovery: { summary: "Found 4 mailboxes", items: [] },
            },
            201,
          ),
        );
      }
      if (url.pathname === "/api/connections/mcp/probe" && method === "POST") {
        return Promise.resolve(
          jsonRes({
            transport: "http",
            serverInfo: { name: "acme", title: "Acme MCP" },
            auth: "api_key",
            tools: [{ name: "list_items", group: "read" }],
            groups: [{ id: "read", tools: 1, defaultPolicy: "allow" }],
            install: false,
          }),
        );
      }
      if (url.pathname === "/api/connections/mcp" && method === "POST") {
        const b = body as { url?: string };
        if (b.url?.includes("oauth")) {
          return Promise.resolve(
            jsonRes(
              {
                flowId: "oauth-1",
                connectionId: "mcp:oauth",
                authorizeUrl: "https://oauth.example.test",
                state: "pending",
                startedAt: "2026-12-20T10:00:00Z",
                expiresAt: "2026-12-20T10:10:00Z",
              },
              202,
            ),
          );
        }
        return Promise.resolve(
          jsonRes(
            {
              id: "mcp:acme",
              kind: "mcp",
              connector: "mcp",
              label: "Acme MCP",
              spaces: [1],
              state: "connected",
              auth: "connected",
              groups: [],
              actionsThisWeek: 0,
            },
            201,
          ),
        );
      }
      if (url.pathname === "/api/runners") {
        return Promise.resolve(jsonRes({ runners: [{ name: "mac", place: "Work Mac", connected: true }] }));
      }
      if (url.pathname === "/api/runners/mac/setup-engine" && method === "POST") {
        return Promise.resolve(
          jsonRes({
            jobId: "j-1",
            machine: "mac",
            deviceLabel: "Work Mac",
            engine: "codex",
            state: "sign_in",
            steps: [{ id: "login", title: "Sign in", state: "doing" }],
            signInCode: "CODE-7788",
            signInUrl: "https://auth.openai.com/device",
            startedAt: "2026-12-20T10:00:00Z",
          }),
        );
      }
      if (url.pathname === "/api/runners/mac/setup-engine/j-1") {
        return Promise.resolve(
          jsonRes({
            jobId: "j-1",
            machine: "mac",
            deviceLabel: "Work Mac",
            engine: "codex",
            state: "ready",
            steps: [{ id: "login", title: "Done", state: "done" }],
            startedAt: "2026-12-20T10:00:00Z",
          }),
        );
      }
      return Promise.resolve(jsonRes({}));
    });

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{emailSettings ? <EmailAccountsPane /> : <ConnectionsPage />}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    return { store, calls };
  }

  it("requests basic Outlook mail access by default and leaves custom credentials out when collapsed", async () => {
    const { store, calls } = await renderLivePage(true, "User.Read Mail.ReadBasic");
    fireEvent.click(await screen.findByText("Add Outlook"));
    expect(screen.queryByText("Read mail and calendar")).toBeNull();
    expect(screen.queryByText("Add and change events")).toBeNull();
    fireEvent.click(screen.getByText("Use your own OAuth client"));
    fireEvent.change(screen.getByLabelText("Client ID"), { target: { value: "unused-client" } });
    fireEvent.click(screen.getByText("Hide custom OAuth client"));
    fireEvent.click(screen.getByTestId("connect-continue"));
    await screen.findByTestId("connect-step-sign-in");
    expect(calls.find((c) => c.path === "/api/connections/oauth/start")?.body).toEqual({
      connector: "outlook",
      spaces: [1],
      readBody: false,
      calendar: "none",
      send: false,
      backgroundSync: false,
    });
    store.getState().dispose();
  });

  it("keeps optional Outlook permissions and client registration independent", async () => {
    const { store, calls } = await renderLivePage(true, "User.Read Mail.Read Calendars.Read offline_access Mail.Send");
    fireEvent.click(await screen.findByText("Add Outlook"));
    fireEvent.click(screen.getByText("Read message bodies and attachments"));
    fireEvent.click(screen.getByText("Allow background access"));
    fireEvent.change(screen.getByLabelText("Calendar access"), { target: { value: "read" } });
    expect(screen.queryByText("Add and change events")).toBeNull();
    fireEvent.click(screen.getByText("Allow sending mail"));
    fireEvent.click(screen.getByText("Use your own OAuth client"));
    fireEvent.change(screen.getByLabelText("Client ID"), { target: { value: "my-client" } });
    fireEvent.click(screen.getByTestId("connect-continue"));
    await screen.findByTestId("connect-step-sign-in");
    expect(calls.find((c) => c.path === "/api/connections/oauth/start")?.body).toMatchObject({
      readBody: true,
      calendar: "read",
      send: true,
      backgroundSync: true,
      client: { clientId: "my-client" },
    });
    store.getState().dispose();
  });

  it.each(["Gmail", "Outlook"])("guides custom %s setup without starting authorization or losing input", async (provider) => {
    const { store, calls } = await renderLivePage(true, "User.Read Mail.ReadBasic");
    fireEvent.click(await screen.findByText("Add " + provider));
    fireEvent.click(screen.getByText("Use your own OAuth client"));
    fireEvent.change(screen.getByLabelText("Client ID"), { target: { value: "keep-me" } });
    fireEvent.click(within(screen.getByTestId("custom-oauth-help")).getByRole("button", { name: provider + " setup guide" }));
    const guide = within(await screen.findByTestId(provider.toLowerCase() + "-setup-guide"));
    expect(guide.getByText(provider === "Gmail" ? "Open Gmail API library ↗" : "Open Microsoft Entra ↗")).toBeVisible();
    fireEvent.click(guide.getByText("Next"));
    if (provider === "Gmail") fireEvent.click(guide.getByText("Next"));
    expect(await guide.findByText("https://box.example.test/api/connections/oauth/callback")).toBeVisible();
    expect(guide.getByText("Copy redirect URI")).toBeVisible();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByLabelText("Client ID")).toHaveValue("keep-me");
    expect(calls.some((c) => c.path === "/api/connections/oauth/start")).toBe(false);
    store.getState().dispose();
  });

  it("blocks unexpected Outlook calendar access from older servers", async () => {
    const { store } = await renderLivePage(true, "User.Read Mail.Read Calendars.ReadWrite offline_access");
    fireEvent.click(await screen.findByText("Add Outlook"));
    fireEvent.click(screen.getByTestId("connect-continue"));
    expect((await screen.findAllByText(/did not match your choices/)).length).toBeGreaterThan(0);
    expect(screen.queryByTestId("connect-step-sign-in")).toBeNull();
    store.getState().dispose();
  });

  it("keeps keyboard focus while typing an email label and restores it on Escape", async () => {
    const { store } = await renderLivePage(true);
    const opener = await screen.findByRole("button", { name: "Add Gmail" });
    opener.focus();
    fireEvent.click(opener);
    const label = await screen.findByPlaceholderText("e.g. Work Gmail");
    await waitFor(() => expect(screen.getByTestId("connect-flow").contains(document.activeElement)).toBe(true));
    label.focus();
    for (const value of ["W", "Wo", "Work"]) {
      fireEvent.change(label, { target: { value } });
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(label).toHaveFocus();
    }
    fireEvent.keyDown(label, { key: "Escape" });
    expect(opener).toHaveFocus();
    store.getState().dispose();
  });

  it("manages a direct mailbox from Settings and opens the IMAP form without adding AI accounts", async () => {
    const { store, calls } = await renderLivePage(true);
    expect(await screen.findAllByText("alex@example.com")).toHaveLength(1);
    expect(screen.queryByText("Add Codex")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Manage alex@example.com" }));
    expect(await screen.findByTestId("connection-detail-back")).toHaveTextContent("Email accounts");
    await waitFor(() => expect(calls.some((c) => c.path === "/api/connections/gmail%3Awork")).toBe(true));
    fireEvent.click(screen.getByTestId("connection-detail-back"));
    fireEvent.click(screen.getByText("Add IMAP"));
    expect(await screen.findByTestId("imap-username")).toBeInTheDocument();
    store.getState().dispose();
  });

  it("walks from a Gmail alert through direct setup without starting another sign-in", async () => {
    const { store, calls } = await renderLivePage();
    const banner = await screen.findByTestId("connections-needs-banner");
    fireEvent.click(within(banner).getByRole("button", { name: "Gmail setup guide" }));
    const guide = within(await screen.findByTestId("gmail-setup-guide"));
    expect(guide.getByText("Direct connection · Work Gmail")).toBeInTheDocument();
    expect(guide.getByText(/Enable the Gmail API/)).toBeInTheDocument();
    fireEvent.click(guide.getByRole("button", { name: "Next" }));
    expect(guide.getByText(/Test users/)).toBeInTheDocument();
    fireEvent.click(guide.getByRole("button", { name: "Next" }));
    expect(await guide.findByText("https://box.example.test/api/connections/oauth/callback")).toBeInTheDocument();
    fireEvent.click(guide.getByRole("button", { name: "Next" }));
    expect(guide.getByText(/Client secret/)).toBeInTheDocument();
    fireEvent.click(guide.getByRole("button", { name: "Back" }));
    expect(guide.getByRole("button", { name: "Copy redirect URI" })).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByTestId("gmail-setup-guide")).toBeNull();
    expect(calls.some((c) => c.method === "POST" && c.path.includes("/connections/"))).toBe(false);
    store.getState().dispose();
  });

  it("renders real KPIs, Space filters, Chrome discovery, ledger-ranked suggestions, and detail controls", async () => {
    const { store, calls } = await renderLivePage();
    await waitFor(() => expect(screen.getByTestId("connections-stat-actions")).toHaveTextContent("22actions this week"));
    expect(screen.getByTestId("connections-stat-unapproved")).toHaveTextContent("0sent without your OK");
    expect(screen.getByTestId("connections-space-filter")).toBeInTheDocument();
    expect(screen.getByTestId("connections-needs-banner")).toHaveTextContent("Work Gmail");
    expect(screen.getByTestId("discovered-chrome-profile-chrome-Profile 2")).toHaveTextContent("Side Project");
    expect(screen.getByText("3 refused messaging lookups this week")).toBeInTheDocument();
    expect(screen.getByTestId("connections-starter-prompts")).toHaveTextContent("Summarize unread mail");

    // Pair discovered Chrome profile
    fireEvent.click(within(screen.getByTestId("discovered-chrome-profile-chrome-Profile 2")).getByRole("button", { name: "Pair" }));
    await waitFor(() => expect(calls.some((c) => c.path === "/api/chrome" && c.method === "POST")).toBe(true));

    // Open live ConnectionDetail
    fireEvent.click(screen.getByTestId("connection-tile-gmail:work"));
    expect(await screen.findByTestId("connection-detail-impact")).toHaveTextContent("Check inbox replies");
    expect(await screen.findByTestId("ledger-inbound-1")).toHaveTextContent("via inb_desk");

    // Fixed-core group omits "Allow"
    const sendRow = screen.getByTestId("permission-group-send");
    fireEvent.click(within(sendRow).getByRole("combobox"));
    expect(screen.queryByRole("option", { name: "Allow" })).toBeNull();
    fireEvent.click(screen.getByRole("option", { name: "Never" }));
    await waitFor(() =>
      expect(calls.some((c) => c.method === "PATCH" && (c.body as { groups?: { send?: string } })?.groups?.send === "never")).toBe(true),
    );

    // Space toggle, Pause/Resume, Snooze, and Reauth (multi-poll pending -> completed)
    fireEvent.click(screen.getByTestId("connection-space-1"));
    await waitFor(() =>
      expect(calls.some((c) => c.method === "PATCH" && Array.isArray((c.body as { spaces?: number[] })?.spaces))).toBe(true),
    );

    fireEvent.click(screen.getByTestId("connection-detail-snooze"));
    await waitFor(() =>
      expect(calls.some((c) => c.method === "PATCH" && Boolean((c.body as { snoozedUntil?: string })?.snoozedUntil))).toBe(true),
    );

    fireEvent.click(screen.getByTestId("connection-detail-signin"));
    await waitFor(() => expect(calls.filter((c) => c.path === "/api/connections/flows/reauth-1").length).toBeGreaterThanOrEqual(2), {
      timeout: 5000,
    });

    fireEvent.click(screen.getByTestId("connection-detail-pause-toggle"));
    await waitFor(() => expect(screen.getByTestId("connection-detail-resume")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("connection-detail-resume"));
    await waitFor(() => expect(screen.queryByTestId("connection-detail-resume")).toBeNull());

    fireEvent.click(screen.getByTestId("connection-detail-disconnect"));
    fireEvent.click(screen.getByTestId("connection-detail-disconnect-confirm"));
    await waitFor(() => expect(calls.some((c) => c.method === "DELETE" && c.path === "/api/connections/gmail%3Awork")).toBe(true));
    store.getState().dispose();
  }, 15000);

  it("handles Browse requests, Inbound /mcp/external grants, OAuth, IMAP, Codex, and outbound MCP probe/add", async () => {
    const { store, calls } = await renderLivePage();
    fireEvent.click(await screen.findByTestId("connections-tab-browse"));

    // Requested by you create + withdraw
    fireEvent.click(await screen.findByTestId("connections-cat-requested"));
    expect(await screen.findByTestId("connector-request-row-1")).toHaveTextContent("Strava");
    fireEvent.change(screen.getByTestId("connector-request-name"), { target: { value: "Linear" } });
    fireEvent.click(screen.getByTestId("connector-request-submit"));
    await waitFor(() => expect(screen.getByTestId("connector-request-row-2")).toHaveTextContent("Linear"));
    fireEvent.click(screen.getByTestId("connector-request-withdraw-2"));
    await waitFor(() => expect(screen.queryByTestId("connector-request-row-2")).toBeNull());

    // AI category -> Inbound /mcp/external dialog (no placeholder toast)
    fireEvent.click(screen.getByTestId("connections-cat-ai_models"));
    expect(await screen.findByTestId("connections-use-elsewhere")).toHaveTextContent("Memory sharing off");
    fireEvent.click(screen.getByTestId("connections-use-elsewhere-btn"));
    expect(await screen.findByTestId("inbound-mcp-resource")).toHaveTextContent("https://box.example.test/mcp/external");

    // External memory sharing defaults strictly OFF with per-Space opt-in switches disabled
    const masterSwitch = within(screen.getByTestId("inbound-memory-master")).getByRole("switch");
    expect(masterSwitch).toHaveAttribute("aria-checked", "false");
    const personalSpaceSwitch = within(screen.getByTestId("inbound-memory-space-1")).getByRole("switch");
    expect(personalSpaceSwitch).toBeDisabled();
    fireEvent.click(masterSwitch);
    await waitFor(() => expect(masterSwitch).toHaveAttribute("aria-checked", "true"));
    expect(personalSpaceSwitch).not.toBeDisabled();
    fireEvent.click(personalSpaceSwitch);
    await waitFor(() => expect(personalSpaceSwitch).toHaveAttribute("aria-checked", "true"));
    expect(
      calls.some(
        (c) =>
          c.method === "PUT" &&
          c.path === "/api/connections/inbound/memory" &&
          JSON.stringify(c.body) === JSON.stringify({ externalMemoryEnabled: true, allowedSpaces: [1] }),
      ),
    ).toBe(true);

    // Per-app memory permission picker defaults to Off, sends memory scopes when selected
    const picker = screen.getByTestId("inbound-mcp-memory-picker");
    expect(within(picker).getByRole("radio", { name: "Off" })).toHaveAttribute("aria-checked", "true");
    expect(await screen.findByTestId("inbound-mcp-memory-badge-10")).toHaveTextContent("Memory: Off");

    fireEvent.change(screen.getByTestId("inbound-mcp-name"), { target: { value: "Cursor" } });
    fireEvent.click(within(picker).getByRole("radio", { name: "Read & write" }));
    fireEvent.click(screen.getByTestId("inbound-mcp-create"));
    expect(await screen.findByTestId("inbound-access-token")).toHaveTextContent("os_live_secret_once");
    expect(await screen.findByTestId("inbound-mcp-memory-badge-11")).toHaveTextContent("Memory: Read & write");
    expect(
      calls.some(
        (c) =>
          c.method === "POST" &&
          c.path === "/api/connections/inbound" &&
          Array.isArray((c.body as { scopes?: string[] }).scopes) &&
          (c.body as { scopes: string[] }).scopes.includes("memory:read") &&
          (c.body as { scopes: string[] }).scopes.includes("memory:write"),
      ),
    ).toBe(true);

    // Picker resets to Off after creating a grant; test Read only and Off creations too.
    expect(within(picker).getByRole("radio", { name: "Off" })).toHaveAttribute("aria-checked", "true");
    fireEvent.change(screen.getByTestId("inbound-mcp-name"), { target: { value: "ReaderBot" } });
    fireEvent.click(within(picker).getByRole("radio", { name: "Read only" }));
    fireEvent.click(screen.getByTestId("inbound-mcp-create"));
    expect(await screen.findByTestId("inbound-mcp-memory-badge-12")).toHaveTextContent("Memory: Read only");
    expect(
      calls.some(
        (c) =>
          c.method === "POST" &&
          c.path === "/api/connections/inbound" &&
          (c.body as { name?: string }).name === "ReaderBot" &&
          (c.body as { scopes: string[] }).scopes.includes("memory:read") &&
          !(c.body as { scopes: string[] }).scopes.includes("memory:write"),
      ),
    ).toBe(true);

    fireEvent.change(screen.getByTestId("inbound-mcp-name"), { target: { value: "NoMemBot" } });
    fireEvent.click(screen.getByTestId("inbound-mcp-create"));
    expect(await screen.findByTestId("inbound-mcp-memory-badge-13")).toHaveTextContent("Memory: Off");
    expect(
      calls.some(
        (c) =>
          c.method === "POST" &&
          c.path === "/api/connections/inbound" &&
          (c.body as { name?: string }).name === "NoMemBot" &&
          !(c.body as { scopes: string[] }).scopes.some((s) => s.startsWith("memory:")),
      ),
    ).toBe(true);

    fireEvent.click(screen.getByTestId("inbound-mcp-revoke-10"));
    await waitFor(() => expect(calls.some((c) => c.method === "DELETE" && c.path === "/api/connections/inbound/10")).toBe(true));
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(await screen.findByTestId("connections-use-elsewhere")).toHaveTextContent("Memory sharing: 1 Space");

    // Live Codex sign-in inside ConnectFlowDialog
    fireEvent.click(within(screen.getByTestId("connection-ai-codex")).getByRole("button", { name: "Connect" }));
    fireEvent.click(await screen.findByTestId("engine-signin-start"));
    expect(await screen.findByTestId("engine-signin-code")).toHaveTextContent("CODE-7788");
    await waitFor(() => expect(screen.getByTestId("engine-signin-ready")).toBeInTheDocument(), { timeout: 3000 });
    fireEvent.keyDown(document, { key: "Escape" });

    // Live OAuth flow (Slack)
    fireEvent.click(screen.getByTestId("connections-cat-messaging"));
    fireEvent.click(screen.getByTestId("connection-row-slack"));
    fireEvent.click(await screen.findByText("Use your own OAuth client"));
    expect(screen.getByText("/api/connections/oauth/callback")).toBeInTheDocument();
    fireEvent.click(screen.getByText("Hide custom OAuth client"));
    expect(screen.queryByText("/api/connections/oauth/callback")).toBeNull();
    fireEvent.click(await screen.findByTestId("connect-continue"));
    expect(await screen.findByTestId("connect-step-connected", undefined, { timeout: 3500 })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));

    // Live IMAP connect
    fireEvent.click(screen.getByTestId("connections-cat-mail_calendar"));
    fireEvent.click(screen.getByTestId("connection-row-imap"));
    fireEvent.change(await screen.findByTestId("imap-username"), { target: { value: "me@example.com" } });
    fireEvent.change(screen.getByTestId("imap-password"), { target: { value: "app-pw" } });
    fireEvent.click(screen.getByTestId("connect-continue"));
    expect(await screen.findByText("Found 4 mailboxes")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));

    // Live outbound MCP probe + add (201 ready with API key) & stdio confirmInstall guard
    fireEvent.click(screen.getByTestId("connections-add-mcp"));
    fireEvent.change(screen.getByTestId("add-mcp-address"), { target: { value: "https://mcp.acme.dev/mcp" } });
    fireEvent.click(screen.getByTestId("add-mcp-probe"));
    expect(await screen.findByText("Acme MCP")).toBeInTheDocument();
    fireEvent.change(screen.getByTestId("add-mcp-api-key"), { target: { value: "vault-k" } });
    fireEvent.click(screen.getByTestId("add-mcp-submit"));
    await waitFor(() =>
      expect(calls.some((c) => c.path === "/api/connections/mcp" && (c.body as { apiKey?: string })?.apiKey === "vault-k")).toBe(true),
    );

    // Stdio confirmInstall guard
    fireEvent.click(screen.getByTestId("connections-add-mcp"));
    fireEvent.change(screen.getByTestId("add-mcp-address"), { target: { value: "npx -y @acme/mcp-notes" } });
    fireEvent.click(screen.getByTestId("add-mcp-signin-none"));
    expect(screen.getByTestId("add-mcp-submit")).toBeDisabled();
    fireEvent.click(within(screen.getByTestId("add-mcp-confirm-install")).getByRole("checkbox"));
    expect(screen.getByTestId("add-mcp-submit")).not.toBeDisabled();
    store.getState().dispose();
  }, 15000);
});
