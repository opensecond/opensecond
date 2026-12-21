import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ConnectionView, ConnectorRoutingView, SpaceView } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { ConnectionsPage } from "./ConnectionsPage.tsx";
import { resetPreviewMultiAccount } from "./previewMultiAccount.ts";

beforeEach(() => {
  resetPreviewMultiAccount();
});

afterEach(() => {
  cleanup();
});

function renderPreview() {
  const store = createWorkspaceStore({ demoMode: "preview" });
  store.setState({ connectionMode: "preview" });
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

function renderLiveMock(clientMock: Partial<OpenSecondApiClient>) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    getClient: () => clientMock as OpenSecondApiClient,
  });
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

describe("F1 · Apps By-Space and By-App", () => {
  it("switches between All, By space, and By app views and opens Edit space + New space", async () => {
    renderPreview();
    expect(await screen.findByTestId("apps-view-all")).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(screen.getByTestId("apps-view-space"));
    const grid = await screen.findByTestId("apps-by-space-grid");
    expect(within(grid).getByTestId("space-card-1")).toHaveTextContent("Personal");
    expect(within(grid).getByTestId("space-card-1")).toHaveTextContent("82% used");
    expect(within(grid).getByTestId("space-card-2")).toHaveTextContent("Northwind");
    expect(within(grid).getByTestId("space-card-2")).toHaveTextContent("14% used");
    expect(within(grid).getByTestId("space-card-3")).toHaveTextContent("Studio North");
    expect(within(grid).getByTestId("space-card-1")).toHaveTextContent("Toronto trip");

    // Edit space updates the card title in place.
    fireEvent.click(screen.getByTestId("space-card-edit-3"));
    const editDialog = await screen.findByTestId("edit-space-dialog");
    fireEvent.change(within(editDialog).getByTestId("edit-space-name"), { target: { value: "North Studio" } });
    fireEvent.click(within(editDialog).getByTestId("edit-space-save"));
    await waitFor(() => expect(screen.getByTestId("space-card-3")).toHaveTextContent("North Studio"));

    // + New space opens CreateSpaceDialog.
    fireEvent.click(screen.getByTestId("apps-new-space"));
    expect(await screen.findByTestId("create-space-dialog")).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });

    // By app groups both Gmail accounts together.
    fireEvent.click(screen.getByTestId("apps-view-app"));
    const gmailGroup = await screen.findByTestId("app-group-gmail");
    expect(gmailGroup).toHaveTextContent("2 accounts");
    expect(gmailGroup).toHaveTextContent("Personal");
    expect(gmailGroup).toHaveTextContent("Work");
    expect(gmailGroup).toHaveTextContent("Default");
  });
});

describe("C1–C3 · Multi-account Gmail (preview)", () => {
  it("opens Gmail multi-account view, reorders default via button & drag, edits routing, drills down to C2, and adds a second account (C3)", async () => {
    renderPreview();
    fireEvent.click(await screen.findByTestId("connection-tile-gmail"));

    // C1 unified view
    const view = await screen.findByTestId("multi-account-view-gmail");
    expect(view).toHaveTextContent("2 accounts");
    expect(view).toHaveTextContent("How it picks, in order");
    expect(view).toHaveTextContent("Kept apart");
    expect(screen.getByTestId("multi-account-card-gmail:personal")).toHaveAttribute("data-default", "true");

    // Keyboard/button reorder swaps Personal and Work.
    fireEvent.click(screen.getByTestId("move-up-gmail:work"));
    await waitFor(() => expect(screen.getByTestId("multi-account-card-gmail:work")).toHaveAttribute("data-default", "true"));

    // Drag-and-drop moves Personal back to top.
    const personalCard = screen.getByTestId("multi-account-card-gmail:personal");
    const workCard = screen.getByTestId("multi-account-card-gmail:work");
    fireEvent.dragStart(personalCard);
    fireEvent.dragOver(workCard);
    fireEvent.drop(workCard);
    await waitFor(() => expect(screen.getByTestId("multi-account-card-gmail:personal")).toHaveAttribute("data-default", "true"));

    // Project mapping inline editor toggles open.
    fireEvent.click(screen.getByTestId("routing-project-defaults-toggle"));
    expect(screen.getByTestId("routing-project-editor")).toBeInTheDocument();

    // C2 drill-down via account card.
    fireEvent.click(screen.getByRole("button", { name: "Open Personal account" }));
    const detail = await screen.findByTestId("connection-detail");
    expect(detail).toHaveTextContent("Apps · Gmail · Personal account");
    expect(detail).toHaveTextContent("Ask me sends it to Needs you first");
    expect(detail).toHaveTextContent("Found the Air Canada booking and the fare hold");
    expect(detail).toHaveTextContent("Your data");

    // Pause / Resume toggle works.
    fireEvent.click(screen.getByTestId("connection-detail-pause-toggle"));
    expect(screen.getByTestId("connection-detail-pause-toggle")).toHaveTextContent("Resume");
    fireEvent.click(screen.getByTestId("connection-detail-pause-toggle"));
    expect(screen.getByTestId("connection-detail-pause-toggle")).toHaveTextContent("Pause");

    // Breadcrumb back to Gmail C1 view.
    fireEvent.click(screen.getByTestId("connection-detail-back-connector"));
    expect(await screen.findByTestId("multi-account-view-gmail")).toBeInTheDocument();

    // C3 add account wizard with custom label and starter rules.
    fireEvent.click(screen.getByTestId("multi-account-add-btn"));
    const dialog = await screen.findByTestId("add-second-account-dialog");
    expect(within(dialog).getByTestId("add-account-submit")).toHaveTextContent("Add Work account");
    fireEvent.click(within(dialog).getByTestId("add-account-label-custom-toggle"));
    fireEvent.change(within(dialog).getByTestId("add-account-custom-label"), { target: { value: "Family Hub" } });
    expect(within(dialog).getByTestId("add-account-submit")).toHaveTextContent("Add Family Hub account");
    fireEvent.click(within(dialog).getByTestId("starter-rule-copy-from"));
    fireEvent.click(within(dialog).getByTestId("add-account-submit"));

    await waitFor(() => expect(screen.getByTestId("multi-account-view-gmail")).toHaveTextContent("3 accounts"));
    expect(screen.getByTestId("multi-account-card-gmail:family-hub")).toBeInTheDocument();
  });
});

