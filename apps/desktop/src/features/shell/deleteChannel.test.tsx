import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { OpenSecondApiClient } from "@/api/client.ts";
import type { OpenSecondState } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ContextTabView } from "@/features/chat/sidebar/ContextTabView.tsx";
import { SettingsPrivacyPane } from "@/features/settings/SettingsPrivacyUpdatesShortcutsPanes.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { WorkspaceHeader } from "./WorkspaceHeader.tsx";

function baseState(): OpenSecondState {
  return {
    on: true,
    pending: 0,
    room: 1,
    busy: false,
    live: null,
    unread: false,
    chat: [],
    earlier: false,
    rooms: [
      { id: 1, name: "Main", project: null, unread: 0, needs: 0, busy: false, active: true, status: "active" },
      { id: 2, name: "general", project: 10, unread: 0, needs: 0, busy: false, active: true, status: "active" },
      { id: 7, name: "Helper", project: 11, unread: 0, needs: 0, busy: false, active: true, status: "active" },
      { id: 9, name: "old-notes", project: 12, unread: 0, needs: 0, busy: false, active: false, status: "archived" },
    ],
    agents: [
      { id: "main", name: "Lead", principal: "", room: 1, enabled: true, pendingApprovals: 0 },
      { id: "helper", name: "Helper", principal: "", room: 7, enabled: true, pendingApprovals: 0 },
    ],
  };
}

describe("Delete channel desktop UI", () => {
  it("hides Delete channel on Main and configured agent 1:1 rooms, and shows it with confirmation on regular channels", async () => {
    const user = userEvent.setup();
    const deleteCalls: string[] = [];
    const fetchMock: typeof fetch = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      if (method === "DELETE" && url.includes("/api/rooms/")) {
        deleteCalls.push(`${method} ${new URL(url).pathname}`);
        return Promise.resolve(
          new Response(JSON.stringify({ ok: true }), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      }
      return Promise.resolve(new Response(JSON.stringify(baseState()), { status: 200, headers: { "Content-Type": "application/json" } }));
    });

    const apiClient = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "tok",
      fetchImpl: fetchMock,
    });
    const store = createWorkspaceStore({
      fetchImpl: fetchMock,
      initialRoute: { kind: "room", roomId: 1 },
    });
    store.setState({
      connectionMode: "live",
      activeUrl: "http://127.0.0.1:18990",
      activeRoom: 1,
      route: { kind: "room", roomId: 1 },
      state: baseState(),
      getClient: () => apiClient,
    });

    const { rerender } = render(
      <ThemeProvider>
        <WorkspaceStoreProvider value={store}>
          <ToastProvider>
            <WorkspaceHeader isMac />
            <ContextTabView roomId={1} roomName="Main" threads={[]} onOpenExternal={vi.fn()} />
          </ToastProvider>
        </WorkspaceStoreProvider>
      </ThemeProvider>,
    );

    // Main has no delete action in header menu or Context tab.
    await user.click(screen.getByTestId("room-actions-trigger"));
    expect(screen.queryByRole("menuitem", { name: /Delete channel/i })).not.toBeInTheDocument();
    expect(screen.queryByTestId("context-delete-channel")).not.toBeInTheDocument();
    await user.keyboard("{Escape}");

    // Configured agent primary room (id 7) also hides delete everywhere.
    store.setState({ activeRoom: 7, route: { kind: "room", roomId: 7 } });
    rerender(
      <ThemeProvider>
        <WorkspaceStoreProvider value={store}>
          <ToastProvider>
            <WorkspaceHeader isMac />
            <ContextTabView roomId={7} roomName="Helper" threads={[]} onOpenExternal={vi.fn()} />
          </ToastProvider>
        </WorkspaceStoreProvider>
      </ThemeProvider>,
    );
    await user.click(screen.getByTestId("room-actions-trigger"));
    expect(screen.queryByRole("menuitem", { name: /Delete channel/i })).not.toBeInTheDocument();
    expect(screen.queryByTestId("context-delete-channel")).not.toBeInTheDocument();
    await user.keyboard("{Escape}");

    // Regular channel (id 2) shows delete action; cancelling leaves room intact; confirming removes it and switches to Main.
    store.setState({ activeRoom: 2, route: { kind: "room", roomId: 2 } });
    rerender(
      <ThemeProvider>
        <WorkspaceStoreProvider value={store}>
          <ToastProvider>
            <WorkspaceHeader isMac />
            <ContextTabView roomId={2} roomName="general" threads={[]} onOpenExternal={vi.fn()} />
          </ToastProvider>
        </WorkspaceStoreProvider>
      </ThemeProvider>,
    );

    await user.click(screen.getByTestId("context-delete-channel"));
    expect(screen.getByTestId("delete-channel-dialog")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(deleteCalls).toEqual([]);
    expect(store.getState().state?.rooms?.some((r) => r.id === 2)).toBe(true);

    await user.click(screen.getByTestId("room-actions-trigger"));
    await user.click(screen.getByRole("menuitem", { name: /Delete channel/i }));
    await user.click(await screen.findByTestId("delete-channel-confirm"));

    await waitFor(() => {
      expect(store.getState().state?.rooms?.some((r) => r.id === 2)).toBe(false);
    });
    expect(deleteCalls).toEqual(["DELETE /api/rooms/2"]);
    expect(store.getState().activeRoom).toBe(1);
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });
  });

  it("shows Delete button for archived deletable channels in SettingsPrivacyPane and omits it for protected rooms", async () => {
    const user = userEvent.setup();
    const state = baseState();
    state.rooms = [
      ...(state.rooms ?? []),
      { id: 7, name: "Helper", project: 11, unread: 0, needs: 0, busy: false, active: false, status: "archived" },
    ].filter((r, i, arr) => arr.findIndex((x) => x.id === r.id && x.active === r.active) === i);
    state.rooms = state.rooms.filter((r) => !(r.id === 7 && r.active));

    const store = createWorkspaceStore({ initialRoute: { kind: "settings", pane: "privacy" } });
    store.setState({ connectionMode: "preview", state });

    render(
      <ThemeProvider>
        <WorkspaceStoreProvider value={store}>
          <ToastProvider>
            <SettingsPrivacyPane />
          </ToastProvider>
        </WorkspaceStoreProvider>
      </ThemeProvider>,
    );

    expect(screen.queryByTestId("delete-archived-room-7")).not.toBeInTheDocument();
    expect(screen.getByTestId("delete-archived-room-9")).toBeInTheDocument();

    await user.click(screen.getByTestId("delete-archived-room-9"));
    expect(screen.getByTestId("delete-channel-dialog")).toBeInTheDocument();
    await user.click(screen.getByTestId("delete-channel-confirm"));

    await waitFor(() => {
      expect(store.getState().state?.rooms?.some((r) => r.id === 9)).toBe(false);
    });
  });
});
