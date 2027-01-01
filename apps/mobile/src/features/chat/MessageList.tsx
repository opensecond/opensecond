import type { ClientKernel } from "@opensecond/client-kernel";
import { FlashList, type FlashListRef } from "@shopify/flash-list";
import type { PullBackCheckMessage } from "@opensecond/client-sync/scheduledAndGestures";
import * as Clipboard from "expo-clipboard";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, memo, type ReactNode } from "react";
import {
  ActivityIndicator,
  Platform,
  Pressable,
  StyleSheet,
  View,
  type NativeScrollEvent,
  type NativeSyntheticEvent,
  type ScrollViewProps,
} from "react-native";
import { KeyboardChatScrollView, KeyboardEvents } from "react-native-keyboard-controller";
import Animated, { useReducedMotion } from "react-native-reanimated";
import type {
  AgentRow,
  ChatMsg,
  DecisionCardBlock,
  DelegationGroupBlock,
  IncidentReportBlock,
  Issue,
  Live,
  LiveActivityGroup,
  LiveStep,
  LiveSubagent,
  LiveTypingState,
  QueuedMessage,
  RoomRow,
  TaskStatus,
  ThinkingStep,
  ThreadAnchor,
} from "@/api";
import { deriveDonePillState } from "@opensecond/client-sync/chatMotions";
import { daysFromToday, parseInstant, shortDate, weekdayClock } from "@/format/time";
import type { LocalOpsReportEntry } from "@/sync/outbox";
import { inBackground } from "@/log";
import {
  matchMessageDecorators,
  renderIsolatedContribution,
  useMessageDecorators,
  type MobileMessageDecoratorContext,
  type MobileMessageDecoratorEntry,
} from "@/plugins/contributions";
import { OWN_LIVE_KEY, liveAgentKey, type TurnOutcome } from "@/state/live";
import type { Pending } from "@/state/talk";
import { MOTION, makeUpwardSettle, useTheme, type CastRole } from "@/theme";
import { ActionSheet, Button, Icon, Loading, Text, type MentionMeta, type SheetAction } from "@/ui";
import { copyText } from "@/ui/markdownParse";
import { USER_TURN_GAP, workedDurationMs } from "./agentSurfaces";
import { AssistantBubble, Stamp, UserBubble } from "./Bubbles";
import { ColdOpenPreview } from "./ColdOpenPreview";
import { SCROLL_TO_BOTTOM_GAP } from "./composerSurface";
import { EventBatch } from "./EventBatch";
import { GroupEventPill } from "./GroupEventPill";
import { isMessagePinned } from "./pinnedMessages";
import {
  createPinController,
  isNewSend,
  newestFollowSignature,
  newestOffset,
  visibleContentAnchor,
  type PinAction,
  type ScrollPhase,
} from "./pinning";
import { ProposalCards } from "./ProposalCards";
import { QuickReplies } from "./QuickReplies";
import { quickRepliesOf } from "./quickReplyChips";
import { canQuoteMessage } from "./quoteSelection";
import { DelegationGroupCard } from "./DelegationGroupCard";
import { replyingTo } from "./mentions";
import { resolveMobileMessageAuthor } from "./messageAttribution";
import { buildOpsMenuDescriptor, getOpsReportReceiptBlock, hasIncidentReportBlock } from "./opsBlocks";
import { buildRows, type Row } from "./rows";
import { canSwipeReplyMessage } from "./swipeReply";
import { SwipeReplyRow } from "./SwipeReplyRow";
import { ThreadUpdateFold, ThreadUpdateRow } from "./ThreadUpdateRow";
import { isThreadUpdate } from "./threadUpdates";
import { useWarmChat } from "./warmChat";
import type { ActionPromptBlockData, BotHatchedBlockData, MemoryAttributionItem } from "@opensecond/client-sync/mentionsAndActions";
import { parseBotHatchedBlock } from "./Phase3Blocks";
import { Welcome } from "./Welcome";
import { LivingHairBot } from "./LivingHairBot";
import { isLegacyWorkerBriefMessage, resolveThreadLiveLine } from "./threadChatModel";
import { MAIN_AGENT_ID } from "./liveAgents";
import { LiveTurns, SETTLE_TOTAL_MS, TurnOutcomeRow } from "./WorkingGroup";
import { splitLiveTurns, type WorkingTurn } from "./workingTurns";

export interface ThreadOriginInfo {
  roomId: number;
  roomName: string;
  at?: string | null;
  anchorMessage?: ThreadAnchor | null;
}

export interface ThreadStatusFooterInfo {
  kind: "done" | "stuck" | "stopped";
  agentName: string;
}

export type MessageListItem =
  | Row
  | { kind: "pending"; key: "pending" }
  | { kind: "working"; key: "working" }
  | { kind: "outcome"; key: "outcome" }
  | { kind: "queued"; key: string; item: QueuedMessage }
  | { kind: "threadStatus"; key: "thread-status" };

export type MessageListItemType =
  | "user"
  | "assistant"
  | "media"
  | "thread_update"
  | "thread_update_fold"
  | "group_event"
  | "event_batch"
  | "pending"
  | "working"
  | "outcome"
  | "queued"
  | "thread_status";

/** Classifies each chat row into a dedicated FlashList recycling pool. */
export function getMessageListItemType(item: MessageListItem): MessageListItemType {
  switch (item.kind) {
    case "pending":
      return "pending";
    case "working":
      return "working";
    case "outcome":
      return "outcome";
    case "threadUpdateFold":
      return "thread_update_fold";
    case "queued":
      return "queued";
    case "threadStatus":
      return "thread_status";
    case "groupEvent":
      return "group_event";
    case "events":
      return "event_batch";
    case "message":
      if (isThreadUpdate(item.msg)) return "thread_update";
      if ((item.msg.files?.length ?? 0) > 0) return "media";
      return item.msg.mine ? "user" : "assistant";
  }
}

const FLASH_MVCP = { disabled: false } as const;
const DRAW_DISTANCE_PX = 600;
const NO_LANES: readonly Live[] = [];
const NO_STEPS: readonly LiveStep[] = [];
const NO_GROUPS: readonly LiveActivityGroup[] = [];
const NO_SUBAGENTS: readonly LiveSubagent[] = [];
const NO_THINKING_STEPS: readonly ThinkingStep[] = [];
const NO_TYPING_STATES: Readonly<Record<string, LiveTypingState>> = {};
const useIsomorphicLayoutEffect = typeof window !== "undefined" ? useLayoutEffect : useEffect;

