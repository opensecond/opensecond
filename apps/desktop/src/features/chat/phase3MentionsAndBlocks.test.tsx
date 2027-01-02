import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { AgentRow, ChatMsg, MessageBlock } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { Composer } from "./Composer.tsx";
import { MessageBlocks } from "./MessageBlocks.tsx";
import { MessageBubble } from "./MessageBubble.tsx";

beforeEach(async () => {
  await enableAgentsPluginForTest();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetDesktopKernelForTests();
});

function createTestStore(overrides?: { agents?: AgentRow[]; machines?: Record<string, string | null>; client?: OpenSecondApiClient }) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  const base = store.getState().state!;
  store.setState({
    connectionMode: overrides?.client ? "live" : "preview",
    getClient: () => overrides?.client ?? null,
    state: {
      ...base,
      agents: overrides?.agents ?? base.agents,
      machines: overrides?.machines ?? base.machines,
    },
  });
  return store;
}

function renderWithStore(store: ReturnType<typeof createTestStore>, node: React.ReactNode) {
  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

describe("Phase 3B desktop mentions, hatching, move-device, and inline blocks", () => {
  it("renders 60+ compact 32px scrollable @ mention candidates with pinned + New bot footer and allows @ in direct rooms", async () => {
    const manyAgents: AgentRow[] = Array.from({ length: 65 }, (_, i) => ({
      id: `bot-${i + 1}`,
      name: `Bot ${String(i + 1).padStart(2, "0")}`,
      principal: "",
      room: 100 + i,
      dmRoomId: 100 + i,
      enabled: true,
      pendingApprovals: 0,
    }));
    const store = createTestStore({ agents: manyAgents });
    const base = store.getState().state!;
    store.setState({
      state: {
        ...base,
        rooms: [
          ...(base.rooms ?? []),
          {
            id: 101,
            name: "Bot 01",
            kind: "direct",
            space: 1,
            unread: 0,
            needs: 0,
            busy: false,
            active: true,
            agents: [{ agent: "bot-1", mode: "active", lanePolicy: "per_channel", role: "member", name: "Bot 01" }],
          },
        ],
      },
    });

    renderWithStore(store, <Composer roomId={101} roomName="Bot 01" isWorking={false} voiceSupported={false} />);

    expect(screen.getByTestId("composer-mention")).toBeInTheDocument();
    const input = screen.getByTestId<HTMLTextAreaElement>("composer-input");
    fireEvent.change(input, { target: { value: "@", selectionStart: 1 } });

    const listbox = await screen.findByTestId("mention-typeahead");
    const options = within(listbox).getAllByRole("option");
    expect(options.length).toBeGreaterThanOrEqual(65);
    expect(options[0]!.className).toContain("h-8");
    expect(listbox.className).toContain("max-h-[260px]");
    expect(listbox.className).toContain("overflow-y-auto");
    expect(within(listbox).getByTestId("mention-new-bot-btn")).toBeInTheDocument();
  });

  it("opens lazy HatchBotDialog from + New bot, submits POST /api/agents/hatch, and navigates to hatched DM", async () => {
    const post = vi.fn().mockResolvedValue({
      agent: { id: "churn-watch", name: "Churn Watch", principal: "", room: 77, dmRoomId: 77, enabled: true, pendingApprovals: 0 },
      dmRoomId: 77,
      block: {
        agentId: "churn-watch",
        name: "Churn Watch",
        avatar: "C",
        accent: "#2563EB",
        purpose: "Watch my Stripe account and alert me on churn",
        dmRoomId: 77,
        suggestedConnector: "stripe",
      },
    });
    const mockClient = {
      transport: { post },
      resolveUrl: (p: string) => `http://localhost${p}`,
      getAccessToken: () => "tok",
      getState: vi.fn().mockRejectedValue(new Error("skip refresh")),
    } as unknown as OpenSecondApiClient;

    const store = createTestStore({ client: mockClient });
    await enableAgentsPluginForTest(store);
    const navSpy = vi.spyOn(store.getState(), "navigate");
    renderWithStore(store, <Composer roomId={2} roomName="Desktop Shell" isWorking={false} voiceSupported={false} />);

    const input = screen.getByTestId<HTMLTextAreaElement>("composer-input");
    fireEvent.change(input, { target: { value: "@", selectionStart: 1 } });
    const newBotBtn = await screen.findByTestId("mention-new-bot-btn");
    fireEvent.click(newBotBtn);

    const dialog = await screen.findByTestId("hatch-bot-dialog");
    expect(screen.getByText("New bot")).toBeInTheDocument();
    expect(screen.getByText("What should your new bot do?")).toBeInTheDocument();
    const chips = within(dialog).getAllByTestId("hatch-suggestion-chip");
    expect(chips).toHaveLength(3);
    fireEvent.click(chips[0]!);
    fireEvent.click(screen.getByTestId("hatch-bot-submit"));

    await waitFor(() =>
      expect(post).toHaveBeenCalledWith(
        "agents/hatch",
        expect.objectContaining({
          prompt: chips[0]!.textContent,
          roomId: 2,
        }),
        expect.anything(),
      ),
    );

    const result = await screen.findByTestId("hatch-bot");
    expect(result).toHaveTextContent("Churn Watch");
    expect(within(result).getByTestId("hatch-bot-connect")).toBeInTheDocument();
    expect(within(result).getByTestId("hatch-bot-later")).toBeInTheDocument();

    fireEvent.click(within(result).getByTestId("hatch-bot-open-chat"));
    expect(navSpy).toHaveBeenCalledWith({ kind: "room", roomId: 77 });
  });

  it("opens lazy MoveDeviceDialog from header device pill on non-Main room and posts /api/threads/{id}/move-device", async () => {
    const post = vi.fn().mockResolvedValue({
      threadId: 2,
      previousDevice: "server",
      targetDevice: "office-pc",
      quiescedTurn: false,
      handoverPending: false,
    });
    const mockClient = {
      transport: { post },
      resolveUrl: (p: string) => `http://localhost${p}`,
      getAccessToken: () => "tok",
    } as unknown as OpenSecondApiClient;

    const store = createTestStore({
      client: mockClient,
      machines: { "office-pc": null, "backup-box": "offline" },
    });
    store.setState((s) => ({
      activeRoom: 2,
      route: { kind: "room", roomId: 2 },
      state: {
        ...s.state!,
        room: 2,
        rooms: (s.state?.rooms ?? []).map((r) => (r.id === 2 ? { ...r, deviceIsCloud: true, deviceName: "Cloud", deviceOnline: true } : r)),
      },
    }));

    renderWithStore(store, <WorkspaceHeader isMac={false} />);

    const pill = screen.getByTestId("header-device-pill");
    expect(pill.tagName).toBe("BUTTON");
    expect(pill).toHaveTextContent("Cloud");
    fireEvent.click(pill);

    const dialog = await screen.findByTestId("move-device-dialog");
    expect(screen.getByText("Move this session to…")).toBeInTheDocument();
    expect(within(dialog).getByTestId("move-device-option-server")).toHaveTextContent("Always on");
    expect(within(dialog).getByTestId("move-device-option-office-pc")).toHaveTextContent("Online");
    expect(within(dialog).getByTestId("move-device-option-backup-box")).toHaveTextContent("offline");

    fireEvent.click(within(dialog).getByTestId("move-device-option-office-pc"));
    await waitFor(() => expect(post).toHaveBeenCalledWith("threads/2/move-device", { device: "office-pc" }));
    await waitFor(() => expect(screen.getByTestId("header-device-pill")).toHaveTextContent("office-pc"));
  });

  it("renders action_prompt, spawned_thread, and bot_hatched inline blocks in MessageBlocks", async () => {
    const post = vi.fn().mockResolvedValue({
      messageId: 42,
      actionId: "approve",
      block: { resolvedActionId: "approve", resolvedLabel: "Approved" },
    });
    const mockClient = {
      transport: { post },
      resolveUrl: (p: string) => `http://localhost${p}`,
      getAccessToken: () => "tok",
    } as unknown as OpenSecondApiClient;
    const store = createTestStore({ client: mockClient });
    const onNavigate = vi.fn();

    const blocks: MessageBlock[] = [
      {
        kind: "action_prompt",
        payload: {
          prompt: "Ship release notes now?",
          actions: [
            { id: "approve", label: "Send now", style: "primary" },
            { id: "skip", label: "Skip" },
          ],
        },
      },
      {
        kind: "spawned_thread",
        payload: {
          threadId: 55,
          title: "Audit retry headers",
          status: "running",
          agentName: "Scout",
        },
      },
      {
        kind: "bot_hatched",
        payload: {
          agentId: "pr-bot",
          name: "PR Reviewer",
          purpose: "Review open PRs every morning",
          dmRoomId: 88,
          suggestedConnector: "github",
        },
      },
    ];

    renderWithStore(store, <MessageBlocks blocks={blocks} roomId={2} messageId={42} onNavigate={onNavigate} onOpenExternal={vi.fn()} />);

    const actionCard = screen.getByTestId("action-prompt-block");
    expect(actionCard).toHaveTextContent("Ship release notes now?");
    fireEvent.click(within(actionCard).getByTestId("action-prompt-btn-approve"));
    await waitFor(() => expect(post).toHaveBeenCalledWith("messages/42/actions/approve", { label: "Send now" }));
    expect(await within(actionCard).findByTestId("action-prompt-resolved")).toHaveTextContent("Approved");

    const spawned = screen.getByTestId("spawned-thread-block");
    expect(spawned).toHaveTextContent("On it, in its own thread");
    expect(spawned).toHaveTextContent("Audit retry headers");
    expect(spawned).toHaveTextContent("running");
    expect(spawned).toHaveTextContent("Scout");
    fireEvent.click(spawned);
    expect(onNavigate).toHaveBeenCalledWith({ kind: "room", roomId: 55 });

    const hatched = screen.getByTestId("bot-hatched-block");
    expect(hatched).toHaveTextContent("PR Reviewer");
    fireEvent.click(within(hatched).getByTestId("bot-hatched-connect"));
    expect(onNavigate).toHaveBeenCalledWith({ kind: "connections" });
    fireEvent.click(within(hatched).getByTestId("bot-hatched-open-chat"));
    expect(onNavigate).toHaveBeenCalledWith({ kind: "room", roomId: 88 });
    fireEvent.click(within(hatched).getByTestId("bot-hatched-later"));
    expect(within(hatched).queryByTestId("bot-hatched-open-chat")).not.toBeInTheDocument();
  });

  it("renders tappable Remembered from attribution footer in MessageBubble and supports navigate or snippet toggle", () => {
    const store = createTestStore();
    const onNavigate = vi.fn();

    const msgWithRoom = {
      id: 201,
      mine: false,
      text: "Here is your invoice summary.",
      time: "10:00",
      at: "2026-12-31T10:00:00Z",
      recalledFrom: [{ roomId: 9, label: "Billing", snippet: "Stripe renewal is on the 15th." }],
    } as ChatMsg;

    const { rerender } = renderWithStore(
      store,
      <MessageBubble
        message={msgWithRoom}
        authorLabel="OpenSecond"
        isPinned={false}
        isHighlighted={false}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onNavigate={onNavigate}
        onOpenExternal={vi.fn()}
      />,
    );

    const line = screen.getByTestId("memory-attribution-line");
    expect(line).toHaveTextContent("Remembered from Billing");
    fireEvent.click(line);
    expect(onNavigate).toHaveBeenCalledWith({ kind: "room", roomId: 9 });

    const msgWithSnippetOnly = {
      ...msgWithRoom,
      id: 202,
      recalledFrom: [{ label: "Notes", snippet: "Customer prefers Tuesday check-ins." }, { label: "Calendar" }],
    } as ChatMsg;

    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <MessageBubble
              message={msgWithSnippetOnly}
              authorLabel="OpenSecond"
              isPinned={false}
              isHighlighted={false}
              onReply={vi.fn()}
              onJumpToMessage={vi.fn()}
              onPinToggle={vi.fn().mockResolvedValue(undefined)}
              onOpenReport={vi.fn()}
              onOpenTrace={vi.fn()}
              onNavigate={onNavigate}
              onOpenExternal={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const line2 = screen.getByTestId("memory-attribution-line");
    expect(line2).toHaveTextContent("Remembered from Notes +1");
    expect(screen.queryByTestId("memory-attribution-preview")).not.toBeInTheDocument();
    fireEvent.click(line2);
    expect(screen.getByTestId("memory-attribution-preview")).toHaveTextContent("Customer prefers Tuesday check-ins.");
  });
});
