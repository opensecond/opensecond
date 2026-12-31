import { deriveDonePillState } from "@opensecond/client-sync/chatMotions";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState, type WheelEvent } from "react";
import type { AnchorThread, ChatMsg, IncidentReportBlock, Live } from "@/api/types.ts";
import type { DesktopOpsOutboxEntry } from "./opsOutbox.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import { Button, EmptyState, IconButton, Icon, useTheme, type TeammateRole } from "@/design-system/index.ts";
import { EmberMark } from "@/ui/EmberMark.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { replyingToLine } from "@/features/shell/channels.ts";
import { useMentionNames } from "./useComposerMentions.tsx";
import type { ConnectionMode, FailedOutgoing, ReplyTarget } from "@/state/workspaceStore.ts";
import { EventBatch } from "./EventBatch.tsx";
import { GroupEventPill } from "./GroupEventPill.tsx";
import { buildRows, type Row } from "./eventRows.ts";
import { isThreadUpdate } from "./threadUpdateDetect.ts";

const LazyThreadUpdateFold = lazy(() => import("./ThreadUpdateRow.tsx").then((m) => ({ default: m.ThreadUpdateFold })));
import { workedDurationMs } from "./agent/agentSurfaces.ts";
import { LiveTurnView } from "./LiveTurnView.tsx";
import { splitLiveTurns, type AttributedLive } from "./agent/workingGroup.ts";
import { SETTLE_TOTAL_MS, TurnOutcomeRow, WorkingGroupRow } from "./WorkingGroupRow.tsx";
import type { TurnOutcome } from "@/state/liveStore.ts";
import { MessageBubble, isHtmlReportTarget } from "./MessageBubble.tsx";
import { QuoteExcerpt, QuoteField } from "./QuoteCard.tsx";
import { readDomMessageSelection, type DomMessageSelection } from "./quoteSelection.ts";
import { computeUnreadDivider, formatUnreadDividerLabel, getRoomScrollMemory, type RoomUnreadDivider } from "./roomScrollMemory.ts";
import { openOpensecondHref } from "./sidebar/openThread.ts";

export interface MessageListProps {
  roomId: number;
  roomName: string;
  unreadCount?: number;
  authorLabel: string;
  /** Which of the cast writes here, and the role written after its name. */
  authorRole?: TeammateRole;
  authorTitle?: string | null;
  /** True in a private 1:1 Agent DM to keep turn chrome calm and quiet. */
  isDirectDm?: boolean;
  messages: readonly ChatMsg[];
  pinnedIds: ReadonlySet<number>;
  liveTurn: Live | null;
  /**
   * Every live turn in the room with whose it is: the room's own and other Agents' working beside it, stacked. Left out,
   * the list shows `liveTurn` alone, unattributed.
   */
  liveTurns?: readonly AttributedLive[];
  /** Message id most recently handed off from a live turn so the waiting bot settles happy and the reply smiles. */
  handedOffId?: number | null;
  failedSends: readonly FailedOutgoing[];
  hasEarlier: boolean;
  loadingEarlier: boolean;
  jumpRequest: { room: number; messageId: number; seq: number } | null;
  onClearJumpRequest: () => void;
  onLoadEarlier: () => Promise<void>;
  onReply: (target: ReplyTarget) => void;
  onJumpToMessage: (messageId: number) => void;
  onPinToggle: (messageId: number, currentlyPinned: boolean) => Promise<void>;
  onRetryFailed: (localId: string) => void;
  onDismissFailed: (localId: string) => void;
  onOpenReport: (title: string, url: string) => void;
  onOpenTrace: (messageId: number) => void;
  onBranchAsTask?: (message: ChatMsg) => void;
  onExplainSimply?: (prompt: string) => void;
  /** Sends a one-tap answer offered under the latest reply. */
  onQuickReply?: (messageId: number, text: string) => void;
  onNavigate: (route: DesktopRoute) => void;
  onOpenExternal: (url: string) => void;
  onOpenThread?: (thread: AnchorThread) => void;
  onConnectHut: () => void;
  connectionMode?: ConnectionMode;
  isMac: boolean;
  /** Space kept above the first message for something floating over the list's top (the room's island). */
  topClearance?: number;
  /** Terminal outcome for a stopped or failed turn so the UI shows it in-place with optional Retry. */
  lastOutcome?: TurnOutcome | null;
  onRetryOutcome?: () => void;
  onDismissOutcome?: () => void;
  canReport?: boolean;
  opsOutboxByMessage?: Readonly<Record<number, DesktopOpsOutboxEntry>>;
  serverUnreachable?: boolean;
  onReportToOps?: (message: ChatMsg, opts?: { localEntry?: DesktopOpsOutboxEntry | null; previousReportId?: number | null }) => void;
  onRetryOpsReport?: (messageId: number) => void;
  onReportAgainFromCard?: (block: IncidentReportBlock) => void;
  onTrackAsIssue?: (message: ChatMsg) => void;
  onPullBackText?: (text: string) => void;
}