export interface MessageListProps {
  /** The room on screen: another one opens at its newest message. */
  room: number;
  /** Who noticed the room's events, as its quiet lines say it: the ember by its name, or the room's agent. */
  noticer: string;
  /** The room's messages, oldest first; undefined while a room never held is on its way. */
  chat: readonly ChatMsg[] | undefined;
  pending: Pending | undefined;
  /** Your message reached the room's chat: its own copy shows instead. */
  delivered: boolean;
  working: boolean;
  doing: string | null;
  doingSeq?: number;
  /** The turn's trail of steps, while OpenSecond works. */
  steps?: readonly LiveStep[];
  /** Purposeful grouped work summaries folded from `steps`. */
  groups?: readonly LiveActivityGroup[];
  /** Live helper subagents telemetry in the active turn. */
  subagents?: readonly LiveSubagent[];
  /** Server-sanitized plain human step lines for the Tap-to-Peek Thinking sheet. */
  thinkingSteps?: readonly ThinkingStep[];
  /** Streamed reply text accumulated so far in the live turn. */
  liveText?: string;
  /** Masked live thinking summary tail. */
  thinking?: string | null;
  /** Optional heading for the active thinking block. */
  thinkingHeading?: string | null;
  /** ISO-8601 UTC start timestamp for elapsed timer display. */
  startedAt?: string | null;
  /** Monotonic server turn id for scoping text reveal progress. */
  turnId?: number | null;
  /** Id of the message that was just morphed atomically from the live stream. */
  handedOffId?: number | null;
  /** Latest server typing state keyed by live agent id (`"thinking"`, `"tooling"`, `"composing"`). */
  typingStates?: Readonly<Record<string, LiveTypingState>>;
  /** True when the chat screen is currently focused (pauses off-screen animations when false). */
  screenFocused?: boolean;
  /** The Agent whose turn the live row above shows: its emblem and name lead the phase word. */
  agent?: { id: string; name: string } | null;
  /** Other Agents' live turns running beside the Channel's own, each shown as its own row under it. */
  lanes?: readonly Live[];
  /** Names a lane's Agent. */
  laneAgent?: (live: Live) => { id: string; name: string };
  hasEarlier: boolean;
  onLoadEarlier: () => Promise<void>;
  onReply: (m: ChatMsg) => void;
  /** "Quote text…": highlight a specific excerpt of a message into a reply. */
  onQuoteText?: (m: ChatMsg) => void;
  onRetry: () => void;
  onLink: (url: string) => void;
  /** "Explain simply": the same answer again in simpler words. */
  onExplain: (m: ChatMsg) => void;
  /** "Branch as task…": promote this message into a task thread. */
  onBranch?: (m: ChatMsg) => void;
  /** "Track in # issues": track this message as a Space issue with duplicate check. */
  onTrackIssue?: (m: ChatMsg) => void;
  onOpenIssueThread?: (taskId: number, key: string, threadRoom: number | null) => void;
  onPickIssueDecision?: (taskId: number, threadRoom: number | null, choice: string) => void;
  onResolveDuplicate?: (messageId: number, action: "merge" | "create_new") => void;
  /** Open an anchored task thread by room id. */
  onOpenThread?: (room: number) => void;
  pinnedIds?: ReadonlySet<number>;
  onPin?: (m: ChatMsg) => void;
  onUnpin?: (m: ChatMsg) => void;
  jumpTarget?: { id: number; seq: number } | null;
  /** Monotonically bumped when a notification or unread row opens this room so the newest message is revealed. */
  revealNewestSeq?: number;
  onStarter: (text: string) => void;
  /** Remembered project label shown in the 3-pill strip on new threads. */
  projectName?: string | null;
  onPickProject?: () => void;
  /** Remembered execution device label shown in the 3-pill strip on new threads. */
  deviceLabel?: string | null;
  deviceOnline?: boolean | null;
  deviceIsCloud?: boolean;
  deviceLastSeenLabel?: string | null;
  onPickDevice?: () => void;
  /** Whether the new thread runs in an isolated git worktree ("Own copy"). */
  worktree?: boolean;
  onToggleWorktree?: () => void;
  /** Optional Phase 3 inline block & memory attribution handlers. */
  onPressMemoryAttribution?: (items: readonly MemoryAttributionItem[]) => void;
  onActionPrompt?: (block: ActionPromptBlockData, actionId: string, label: string, messageId?: number) => Promise<void> | void;
  onConnectHatchedBot?: (block: BotHatchedBlockData) => void;
  onOpenHatchedBotChat?: (block: BotHatchedBlockData) => void;
  onDismissHatchedBot?: (block: BotHatchedBlockData) => void;
  dismissedBotIds?: ReadonlySet<string>;
  /** Sends a one-tap answer offered under the newest reply. */
  onQuickReply?: (text: string) => void;
  taskStatus: (id: number) => TaskStatus | undefined;
  /** How far the list's bottom sits above the screen's when the keyboard is down (the tab bar): the keyboard lifts the
   * newest messages by its height less this, together with the message box. */
  keyboardOffset: number;
  /** What covers the list's ends: the header above, the message box and the tab bar below; it scrolls under them. */
  insets: { top: number; bottom: number };
  /** What the list shows before the room's chat is here (OpenSecond not reached yet, or why not); "Opening the chat" if unset. */
  waiting?: ReactNode;
  /** The handles that `@mention` the room's Agents: a reply to a message that names one says `replying to @you`. */
  mentionHandles?: readonly string[];
  /** Rich metadata for rendering inline mention chips with avatars, tint, and presence. */
  mentions?: readonly MentionMeta[];
  onMentionPress?: (meta: MentionMeta) => void;
  /** Configured agents for per-message `authorAgentId` attribution and delegation rollup cards. */
  agents?: readonly AgentRow[];
  /** Live issues/tasks for hydrating thread update cards with owner, state, and decision buttons. */
  issues?: readonly Issue[];
  /** Rooms list for resolving a thread update's own room owner without falling back to the chat lead. */
  rooms?: readonly RoomRow[];
  /** Current room metadata to distinguish multi-agent Channels from calm 1:1 DMs and show cold-open previews. */
  roomRow?: Pick<RoomRow, "id" | "kind" | "agents"> & Partial<Pick<RoomRow, "name" | "last" | "lastAt" | "lastMine">>;
  isDirectDm?: boolean;
  onCancelDelegation?: (parentThreadId: number) => void | Promise<void>;
  onPickDecision?: (block: DecisionCardBlock, choice: string) => Promise<void> | void;
  /** Active delegation groups shown at the newest end of a Thread before their rollup message lands. */
  liveDelegations?: readonly DelegationGroupBlock[];
  /** Stopped or failed turn outcome shown in-place with optional Retry / partial draft. */
  lastOutcome?: TurnOutcome | null;
  onRetryOutcome?: () => void;
  onDismissOutcome?: () => void;
  canReport?: boolean;
  opsReportsByMessage?: Readonly<Record<number, LocalOpsReportEntry | undefined>>;
  serverUnreachable?: boolean;
  onReportToOps?: (m: ChatMsg, opts?: { localEntry?: LocalOpsReportEntry | null; previousReportId?: number | null }) => void;
  onRetryOpsReport?: (clientId: string) => void;
  onReportAgainFromCard?: (block: IncidentReportBlock) => void;
  /** Recalls an own message before an assistant reply lands after it. */
  onPullBack?: (messageId: number) => void | Promise<void>;
  onJumpToRoomMessage?: (roomId: number, messageId: number) => void;
  onJumpNotFound?: (messageId: number) => void;
  /** Raw task brief used to filter legacy copied worker brief messages inside thread chats. */
  threadBrief?: string | null;
  /** Enables calm version-1 thread chat presentation inside this list. */
  isThread?: boolean;
  /** Name of the agent answering in this thread chat. */
  threadAgentName?: string;
  /** Cast role used for the agent's calm live avatar in this thread chat. */
  threadAgentRole?: CastRole;
  /** Source chat link and original message anchored at the start of this thread. */
  threadOrigin?: ThreadOriginInfo | null;
  /** Navigates back to the source chat and jumps to the original message. */
  onOpenOrigin?: () => void;
  /** Opens the unified thread info sheet when tapping the calm live line. */
  onOpenThreadInfo?: () => void;
  /** One calm, human-readable line showing what the agent is doing right now. */
  threadLiveLine?: string | null;
  /** Terminal status row shown at the bottom of an idle thread with no queued messages. */
  threadStatusFooter?: ThreadStatusFooterInfo | null;
  /** Retries a stuck thread. */
  onRetryStuck?: () => void;
  /** Stops current work without losing queued messages and delivers the queued message immediately. */
  onSendNow?: (messageId: number) => void;
  /** Talk-service queued messages waiting to be read in this thread. */
  threadQueuedItems?: readonly QueuedMessage[];
  /** Optional client kernel override for testing. */
  kernel?: ClientKernel;
}

/**
 * The conversation, newest at the bottom like Messages. It opens at the newest message, and a send goes back to it.
 * Pinned to the newest unless you scrolled up to read; then nothing moves the page, and a button (a pill saying so when
 * OpenSecond said something since) takes you back down.
 */
