import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ScheduledMessageItem } from "@opensecond/client-sync/scheduledAndGestures";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { Composer } from "./Composer.tsx";
import { MessageList } from "./MessageList.tsx";
import { SendOptionsPopover } from "./SendOptionsPopover.tsx";

beforeEach(() => {
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    cb(0);
    return 1;
  });
  vi.stubGlobal("cancelAnimationFrame", () => {});
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function createLiveStore(transport: { get?: ReturnType<typeof vi.fn>; post?: ReturnType<typeof vi.fn>; del?: ReturnType<typeof vi.fn> }) {
  const store = createWorkspaceStore({ demoMode: null });
  const client = { transport } as unknown as OpenSecondApiClient;
  store.setState({
    connectionMode: "live",
    getClient: () => client,
  });
  return store;
}

function renderWithProviders(ui: React.ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  return render(
    <ThemeProvider initialReducedMotion>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

const sampleScheduled: ScheduledMessageItem[] = [
  {
    id: 42,
    roomId: 1,
    text: "Send evening status summary",
    deliverAt: "2026-12-31T17:00:00.000Z",
    status: "pending",
    createdAt: "2026-12-31T12:00:00.000Z",
  },
];

describe("Phase 5B-2 desktop Send Options (#6) and Pull-Back (#7)", () => {
  it("SendOptionsPopover shows Now / After this one / Tonight when busy, dispatches sendAt on Tonight, and cancels scheduled items", () => {
    const onSendWithMode = vi.fn();
    const onScheduleSend = vi.fn();
    const onCancelScheduled = vi.fn();
    const onClose = vi.fn();

    renderWithProviders(
      <SendOptionsPopover
        isBusy
        scheduled={sampleScheduled}
        onSendWithMode={onSendWithMode}
        onScheduleSend={onScheduleSend}
        onCancelScheduled={onCancelScheduled}
        onClose={onClose}
      />,
    );

    const popover = screen.getByTestId("send-options-popover");
    expect(within(popover).getByText("Now")).toBeInTheDocument();
    expect(within(popover).getByText("After this one")).toBeInTheDocument();
    expect(within(popover).getByText("Tonight")).toBeInTheDocument();

    const tray = within(popover).getByTestId("scheduled-messages-tray");
    expect(within(tray).getByText("Send evening status summary")).toBeInTheDocument();
    fireEvent.click(within(tray).getByTestId("cancel-scheduled-btn"));
    expect(onCancelScheduled).toHaveBeenCalledWith(42);

    fireEvent.click(within(popover).getByTestId("send-option-after_this"));
    expect(onSendWithMode).toHaveBeenCalledWith("queue");

    fireEvent.click(within(popover).getByTestId("send-option-now"));
    expect(onSendWithMode).toHaveBeenCalledWith("interrupt");

    fireEvent.click(within(popover).getByTestId("send-option-tonight"));
    expect(onScheduleSend).toHaveBeenCalledTimes(1);
    const sentAt = onScheduleSend.mock.calls[0]?.[0] as string;
    expect(Number.isNaN(new Date(sentAt).getTime())).toBe(false);
    expect(onClose).toHaveBeenCalledTimes(3);
  });

  it("SendOptionsPopover hides After this one when idle", () => {
    renderWithProviders(
      <SendOptionsPopover
        isBusy={false}
        scheduled={[]}
        onSendWithMode={vi.fn()}
        onScheduleSend={vi.fn()}
        onCancelScheduled={vi.fn()}
        onClose={vi.fn()}
      />,
    );
    expect(screen.getByText("Now")).toBeInTheDocument();
    expect(screen.queryByText("After this one")).not.toBeInTheDocument();
    expect(screen.getByText("Tonight")).toBeInTheDocument();
    expect(screen.queryByTestId("scheduled-messages-tray")).not.toBeInTheDocument();
  });

  it("Composer opens lazy SendOptionsPopover on context menu, schedules via POST /api/talk, clears draft, and cancels via DELETE /api/scheduled/{id}", async () => {
    const get = vi.fn().mockResolvedValueOnce({ items: sampleScheduled }).mockResolvedValueOnce({ items: sampleScheduled });
    const post = vi.fn().mockResolvedValue({ ok: true, started: false, scheduledId: 99 });
    const del = vi.fn().mockResolvedValue({ ok: true });
    const store = createLiveStore({ get, post, del });

    renderWithProviders(<Composer roomId={1} roomName="OpenSecond" isWorking={false} voiceSupported={false} />, store);

    const tray = await screen.findByTestId("scheduled-messages-tray");
    expect(get).toHaveBeenCalledWith("/api/rooms/1/scheduled");
    expect(within(tray).getByText("Send evening status summary")).toBeInTheDocument();

    fireEvent.change(screen.getByTestId("composer-input"), { target: { value: "Review release notes tonight" } });
    fireEvent.contextMenu(screen.getByTestId("send-message-button"));

    const popover = await screen.findByTestId("send-options-popover");
    fireEvent.click(within(popover).getByTestId("send-option-tonight"));

    await waitFor(() => {
      expect(post).toHaveBeenCalledTimes(1);
    });
    const [path, body] = post.mock.calls[0] as [string, { room: number; text: string; files: unknown[]; sendAt: string }];
    expect(path).toBe("/api/talk");
    expect(body.room).toBe(1);
    expect(body.text).toBe("Review release notes tonight");
    expect(body.files).toEqual([]);
    expect(Number.isNaN(new Date(body.sendAt).getTime())).toBe(false);
    await waitFor(() => {
      expect(store.getState().drafts[1]).toBe("");
    });

    fireEvent.click(within(await screen.findByTestId("scheduled-messages-tray")).getByTestId("cancel-scheduled-btn"));
    await waitFor(() => {
      expect(del).toHaveBeenCalledWith("/api/scheduled/42");
    });
    await waitFor(() => {
      expect(screen.queryByTestId("scheduled-messages-tray")).not.toBeInTheDocument();
    });
  });

  it("renders Pull back ONLY on user messages with no assistant reply after them, posts pull-back, removes message, and restores text", async () => {
    const messages: ChatMsg[] = [
      { id: 10, mine: true, time: "09:00", at: "2026-12-31T09:00:00Z", text: "First prompt" },
      { id: 11, mine: false, time: "09:01", at: "2026-12-31T09:01:00Z", text: "Assistant reply" },
      { id: 12, mine: true, time: "09:02", at: "2026-12-31T09:02:00Z", text: "Follow-up typo" },
      { id: 13, mine: false, event: true, time: "09:02", at: "2026-12-31T09:02:05Z", text: "Agent started working" },
    ];
    const post = vi.fn().mockResolvedValue({
      recalled: true,
      cancelledTurn: true,
      messageId: 12,
      roomId: 1,
      text: "Follow-up typo",
    });
    const store = createLiveStore({ post });
    const base = store.getState().state!;
    store.setState({
      roomMessages: { 1: messages },
      state: { ...base, room: 1, chat: messages },
    });
    const onPullBackText = vi.fn();

    renderWithProviders(
      <MessageList
        roomId={1}
        roomName="OpenSecond"
        authorLabel="Ember"
        messages={messages}
        pinnedIds={new Set()}
        liveTurn={null}
        failedSends={[]}
        hasEarlier={false}
        loadingEarlier={false}
        jumpRequest={null}
        onClearJumpRequest={vi.fn()}
        onLoadEarlier={vi.fn().mockResolvedValue(undefined)}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onRetryFailed={vi.fn()}
        onDismissFailed={vi.fn()}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
        onConnectHut={vi.fn()}
        onPullBackText={onPullBackText}
        isMac
      />,
      store,
    );

    const firstMsg = screen.getByTestId("chat-message-10");
    const lastUserMsg = screen.getByTestId("chat-message-12");

    expect(within(firstMsg).queryByTestId("pull-back-message-btn")).not.toBeInTheDocument();
    expect(within(lastUserMsg).getByTestId("pull-back-message-btn")).toBeInTheDocument();

    fireEvent.click(within(lastUserMsg).getByTestId("pull-back-message-btn"));

    await waitFor(() => {
      expect(post).toHaveBeenCalledWith("/api/messages/12/pull-back");
    });
    await waitFor(() => {
      expect(onPullBackText).toHaveBeenCalledWith("Follow-up typo");
    });
    expect(store.getState().roomMessages[1]?.some((m) => m.id === 12)).toBe(false);
  });
});