/** How close to the bottom a scroll back down must come to follow the conversation again. */
const REPIN_PX = 28;

/** 28px after the user's turns, 24px after the assistant's, tighter after event batches and thread updates. */
function rowGap(row: Row): string {
  if (row.kind === "events" || row.kind === "groupEvent") return "pb-2.5";
  if (row.kind === "threadUpdateFold" || (row.kind === "message" && isThreadUpdate(row.msg))) return "pb-3";
  return "pb-[24px]";
}

/** Virtualized message list supporting pagination, jump-to highlight, LiveTurnV3 tail, and floating Quote selection pill. */
export function MessageList({
  roomId,
  roomName,
  unreadCount,
  authorLabel,
  authorRole,
  authorTitle,
  isDirectDm = false,
  messages,
  pinnedIds,
  liveTurn,
  liveTurns,
  handedOffId = null,
  failedSends,
  hasEarlier,
  loadingEarlier,
  jumpRequest,
  onClearJumpRequest,
  onLoadEarlier,
  onReply,
  onJumpToMessage,
  onPinToggle,
  onRetryFailed,
  onDismissFailed,
  onOpenReport,
  onOpenTrace,
  onBranchAsTask,
  onExplainSimply,
  onQuickReply,
  onNavigate,
  onOpenExternal,
  onOpenThread,
  onConnectHut,
  connectionMode = "preview",
  topClearance,
  isMac,
  lastOutcome = null,
  onRetryOutcome,
  onDismissOutcome,
  canReport = false,
  opsOutboxByMessage,
  serverUnreachable = false,
  onReportToOps,
  onRetryOpsReport,
  onReportAgainFromCard,
  onTrackAsIssue,
  onPullBackText,
}: MessageListProps) {
  const store = useWorkspaceStoreApi();
  const scrollMemory = useMemo(() => getRoomScrollMemory(store), [store]);
  const { reducedMotion } = useTheme();
  const issues = useWorkspace((s) => s.state?.issues);
  const storeUnread = useWorkspace((s) =>
    s.enteringRoomUnread?.roomId === roomId ? s.enteringRoomUnread.count : (s.state?.rooms?.find((r) => r.id === roomId)?.unread ?? 0),
  );
  const effectiveUnreadCount = unreadCount ?? storeUnread;
  const mentionInfo = useMentionNames(roomId);
  const resolveTaskTitle = useCallback((taskId: number) => issues?.find((issue) => issue.id === taskId)?.title, [issues]);
  const openLiveLink = (href: string) => {
    if (isHtmlReportTarget(href)) {
      onOpenReport(href.split("/").pop()?.split("?")[0] ?? "HTML Report", href);
    } else if (href.startsWith("opensecond://")) {
      openOpensecondHref(store, href, roomId, onNavigate);
    } else {
      onOpenExternal(href);
    }
  };
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [atBottom, setAtBottom] = useState(true);
  const [unreadSinceScroll, setUnreadSinceScroll] = useState(0);
  const [lastAssistantSettled, setLastAssistantSettled] = useState(false);
  const [lastAssistantPreview, setLastAssistantPreview] = useState<string | null>(null);
  const [highlightedId, setHighlightedId] = useState<number | null>(null);
  const [selectionQuote, setSelectionQuote] = useState<DomMessageSelection | null>(null);
  const [selectionComment, setSelectionComment] = useState("");
  // While the person writes in the popover, the page selection is gone (focus moved): keep the quote.
  const popoverEngagedRef = useRef(false);
  const commentInputRef = useRef<HTMLInputElement | null>(null);

  const rows = useMemo(() => buildRows(messages, issues), [messages, issues]);
  const workedById = useMemo(() => {
    const out = new Map<number, number>();
    messages.forEach((m, i) => {
      const ms = workedDurationMs(messages, i);
      if (ms !== null) out.set(m.id, ms);
    });
    return out;
  }, [messages]);
  const lastNonMineId = useMemo(() => messages.reduce((max, m) => (!m.mine && !m.event && m.id > max ? m.id : max), -1), [messages]);
  const handlePullBack = useCallback(
    (msg: ChatMsg) => {
      if (!onPullBackText) return;
      import("./SendOptionsPopover.tsx").then((m) => m.pullBackRoomMessage(store, roomId, msg, onPullBackText)).catch(() => undefined);
    },
    [onPullBackText, roomId, store],
  );

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (idx) => {
      const row = rows[idx];
      if (!row) return 116;
      if (row.kind === "events" || row.kind === "groupEvent") return 36;
      if (row.kind === "threadUpdateFold") return 44;
      return 116;
    },
    initialRect: { width: 780, height: 640 },
    overscan: 6,
    getItemKey: (idx) => rows[idx]?.key ?? idx,
  });

  // Update the selection popover on pointer/keyboard release inside the message stream. It never takes focus by itself,
  // so ⌘C / Ctrl+C still copies the highlighted text.
  const refreshSelection = useCallback(() => {
    if (popoverEngagedRef.current) return;
    const sel = readDomMessageSelection(scrollRef.current);
    if (!sel) {
      setSelectionQuote(null);
      return;
    }
    const targetMsg = messages.find((m) => m.id === sel.messageId);
    if (!targetMsg || targetMsg.event) {
      setSelectionQuote(null);
      return;
    }
    setSelectionQuote(sel);
    setSelectionComment("");
  }, [messages]);

  const closeSelectionPopover = useCallback(() => {
    popoverEngagedRef.current = false;
    setSelectionQuote(null);
    setSelectionComment("");
  }, []);

  useEffect(() => {
    const onSelectionChange = () => refreshSelection();
    document.addEventListener("selectionchange", onSelectionChange);
    return () => document.removeEventListener("selectionchange", onSelectionChange);
  }, [refreshSelection]);

  // Cmd/Ctrl+Shift+Q moves focus into the highlighted text's "Write a reply" input.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (selectionQuote && (e.metaKey || e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === "q") {
        e.preventDefault();
        popoverEngagedRef.current = true;
        commentInputRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectionQuote]);

  // Stick to bottom while pinned. The pin lives in a ref so the frame and resize callbacks read it synchronously; any
  // upward intent (a 1 px trackpad delta included) unpins at once, and only coming back within REPIN_PX re-pins.
  const pinnedRef = useRef(true);
  const lastScrollTopRef = useRef(0);
  const snapFrameRef = useRef<number | null>(null);
  const restoreFrameRef = useRef<number | null>(null);
  const messagesRef = useRef(messages);
  messagesRef.current = messages;
  const unreadCountRef = useRef(effectiveUnreadCount);
  unreadCountRef.current = effectiveUnreadCount;
  const pendingUnreadCountRef = useRef(0);
  const [unreadDivider, setUnreadDivider] = useState<RoomUnreadDivider | null>(null);
  const cancelSnap = useCallback(() => {
    if (snapFrameRef.current !== null) cancelAnimationFrame(snapFrameRef.current);
    snapFrameRef.current = null;
  }, []);
  const cancelRestore = useCallback(() => {
    if (restoreFrameRef.current !== null) cancelAnimationFrame(restoreFrameRef.current);
    restoreFrameRef.current = null;
  }, []);
  // Track messages present on initial room mount so only newly arriving turns animate with a soft settle.
  const [seenOnMount, setSeenOnMount] = useState<{ room: number; ids: Set<number> }>(() => ({
    room: roomId,
    ids: new Set(messages.map((m) => m.id)),
  }));
  if (seenOnMount.room !== roomId) {
    setSeenOnMount({ room: roomId, ids: new Set(messages.map((m) => m.id)) });
  }

  // Our own writes record the resulting scrollTop, so the scroll event they cause never reads as the user moving up.
  const snapToBottom = useCallback(
    (smooth = false) => {
      const el = scrollRef.current;
      if (!el || !pinnedRef.current) return;
      if (smooth && !reducedMotion && typeof el.scrollTo === "function") {
        el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
      }
      el.scrollTop = el.scrollHeight;
      lastScrollTopRef.current = el.scrollTop;
    },
    [reducedMotion],
  );
  const setPinned = useCallback(
    (pinned: boolean) => {
      pinnedRef.current = pinned;
      setAtBottom(pinned);
      if (pinned) {
        setUnreadSinceScroll(0);
        setLastAssistantSettled(false);
        setLastAssistantPreview(null);
      } else {
        cancelSnap();
      }
    },
    [cancelSnap],
  );
  const pinToBottom = useCallback(
    (smooth = false) => {
      cancelRestore();
      setPinned(true);
      snapToBottom(smooth);
      if (scrollRef.current) {
        scrollMemory.setScroll(roomId, { scrollTop: scrollRef.current.scrollTop, atBottom: true });
      }
    },
    [cancelRestore, roomId, scrollMemory, setPinned, snapToBottom],
  );

  // Restore saved scroll offset when returning to a scrolled-up room; otherwise pin to bottom.
  // Also snapshot the entering unread divider boundary and save/clear on room exit.
  const lastMsg = messages[messages.length - 1];
  const seenTailRef = useRef<{ roomId: number; id: number | undefined }>({ roomId, id: lastMsg?.id });
  useEffect(() => {
    const exitEl = scrollRef.current;
    const savedScroll = scrollMemory.getScroll(roomId);
    if (savedScroll && !savedScroll.atBottom) {
      setPinned(false);
      if (exitEl) {
        const maxTop = Math.max(0, exitEl.scrollHeight - exitEl.clientHeight);
        exitEl.scrollTop = Math.min(savedScroll.scrollTop, maxTop);
        lastScrollTopRef.current = exitEl.scrollTop;
        restoreFrameRef.current = requestAnimationFrame(() => {
          restoreFrameRef.current = null;
          const el = scrollRef.current;
          if (!el || pinnedRef.current) return;
          const nextMax = Math.max(0, el.scrollHeight - el.clientHeight);
          el.scrollTop = Math.min(savedScroll.scrollTop, nextMax);
          lastScrollTopRef.current = el.scrollTop;
        });
      }
    } else {
      pinToBottom();
    }

    const enteringUnread = unreadCountRef.current;
    const savedUnread = scrollMemory.getUnread(roomId);
    if (enteringUnread > 0) {
      if (messagesRef.current.length > 0) {
        const computed = computeUnreadDivider(messagesRef.current, enteringUnread);
        scrollMemory.setUnread(roomId, computed);
        setUnreadDivider(computed);
        pendingUnreadCountRef.current = 0;
      } else {
        pendingUnreadCountRef.current = enteringUnread;
        setUnreadDivider(savedUnread);
      }
    } else if (savedUnread) {
      pendingUnreadCountRef.current = 0;
      setUnreadDivider(savedUnread);
    } else {
      pendingUnreadCountRef.current = 0;
      setUnreadDivider(null);
    }

    return () => {
      cancelRestore();
      if (exitEl) {
        scrollMemory.setScroll(roomId, { scrollTop: lastScrollTopRef.current, atBottom: pinnedRef.current });
      }
      scrollMemory.clearUnread(roomId);
    };
  }, [roomId, scrollMemory, pinToBottom, setPinned, cancelRestore]);

  useEffect(() => {
    if (pendingUnreadCountRef.current > 0 && messages.length > 0) {
      const computed = computeUnreadDivider(messages, pendingUnreadCountRef.current);
      pendingUnreadCountRef.current = 0;
      scrollMemory.setUnread(roomId, computed);
      setUnreadDivider(computed);
    }
  }, [roomId, messages, scrollMemory]);

  useEffect(() => {
    if (seenTailRef.current.roomId === roomId && lastMsg && lastMsg.id !== seenTailRef.current.id) {
      if (lastMsg.mine) {
        pinToBottom();
        scrollMemory.clearUnread(roomId);
        pendingUnreadCountRef.current = 0;
        setUnreadDivider(null);
      } else if (!pinnedRef.current && !lastMsg.event) {
        setUnreadSinceScroll((c) => c + 1);
        const preview = lastMsg.text.replace(/\s+/g, " ").trim();
        if (preview) setLastAssistantPreview(preview.slice(0, 120));
      }
    }
    seenTailRef.current = { roomId, id: lastMsg?.id };
  }, [roomId, lastMsg, pinToBottom, scrollMemory]);

  const totalVirtualHeight = virtualizer.getTotalSize();
  const shownLive: readonly AttributedLive[] = liveTurns ?? (liveTurn ? [{ live: liveTurn, agent: null }] : []);
  const liveSplit = splitLiveTurns(shownLive, { streamLive: isDirectDm });
  const prevShownLiveCountRef = useRef(shownLive.length);
  useEffect(() => {
    const hadLive = prevShownLiveCountRef.current > 0;
    prevShownLiveCountRef.current = shownLive.length;
    if (hadLive && shownLive.length === 0 && !pinnedRef.current && !lastOutcome) {
      setLastAssistantSettled(true);
    }
  }, [lastOutcome, shownLive.length]);
  const [settlingHold, setSettlingHold] = useState(false);
  const prevWorkingLenRef = useRef(liveSplit.working.length);
  const prevHandedRef = useRef<number | null>(handedOffId);
  useEffect(() => {
    const hadWorking = prevWorkingLenRef.current > 0;
    const handoffChanged = handedOffId !== null && handedOffId !== prevHandedRef.current;
    prevWorkingLenRef.current = liveSplit.working.length;
    prevHandedRef.current = handedOffId;
    if (liveSplit.working.length > 0) {
      setSettlingHold(false);
      return undefined;
    }
    if (!(hadWorking && handoffChanged) || reducedMotion) return undefined;
    setSettlingHold(true);
    const timer = setTimeout(() => setSettlingHold(false), SETTLE_TOTAL_MS);
    return () => clearTimeout(timer);
  }, [handedOffId, liveSplit.working.length, reducedMotion]);
  // Exclude per-token live text length from tailSignature so ResizeObserver follows height growth smoothly without scroll thrash.
  const tailSignature = `${roomId}:${rows.length}:${messages.length}:${shownLive.length}:${liveSplit.streaming.length}:${lastOutcome ? lastOutcome.kind : ""}:${failedSends.length}:${totalVirtualHeight}`;
  const prevMsgCountRef = useRef(messages.length);
  useEffect(() => {
    const grew = messages.length > prevMsgCountRef.current;
    prevMsgCountRef.current = messages.length;
    if (!pinnedRef.current) return undefined;
    snapFrameRef.current = requestAnimationFrame(() => {
      snapFrameRef.current = null;
      snapToBottom(grew);
    });
    return cancelSnap;
  }, [tailSignature, messages.length, snapToBottom, cancelSnap]);

  const isEmpty = messages.length === 0 && shownLive.length === 0 && failedSends.length === 0 && !lastOutcome;
  useEffect(() => {
    const el = scrollRef.current;
    if (!el || typeof ResizeObserver === "undefined") return undefined;
    const ro = new ResizeObserver(() => snapToBottom(false));
    ro.observe(el);
    if (el.firstElementChild) ro.observe(el.firstElementChild);
    return () => ro.disconnect();
  }, [isEmpty, snapToBottom]);

  // Jump-to-message scroll + temporary ring highlight.
  useEffect(() => {
    if (!jumpRequest || jumpRequest.room !== roomId) return undefined;
    const idx = rows.findIndex((row) =>
      row.kind === "message" || row.kind === "groupEvent" ? row.msg.id === jumpRequest.messageId : row.ids.includes(jumpRequest.messageId),
    );
    if (idx < 0) return undefined;

    virtualizer.scrollToIndex(idx, { align: "center" });
    setHighlightedId(jumpRequest.messageId);
    onClearJumpRequest();
    const timer = setTimeout(() => setHighlightedId(null), 2400);
    return () => clearTimeout(timer);
  }, [jumpRequest, roomId, rows, virtualizer, onClearJumpRequest]);

  // Any move up by the user unpins, however close to the bottom (scrollbar drag, keys, touch); a move up that still
  // ends at the bottom is the content shrinking, not the user. Back within REPIN_PX of the bottom re-pins.
  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    cancelRestore();
    const top = el.scrollTop;
    const distanceFromBottom = el.scrollHeight - top - el.clientHeight;
    const movedUp = top < lastScrollTopRef.current - 1;
    lastScrollTopRef.current = top;
    if (movedUp && distanceFromBottom > 1) {
      if (pinnedRef.current) setPinned(false);
    } else if (distanceFromBottom <= REPIN_PX && !pinnedRef.current) {
      setPinned(true);
    }
    scrollMemory.setScroll(roomId, { scrollTop: top, atBottom: pinnedRef.current });
    if (top < 48 && hasEarlier && !loadingEarlier) {
      onLoadEarlier().catch(() => undefined);
    }
  };

  // Attaches the highlighted excerpt, with what was written about it (blank: a bare quote), to the composer.
  const applySelectionQuote = () => {
    if (!selectionQuote) return;
    const target = messages.find((m) => m.id === selectionQuote.messageId);
    if (!target) return;
    onReply({
      messageId: target.id,
      mine: target.mine,
      at: target.at,
      previewText: selectionQuote.excerpt,
      quotedExcerpt: selectionQuote.excerpt,
      comment: selectionComment.trim() || null,
    });
    window.getSelection()?.removeAllRanges();
    closeSelectionPopover();
  };

  // A trackpad's smallest upward delta unpins before the next frame can snap back down (pinch zoom aside).
  const handleWheel = (e: WheelEvent<HTMLDivElement>) => {
    if (e.deltaY < 0 && !e.ctrlKey && e.currentTarget.scrollTop > 0 && pinnedRef.current) {
      cancelRestore();
      setPinned(false);
      scrollMemory.setScroll(roomId, { scrollTop: e.currentTarget.scrollTop, atBottom: false });
    }
  };

  // Empty rooms normally open on Ask Home (ChatRoomView); this is the quiet fallback.
  if (isEmpty) {
    return (
      <div className="flex flex-1 items-center justify-center bg-[var(--eh-bg)] px-6">
        <EmptyState
          icon={<EmberMark variant="compact" size={28} state="idle" />}
          title={roomName}
          description={
            connectionMode === "no_internet"
              ? "No internet connection. Check your connection and try again."
              : `Start a conversation below, drop files to attach, or press ${isMac ? "⌘K" : "Ctrl+K"} to search.`
          }
          action={
            connectionMode === "offline" ? (
              <Button variant="secondary" size="sm" onClick={onConnectHut}>
                Reconnect to this computer
              </Button>
            ) : undefined
          }
        />
      </div>
    );
  }

  const virtualItems = virtualizer.getVirtualItems();
  // One-tap answers only ever show under the room's latest message, an answer, with nothing failed after it.
  const last = messages[messages.length - 1];
  const quickId = last && !last.mine && !last.event && last.suggestedReplies?.length && failedSends.length === 0 ? last.id : null;
  const replyLine = (msg: ChatMsg): string | null => {
    if (msg.mine || msg.event) return null;
    const at = messages.indexOf(msg);
    const prev = at > 0 ? messages[at - 1] : undefined;
    return prev?.mine ? replyingToLine(prev.text, mentionInfo.agentNames, "you") : null;
  };
  const renderBubble = (msg: ChatMsg, isLatestAskForThread?: boolean) => {
    const isNew = seenOnMount.room === roomId && !seenOnMount.ids.has(msg.id);
    const bubble = (
      <MessageBubble
        mentions={mentionInfo.names}
        replyingTo={replyLine(msg)}
        message={msg}
        authorLabel={authorLabel}
        authorRole={authorRole}
        authorTitle={authorTitle}
        isDirectDm={isDirectDm}
        isLatestAskForThread={isLatestAskForThread}
        justArrived={msg.id === handedOffId}
        isPinned={Boolean(msg.pinned) || pinnedIds.has(msg.id)}
        isHighlighted={highlightedId === msg.id}
        onReply={onReply}
        onJumpToMessage={onJumpToMessage}
        onPinToggle={onPinToggle}
        onOpenReport={onOpenReport}
        onOpenTrace={onOpenTrace}
        onBranchAsTask={onBranchAsTask}
        onExplainSimply={onExplainSimply}
        onNavigate={onNavigate}
        onOpenExternal={onOpenExternal}
        onOpenThread={onOpenThread}
        workedMs={workedById.get(msg.id) ?? null}
        roomId={roomId}
        onQuickReply={onQuickReply && msg.id === quickId ? (text) => onQuickReply(msg.id, text) : undefined}
        canReport={canReport}
        localOpsReport={opsOutboxByMessage?.[msg.id] ?? null}
        serverUnreachable={serverUnreachable}
        onReportToOps={onReportToOps}
        onRetryOpsReport={onRetryOpsReport}
        onReportAgainFromCard={onReportAgainFromCard}
        onTrackAsIssue={onTrackAsIssue}
        onPullBack={onPullBackText && msg.mine && !msg.event && msg.id > 0 && msg.id > lastNonMineId ? handlePullBack : undefined}
      />
    );
    return isNew || (msg.mine && msg.id < 0) ? (
      <div className={msg.mine ? "eh-msg-send eh-send-wave" : "eh-msg-settle"} data-testid={`msg-enter-${msg.id}`}>
        {bubble}
      </div>
    ) : (
      bubble
    );
  };

  const renderRow = (row: Row) => {
    const showUnread =
      unreadDivider !== null &&
      (row.kind === "message" || row.kind === "groupEvent"
        ? row.msg.id === unreadDivider.firstUnreadMessageId
        : row.ids.includes(unreadDivider.firstUnreadMessageId));
    const label = showUnread && unreadDivider ? formatUnreadDividerLabel(unreadDivider.count) : "";
    const content = (() => {
      if (row.kind === "threadUpdateFold") {
        const foldHighlighted = highlightedId !== null && row.ids.includes(highlightedId);
        return (
          <Suspense fallback={null}>
            <LazyThreadUpdateFold
              id={String(row.ids[0] ?? row.key)}
              msgs={row.msgs}
              issues={issues}
              roomId={roomId}
              isDirectDm={isDirectDm}
              isHighlighted={foldHighlighted}
              highlightedMessageId={foldHighlighted ? highlightedId : null}
              onOpenThread={onOpenThread}
            />
          </Suspense>
        );
      }
      if (row.kind === "groupEvent") {
        return (
          <GroupEventPill block={row.block} fallbackText={row.msg.text} id={row.msg.id} isHighlighted={highlightedId === row.msg.id} />
        );
      }
      if (row.kind === "events") {
        return (
          <EventBatch
            text={row.text}
            noticer={authorLabel}
            ids={row.ids}
            isHighlighted={highlightedId !== null && row.ids.includes(highlightedId)}
          />
        );
      }
      return renderBubble(row.msg, row.isLatestAskForThread);
    })();
    if (!showUnread) return content;
    return (
      <>
        <div
          data-testid="unread-messages-divider"
          role="separator"
          aria-label={label}
          className="mb-3 flex items-center gap-2 text-micro font-medium text-[var(--eh-text-faint)]"
        >
          <span className="h-px flex-1 bg-[var(--eh-border-subtle)]" aria-hidden="true" />
          <span>{label}</span>
          <span className="h-px flex-1 bg-[var(--eh-border-subtle)]" aria-hidden="true" />
        </div>
        {content}
      </>
    );
  };
  // Above the highlight when there is room, else just under it; centred on it, kept inside the window.
  const popoverTop = selectionQuote
    ? selectionQuote.rect.top - 112 >= 56
      ? selectionQuote.rect.top - 112
      : selectionQuote.rect.top + selectionQuote.rect.height + 8
    : 0;
  const popoverLeft = selectionQuote
    ? Math.max(
        16,
        Math.min(
          selectionQuote.rect.left + selectionQuote.rect.width / 2 - 150,
          (typeof window !== "undefined" ? window.innerWidth : 1200) - 316,
        ),
      )
    : 0;

  return (
    <div className="relative flex min-h-0 flex-1 flex-col bg-[var(--eh-bg)]">
      {/* Floating selection popover: the excerpt over a quiet "Write a reply" input. It takes focus only when clicked. */}
      {selectionQuote && (
        <form
          style={{ top: `${popoverTop}px`, left: `${popoverLeft}px` }}
          onPointerDown={() => {
            popoverEngagedRef.current = true;
          }}
          onBlur={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget)) {
              popoverEngagedRef.current = false;
              refreshSelection();
            }
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              closeSelectionPopover();
            }
          }}
          onSubmit={(e) => {
            e.preventDefault();
            applySelectionQuote();
          }}
          className="eh-no-drag fixed z-40 flex w-[300px] flex-col gap-2 rounded-[12px] border border-[var(--eh-border)] bg-[var(--eh-surface-popover)] p-2.5 shadow-[var(--eh-shadow-md)]"
        >
          <QuoteExcerpt text={selectionQuote.excerpt} lines={2} />
          <QuoteField
            label="Write a reply to this quote"
            placeholder="Write a reply"
            value={selectionComment}
            onChange={setSelectionComment}
            inputRef={commentInputRef}
          >
            <IconButton
              type="submit"
              size="sm"
              aria-label="Add comment"
              onMouseDown={(e) => e.preventDefault()}
              icon={<Icon name="message-text" className="h-4 w-4" />}
            />
          </QuoteField>
        </form>
      )}

      <div
        ref={scrollRef}
        onScroll={handleScroll}
        onWheel={handleWheel}
        onMouseUp={refreshSelection}
        onKeyUp={refreshSelection}
        data-testid="chat-message-list"
        className="flex flex-1 flex-col overflow-y-auto px-4 pt-7 pb-0"
        style={topClearance ? { paddingTop: topClearance } : undefined}
      >
        {/* A short chat sits on the composer, as the W1 and W4.3 frames draw it; a long one scrolls as before. */}
        <div className="mx-auto mt-auto flex w-full max-w-column shrink-0 flex-col">
          {/* Earlier History Pagination Button */}
          {hasEarlier && (
            <div className="mb-3 flex justify-center">
              <Button
                size="sm"
                variant="secondary"
                loading={loadingEarlier}
                iconLeft={<Icon name="history" className="h-3.5 w-3.5" />}
                onClick={() => {
                  onLoadEarlier().catch(() => undefined);
                }}
              >
                {loadingEarlier ? "Loading earlier…" : "Load earlier messages"}
              </Button>
            </div>
          )}

          {/* Virtualized Messages (or zero-height initial fallback before layout measurement) */}
          {virtualItems.length > 0 ? (
            <div style={{ height: `${virtualizer.getTotalSize()}px`, position: "relative", width: "100%" }}>
              {virtualItems.map((vRow) => {
                const row = rows[vRow.index];
                if (!row) return null;
                return (
                  <div
                    key={vRow.key}
                    data-index={vRow.index}
                    ref={virtualizer.measureElement}
                    style={{
                      position: "absolute",
                      top: 0,
                      left: 0,
                      width: "100%",
                      transform: `translateY(${vRow.start}px)`,
                    }}
                    className={rowGap(row)}
                  >
                    {renderRow(row)}
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="flex flex-col">
              {rows.slice(-40).map((row) => (
                <div key={row.key} className={rowGap(row)}>
                  {renderRow(row)}
                </div>
              ))}
            </div>
          )}

          {/* Failed Outgoing Retry Cards */}
          {failedSends.map((failed) => (
            <div
              key={failed.localId}
              data-testid={`failed-send-${failed.localId}`}
              className="mt-2 flex items-center justify-between gap-3 self-end rounded-[12px] border border-[var(--eh-danger)] bg-[var(--eh-danger-soft)] px-3.5 py-2 text-caption text-[var(--eh-text)]"
            >
              <div className="flex min-w-0 items-center gap-2">
                <Icon name="alert-circle" className="h-4 w-4 shrink-0 text-[var(--eh-danger)]" />
                <div className="min-w-0">
                  <div className="truncate font-medium">{failed.text}</div>
                  <div className="text-micro text-[var(--eh-danger)]">{failed.error}</div>
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-1">
                <Button
                  size="sm"
                  variant="secondary"
                  iconLeft={<Icon name="rotate-ccw" className="h-3 w-3" />}
                  onClick={() => onRetryFailed(failed.localId)}
                >
                  Retry
                </Button>
                <IconButton
                  size="sm"
                  variant="ghost"
                  aria-label="Dismiss failed message"
                  icon={<Icon name="x" className="h-3.5 w-3.5" />}
                  onClick={() => onDismissFailed(failed.localId)}
                />
              </div>
            </div>
          ))}

          {/*
           * Live turns: each Agent already streaming a reply keeps its own readable row; every Agent still thinking or
           * working shares one compact grouped row beneath them.
           */}
          {(shownLive.length > 0 || settlingHold) && (
            <div data-testid="live-turns" className="mt-2 flex flex-col gap-5">
              {liveSplit.streaming.map(({ live, agent }) => (
                <LiveTurnView
                  key={`${agent?.id ?? "own"}:${live.turn ?? 0}`}
                  live={live}
                  agent={agent}
                  resolveTaskTitle={resolveTaskTitle}
                  onOpenLink={openLiveLink}
                  streamRaw={isDirectDm && live.text.trim().length > 0}
                />
              ))}
              {(liveSplit.working.length > 0 || settlingHold) && <WorkingGroupRow turns={liveSplit.working} handedOffId={handedOffId} />}
            </div>
          )}

          {shownLive.length === 0 && !settlingHold && lastOutcome && (
            <TurnOutcomeRow outcome={lastOutcome} onRetry={onRetryOutcome} onDismiss={onDismissOutcome} />
          )}
        </div>
      </div>

      {/* Scroll-to-latest / Done pill (#13) when scrolled up */}
      {!atBottom &&
        (() => {
          const donePill = deriveDonePillState({
            scrolledUp: true,
            unreadSinceScroll,
            lastAssistantSettled,
            lastAssistantPreview,
          });
          return (
            <div className="pointer-events-none absolute right-6 bottom-3 z-20 flex justify-end">
              <Button
                size="sm"
                variant="secondary"
                data-testid={donePill.visible ? "scrolled-up-done-pill" : undefined}
                aria-label={donePill.visible ? `${donePill.label} · Latest` : "Latest"}
                iconLeft={<Icon name="arrow-down" className="h-3.5 w-3.5" />}
                onClick={() => pinToBottom(true)}
                className="pointer-events-auto shadow-[var(--eh-shadow-md)]"
              >
                {donePill.visible ? donePill.label : "Latest"}
              </Button>
            </div>
          );
        })()}
    </div>
  );
}