export function MessageList(props: MessageListProps) {
  const {
    room,
    noticer,
    chat,
    pending,
    delivered,
    working,
    doing,
    doingSeq,
    steps,
    groups,
    subagents,
    thinkingSteps,
    liveText = "",
    thinking = null,
    thinkingHeading = null,
    startedAt = null,
    turnId = null,
    handedOffId = null,
    typingStates = NO_TYPING_STATES,
    screenFocused = true,
    agent = null,
    lanes = NO_LANES,
    laneAgent,
    hasEarlier,
    onLoadEarlier,
    onLink,
    taskStatus,
    pinnedIds,
    onPin,
    onUnpin,
    jumpTarget,
    revealNewestSeq = 0,
    keyboardOffset,
    insets,
  } = props;
  const { colors, spacing } = useTheme();
  const messageDecorators = useMessageDecorators(props.kernel);
  const reduced = useReducedMotion();
  const warmLook = useWarmChat();
  const list = useRef<FlashListRef<MessageListItem>>(null);
  const [away, setAway] = useState(false);
  const [holdingPosition, setHoldingPosition] = useState(false);
  const [unseen, setUnseen] = useState(false);
  const [unseenCount, setUnseenCount] = useState(0);
  const [settledWhileAway, setSettledWhileAway] = useState(false);
  const [loading, setLoading] = useState(false);
  const [earlierFailed, setEarlierFailed] = useState(false);
  const loadingEarlierRef = useRef(false);
  const earlierGenRef = useRef(0);
  const [menu, setMenu] = useState<ChatMsg | null>(null);
  const [highlightedId, setHighlightedId] = useState<number | null>(null);
  const [pendingJump, setPendingJump] = useState<{ id: number; attempts: number } | null>(null);
  const [missingJump, setMissingJump] = useState<{ id: number; seq: number } | null>(null);
  const [scrollRequest, setScrollRequest] = useState<{ id: number; index: number; seq: number } | null>(null);
  const [handledJumpSeq, setHandledJumpSeq] = useState<number | null>(null);
  const highlightTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const pagingJump = useRef(false);
  const [seenChat, setSeenChat] = useState<{ room: number; skipIds: Set<number> | null }>(() => ({
    room,
    skipIds: chat !== undefined ? new Set(chat.map((m) => m.id)) : null,
  }));

  if (seenChat.room !== room) {
    setSeenChat({
      room,
      skipIds: chat !== undefined ? new Set(chat.map((m) => m.id)) : null,
    });
  } else if (seenChat.skipIds === null && chat !== undefined) {
    setSeenChat({
      room,
      skipIds: new Set(chat.map((m) => m.id)),
    });
  } else if (handedOffId !== null && seenChat.skipIds !== null && !seenChat.skipIds.has(handedOffId)) {
    const nextSkip = new Set(seenChat.skipIds);
    nextSkip.add(handedOffId);
    setSeenChat({ room, skipIds: nextSkip });
  }
  // The keyboard's share of the list's end (its inset there), and the scroll pinning state machine.
  const keyboardInset = useRef(0);
  const pin = useRef<ReturnType<typeof createPinController> | null>(null);
  const getPin = useCallback(() => (pin.current ??= createPinController()), []);
  const pinTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const keyboardTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const toNewest = useCallback(
    (animated = true) => list.current?.scrollToOffset({ offset: newestOffset(Platform.OS, keyboardInset.current), animated }),
    [],
  );

  // Away or at the newest, driven by `createPinController`: tracks synchronous native iOS inset on scroll events,
  // re-pins when newly arrived content grows after initial mount, and settles short animated scrolls without fighting
  // user drag gestures or keyboard transitions.
  const applyAction = useCallback(
    function apply(action: PinAction) {
      if (action.syncedInset !== undefined) keyboardInset.current = action.syncedInset;
      setAway(action.away);
      setHoldingPosition(action.holdingPosition);
      if (action.clearUnseen) {
        setUnseen(false);
        setUnseenCount(0);
        setSettledWhileAway(false);
      }
      if (action.pinTimerMs === null) {
        clearTimeout(pinTimer.current);
        pinTimer.current = undefined;
      } else if (action.pinTimerMs !== undefined) {
        clearTimeout(pinTimer.current);
        pinTimer.current = setTimeout(() => apply(getPin().onPinTimeout()), action.pinTimerMs);
      }
      if (action.keyboardTimerMs === null) {
        clearTimeout(keyboardTimer.current);
        keyboardTimer.current = undefined;
      } else if (action.keyboardTimerMs !== undefined) {
        clearTimeout(keyboardTimer.current);
        keyboardTimer.current = setTimeout(() => apply(getPin().onKeyboardSettled()), action.keyboardTimerMs);
      }
      if (action.scroll) toNewest(action.scroll.animated);
    },
    [getPin, toNewest],
  );
  const handleScroll = useCallback(
    (phase: ScrollPhase) => (e: NativeSyntheticEvent<NativeScrollEvent>) => {
      applyAction(
        getPin().onScroll(
          Platform.OS,
          e.nativeEvent.contentOffset.y,
          keyboardInset.current,
          phase,
          e.nativeEvent.contentInset?.top,
          phase === "endDrag"
            ? {
                velocityY: e.nativeEvent.velocity?.y,
                targetOffsetY: e.nativeEvent.targetContentOffset?.y,
              }
            : undefined,
        ),
      );
    },
    [applyAction, getPin],
  );
  const onScroll = useMemo(() => handleScroll("scroll"), [handleScroll]);
  const onScrollEndDrag = useMemo(() => handleScroll("endDrag"), [handleScroll]);
  const onMomentumScrollEnd = useMemo(() => handleScroll("momentumEnd"), [handleScroll]);
  const onScrollBeginDrag = useCallback(() => applyAction(getPin().onBeginDrag()), [applyAction, getPin]);
  const onMomentumScrollBegin = useCallback(() => applyAction(getPin().onMomentumBegin()), [applyAction, getPin]);
  const onContentSizeChange = useCallback((_w: number, h: number) => applyAction(getPin().onContentSizeChange(h)), [applyAction, getPin]);
  useEffect(() => {
    const moving = () => applyAction(getPin().onKeyboardMoving());
    const settled = () => applyAction(getPin().onKeyboardSettled());
    const subs = [
      KeyboardEvents.addListener("keyboardWillShow", moving),
      KeyboardEvents.addListener("keyboardWillHide", moving),
      KeyboardEvents.addListener("keyboardDidShow", settled),
      KeyboardEvents.addListener("keyboardDidHide", settled),
    ];
    return () => {
      clearTimeout(pinTimer.current);
      clearTimeout(keyboardTimer.current);
      for (const sub of subs) sub.remove();
    };
  }, [applyAction, getPin]);

  // Down to the newest, at once: it counts as there from this render on, so what this render adds (your message on its
  // way) is laid out at the newest instead of held where you were reading.
  const [toGo, setToGo] = useState<{ animated: boolean; roomReset?: boolean } | null>(null);
  const goNewest = (animated: boolean, roomReset = false) => {
    setAway(false);
    setHoldingPosition(false);
    setUnseen(false);
    setUnseenCount(0);
    setSettledWhileAway(false);
    setToGo({ animated, roomReset });
  };
  const [sentFor, setSentFor] = useState(pending);
  if (pending !== sentFor) {
    setSentFor(pending);
    if (isNewSend(sentFor, pending)) goNewest(true);
  }
  const [shownRoom, setShownRoom] = useState(room);
  const [handledRevealSeq, setHandledRevealSeq] = useState(revealNewestSeq);
  if (room !== shownRoom) {
    setShownRoom(room);
    setHandledRevealSeq(revealNewestSeq);
    setPendingJump(null);
    setHighlightedId(null);
    goNewest(false, true);
  } else if (revealNewestSeq !== handledRevealSeq) {
    setHandledRevealSeq(revealNewestSeq);
    setPendingJump(null);
    setHighlightedId(null);
    goNewest(false, true);
  }
  useEffect(() => {
    pagingJump.current = false;
  }, [room]);
  useEffect(() => {
    return () => {
      clearTimeout(highlightTimer.current);
    };
  }, []);

  const displayChat = useMemo(() => {
    if (!chat) return undefined;
    if (!props.isThread) return chat;
    return chat.filter((m) => !isLegacyWorkerBriefMessage(m, props.threadBrief));
  }, [chat, props.isThread, props.threadBrief]);
  const rows = useMemo(() => buildRows(displayChat ?? [], props.issues), [displayChat, props.issues]);
  const dmAgentId = useMemo(() => {
    if (!props.isDirectDm) return null;
    const match = (props.agents ?? []).find((a) => (a.dmRoomId ?? a.room) === room);
    return match?.id ?? (room === 1 ? MAIN_AGENT_ID : null);
  }, [props.isDirectDm, props.agents, room]);
  const mentionHandles = props.mentionHandles;
  const replyingById = useMemo(() => {
    const out = new Map<number, string>();
    if (!mentionHandles || mentionHandles.length === 0) return out;
    (displayChat ?? []).forEach((m, i) => {
      const who = replyingTo(displayChat ?? [], i, mentionHandles);
      if (who) out.set(m.id, who);
    });
    return out;
  }, [displayChat, mentionHandles]);
  const workedById = useMemo(() => {
    const out = new Map<number, number>();
    (displayChat ?? []).forEach((m, i) => {
      const ms = workedDurationMs(displayChat ?? [], i);
      if (ms !== null) out.set(m.id, ms);
    });
    return out;
  }, [displayChat]);
  const hasStreamText = liveText.trim() !== "";
  // Every live turn in the Channel with whose it is: its own first (also while your message is on its way), then the
  // other Agents' beside it in the order they started. Those streaming prose keep their own rows; the rest share a pill.
  const liveSplit = useMemo(() => {
    const turns: WorkingTurn[] = [];
    if (working || hasStreamText || lanes.length === 0) {
      const ownAgent = agent ?? { id: MAIN_AGENT_ID, name: noticer };
      turns.push({
        key: `own-${turnId ?? 0}`,
        agent: ownAgent,
        doing,
        doingSeq,
        steps: steps ?? NO_STEPS,
        groups: groups ?? NO_GROUPS,
        subagents: subagents ?? NO_SUBAGENTS,
        thinkingSteps: thinkingSteps ?? NO_THINKING_STEPS,
        thinking,
        thinkingHeading,
        startedAt,
        turnId,
        text: liveText,
        typingState: typingStates[ownAgent.id] ?? typingStates[OWN_LIVE_KEY] ?? null,
      });
    }
    for (const lane of lanes) {
      turns.push({
        key: `lane-${lane.agentId ?? ""}-${lane.turn ?? 0}`,
        agent: laneAgent ? laneAgent(lane) : { id: lane.agentId ?? "", name: lane.agentName ?? lane.agentId ?? "" },
        doing: lane.doing ?? null,
        steps: lane.steps ?? NO_STEPS,
        groups: lane.groups ?? NO_GROUPS,
        subagents: lane.subagents ?? NO_SUBAGENTS,
        thinkingSteps: lane.thinkingSteps ?? NO_THINKING_STEPS,
        thinking: lane.thinking ?? null,
        thinkingHeading: lane.thinkingHeading ?? null,
        startedAt: lane.startedAt ?? null,
        turnId: lane.turn ?? null,
        text: lane.text,
        typingState: typingStates[liveAgentKey(lane)] ?? null,
      });
    }
    return splitLiveTurns(turns, { streamLive: Boolean(props.isDirectDm) });
  }, [
    working,
    hasStreamText,
    lanes,
    laneAgent,
    turnId,
    agent,
    noticer,
    doing,
    doingSeq,
    steps,
    groups,
    subagents,
    thinkingSteps,
    thinking,
    thinkingHeading,
    startedAt,
    liveText,
    typingStates,
    props.isDirectDm,
  ]);
  const active = working || hasStreamText || lanes.length > 0 || (pending && !delivered && pending.note === null && !pending.failed);
  const hasWaiting = liveSplit.waiting.length > 0;
  const [settlingHold, setSettlingHold] = useState(false);
  const prevWaitingRef = useRef(hasWaiting);
  const prevHandedOffRef = useRef<number | null>(handedOffId);
  useIsomorphicLayoutEffect(() => {
    const endedOnHandoff = prevWaitingRef.current && !active && handedOffId !== null && handedOffId !== prevHandedOffRef.current;
    prevWaitingRef.current = hasWaiting;
    prevHandedOffRef.current = handedOffId;
    if (active) {
      setSettlingHold(false);
      return undefined;
    }
    if (!endedOnHandoff || reduced) return undefined;
    setSettlingHold(true);
    const timer = setTimeout(() => setSettlingHold(false), SETTLE_TOTAL_MS);
    return () => clearTimeout(timer);
  }, [active, hasWaiting, handedOffId, reduced]);
  const queuedIdsInChat = useMemo(() => {
    const ids = new Set<number>();
    for (const m of displayChat ?? []) {
      if (m.mine && m.queued) ids.add(m.id);
    }
    return ids;
  }, [displayChat]);
  const extraThreadQueued = useMemo(() => {
    if (!props.isThread || !props.threadQueuedItems || props.threadQueuedItems.length === 0) return [];
    return props.threadQueuedItems.filter((q) => !queuedIdsInChat.has(q.id));
  }, [props.isThread, props.threadQueuedItems, queuedIdsInChat]);
  const hasAnyQueued = queuedIdsInChat.size > 0 || extraThreadQueued.length > 0;
  const { items, ephemeralHeadCount } = useMemo<{ items: MessageListItem[]; ephemeralHeadCount: number }>(() => {
    const top: MessageListItem[] = [];
    const suppressStoppedOutcome = Boolean(
      props.isThread && props.lastOutcome?.kind === "stopped" && (hasAnyQueued || props.threadStatusFooter?.kind === "stopped"),
    );
    if (active || settlingHold) top.push({ kind: "working", key: "working" });
    else if (props.isThread && !hasAnyQueued && props.threadStatusFooter) {
      top.push({ kind: "threadStatus", key: "thread-status" });
    } else if (props.lastOutcome && !suppressStoppedOutcome) {
      top.push({ kind: "outcome", key: "outcome" });
    }
    if (extraThreadQueued.length > 0) {
      for (const q of [...extraThreadQueued].reverse()) {
        top.push({ kind: "queued", key: `queued-${q.id}`, item: q });
      }
    }
    if (pending && !delivered) top.push({ kind: "pending", key: "pending" });
    return { items: [...top, ...[...rows].reverse()], ephemeralHeadCount: top.length };
  }, [
    rows,
    pending,
    delivered,
    active,
    settlingHold,
    props.isThread,
    props.lastOutcome,
    props.threadStatusFooter,
    hasAnyQueued,
    extraThreadQueued,
  ]);

  // The list is there from the first frame, empty while the chat is on its way: react-native-screens applies the chat
  // screen's scroll-edge settings to the scroll view it finds when the screen attaches, and finds none if a loading
  // view stands in its place (a cold start opens straight into the chat).
  const opening = displayChat === undefined;
  // One-tap answers show only under the newest message, and hide the moment something of yours is on its way.
  const quickId = quickRepliesOf(displayChat, pending !== undefined && !delivered)?.id ?? null;

  const latestAssistant = useMemo(() => displayChat?.findLast((m) => !m.mine && !m.event), [displayChat]);
  const latest = latestAssistant?.id;
  const seenLatest = useRef(latest);
  const wasWorkingRef = useRef(working);
  useEffect(() => {
    if (latest !== seenLatest.current && (away || holdingPosition)) {
      const prevId = seenLatest.current;
      let added = 1;
      if (displayChat && prevId !== undefined) {
        const prevIdx = displayChat.findIndex((m) => m.id === prevId);
        if (prevIdx >= 0) {
          const arrivals = displayChat.slice(prevIdx + 1).filter((m) => !m.mine && !m.event).length;
          if (arrivals > 0) added = arrivals;
        }
      }
      setUnseen(true);
      setUnseenCount((prev) => prev + added);
    }
    seenLatest.current = latest;
  }, [latest, away, holdingPosition, displayChat]);
  useEffect(() => {
    if (wasWorkingRef.current && !working && (away || holdingPosition)) {
      setSettledWhileAway(true);
    }
    wasWorkingRef.current = working;
  }, [working, away, holdingPosition]);
  const donePill = useMemo(
    () =>
      deriveDonePillState({
        scrolledUp: away,
        unreadSinceScroll: unseen ? Math.max(1, unseenCount) : 0,
        lastAssistantSettled: settledWhileAway && !working,
        lastAssistantPreview: latestAssistant?.text ?? null,
      }),
    [away, unseen, unseenCount, settledWhileAway, working, latestAssistant?.text],
  );
  // At the newest, what arrives (a reply, even behind the working row, or quick replies/proposals) keeps the newest in
  // view; away, it doesn't move.
  const latestMsg = displayChat?.at(-1);
  const latestRow = rows.at(-1);
  const followSignature = useMemo(
    () =>
      newestFollowSignature({
        topItemKey: opening ? undefined : items[0]?.key,
        latestRowKey: latestRow?.key,
        latestMessageId: latestMsg?.id,
        quickReplyMessageId: quickId,
        latestProposalCount: latestMsg && !latestMsg.mine ? (latestMsg.proposals?.length ?? 0) : 0,
        hasStreamText,
        latestFileCount: latestMsg?.files?.length ?? 0,
      }),
    [opening, items, latestRow?.key, latestMsg, quickId, hasStreamText],
  );
  const handledToGo = useRef(toGo);
  const followed = useRef<string | null>(followSignature);
  useIsomorphicLayoutEffect(() => {
    if (toGo && toGo !== handledToGo.current) {
      handledToGo.current = toGo;
      followed.current = followSignature;
      applyAction(toGo.roomReset ? getPin().resetForRoom() : getPin().beginPin(toGo.animated));
      return;
    }
    if (followSignature === followed.current) return;
    const hadPrevious = followed.current !== null;
    followed.current = followSignature;
    if (followSignature !== null) {
      applyAction(getPin().onArrival(hadPrevious));
    }
  }, [toGo, followSignature, applyAction, getPin]);

  const oldestChatId = displayChat?.[0]?.id ?? null;
  const [earlierScope, setEarlierScope] = useState(() => ({ room, oldestChatId }));
  if (earlierScope.room !== room || earlierScope.oldestChatId !== oldestChatId) {
    setEarlierScope({ room, oldestChatId });
    if (earlierFailed) setEarlierFailed(false);
    if (earlierScope.room !== room && loading) setLoading(false);
  }
  useEffect(() => {
    earlierGenRef.current += 1;
    loadingEarlierRef.current = false;
    return () => {
      earlierGenRef.current += 1;
      loadingEarlierRef.current = false;
    };
  }, [room]);

  const earlier = useCallback(async () => {
    if (loadingEarlierRef.current) return;
    loadingEarlierRef.current = true;
    const gen = earlierGenRef.current;
    setEarlierFailed(false);
    setLoading(true);
    try {
      await onLoadEarlier();
    } catch {
      if (earlierGenRef.current === gen) {
        setEarlierFailed(true);
      }
    } finally {
      if (earlierGenRef.current === gen) {
        loadingEarlierRef.current = false;
        setLoading(false);
      }
    }
  }, [onLoadEarlier]);

  const handleEndReached = useCallback(() => {
    if (hasEarlier && !opening && items.length > 0 && !loadingEarlierRef.current && !earlierFailed) {
      inBackground(earlier(), "MessageList: earlier");
    }
  }, [hasEarlier, opening, items.length, earlierFailed, earlier]);

  const jumpIndexOf = useCallback(
    (id: number) =>
      items.findIndex(
        (it) =>
          (it.kind === "message" && it.msg.id === id) ||
          (it.kind === "threadUpdateFold" && it.ids.includes(id)) ||
          (it.kind === "groupEvent" && it.msg.id === id) ||
          (it.kind === "events" && it.ids.includes(id)),
      ),
    [items],
  );

  const jump = useCallback(
    (id: number) => {
      const index = jumpIndexOf(id);
      if (index >= 0) {
        setPendingJump(null);
        setHighlightedId(id);
        setScrollRequest((cur) => ({ id, index, seq: (cur?.seq ?? 0) + 1 }));
        return;
      }
      if (hasEarlier) setPendingJump({ id, attempts: 0 });
      else setMissingJump((cur) => ({ id, seq: (cur?.seq ?? 0) + 1 }));
    },
    [jumpIndexOf, hasEarlier],
  );

  if (jumpTarget && jumpTarget.seq !== handledJumpSeq) {
    setHandledJumpSeq(jumpTarget.seq);
    jump(jumpTarget.id);
  } else if (pendingJump) {
    const foundIndex = jumpIndexOf(pendingJump.id);
    if (foundIndex >= 0) {
      const foundId = pendingJump.id;
      setPendingJump(null);
      setHighlightedId(foundId);
      setScrollRequest((cur) => ({ id: foundId, index: foundIndex, seq: (cur?.seq ?? 0) + 1 }));
    } else if (!hasEarlier || pendingJump.attempts >= 10) {
      const missedId = pendingJump.id;
      setPendingJump(null);
      setMissingJump((cur) => ({ id: missedId, seq: (cur?.seq ?? 0) + 1 }));
    }
  }

  useEffect(() => {
    if (!scrollRequest) return;
    applyAction(getPin().cancelPin());
    if (list.current) {
      inBackground(
        list.current.scrollToIndex({ index: scrollRequest.index, viewPosition: 0.5, animated: true }).catch(() => undefined),
        "MessageList: scrollToIndex",
      );
    }
    const targetId = scrollRequest.id;
    clearTimeout(highlightTimer.current);
    highlightTimer.current = setTimeout(() => {
      setHighlightedId((prev) => (prev === targetId ? null : prev));
    }, 1600);
  }, [scrollRequest, applyAction, getPin]);

  useEffect(() => {
    if (!pendingJump || !hasEarlier || pendingJump.attempts >= 10 || pagingJump.current) return;
    const foundIndex = jumpIndexOf(pendingJump.id);
    if (foundIndex >= 0) return;
    pagingJump.current = true;
    const targetId = pendingJump.id;
    inBackground(
      onLoadEarlier()
        .catch(() => undefined)
        .finally(() => {
          pagingJump.current = false;
          setPendingJump((cur) => (cur && cur.id === targetId ? { id: targetId, attempts: cur.attempts + 1 } : cur));
        }),
      "MessageList: jumpEarlier",
    );
  }, [pendingJump, jumpIndexOf, hasEarlier, onLoadEarlier]);

  const handleOpenMenu = useCallback((m: ChatMsg) => setMenu(m), []);
  const keyExtractor = useCallback((item: MessageListItem) => item.key, []);
  const {
    agents: propsAgents,
    issues: propsIssues,
    rooms: propsRooms,
    roomRow: propsRoomRow,
    isDirectDm: propsIsDirectDm,
    onOpenThread: propsOnOpenThread,
    onCancelDelegation: propsOnCancelDelegation,
    onPickDecision: propsOnPickDecision,
    onOpenIssueThread: propsOnOpenIssueThread,
    onPickIssueDecision: propsOnPickIssueDecision,
    onResolveDuplicate: propsOnResolveDuplicate,
    onPressMemoryAttribution: propsOnPressMemoryAttribution,
    onActionPrompt: propsOnActionPrompt,
    onConnectHatchedBot: propsOnConnectHatchedBot,
    onOpenHatchedBotChat: propsOnOpenHatchedBotChat,
    onDismissHatchedBot: propsOnDismissHatchedBot,
    dismissedBotIds: propsDismissedBotIds,
    mentions: propsMentions,
    onMentionPress: propsOnMentionPress,
    onReply: propsOnReply,
    onQuickReply: propsOnQuickReply,
    onRetry: propsOnRetry,
    lastOutcome: propsLastOutcome,
    onRetryOutcome: propsOnRetryOutcome,
    onDismissOutcome: propsOnDismissOutcome,
    canReport: propsCanReport,
    opsReportsByMessage: propsOpsReportsByMessage,
    serverUnreachable: propsServerUnreachable,
    onReportToOps: propsOnReportToOps,
    onRetryOpsReport: propsOnRetryOpsReport,
    chat: propsChat,
    onReportAgainFromCard: propsOnReportAgainFromCard,
    onPullBack: propsOnPullBack,
    onJumpToRoomMessage: propsOnJumpToRoomMessage,
    onJumpNotFound: propsOnJumpNotFound,
    isThread: propsIsThread,
    threadAgentName: propsThreadAgentName,
    threadAgentRole: propsThreadAgentRole,
    onOpenThreadInfo: propsOnOpenThreadInfo,
    threadLiveLine: propsThreadLiveLine,
    threadStatusFooter: propsThreadStatusFooter,
    onRetryStuck: propsOnRetryStuck,
    onSendNow: propsOnSendNow,
    kernel: propsKernel,
  } = props;
  const resolvedThreadAgentName = propsThreadAgentName ?? agent?.name ?? noticer;
  const ownTypingState = typingStates[agent?.id ?? MAIN_AGENT_ID] ?? typingStates[OWN_LIVE_KEY] ?? null;
  const threadLivePhase = ownTypingState === "composing" || hasStreamText ? "typing" : "thinking";

  useEffect(() => {
    if (!missingJump) return;
    propsOnJumpNotFound?.(missingJump.id);
  }, [missingJump, propsOnJumpNotFound]);

  const renderItem = useCallback(
    ({ item }: { item: MessageListItem }) => {
      switch (item.kind) {
        case "working":
          return propsIsThread ? (
            <ThreadLiveLineRow
              agentName={resolvedThreadAgentName}
              agentRole={propsThreadAgentRole ?? "lead"}
              line={propsThreadLiveLine ?? resolveThreadLiveLine({ doing })}
              phase={threadLivePhase}
              paused={!screenFocused || away}
              onPress={propsOnOpenThreadInfo}
            />
          ) : (
            <LiveTurns turns={liveSplit} handedOffId={handedOffId} paused={!screenFocused || away} onLink={onLink} />
          );
        case "threadStatus":
          return propsThreadStatusFooter ? <ThreadStatusFooterRow status={propsThreadStatusFooter} onRetry={propsOnRetryStuck} /> : null;
        case "queued":
          return (
            <View style={{ gap: spacing.xs }}>
              <UserBubble messageId={item.item.id} text={item.item.fullText ?? item.item.text} onLink={onLink} />
              <QueuedWaitingRow
                agentName={resolvedThreadAgentName}
                working={Boolean(active)}
                messageId={item.item.id}
                onSendNow={propsOnSendNow}
              />
            </View>
          );
        case "outcome":
          return propsLastOutcome ? (
            <TurnOutcomeRow outcome={propsLastOutcome} onRetry={propsOnRetryOutcome} onDismiss={propsOnDismissOutcome} />
          ) : null;
        case "pending":
          return pending ? <PendingRow pending={pending} onRetry={propsOnRetry} onLink={onLink} onQuote={jump} /> : null;
        case "threadUpdateFold":
          return (
            <View>
              {item.stamp && <Stamp date={item.stamp} />}
              <ThreadUpdateFold
                id={String(item.ids[0] ?? item.key)}
                msgs={item.msgs}
                issues={propsIssues}
                agents={propsAgents}
                rooms={propsRooms}
                isDirectDm={propsIsDirectDm}
                dmAgentId={dmAgentId}
                onOpenThread={propsOnOpenThread}
                onOpenIssueThread={propsOnOpenIssueThread}
              />
            </View>
          );
        case "groupEvent":
          return (
            <View>
              {item.stamp && <Stamp date={item.stamp} />}
              <GroupEventPill block={item.block} fallbackText={item.msg.text} />
            </View>
          );
        case "events":
          return (
            <View>
              {item.stamp && <Stamp date={item.stamp} />}
              <EventBatch text={item.text} noticer={noticer} />
            </View>
          );
        case "message": {
          const m = item.msg;
          const isEntering = seenChat.room === room && seenChat.skipIds !== null && !seenChat.skipIds.has(m.id);
          return (
            <MessageRow
              msg={m}
              stamp={item.stamp}
              room={room}
              noticer={noticer}
              warmLook={warmLook}
              reduced={reduced}
              isEntering={isEntering}
              justArrived={m.id === handedOffId}
              replyLine={replyingById.get(m.id) ?? null}
              workedMs={workedById.get(m.id) ?? null}
              pinned={isMessagePinned(m, pinnedIds)}
              highlighted={highlightedId === m.id}
              showQuickReplies={Boolean(propsOnQuickReply && m.id === quickId && m.suggestedReplies)}
              spacingXs={spacing.xs}
              spacingSm={spacing.sm}
              agents={propsAgents}
              issues={propsIssues}
              rooms={propsRooms}
              roomRow={propsRoomRow}
              isDirectDm={propsIsDirectDm}
              dmAgentId={dmAgentId}
              isLatestAskForThread={item.isLatestAskForThread}
              mentions={propsMentions}
              onMentionPress={propsOnMentionPress}
              onOpenThread={propsOnOpenThread}
              onCancelDelegation={propsOnCancelDelegation}
              onPickDecision={propsOnPickDecision}
              onOpenIssueThread={propsOnOpenIssueThread}
              onPickIssueDecision={propsOnPickIssueDecision}
              onResolveDuplicate={propsOnResolveDuplicate}
              onPressMemoryAttribution={propsOnPressMemoryAttribution}
              onActionPrompt={propsOnActionPrompt}
              onConnectHatchedBot={propsOnConnectHatchedBot}
              onOpenHatchedBotChat={propsOnOpenHatchedBotChat}
              onDismissHatchedBot={propsOnDismissHatchedBot}
              dismissedBotIds={propsDismissedBotIds}
              onLink={onLink}
              onOpenMenu={handleOpenMenu}
              onQuote={jump}
              onReply={propsOnReply}
              onQuickReply={propsOnQuickReply}
              onJumpToRoomMessage={propsOnJumpToRoomMessage}
              localOpsReport={propsOpsReportsByMessage?.[m.id] ?? null}
              serverUnreachable={propsServerUnreachable}
              onOpenOpsReport={propsOnReportToOps}
              onRetryOpsReport={propsOnRetryOpsReport}
              onReportAgainFromCard={propsOnReportAgainFromCard}
              allMessages={propsChat}
              onPullBack={propsOnPullBack}
              taskStatus={taskStatus}
              showQueuedRow={Boolean(propsIsThread && m.mine && m.queued)}
              queuedAgentName={resolvedThreadAgentName}
              queuedWorking={Boolean(active)}
              onSendNow={propsOnSendNow}
              messageDecorators={messageDecorators}
              kernel={propsKernel}
            />
          );
        }
      }
    },
    [
      propsIsThread,
      resolvedThreadAgentName,
      propsThreadAgentRole,
      propsThreadLiveLine,
      doing,
      threadLivePhase,
      propsOnOpenThreadInfo,
      propsThreadStatusFooter,
      propsOnRetryStuck,
      active,
      propsOnSendNow,
      liveSplit,
      handedOffId,
      screenFocused,
      away,
      onLink,
      propsLastOutcome,
      propsOnRetryOutcome,
      propsOnDismissOutcome,
      pending,
      propsOnRetry,
      jump,
      noticer,
      seenChat.room,
      seenChat.skipIds,
      room,
      warmLook,
      reduced,
      replyingById,
      workedById,
      pinnedIds,
      highlightedId,
      propsOnQuickReply,
      quickId,
      spacing.xs,
      spacing.sm,
      propsAgents,
      propsIssues,
      propsRooms,
      propsRoomRow,
      propsIsDirectDm,
      dmAgentId,
      propsMentions,
      propsOnMentionPress,
      propsOnOpenThread,
      propsOnCancelDelegation,
      propsOnPickDecision,
      propsOnOpenIssueThread,
      propsOnPickIssueDecision,
      propsOnResolveDuplicate,
      propsOnPressMemoryAttribution,
      propsOnActionPrompt,
      propsOnConnectHatchedBot,
      propsOnOpenHatchedBotChat,
      propsOnDismissHatchedBot,
      propsDismissedBotIds,
      handleOpenMenu,
      propsOnReply,
      propsOnJumpToRoomMessage,
      propsOpsReportsByMessage,
      propsServerUnreachable,
      propsOnReportToOps,
      propsOnRetryOpsReport,
      propsOnReportAgainFromCard,
      propsOnPullBack,
      propsChat,
      taskStatus,
      messageDecorators,
      propsKernel,
    ],
  );

  // Keep `renderScrollComponent` referentially stable so FlashList never remounts KeyboardChatScrollView.
  const scrollerStateRef = useRef({ keyboardOffset, applyAction, getPin });
  useIsomorphicLayoutEffect(() => {
    scrollerStateRef.current = { keyboardOffset, applyAction, getPin };
  }, [keyboardOffset, applyAction, getPin]);
  // The keyboard lifts the newest messages with the message box, and a drag down the list takes it away, finger-led.
  const scroller = useCallback(
    (scroll: ScrollViewProps) => (
      <KeyboardChatScrollView
        {...scroll}
        inverted
        offset={scrollerStateRef.current.keyboardOffset}
        onContentInsetChange={(inset) => {
          const prev = keyboardInset.current;
          keyboardInset.current = inset.top;
          const { applyAction: apply, getPin: pinFn } = scrollerStateRef.current;
          apply(pinFn().onContentInsetChange(Platform.OS, prev, inset.top));
        }}
      />
    ),
    [],
  );

  const actions: SheetAction[] = menu
    ? [
        { label: "Reply", icon: "arrow-undo-outline", onPress: () => props.onReply(menu) },
        ...(props.onQuoteText && canQuoteMessage(menu)
          ? [{ label: "Quote text…", icon: "text-outline" as const, onPress: () => props.onQuoteText?.(menu) }]
          : []),
        ...(!menu.event && (onPin || onUnpin)
          ? [
              isMessagePinned(menu, pinnedIds)
                ? { label: "Unpin", icon: "pin-outline" as const, onPress: () => onUnpin?.(menu) }
                : { label: "Pin", icon: "pin-outline" as const, onPress: () => onPin?.(menu) },
            ]
          : []),
        ...(props.onBranch
          ? [{ label: "Branch as thread…", icon: "git-branch-outline" as const, onPress: () => props.onBranch?.(menu) }]
          : []),
        {
          label: "Copy",
          icon: "copy-outline",
          onPress: () => inBackground(Clipboard.setStringAsync(copyText(menu.text)), "MessageList: setStringAsync"),
        },
        ...(menu.mine
          ? []
          : [{ label: "Explain simply", icon: "chatbubble-ellipses-outline" as const, onPress: () => props.onExplain(menu) }]),
        ...(props.onTrackIssue && !menu.event && menu.text.trim() !== "" && !hasIncidentReportBlock(menu.blocks)
          ? [
              {
                label: "Track as issue",
                subtitle: "Something for your team to do",
                icon: "alert-circle-outline" as const,
                dividerBefore: true,
                onPress: () => props.onTrackIssue?.(menu),
              },
            ]
          : []),
        ...(propsCanReport && propsOnReportToOps && !menu.event && menu.id > 0 && !hasIncidentReportBlock(menu.blocks)
          ? (() => {
              const receipt = getOpsReportReceiptBlock(menu.blocks);
              const localEntry = propsOpsReportsByMessage?.[menu.id] ?? null;
              const desc = buildOpsMenuDescriptor(receipt, localEntry);
              const showTrackIssue = Boolean(props.onTrackIssue && !menu.event && menu.text.trim() !== "");
              return [
                {
                  label: desc.label,
                  subtitle: desc.subtitle,
                  icon: desc.icon,
                  disabled: desc.disabled,
                  dividerBefore: !showTrackIssue,
                  onPress: () => {
                    if ((desc.kind === "open" || desc.kind === "investigating") && receipt && propsOnJumpToRoomMessage) {
                      propsOnJumpToRoomMessage(receipt.targetRoomId, receipt.reportMessageId);
                    } else if (desc.kind === "report_again" && receipt) {
                      propsOnReportToOps(menu, { previousReportId: receipt.reportId });
                    } else {
                      propsOnReportToOps(menu, { localEntry });
                    }
                  },
                },
              ];
            })()
          : []),
      ]
    : [];

  const listExtra = useMemo(
    () => ({
      pinnedIds,
      highlightedId,
      quickId,
      liveSplit,
      handedOffId,
      screenFocused,
      away,
      propsIssues,
      propsRooms,
      propsOpsReportsByMessage,
      propsServerUnreachable,
      messageDecorators,
    }),
    [
      pinnedIds,
      highlightedId,
      quickId,
      liveSplit,
      handedOffId,
      screenFocused,
      away,
      propsIssues,
      propsRooms,
      propsOpsReportsByMessage,
      propsServerUnreachable,
      messageDecorators,
    ],
  );
  const minIndexForVisible = visibleContentAnchor(holdingPosition, ephemeralHeadCount, opening ? 0 : items.length).minIndexForVisible;
  const nativeMaintainVisibleContentPosition = useMemo(() => ({ minIndexForVisible }), [minIndexForVisible]);
  const scrollOverrideProps = useMemo(
    () => ({ maintainVisibleContentPosition: nativeMaintainVisibleContentPosition }),
    [nativeMaintainVisibleContentPosition],
  );
  const rowGap = spacing.sm + 2;
  const rowSeparator = useMemo(() => {
    function MessageRowSeparator() {
      return <View style={{ height: rowGap }} />;
    }
    return MessageRowSeparator;
  }, [rowGap]);
  const contentContainerStyle = useMemo(
    () => [
      {
        paddingHorizontal: spacing.lg,
        paddingTop: spacing.md + insets.bottom,
        paddingBottom: spacing.lg + insets.top,
      },
      opening && styles.grow,
    ],
    [spacing.lg, spacing.md, insets.bottom, insets.top, opening],
  );
  const scrollIndicatorInsets = useMemo(() => ({ top: insets.bottom, bottom: insets.top }), [insets.bottom, insets.top]);
  const listHeader = useMemo(
    () =>
      props.liveDelegations && props.liveDelegations.length > 0 ? (
        <View style={{ gap: spacing.sm, paddingTop: spacing.xs }}>
          {props.liveDelegations.map((block) => (
            <DelegationGroupCard
              key={block.groupId}
              block={block}
              agents={props.agents}
              onOpenThread={props.onOpenThread}
              onCancelGroup={props.onCancelDelegation}
            />
          ))}
        </View>
      ) : undefined,
    [props.liveDelegations, props.agents, props.onOpenThread, props.onCancelDelegation, spacing.sm, spacing.xs],
  );
  const anchorAlreadyShown = useMemo(() => {
    const anchor = props.threadOrigin?.anchorMessage;
    const first = displayChat?.[0];
    if (!anchor || !first) return false;
    if (first.id === anchor.id) return true;
    const anchorText = anchor.text.trim();
    return Boolean(first.mine && anchorText !== "" && first.text.trim() === anchorText);
  }, [props.threadOrigin?.anchorMessage, displayChat]);
  const listEmpty = useMemo(
    () => (
      // One View: the inverted list flips it back upright through its style; a bare element, a Fragment or a component
      // that takes no style (Welcome) would show upside down.
      <View style={styles.fill}>
        {opening ? (
          (props.waiting ??
          (props.roomRow ? (
            <ColdOpenPreview
              roomName={props.roomRow.name}
              last={props.roomRow.last}
              lastAt={props.roomRow.lastAt}
              lastMine={props.roomRow.lastMine}
              authorName={noticer}
            />
          ) : (
            <Loading label="Opening the chat" />
          )))
        ) : props.isThread && props.threadOrigin ? (
          <ThreadOriginBlock
            origin={props.threadOrigin}
            showAnchorMessage={!anchorAlreadyShown}
            onOpenOrigin={props.onOpenOrigin}
            onLink={onLink}
          />
        ) : (
          <Welcome
            onStarter={props.onStarter}
            projectName={props.projectName}
            onPickProject={props.onPickProject}
            deviceLabel={props.deviceLabel}
            deviceOnline={props.deviceOnline}
            deviceIsCloud={props.deviceIsCloud}
            deviceLastSeenLabel={props.deviceLastSeenLabel}
            onPickDevice={props.onPickDevice}
            worktree={props.worktree}
            onToggleWorktree={props.onToggleWorktree}
          />
        )}
      </View>
    ),
    [
      opening,
      props.waiting,
      props.roomRow,
      noticer,
      props.isThread,
      props.threadOrigin,
      anchorAlreadyShown,
      props.onOpenOrigin,
      props.onStarter,
      props.projectName,
      props.onPickProject,
      props.deviceLabel,
      props.deviceOnline,
      props.deviceIsCloud,
      props.deviceLastSeenLabel,
      props.onPickDevice,
      props.worktree,
      props.onToggleWorktree,
      onLink,
    ],
  );
  const listFooter = useMemo(() => {
    if (opening) return undefined;
    const showLoadingEarlier = hasEarlier && rows.length > 0 && loading;
    const showRetryEarlier = hasEarlier && rows.length > 0 && earlierFailed && !loading;
    const showEarlier = showLoadingEarlier || showRetryEarlier;
    const showOrigin = Boolean(props.isThread && props.threadOrigin && !hasEarlier && items.length > 0);
    if (!showEarlier && !showOrigin) return undefined;
    return (
      <View style={[styles.footer, showEarlier && showOrigin && { gap: rowGap }, showOrigin && { paddingBottom: rowGap }]}>
        {showLoadingEarlier ? (
          <View
            testID="earlier-loading"
            style={styles.earlier}
            accessibilityRole="progressbar"
            accessibilityLabel="Loading earlier messages"
          >
            <ActivityIndicator size="small" color={colors.textTertiary} />
          </View>
        ) : showRetryEarlier ? (
          <View testID="earlier-retry" style={styles.earlier}>
            <Button label="Retry earlier messages" variant="plain" onPress={() => inBackground(earlier(), "MessageList: earlier")} />
          </View>
        ) : null}
        {showOrigin && props.threadOrigin ? (
          <ThreadOriginBlock
            origin={props.threadOrigin}
            showAnchorMessage={!anchorAlreadyShown}
            onOpenOrigin={props.onOpenOrigin}
            onLink={onLink}
          />
        ) : null}
      </View>
    );
  }, [
    opening,
    hasEarlier,
    rows.length,
    props.isThread,
    props.threadOrigin,
    items.length,
    anchorAlreadyShown,
    props.onOpenOrigin,
    rowGap,
    loading,
    earlierFailed,
    colors.textTertiary,
    earlier,
    onLink,
  ]);

  return (
    <View style={styles.fill}>
      {/* Upside down, the list would get iOS 26's scroll-edge fade over all of it: the Chat tab's stack screen turns
          the effect off for it (scrollEdgeEffects, Tabs.tsx). */}
      <FlashList
        ref={list}
        inverted
        renderScrollComponent={scroller}
        data={opening ? [] : items}
        extraData={listExtra}
        keyExtractor={keyExtractor}
        getItemType={getMessageListItemType}
        renderItem={renderItem}
        ItemSeparatorComponent={rowSeparator}
        drawDistance={DRAW_DISTANCE_PX}
        ListHeaderComponent={listHeader}
        // Inverted: the content's top is the screen's bottom.
        contentContainerStyle={contentContainerStyle}
        scrollIndicatorInsets={scrollIndicatorInsets}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="interactive"
        onScroll={onScroll}
        onScrollBeginDrag={onScrollBeginDrag}
        onScrollEndDrag={onScrollEndDrag}
        onMomentumScrollBegin={onMomentumScrollBegin}
        onMomentumScrollEnd={onMomentumScrollEnd}
        onContentSizeChange={onContentSizeChange}
        onEndReached={handleEndReached}
        onEndReachedThreshold={1.5}
        scrollEventThrottle={16}
        // Always mounted so Fabric never toggles `collapsableChildren` mid-scroll and there is zero lag window when
        // scrolling up. While holding position above the newest edge, skips ephemeral head rows (`working`/`pending`)
        // so handoff unmounts cannot break anchoring; while pinned at newest, keeps index 0 for smooth streaming.
        maintainVisibleContentPosition={FLASH_MVCP}
        overrideProps={scrollOverrideProps}
        ListEmptyComponent={listEmpty}
        ListFooterComponent={listFooter}
      />
      {away && (
        <Pressable
          testID={donePill.visible ? "mobile-scrolled-up-done-pill" : undefined}
          onPress={() => goNewest(true)}
          accessibilityRole="button"
          accessibilityLabel={donePill.visible ? `${donePill.label}: go to the newest` : "Go to the newest message"}
          hitSlop={8}
          style={[
            styles.pill,
            donePill.visible ? styles.centre : [styles.round, { right: spacing.lg }],
            { bottom: insets.bottom + SCROLL_TO_BOTTOM_GAP, backgroundColor: colors.surface, borderColor: colors.border, gap: spacing.xs },
          ]}
        >
          <Icon
            name={donePill.visible && donePill.label === "Done" ? "checkmark-circle" : "arrow-down"}
            size={donePill.visible ? 16 : 20}
            color={colors.accent}
          />
          {donePill.visible && (
            <Text variant="footnote" weight="600">
              {donePill.label}
            </Text>
          )}
        </Pressable>
      )}
      <ActionSheet visible={menu !== null} actions={actions} onClose={() => setMenu(null)} />
    </View>
  );
}

