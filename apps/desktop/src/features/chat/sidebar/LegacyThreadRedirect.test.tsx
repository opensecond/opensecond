import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { SessionRouteRedirect, TaskRouteRedirect } from "./LegacyThreadRedirect.tsx";
import { resetRoomSidebar, roomSidebarStore } from "./roomSidebarStore.ts";

afterEach(() => {
  cleanup();
  resetRoomSidebar();
});

describe("LegacyThreadRedirect", () => {
  it("redirects legacy task routes straight into the unified ThreadPane expanded", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    render(
      <WorkspaceStoreProvider value={store}>
        <TaskRouteRedirect taskId={204} />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      const sb = roomSidebarStore.getState();
      expect(sb.expanded).toBe(true);
      const activeRoom = store.getState().activeRoom;
      expect(sb.rooms[activeRoom]?.activeThreadId).toBe("task:204");
      expect(store.getState().route.kind).toBe("room");
    });
  });

  it("redirects legacy session routes straight into the unified ThreadPane expanded", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    render(
      <WorkspaceStoreProvider value={store}>
        <SessionRouteRedirect sessionId="r-demo02" />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      const sb = roomSidebarStore.getState();
      expect(sb.expanded).toBe(true);
      const activeRoom = store.getState().activeRoom;
      expect(sb.rooms[activeRoom]?.activeThreadId).toBe("session:r-demo02");
      expect(store.getState().route.kind).toBe("room");
    });
  });
});
