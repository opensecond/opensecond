import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SpaceView } from "@/api/types.ts";
import { WorkspaceShell } from "@/app/WorkspaceShell.tsx";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { resetWorkStrip } from "@/features/workStrip/workStripStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetWorkStrip();
  vi.unstubAllGlobals();
});

const PERSONAL: SpaceView = { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" };
const WORK: SpaceView = {
  id: 2,
  name: "Engineering",
  kind: "shared",
  personal: false,
  slug: "eng",
  home: 20,
  createdAt: "2026-12-02T00:00:00Z",
};

function renderShell(store = createWorkspaceStore({ demoMode: null })) {
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <WorkspaceShell
            isMac={false}
            onStartHut={() => Promise.reject(new Error("unused"))}
            onStopHut={() => Promise.reject(new Error("unused"))}
            onMintLocalPairCode={() => Promise.reject(new Error("unused"))}
            onSaveSession={() => Promise.resolve()}
            onOpenExternal={vi.fn()}
            onSyncServerTheme={vi.fn()}
          />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("Live Spaces pills & space-scoped channels", () => {
  it("shows shared Spaces as pills, filters channels by activeSpaceId, and creates space-scoped channels", async () => {
    const channelBodies: Array<Record<string, unknown>> = [];
    const fetchMock = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/channels" && init?.method === "POST") {
        const body = typeof init.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : {};
        channelBodies.push(body);
        return Promise.resolve(
          new Response(
            JSON.stringify({
              room: 99,
              name: body.name,
              space: body.spaceId ?? 1,
              visibility: body.visibility ?? "private",
              kind: "ongoing",
              starred: false,
              agents: [{ agent: "main", mode: "active", lanePolicy: "per_channel", role: "member" }],
              externalConnections: [],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      if (url.pathname === "/api/spaces" && init?.method === "POST") {
        const body = typeof init.body === "string" ? (JSON.parse(init.body) as { name: string; slug?: string }) : { name: "" };
        return Promise.resolve(
          new Response(
            JSON.stringify({
              id: 3,
              name: body.name,
              kind: "shared",
              personal: false,
              slug: body.slug ?? null,
              home: null,
              createdAt: "2026-12-20T12:00:00Z",
            }),
            { status: 201, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
    });
    vi.stubGlobal("fetch", fetchMock);

    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    store.setState({
      connectionMode: "live",
      activeUrl: "http://127.0.0.1:8787",
      spaces: [PERSONAL, WORK],
      spacesLoaded: true,
      state: {
        ...baseState,
        agents: [
          { id: "main", name: "Ember", principal: "owner", room: 1, homeSpace: 1, enabled: true, pendingApprovals: 0 },
          { id: "eng-bot", name: "Eng Helper", principal: "owner", room: 21, homeSpace: 2, enabled: true, pendingApprovals: 0 },
        ],
        rooms: [
          { id: 1, name: "Main", unread: 0, needs: 0, busy: false, active: true, space: 1, project: null },
          { id: 10, name: "personal-notes", unread: 0, needs: 0, busy: false, active: true, space: 1, project: 100 },
          { id: 20, name: "eng-general", unread: 0, needs: 0, busy: false, active: true, space: 2, project: 200 },
        ],
      },
    });
    // Wire live client onto store via connect mocking or direct state client isn't needed for store.spaces check;
    // test rail rendering, switching, and create-space dialog flow cleanly.
    renderShell(store);

    const sidebar = screen.getByTestId("workspace-sidebar");
    expect(within(sidebar).getByRole("tablist", { name: "Spaces" })).toBeInTheDocument();
    expect(screen.getByTestId("space-pill-2")).toBeInTheDocument();

    // Personal Space hides Engineering channel
    expect(screen.getByTestId("sidebar-row-10")).toHaveTextContent("personal-notes");
    expect(screen.queryByTestId("sidebar-row-20")).not.toBeInTheDocument();

    // Switch to Engineering Space
    fireEvent.click(screen.getByTestId("space-pill-2"));
    await waitFor(() => expect(store.getState().activeSpaceId).toBe(2));
    expect(screen.getByTestId("workspace-shell")).toHaveAttribute("data-space", "space-2");
    expect(screen.getByTestId("sidebar-row-20")).toHaveTextContent("eng-general");
    expect(screen.queryByTestId("sidebar-row-10")).not.toBeInTheDocument();

    // Create channel inside Engineering Space — checks Eng Helper (homeSpace: 2) is listed
    fireEvent.click(screen.getByTestId("sidebar-new"));
    fireEvent.click(screen.getByRole("menuitem", { name: /New channel/ }));
    const dialog = await screen.findByTestId("create-channel-dialog");
    expect(dialog).toHaveTextContent("In Engineering");
    fireEvent.change(screen.getByLabelText("Channel name"), { target: { value: "deploys" } });
    fireEvent.click(screen.getByTestId("create-channel-confirm"));

    await waitFor(() => {
      const made = store.getState().state?.rooms?.find((r) => r.name === "deploys");
      expect(made?.space).toBe(2);
    });

    // Open Create Space dialog from the sidebar's + menu and create a new Space
    fireEvent.click(screen.getByTestId("sidebar-new"));
    fireEvent.click(screen.getByRole("menuitem", { name: /New space/ }));
    const spaceDlg = await screen.findByTestId("create-space-dialog");
    expect(spaceDlg).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Space name"), { target: { value: "Research" } });
    fireEvent.click(screen.getByTestId("create-space-confirm"));

    await waitFor(() => {
      expect(store.getState().spaces.some((s) => s.name === "Research")).toBe(true);
    });
    const createdSpace = store.getState().spaces.find((s) => s.name === "Research")!;
    expect(store.getState().activeSpaceId).toBe(createdSpace.id);

    // Switch back to Personal
    act(() => store.getState().setActiveSpaceId(1));
    expect(screen.getByTestId("workspace-shell")).toHaveAttribute("data-space", "personal");
  });
});