// Memoized chat row wrapper so inline closures never defeat React.memo on UserBubble/AssistantBubble.
const MessageRow = memo(function MessageRow({
  msg,
  stamp,
  room,
  noticer,
  warmLook,
  reduced,
  isEntering,
  justArrived,
  replyLine,
  workedMs,
  pinned,
  highlighted,
  showQuickReplies,
  spacingXs,
  spacingSm,
  agents,
  issues,
  rooms,
  roomRow,
  isDirectDm,
  dmAgentId,
  isLatestAskForThread,
  mentions,
  onMentionPress,
  onOpenThread,
  onCancelDelegation,
  onPickDecision,
  onOpenIssueThread,
  onPickIssueDecision,
  onResolveDuplicate,
  onPressMemoryAttribution,
  onActionPrompt,
  onConnectHatchedBot,
  onOpenHatchedBotChat,
  onDismissHatchedBot,
  dismissedBotIds,
  onLink,
  onOpenMenu,
  onQuote,
  onReply,
  onQuickReply,
  onJumpToRoomMessage,
  localOpsReport,
  serverUnreachable,
  onOpenOpsReport,
  onRetryOpsReport,
  onReportAgainFromCard,
  allMessages,
  onPullBack,
  taskStatus,
  showQueuedRow,
  queuedAgentName,
  queuedWorking,
  onSendNow,
  messageDecorators,
  kernel,
}: {
  msg: ChatMsg;
  stamp?: Date | null;
  room: number;
  noticer: string;
  warmLook: boolean;
  reduced: boolean;
  isEntering: boolean;
  justArrived: boolean;
  replyLine: string | null;
  workedMs: number | null;
  pinned: boolean;
  highlighted: boolean;
  showQuickReplies: boolean;
  spacingXs: number;
  spacingSm: number;
  agents?: readonly AgentRow[];
  issues?: readonly Issue[];
  rooms?: readonly RoomRow[];
  roomRow?: Pick<RoomRow, "id" | "kind" | "agents">;
  isDirectDm?: boolean;
  dmAgentId?: string | null;
  isLatestAskForThread?: boolean;
  mentions?: readonly MentionMeta[];
  onMentionPress?: (meta: MentionMeta) => void;
  onOpenThread?: (room: number) => void;
  onCancelDelegation?: (parentThreadId: number) => void | Promise<void>;
  onPickDecision?: (block: DecisionCardBlock, choice: string) => Promise<void> | void;
  onOpenIssueThread?: (taskId: number, key: string, threadRoom: number | null) => void;
  onPickIssueDecision?: (taskId: number, threadRoom: number | null, choice: string) => void;
  onResolveDuplicate?: (messageId: number, action: "merge" | "create_new") => void;
  onPressMemoryAttribution?: (items: readonly MemoryAttributionItem[]) => void;
  onActionPrompt?: (block: ActionPromptBlockData, actionId: string, label: string, messageId?: number) => Promise<void> | void;
  onConnectHatchedBot?: (block: BotHatchedBlockData) => void;
  onOpenHatchedBotChat?: (block: BotHatchedBlockData) => void;
  onDismissHatchedBot?: (block: BotHatchedBlockData) => void;
  dismissedBotIds?: ReadonlySet<string>;
  onLink: (url: string) => void;
  onOpenMenu: (m: ChatMsg) => void;
  onQuote: (id: number) => void;
  onReply: (m: ChatMsg) => void;
  onQuickReply?: (text: string) => void;
  onJumpToRoomMessage?: (roomId: number, messageId: number) => void;
  localOpsReport?: LocalOpsReportEntry | null;
  serverUnreachable?: boolean;
  onOpenOpsReport?: (m: ChatMsg, opts?: { localEntry?: LocalOpsReportEntry | null; previousReportId?: number | null }) => void;
  onRetryOpsReport?: (clientId: string) => void;
  onReportAgainFromCard?: (block: IncidentReportBlock) => void;
  allMessages?: readonly PullBackCheckMessage[];
  onPullBack?: (messageId: number) => void | Promise<void>;
  taskStatus: (id: number) => TaskStatus | undefined;
  showQueuedRow?: boolean;
  queuedAgentName?: string;
  queuedWorking?: boolean;
  onSendNow?: (messageId: number) => void;
  messageDecorators?: readonly MobileMessageDecoratorEntry[];
  kernel?: ClientKernel;
}) {
  const handleMenu = useCallback(() => onOpenMenu(msg), [onOpenMenu, msg]);
  const handleReply = useCallback(() => onReply(msg), [onReply, msg]);
  const handleOpenOpsReview = useCallback(
    () => onOpenOpsReport?.(msg, { localEntry: localOpsReport ?? null }),
    [onOpenOpsReport, msg, localOpsReport],
  );
  const handleRetryOps = useCallback(() => {
    if (localOpsReport) onRetryOpsReport?.(localOpsReport.clientId);
  }, [onRetryOpsReport, localOpsReport]);
  const visibleBlocks = useMemo(() => {
    if (!dismissedBotIds || dismissedBotIds.size === 0 || !msg.blocks?.length) return msg.blocks;
    return msg.blocks.filter((b) => {
      if ((b.kind as string) !== "bot_hatched") return true;
      const parsed = parseBotHatchedBlock(b);
      return !parsed || !dismissedBotIds.has(parsed.agentId);
    });
  }, [msg.blocks, dismissedBotIds]);
  const resolvedAuthor = useMemo(
    () =>
      msg.mine
        ? null
        : resolveMobileMessageAuthor({
            message: msg,
            agents,
            room: roomRow,
            fallbackAuthor: noticer,
            isDirectDm,
            replyingTo: replyLine,
            warmLook,
          }),
    [msg, agents, roomRow, noticer, isDirectDm, replyLine, warmLook],
  );
  const rowContainerStyle = useMemo(
    () => [{ gap: spacingXs }, msg.mine && !warmLook && { paddingBottom: Math.max(0, USER_TURN_GAP - (spacingSm + 2)) }],
    [spacingXs, spacingSm, msg.mine, warmLook],
  );
  const decoratorRowNodes = useMemo(() => {
    if (!messageDecorators || messageDecorators.length === 0) return null;
    const ctx: MobileMessageDecoratorContext = {
      roomId: room,
      messageId: msg.id,
      message: msg,
      text: msg.text,
      mine: msg.mine,
      event: msg.event,
      at: msg.at,
      blocks: visibleBlocks,
      onLink,
      onOpenThread,
    };
    const matched = matchMessageDecorators(messageDecorators, ctx);
    if (matched.length === 0) return null;
    const out: ReactNode[] = [];
    for (const entry of matched) {
      if (!entry.value.renderRow) continue;
      const node = renderIsolatedContribution(entry.pluginId, `message-decorator-row:${entry.id}`, () => entry.value.renderRow!(ctx));
      if (node !== null) out.push(node);
    }
    return out.length > 0 ? out : null;
  }, [messageDecorators, room, msg, visibleBlocks, onLink, onOpenThread]);
  if (decoratorRowNodes) {
    const baseEnter = isEntering ? makeUpwardSettle(MOTION.settle, reduced) : undefined;
    return (
      <Animated.View entering={baseEnter}>
        <View style={{ gap: spacingXs }}>
          {stamp && <Stamp date={stamp} />}
          {decoratorRowNodes}
        </View>
      </Animated.View>
    );
  }
  if (isThreadUpdate(msg)) {
    const baseEnter = isEntering ? makeUpwardSettle(MOTION.settle, reduced) : undefined;
    return (
      <Animated.View entering={baseEnter}>
        <View style={{ gap: spacingXs }}>
          {stamp && <Stamp date={stamp} />}
          <ThreadUpdateRow
            message={msg}
            issues={issues}
            agents={agents}
            rooms={rooms}
            isDirectDm={isDirectDm}
            dmAgentId={dmAgentId}
            isLatestAskForThread={isLatestAskForThread}
            mentions={mentions}
            onMentionPress={onMentionPress}
            onLink={onLink}
            onOpenThread={onOpenThread}
            onOpenIssueThread={onOpenIssueThread}
            onPickDecision={onPickDecision}
          />
        </View>
      </Animated.View>
    );
  }
  const bubble = msg.mine ? (
    <UserBubble
      messageId={msg.id}
      at={msg.at}
      text={msg.text}
      files={msg.files}
      reply={msg.reply}
      quotes={msg.quotes}
      threads={msg.threads}
      onOpenThread={onOpenThread}
      onLink={onLink}
      onMenu={handleMenu}
      onQuote={onQuote}
      pinned={pinned}
      highlighted={highlighted}
      mentions={mentions}
      onMentionPress={onMentionPress}
      blocks={msg.blocks}
      localOpsReport={localOpsReport}
      serverUnreachable={serverUnreachable}
      onJumpToRoomMessage={onJumpToRoomMessage}
      onOpenOpsReview={handleOpenOpsReview}
      onRetryOpsReport={handleRetryOps}
      onReportAgainFromCard={onReportAgainFromCard}
      allMessages={allMessages}
      onPullBack={onPullBack}
      roomId={room}
      messageDecorators={messageDecorators}
      kernel={kernel}
    />
  ) : (
    <AssistantBubble
      messageId={msg.id}
      text={msg.text}
      files={msg.files}
      reply={msg.reply}
      quotes={msg.quotes}
      trace={msg.trace}
      workedMs={workedMs}
      author={resolvedAuthor?.authorName ?? noticer}
      authorAgentId={resolvedAuthor?.agentId ?? null}
      authorRole={resolvedAuthor?.role}
      showAuthorHeader={resolvedAuthor?.showAuthorHeader}
      blocks={visibleBlocks}
      agents={agents}
      onCancelDelegation={onCancelDelegation}
      onPickDecision={onPickDecision}
      onOpenIssueThread={onOpenIssueThread}
      onPickIssueDecision={onPickIssueDecision}
      onResolveDuplicate={onResolveDuplicate}
      recalledFrom={msg.recalledFrom}
      onPressMemoryAttribution={onPressMemoryAttribution}
      onActionPrompt={onActionPrompt}
      onConnectHatchedBot={onConnectHatchedBot}
      onOpenHatchedBotChat={onOpenHatchedBotChat}
      onDismissHatchedBot={onDismissHatchedBot}
      at={msg.at}
      replyingTo={replyLine}
      justArrived={justArrived}
      refs={msg.refs}
      rollup={msg.rollup}
      threads={msg.threads}
      onOpenThread={onOpenThread}
      onLink={onLink}
      onMenu={handleMenu}
      onQuote={onQuote}
      taskStatus={taskStatus}
      pinned={pinned}
      highlighted={highlighted}
      mentions={mentions}
      onMentionPress={onMentionPress}
      localOpsReport={localOpsReport}
      serverUnreachable={serverUnreachable}
      onJumpToRoomMessage={onJumpToRoomMessage}
      onOpenOpsReview={handleOpenOpsReview}
      onRetryOpsReport={handleRetryOps}
      onReportAgainFromCard={onReportAgainFromCard}
      roomId={room}
      messageDecorators={messageDecorators}
      kernel={kernel}
    />
  );
  const baseEnter = isEntering ? makeUpwardSettle(msg.mine ? MOTION.base : MOTION.settle, reduced) : undefined;
  return (
    <Animated.View entering={baseEnter}>
      <View style={rowContainerStyle}>
        {stamp && <Stamp date={stamp} />}
        <SwipeReplyRow recycleKey={msg.id} enabled={canSwipeReplyMessage(msg)} onReply={handleReply} reducedMotion={reduced}>
          {bubble}
        </SwipeReplyRow>
        {showQueuedRow ? (
          <QueuedWaitingRow
            agentName={queuedAgentName ?? noticer}
            working={Boolean(queuedWorking)}
            messageId={msg.id}
            onSendNow={onSendNow}
          />
        ) : null}
        {!msg.mine && msg.proposals && msg.proposals.length > 0 ? (
          <ProposalCards room={room} proposals={msg.proposals} onOpenThread={onOpenThread} />
        ) : null}
        {showQuickReplies && onQuickReply && msg.suggestedReplies ? (
          <QuickReplies replies={msg.suggestedReplies} onPick={onQuickReply} />
        ) : null}
      </View>
    </Animated.View>
  );
});

