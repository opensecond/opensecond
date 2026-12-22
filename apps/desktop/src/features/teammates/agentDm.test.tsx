import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { Agent, SpaceView } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { openOrCreateAgentDm } from "./openAgentDm.ts";
import { TeammateWorkspace } from "./TeammateWorkspace.tsx";

afterEach(() => {
  cleanup();
});

const SPACES: SpaceView[] = [{ id: 1, name: "Personal", slug: "personal", kind: "personal", personal: true, createdAt: "" }];

describe("nullable dmRoomId and lazy agent DM creation (Desktop)", () => {
  it("lazily calls POST /api/agents/{id}/dm and opens the returned room when Chat is clicked on a headless agent", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const headless: Agent = {
      id: "researcher",
      name: "Researcher",
      principal: "owner",
      room: null,
      dmRoomId: null,
      homeSpace: 1,
      enabled: true,
      pendingApprovals: 0,
    };
    const openAgentDm = vi.fn().mockResolvedValue({ agentId: "researcher", dmRoomId: 77, created: true, threadId: null });
    const client = {
      listAgents: vi.fn().mockResolvedValue([headless]),
      listApprovers: vi.fn().mockResolvedValue([]),
      getTrustedRequesters: vi.fn().mockResolvedValue({ requesters: [] }),
      openAgentDm,
      getState: vi.fn().mockResolvedValue({
        room: 77,
        rooms: [{ id: 77, name: "Researcher", kind: "direct", unread: 0, needs: 0, busy: false, active: true }],
        agents: [{ ...headless, dmRoomId: 77, room: 77 }],
        issues: [],
      }),
      history: vi.fn().mockResolvedValue({ chat: [] }),
    } as unknown as OpenSecondApiClient;

    store.setState({
      connectionMode: "live",
      getClient: () => client,
      spaces: SPACES,
      spacesLoaded: true,
      state: {
        ...store.getState().state!,
        agents: [headless],
        rooms: [{ id: 1, name: "Main", kind: "direct", unread: 0, needs: 0, busy: false, active: true }],
      },
    });

    render(
      <ThemeProvider initialReducedMotion={true}>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <TeammateWorkspace initialAgentId="researcher" layout="split" />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const chatBtn = await screen.findByTestId("teammate-chat-researcher");
    fireEvent.click(chatBtn);

    await waitFor(() => {
      expect(openAgentDm).toHaveBeenCalledWith("researcher", {});
      expect(store.getState().activeRoom).toBe(77);
    });
  });

  it("supports spinning out a bounded Thread directly inside an agent DM", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const openAgentDm = vi.fn().mockResolvedValue({ agentId: "coder", dmRoomId: 42, created: false, threadId: 199 });
    store.setState({
      connectionMode: "live",
      getClient: () =>
        ({
          openAgentDm,
          getState: vi.fn().mockResolvedValue({
            room: 42,
            rooms: [
              { id: 42, name: "Coder", kind: "direct", unread: 0, needs: 0, busy: false, active: true },
              { id: 199, name: "Fix retries", kind: "bounded", parent: 42, unread: 0, needs: 0, busy: false, active: true },
            ],
            agents: [],
            issues: [],
          }),
          history: vi.fn().mockResolvedValue({ chat: [] }),
        }) as unknown as OpenSecondApiClient,
      state: {
        ...store.getState().state!,
        rooms: [{ id: 42, name: "Coder", kind: "direct", unread: 0, needs: 0, busy: false, active: true }],
      },
    });

    const res = await openOrCreateAgentDm(
      store,
      { id: "coder", name: "Coder", dmRoomId: 42, room: 42 },
      { spinOutThread: { title: "Fix retries", assignToSelf: true } },
    );

    expect(openAgentDm).toHaveBeenCalledWith("coder", { spinOutThread: { title: "Fix retries", assignToSelf: true } });
    expect(res?.threadId).toBe(199);
  });
});
