import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatMsg } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { clearAllOfflineCache } from "@/state/offlineCache.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { Composer } from "./Composer.tsx";
import { MessageBubble } from "./MessageBubble.tsx";
import { MessageList } from "./MessageList.tsx";
import {
  appendReplyTarget,
  hasQuoteComment,
  normalizeQuoteComment,
  queuedPreviewOf,
  replyTargetsToChatQuotes,
  replyTargetsToQuoteInputs,
  setReplyCommentAt,
  type ReplyTarget,
} from "./quoteTargets.ts";

function target(messageId: number, excerpt: string | null, comment?: string): ReplyTarget {
  return { messageId, mine: false, previewText: excerpt ?? `Whole #${messageId}`, quotedExcerpt: excerpt, comment };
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
  window.getSelection()?.removeAllRanges();
  await clearAllOfflineCache().catch(() => undefined);
});

describe("per-quote comments", () => {
  it("normalizes comments, keeps them on the wire per quote, and lets a repeat quote bring a new comment", () => {
    expect(normalizeQuoteComment("   ")).toBeNull();
    expect(normalizeQuoteComment("  why?  ")).toBe("why?");
    expect(normalizeQuoteComment("c".repeat(4100))).toHaveLength(4000);

    let list = appendReplyTarget([], target(10, "ship on Friday", "  why not Thursday? "));
    list = appendReplyTarget(list, target(10, "write the docs"));
    expect(list.map((t) => t.comment ?? null)).toEqual(["  why not Thursday? ", null]);
    list = appendReplyTarget(list, target(10, "write the docs", "who writes them?"));
    expect(list).toHaveLength(2);
    expect(list[1]?.comment).toBe("who writes them?");
    list = appendReplyTarget(list, target(10, "write the docs"));
    expect(list[1]?.comment).toBe("who writes them?");

    expect(replyTargetsToQuoteInputs(list)).toEqual([
      { messageId: 10, excerpt: "ship on Friday", comment: "why not Thursday?" },
      { messageId: 10, excerpt: "write the docs", comment: "who writes them?" },
    ]);
    const cleared = setReplyCommentAt(list, 0, "");
    expect(cleared[0]?.comment).toBeNull();
    expect(replyTargetsToQuoteInputs(cleared)[0]).toEqual({ messageId: 10, excerpt: "ship on Friday" });
    expect(replyTargetsToChatQuotes(cleared).map((q) => q.comment)).toEqual([null, "who writes them?"]);
    expect(hasQuoteComment(cleared)).toBe(true);
    expect(hasQuoteComment(setReplyCommentAt(cleared, 1, "  "))).toBe(false);
  });

  it("edits and clears each tray quote's comment in place, and comments alone can be sent", async () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    renderWithStore(<Composer roomId={1} roomName="OpenSecond" isWorking={false} voiceSupported={false} />, store);
    act(() => {
      store.getState().addReplyTarget(1, target(102, "first clause"));
      store.getState().addReplyTarget(1, target(103, "second clause"));
    });

    const send = screen.getByRole("button", { name: "Send" });
    expect(send).toBeDisabled();

    const inputs = screen.getAllByLabelText("Comment on this quote");
    expect(inputs).toHaveLength(2);
    fireEvent.change(inputs[1]!, { target: { value: "expand this" } });
    expect(store.getState().replyTargets[1]?.map((t) => t.comment ?? null)).toEqual([null, "expand this"]);
    expect(send).toBeEnabled();

    fireEvent.click(screen.getByRole("button", { name: "Clear comment" }));
    expect(store.getState().replyTargets[1]?.[1]?.comment).toBeNull();
    expect(send).toBeDisabled();

    fireEvent.change(screen.getAllByLabelText("Comment on this quote")[0]!, { target: { value: "  shorter?  " } });
    await act(async () => {
      expect(await store.getState().sendMessage(1)).toBe(true);
    });
    const sent = store.getState().roomMessages[1]?.at(-1);
    expect(sent?.text).toBe("");
    expect(sent?.quotes?.map((q) => [q.text, q.comment])).toEqual([
      ["first clause", "shorter?"],
      ["second clause", null],
    ]);
    store.getState().dispose();
  });

  it("words a queued message by its text, else its quote comments, else what it quotes, else its files", () => {
    const quotes = replyTargetsToChatQuotes([
      target(101, "ship on Friday", "  why not\n Thursday?  "),
      target(102, "write the docs", "   "),
      target(103, null, "summarise this"),
    ]);
    const picture = { name: "shot.png", url: "/uploads/shot.png", kind: "image" as const };
    expect(queuedPreviewOf(" Also\n check ", quotes, [picture])).toBe("Also check");
    expect(queuedPreviewOf("", quotes.slice(0, 1), [])).toBe("why not Thursday?");
    expect(queuedPreviewOf("  ", quotes, [picture])).toBe("why not Thursday? · summarise this");
    const bare = replyTargetsToChatQuotes([target(101, "ship on Friday"), target(104, null)]);
    expect(queuedPreviewOf("", bare, [picture])).toBe("\u201cship on Friday\u201d \u201cWhole #104\u201d");
    expect(queuedPreviewOf("", [], [picture])).toBe("Sent a picture");
    expect(queuedPreviewOf("", [], [picture, picture])).toBe("Sent 2 files");
    const long = queuedPreviewOf("", replyTargetsToChatQuotes([target(101, null, "word ".repeat(60))]), []);
    expect(long.endsWith("…")).toBe(true);
    expect([...long].length).toBeLessThanOrEqual(141);
  });

  it("queues a comments-only message behind a busy turn under its comment, not a blank row", async () => {
    const store = createWorkspaceStore({ demoMode: "queue" });
    act(() => {
      store.getState().addReplyTarget(1, target(102, "first clause", "shorter?"));
    });
    await act(async () => {
      expect(await store.getState().sendMessage(1, "queue")).toBe(true);
    });
    const before = store.getState().roomMessages[1]?.length ?? 0;
    await act(async () => {
      store.getState().addReplyTarget(1, target(102, "first clause", "and Friday?"));
      expect(await store.getState().sendMessage(1, "queue")).toBe(true);
    });
    expect(store.getState().queuedByRoom[1]?.at(-1)?.text).toBe("and Friday?");
    expect(store.getState().queuedByRoom[1]?.at(-1)?.fullText).toBe("");
    // Queued, it is in the tray only: no bubble until its turn starts.
    expect(store.getState().roomMessages[1]?.length ?? 0).toBe(before);
    store.getState().dispose();
  });

  it("pairs each quote with its comment in a sent bubble, and the excerpt still jumps to the original", () => {
    const onJump = vi.fn<(id: number) => void>();
    const msg: ChatMsg = {
      id: 400,
      mine: true,
      time: "10:20",
      at: "2026-12-03T10:20:00Z",
      text: "",
      quotes: [
        { id: 7, mine: false, text: "ship on Friday", quoted: true, comment: "why not Thursday?" },
        { id: 7, mine: false, text: "write the docs", quoted: true },
      ],
    };
    renderWithStore(
      <MessageBubble
        message={msg}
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
      />,
    );
    expect(screen.getByTestId("reply-quotes-400")).toHaveClass("flex-col");
    expect(screen.getAllByText("why not Thursday?")).toHaveLength(1);
    expect(screen.getByTestId("reply-quote-400")).toHaveTextContent("ship on Friday");
    expect(screen.getByTestId("reply-quote-400")).toHaveTextContent("why not Thursday?");
    expect(screen.queryByTestId("quote-card-pill")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("reply-quote-400"));
    fireEvent.click(screen.getByTestId("reply-quote-400-1"));
    expect(onJump.mock.calls.map((c) => c[0])).toEqual([7, 7]);
  });

  it("shows a selection popover that never steals focus, and attaches the quote with what was written", () => {
    const onReply = vi.fn();
    const messages: ChatMsg[] = [
      { id: 5, mine: false, time: "10:00", at: "2026-12-09T10:00:00Z", text: "Ship on Friday, then write the docs." },
    ];
    renderWithStore(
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
        onReply={onReply}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onRetryFailed={vi.fn()}
        onDismissFailed={vi.fn()}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
        onConnectHut={vi.fn()}
        isMac={false}
      />,
    );

    const select = () => {
      const textNode = screen.getByText(/Ship on Friday/).firstChild!;
      const range = document.createRange();
      range.setStart(textNode, 0);
      range.setEnd(textNode, 14);
      const sel = window.getSelection()!;
      sel.removeAllRanges();
      sel.addRange(range);
      fireEvent.mouseUp(screen.getByTestId("chat-message-list"));
    };

    select();
    const input = screen.getByLabelText("Write a reply to this quote");
    expect(input.closest("form")).toHaveTextContent("Ship on Friday");
    expect(input).toHaveAttribute("placeholder", "Write a reply");
    expect(input.closest("form")).toHaveClass("eh-no-drag", "fixed");
    // Highlighting alone leaves focus and the page selection alone, so copying still works.
    expect(document.activeElement).not.toBe(input);
    expect(window.getSelection()?.toString()).toBe("Ship on Friday");

    // An empty reply attaches a bare quote.
    fireEvent.click(screen.getByRole("button", { name: "Add comment" }));
    expect(onReply).toHaveBeenLastCalledWith(expect.objectContaining({ messageId: 5, quotedExcerpt: "Ship on Friday", comment: null }));
    expect(screen.queryByLabelText("Write a reply to this quote")).not.toBeInTheDocument();

    // Ctrl+Shift+Q moves focus into the reply input; Enter attaches the quote with its comment.
    select();
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      cb(0);
      return 0;
    });
    fireEvent.keyDown(window, { key: "Q", ctrlKey: true, shiftKey: true });
    const focused = screen.getByLabelText("Write a reply to this quote");
    expect(document.activeElement).toBe(focused);
    fireEvent.change(focused, { target: { value: "  why not Thursday? " } });
    fireEvent.submit(focused.closest("form")!);
    expect(onReply).toHaveBeenLastCalledWith(
      expect.objectContaining({ messageId: 5, quotedExcerpt: "Ship on Friday", comment: "why not Thursday?" }),
    );
    expect(screen.queryByLabelText("Write a reply to this quote")).not.toBeInTheDocument();
  });
});