// Your message on its way, with the line under it: why it wasn't sent (a tap sends it again), or what happens next.
function PendingRow({
  pending,
  onRetry,
  onLink,
  onQuote,
}: {
  pending: Pending;
  onRetry: () => void;
  onLink: (url: string) => void;
  onQuote?: (id: number) => void;
}) {
  const { spacing } = useTheme();
  return (
    <View style={{ gap: spacing.xs }}>
      {(pending.text !== "" || pending.files.length > 0 || pending.quotes.length > 0) && (
        <UserBubble
          text={pending.text}
          files={pending.files}
          reply={pending.reply}
          quotes={pending.quotes}
          onLink={onLink}
          onQuote={onQuote}
        />
      )}
      {pending.failed ? (
        <Pressable
          onPress={onRetry}
          accessibilityRole="button"
          accessibilityLabel={pending.note ?? "Not sent: tap to send again"}
          style={styles.note}
        >
          <Text variant="caption" tone="danger" align="right">
            {pending.note ?? "Not sent · tap to send again"}
          </Text>
        </Pressable>
      ) : pending.note ? (
        <Text variant="caption" tone="secondary" align="right">
          {pending.note}
        </Text>
      ) : null}
    </View>
  );
}

function formatOriginTime(at?: string | null): string | null {
  const d = parseInstant(at);
  if (!d) return null;
  const days = daysFromToday(d);
  if (days === 0) return d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  if (days < 0 && days > -7) return weekdayClock(d);
  return shortDate(d);
}

