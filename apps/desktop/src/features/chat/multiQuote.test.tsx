import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatMsg } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { clearAllOfflineCache } from "@/state/offlineCache.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { Composer } from "./Composer.tsx";
import { MessageBubble } from "./MessageBubble.tsx";
import {
  MAX_REPLY_QUOTES,
  appendReplyTarget,
  messageQuotesOf,
  removeReplyTargetAt,
  replyTargetsToChatQuotes,
  replyTargetsToQuoteInputs,
  type ReplyTarget,
} from "./quoteTargets.ts";

function makeTarget(messageId: number, excerpt?: string | null, mine = false): ReplyTarget {
  return {
    messageId,
    mine,
    previewText: excerpt ?? `Whole preview #${messageId}`,
    quotedExcerpt: excerpt ?? null,
    at: "2026-12-03T06:00:00Z",
  };
}

function renderWithStore(ui: React.ReactNode, store = createWorkspaceStore({ demoMode: "preview" })) {
  const rendered = render(
    <ThemeProvider initialReducedMotion={true}>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...rendered, store };
}

afterEach(async () => {
  cleanup();
  vi.restoreAllMocks();
  await clearAllOfflineCache().catch(() => undefined);
});

describe("multi-quote desktop helpers and store actions", () => {
  it("appends across messages and same message, dedupes exact pairs, caps at 8, and removes/clears", () => {
    let list: ReplyTarget[] = [];
    list = appendReplyTarget(list, makeTarget(10, "first clause"));
    list = appendReplyTarget(list, makeTarget(10, "  first clause  ")); // exact duplicate ignored
    list = appendReplyTarget(list, makeTarget(10, "second clause")); // same msg, different excerpt kept
    list = appendReplyTarget(list, makeTarget(11, null, true)); // whole message
    list = appendReplyTarget(list, makeTarget(11, null, true)); // duplicate whole message ignored

    expect(list).toHaveLength(3);
    expect(list.map((t) => [t.messageId, t.quotedExcerpt])).toEqual([
      [10, "first clause"],
      [10, "second clause"],
      [11, null],
    ]);

    for (let i = 4; i <= MAX_REPLY_QUOTES + 3; i += 1) {
      list = appendReplyTarget(list, makeTarget(100 + i, `excerpt ${i}`));
    }
    expect(list).toHaveLength(MAX_REPLY_QUOTES);
    expect(list.at(-1)?.messageId).toBe(100 + MAX_REPLY_QUOTES);

    const removed = removeReplyTargetAt(list, 1);
    expect(removed).toHaveLength(MAX_REPLY_QUOTES - 1);
    expect(removed[1]?.messageId).toBe(11);

    expect(replyTargetsToQuoteInputs(removed.slice(0, 2))).toEqual([{ messageId: 10, excerpt: "first clause" }, { messageId: 11 }]);
    expect(replyTargetsToChatQuotes(removed.slice(0, 2)).map((q) => ({ id: q.id, text: q.text, quoted: q.quoted }))).toEqual([
      { id: 10, text: "first clause", quoted: true },
      { id: 11, text: "Whole preview #11", quoted: false },
    ]);
  });

  it("renders compact horizontal composer quote cards, removes individual items, clears all, and clears on Escape", () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    renderWithStore(<Composer roomId={1} roomName="OpenSecond" isWorking={false} voiceSupported={false} />, store);

    act(() => {
      store.getState().addReplyTarget(1, makeTarget(102, "first quoted clause"));
      store.getState().addReplyTarget(2, makeTarget(201, "other room quote"));
    });

    expect(screen.getAllByTestId("composer-reply-chip")).toHaveLength(1);
    expect(screen.getAllByLabelText("Comment on this quote")).toHaveLength(1);
    expect(screen.getByLabelText("Comment on this quote")).toHaveAttribute("placeholder", "Add a comment");
    expect(screen.queryByTestId("composer-clear-all-quotes")).not.toBeInTheDocument();
    expect(screen.queryByText(/Quoting #102/)).not.toBeInTheDocument();

    act(() => {
      store.getState().addReplyTarget(1, makeTarget(101, null, true));
    });

    const list = screen.getByTestId("composer-reply-list");
    expect(screen.getAllByTestId("composer-reply-chip")).toHaveLength(2);
    expect(screen.getAllByLabelText("Comment on this quote")).toHaveLength(2);
    expect(screen.queryByText("2 quotes")).not.toBeInTheDocument();
    expect(screen.getByTestId("composer-clear-all-quotes")).toBeInTheDocument();
    expect(list).toHaveClass("flex-nowrap", "overflow-x-auto");
    expect(list).not.toHaveClass("overflow-y-auto");
    expect(list).not.toHaveClass("max-h-[156px]");

    act(() => {
      store.getState().addReplyTarget(1, makeTarget(102, "second quoted clause"));
      store.getState().addReplyTarget(1, makeTarget(103, "third quoted clause"));
    });

    expect(screen.getAllByTestId("composer-reply-chip")).toHaveLength(4);
    expect(screen.queryByText("4 quotes")).not.toBeInTheDocument();
    expect(list).toHaveClass("overflow-x-auto");
    expect(list).not.toHaveClass("overflow-y-auto");

    fireEvent.click(screen.getByRole("button", { name: "Remove quote 2" }));
    expect(screen.getAllByTestId("composer-reply-chip")).toHaveLength(3);
    expect(screen.queryByText("Whole preview #101")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("composer-clear-all-quotes"));
    expect(screen.queryByTestId("composer-reply-strip")).not.toBeInTheDocument();
    // Other room quote remained untouched
    expect(store.getState().replyTargets[2]).toHaveLength(1);

    act(() => {
      store.getState().addReplyTarget(1, makeTarget(104, "escape dismiss clause"));
    });
    expect(screen.getAllByTestId("composer-reply-chip")).toHaveLength(1);
    fireEvent.keyDown(screen.getByTestId("composer-input"), { key: "Escape" });
    expect(screen.queryByTestId("composer-reply-strip")).not.toBeInTheDocument();

    store.getState().dispose();
  });

  it("sends quotes + legacy reply fields, echoes multi-quote in preview, and preserves quotes on retry", async () => {
    const previewStore = createWorkspaceStore({ demoMode: "preview" });
    act(() => {
      previewStore.getState().addReplyTarget(1, makeTarget(102, "Clause A"));
      previewStore.getState().addReplyTarget(1, makeTarget(101, null, true));
      previewStore.getState().setDraft(1, "Reply covering both");
    });

    await act(async () => {
      const ok = await previewStore.getState().sendMessage(1);
      expect(ok).toBe(true);
    });

    expect(previewStore.getState().replyTargets[1]).toEqual([]);
    const sentMsg = previewStore.getState().roomMessages[1]?.at(-1);
    expect(sentMsg?.reply).toMatchObject({ id: 102, text: "Clause A", quoted: true });
    expect(sentMsg?.quotes).toHaveLength(2);
    expect(sentMsg?.quotes?.map((q) => ({ id: q.id, text: q.text, quoted: q.quoted }))).toEqual([
      { id: 102, text: "Clause A", quoted: true },
      { id: 101, text: "Whole preview #101", quoted: false },
    ]);
    previewStore.getState().dispose();

    const talkCalls: Array<{ path: string; body: unknown }> = [];
    let failTalk = true;
    const baseState = {
      on: true,
      busy: false,
      unread: false,
      pending: 0,
      chat: [{ id: 10, mine: false, time: "10:00", text: "Parent" }],
      earlier: false,
      room: 1,
    };

    const liveStore = createWorkspaceStore({
      demoMode: null,
      fetchImpl: (input, init) => {
        const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url);
        const body = typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
        if (url.pathname === "/api/state") {
          return Promise.resolve(new Response(JSON.stringify(baseState), { status: 200 }));
        }
        if (url.pathname === "/api/theme") {
          return Promise.resolve(new Response(JSON.stringify({}), { status: 200 }));
        }
        if (url.pathname === "/api/live") {
          return Promise.resolve(new Response("", { status: 200, headers: { "Content-Type": "text/event-stream" } }));
        }
        if (url.pathname === "/api/talk") {
          talkCalls.push({ path: url.pathname, body });
          if (failTalk) {
            failTalk = false;
            return Promise.resolve(new Response(JSON.stringify({ error: "temporary error" }), { status: 500 }));
          }
          return Promise.resolve(new Response(JSON.stringify({ ok: true, started: true, id: 25 }), { status: 200 }));
        }
        if (url.pathname === "/api/rooms/9/steer") {
          talkCalls.push({ path: url.pathname, body });
          return Promise.resolve(
            new Response(JSON.stringify({ ok: true, room: 9, task: 3, message: 99, to: "worker", queued: false }), { status: 200 }),
          );
        }
        return Promise.resolve(new Response(JSON.stringify({ ok: true }), { status: 200 }));
      },
    });

    await liveStore.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    act(() => {
      liveStore.getState().addReplyTarget(1, makeTarget(10, "First quote"));
      liveStore.getState().addReplyTarget(1, makeTarget(10, "Second quote"));
      liveStore.getState().setDraft(1, "Multi reply");
    });

    await act(async () => {
      const ok = await liveStore.getState().sendMessage(1);
      expect(ok).toBe(false);
    });

    const expectedQuotes = [
      { messageId: 10, excerpt: "First quote" },
      { messageId: 10, excerpt: "Second quote" },
    ];
    const firstTalkBody = talkCalls[0]?.body as Record<string, unknown> | undefined;
    expect(typeof firstTalkBody?.clientId).toBe("string");
    expect(firstTalkBody).toEqual({
      room: 1,
      text: "Multi reply",
      files: [],
      clientId: firstTalkBody?.clientId,
      replyTo: 10,
      replyQuote: "First quote",
      quotes: expectedQuotes,
    });

    const failed = liveStore.getState().failedSends[1]?.[0];
    expect(failed?.quotes).toEqual(expectedQuotes);

    await act(async () => {
      const retried = await liveStore.getState().retryFailedSend(1, failed!.localId);
      expect(retried).toBe(true);
    });
    expect(talkCalls[1]?.body).toEqual(talkCalls[0]?.body);

    liveStore.setState((s) => ({
      state: {
        ...s.state!,
        room: 9,
        thread: { room: 9, parent: 1, parentName: "OpenSecond", task: 3, anchor: 10, running: false },
      },
    }));
    act(() => {
      liveStore.getState().addReplyTarget(9, makeTarget(10, "Thread clause"));
      liveStore.getState().addReplyTarget(9, makeTarget(11, null, true));
      liveStore.getState().setDraft(9, "Steer reply");
    });

    await act(async () => {
      const ok = await liveStore.getState().sendMessage(9);
      expect(ok).toBe(true);
    });
    // A Task's thread posts like any Channel: the server routes it to the Task's own turn (or its run).
    const thirdTalkBody = talkCalls[2]?.body as Record<string, unknown> | undefined;
    expect(typeof thirdTalkBody?.clientId).toBe("string");
    expect(talkCalls[2]).toEqual({
      path: "/api/talk",
      body: {
        room: 9,
        text: "Steer reply",
        files: [],
        clientId: thirdTalkBody?.clientId,
        replyTo: 10,
        replyQuote: "Thread clause",
        quotes: [{ messageId: 10, excerpt: "Thread clause" }, { messageId: 11 }],
      },
    });
    liveStore.getState().dispose();
  });

  it("renders horizontal quote cards on MessageBubble with Reply pill, supports legacy reply fallback, and jumps on every click", () => {
    const onJump = vi.fn<(id: number) => void>();
    const multiMsg: ChatMsg = {
      id: 300,
      mine: true,
      time: "10:15",
      at: "2026-12-03T10:15:00Z",
      text: "Addressing all points.",
      reply: { id: 101, mine: false, text: "First excerpt", quoted: true },
      quotes: [
        { id: 101, mine: false, text: "First excerpt", quoted: true },
        { id: 101, mine: false, text: "Second excerpt", quoted: true },
        { id: 102, mine: true, text: "Earlier whole note", quoted: false },
      ],
    };
    const legacyMsg: ChatMsg = {
      id: 301,
      mine: false,
      time: "10:16",
      at: "2026-12-03T10:16:00Z",
      text: "Legacy reply only.",
      reply: { id: 99, mine: true, text: "Legacy parent", quoted: false },
    };

    expect(messageQuotesOf(multiMsg)).toHaveLength(3);
    expect(messageQuotesOf(legacyMsg)).toEqual([{ id: 99, mine: true, text: "Legacy parent", quoted: false }]);

    renderWithStore(
      <div>
        <MessageBubble
          message={multiMsg}
          authorLabel="Ember"
          isPinned={false}
          isHighlighted={false}
          onReply={vi.fn()}
          onJumpToMessage={onJump}
          onPinToggle={vi.fn().mockResolvedValue(undefined)}
          onOpenReport={vi.fn()}
          onOpenTrace={vi.fn()}
          onNavigate={vi.fn()}
          onOpenExternal={vi.fn()}
        />
        <MessageBubble
          message={legacyMsg}
          authorLabel="Ember"
          isPinned={false}
          isHighlighted={false}
          onReply={vi.fn()}
          onJumpToMessage={onJump}
          onPinToggle={vi.fn().mockResolvedValue(undefined)}
          onOpenReport={vi.fn()}
          onOpenTrace={vi.fn()}
          onNavigate={vi.fn()}
          onOpenExternal={vi.fn()}
        />
      </div>,
    );

    const multiStrip = screen.getByTestId("reply-quotes-300");
    expect(multiStrip).toHaveClass("flex-nowrap", "overflow-x-auto");
    expect(screen.getAllByTestId("quote-card-pill")).toHaveLength(4);
    expect(screen.queryByText(/Quoted Ember/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Replying to you/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("reply-quote-300"));
    fireEvent.click(screen.getByTestId("reply-quote-300-1"));
    fireEvent.click(screen.getByTestId("reply-quote-300-2"));
    fireEvent.click(screen.getByTestId("reply-quote-301"));

    expect(onJump.mock.calls.map((c) => c[0])).toEqual([101, 101, 102, 99]);
  });
});