describe("C1–C3 · Live API routing & OAuth starter rules", () => {
  it("persists priority reorder via PUT /routing and starterRules via startOAuthConnection", async () => {
    const spaces: SpaceView[] = [
      { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" },
      { id: 2, name: "Studio North", kind: "shared", personal: false, createdAt: "2026-12-01T00:00:00Z" },
    ];
    const connections: ConnectionView[] = [
      {
        id: "gmail:personal",
        kind: "app",
        connector: "gmail",
        label: "Personal",
        account: "personal@example.com",
        spaces: [1],
        state: "connected",
        auth: "connected",
        groups: [
          { id: "read", label: "Read mail", policy: "allow", defaultPolicy: "allow" },
          { id: "send", label: "Send mail", policy: "ask", defaultPolicy: "ask", fixedCore: true },
        ],
        actionsThisWeek: 12,
      },
      {
        id: "gmail:work",
        kind: "app",
        connector: "gmail",
        label: "Work",
        account: "work@example.com",
        spaces: [2],
        state: "read_only",
        auth: "connected",
        groups: [
          { id: "read", label: "Read mail", policy: "allow", defaultPolicy: "allow" },
          { id: "send", label: "Send mail", policy: "never", defaultPolicy: "ask", fixedCore: true },
        ],
        actionsThisWeek: 7,
      },
    ];
    const initialRouting: ConnectorRoutingView = {
      connector: "gmail",
      priorityOrder: ["gmail:personal", "gmail:work"],
      replyUsesOriginal: true,
      projectDefaults: { "Studio North": "gmail:work" },
      whenUnsure: "ask",
    };

    const putConnectorRouting = vi
      .fn()
      .mockImplementation((_c: string, body: ConnectorRoutingView) => Promise.resolve({ ...body, connector: "gmail" }));
    const startOAuthConnection = vi.fn().mockResolvedValue({
      flowId: "flow-1",
      connectionId: "gmail:side",
      authorizeUrl: "https://example.com/auth",
      state: "pending",
      startedAt: "2026-12-20T12:00:00Z",
      expiresAt: "2026-12-20T12:10:00Z",
    });

    renderLiveMock({
      listSpaces: vi.fn().mockResolvedValue({ spaces }),
      listConnections: vi.fn().mockResolvedValue({
        connections,
        kpis: { connected: 2, needsYou: 0, actionsThisWeek: 19, sentWithoutOk: 0, sentUnderStandingOk: 0 },
      }),
      getConnectionsCatalog: vi.fn().mockResolvedValue({ space: 1, categories: [], entries: [] }),
      getConnectionsSuggestions: vi.fn().mockResolvedValue({ space: 1, recommendedConnectors: [], starterPrompts: [] }),
      listConnectorRequests: vi.fn().mockResolvedValue({ requests: [] }),
      listDiscoveredChromeProfiles: vi.fn().mockResolvedValue({ profiles: [] }),
      listInboundClients: vi.fn().mockResolvedValue({ clients: [], resource: "https://example.com/mcp" }),
      getInboundMemoryConfig: vi.fn().mockResolvedValue({ externalMemoryEnabled: false, allowedSpaces: [] }),
      getMacStatus: vi.fn().mockResolvedValue({ online: false, locked: false, idle: 0 }),
      listMachines: vi.fn().mockResolvedValue({ machines: [] }),
      listRunners: vi.fn().mockResolvedValue({ runners: [] }),
      followConnectionEvents: vi.fn().mockResolvedValue(undefined),
      getConnectorRouting: vi.fn().mockResolvedValue(initialRouting),
      putConnectorRouting,
      startOAuthConnection,
      getConnectionFlow: vi.fn().mockResolvedValue({
        flowId: "flow-1",
        connectionId: "gmail:side",
        authorizeUrl: "https://example.com/auth",
        state: "completed",
        startedAt: "2026-12-20T12:00:00Z",
        expiresAt: "2026-12-20T12:10:00Z",
      }),
    });

    fireEvent.click(await screen.findByTestId("connection-tile-gmail:personal"));
    await screen.findByTestId("multi-account-view-gmail");

    fireEvent.click(screen.getByTestId("move-up-gmail:work"));
    await waitFor(() =>
      expect(putConnectorRouting).toHaveBeenCalledWith(
        "gmail",
        expect.objectContaining({
          priorityOrder: ["gmail:work", "gmail:personal"],
          replyUsesOriginal: true,
          whenUnsure: "ask",
        }),
      ),
    );

    fireEvent.click(screen.getByTestId("multi-account-add-btn"));
    const dialog = await screen.findByTestId("add-second-account-dialog");
    fireEvent.click(within(dialog).getByTestId("add-account-label-side-project"));
    fireEvent.click(within(dialog).getByTestId("starter-rule-read-only"));
    fireEvent.click(within(dialog).getByTestId("add-account-submit"));

    await waitFor(() =>
      expect(startOAuthConnection).toHaveBeenCalledWith(
        expect.objectContaining({
          connector: "gmail",
          name: "side-project",
          label: "Side project",
          starterRules: "read_only",
        }),
      ),
    );
  });
});