function ThreadOriginBlock({
  origin,
  showAnchorMessage,
  onOpenOrigin,
  onLink,
}: {
  origin: ThreadOriginInfo;
  showAnchorMessage: boolean;
  onOpenOrigin?: () => void;
  onLink: (url: string) => void;
}) {
  const { colors, spacing } = useTheme();
  const timeLabel = formatOriginTime(origin.at ?? origin.anchorMessage?.at);
  const label = timeLabel ? `${timeLabel} · ${origin.roomName}` : origin.roomName;
  const anchor = origin.anchorMessage;
  return (
    <View style={{ gap: spacing.sm }}>
      <Pressable
        testID="thread-origin-header"
        onPress={onOpenOrigin}
        accessibilityRole="button"
        accessibilityLabel={`Open original message in ${origin.roomName}`}
        style={({ pressed }) => [styles.originHeader, pressed && { opacity: 0.6 }]}
      >
        <Text variant="footnote" tone="secondary" numberOfLines={1}>
          {label}
        </Text>
        <Icon name="chevron-forward" size={14} color={colors.textTertiary} />
      </Pressable>
      {showAnchorMessage && anchor && (anchor.text.trim() !== "" || (anchor.files?.length ?? 0) > 0) ? (
        <View testID="thread-origin-message">
          <UserBubble text={anchor.text} files={anchor.files} onLink={onLink} />
        </View>
      ) : null}
    </View>
  );
}

function ThreadLiveLineRow({
  agentName,
  agentRole,
  line,
  phase,
  paused,
  onPress,
}: {
  agentName: string;
  agentRole: CastRole;
  line: string;
  phase: "thinking" | "typing";
  paused: boolean;
  onPress?: () => void;
}) {
  const { colors } = useTheme();
  return (
    <Pressable
      testID="thread-live-line"
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={`${agentName}: ${line}`}
      accessibilityLiveRegion="polite"
      style={({ pressed }) => [styles.liveLine, pressed && { opacity: 0.65 }]}
    >
      <LivingHairBot role={agentRole} name={agentName} size={28} orbSize={28} phase={phase} paused={paused} />
      <Text variant="footnote" tone="secondary" numberOfLines={1} style={styles.liveLineText}>
        {line}
      </Text>
      <View style={[styles.liveDot, { backgroundColor: colors.textTertiary }]} />
    </Pressable>
  );
}

function QueuedWaitingRow({
  agentName,
  working,
  messageId,
  onSendNow,
}: {
  agentName: string;
  working: boolean;
  messageId: number;
  onSendNow?: (messageId: number) => void;
}) {
  const { colors } = useTheme();
  const statusText = working ? `Waiting for ${agentName} to finish` : "Not read yet";
  return (
    <View testID="queued-waiting-row" style={styles.queuedRow}>
      <Text variant="caption" tone="secondary">
        {statusText}
      </Text>
      {onSendNow ? (
        <Pressable
          testID="queued-send-now"
          onPress={() => onSendNow(messageId)}
          accessibilityRole="button"
          accessibilityLabel={`${statusText}. Send now`}
          style={({ pressed }) => [styles.sendNowBtn, pressed && { opacity: 0.6 }]}
        >
          <Text variant="caption" weight="600" style={{ color: colors.text }}>
            Send now
          </Text>
        </Pressable>
      ) : null}
    </View>
  );
}

function ThreadStatusFooterRow({ status, onRetry }: { status: ThreadStatusFooterInfo; onRetry?: () => void }) {
  const { colors } = useTheme();
  if (status.kind === "done") {
    return (
      <View testID="thread-status-done" style={styles.statusFooterRow}>
        <Icon name="checkmark-circle" size={16} color={colors.done} />
        <Text variant="footnote" tone="secondary">
          Finished
        </Text>
      </View>
    );
  }
  if (status.kind === "stuck") {
    return (
      <View testID="thread-status-stuck" style={styles.statusFooterRow}>
        <Icon name="alert-circle" size={16} color={colors.danger} />
        <Text variant="footnote" tone="danger">
          {`${status.agentName} is stuck`}
        </Text>
        {onRetry ? (
          <Pressable
            testID="thread-status-retry"
            onPress={onRetry}
            accessibilityRole="button"
            accessibilityLabel="Try again"
            style={({ pressed }) => [styles.retryLink, pressed && { opacity: 0.6 }]}
          >
            <Text variant="footnote" weight="600" style={{ color: colors.text }}>
              Try again
            </Text>
          </Pressable>
        ) : null}
      </View>
    );
  }
  return (
    <View testID="thread-status-stopped" style={styles.statusFooterRow}>
      <Text variant="footnote" tone="secondary">
        {`You stopped ${status.agentName}. Write to carry on.`}
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  grow: { flexGrow: 1 },
  footer: { width: "100%" },
  earlier: { alignItems: "center", paddingBottom: 4 },
  originHeader: {
    flexDirection: "row",
    alignItems: "center",
    alignSelf: "flex-start",
    gap: 2,
    minHeight: 32,
  },
  liveLine: {
    flexDirection: "row",
    alignItems: "center",
    alignSelf: "flex-start",
    gap: 10,
    minHeight: 40,
    paddingVertical: 4,
    maxWidth: "100%",
  },
  liveLineText: { flexShrink: 1 },
  liveDot: { width: 5, height: 5, borderRadius: 3 },
  queuedRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "flex-end",
    gap: 8,
    minHeight: 44,
    paddingHorizontal: 4,
  },
  sendNowBtn: {
    minHeight: 44,
    justifyContent: "center",
    paddingHorizontal: 4,
  },
  statusFooterRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    minHeight: 36,
    paddingVertical: 4,
  },
  retryLink: {
    minHeight: 44,
    justifyContent: "center",
    paddingHorizontal: 8,
  },
  note: { alignSelf: "flex-end" },
  pill: {
    position: "absolute",
    flexDirection: "row",
    alignItems: "center",
    paddingHorizontal: 14,
    paddingVertical: 8,
    borderRadius: 999,
    borderWidth: StyleSheet.hairlineWidth,
    elevation: 3,
  },
  centre: { alignSelf: "center" },
  round: { width: 40, height: 40, paddingHorizontal: 0, paddingVertical: 0, justifyContent: "center" },
});
