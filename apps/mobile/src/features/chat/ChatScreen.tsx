import { useIsFocused } from "@react-navigation/native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ComponentRef,
  type Dispatch,
  type SetStateAction,
} from "react";
import * as RN from "react-native";
import { AccessibilityInfo, Alert, Linking, Pressable, StyleSheet, View, type LayoutChangeEvent, type TextInput } from "react-native";
import type { AddModelsPathId } from "@opensecond/client-sync/modelPicker";
import type { ActionPromptBlockData, BotHatchedBlockData, MemoryAttributionItem } from "@opensecond/client-sync/mentionsAndActions";
import type { PullBackResult, ScheduledMessageItem } from "@opensecond/client-sync/scheduledAndGestures";
import { KeyboardStickyView } from "react-native-keyboard-controller";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Defs, LinearGradient, Rect, Stop } from "react-native-svg";
import {
  LIVE_DELIVERY_BUFFERED,
  LIVE_DELIVERY_STREAMING,
  isUnsupportedThreadRoute,
  type ChatFile,
  type ChatMsg,
  type CreateThreadRequest,
  type DecisionCardBlock,
  type DelegationGroupBlock,
  type IncidentReportBlock,
  type Live,
  type LiveTypingState,
  type ModelSelection,
  type OpenSecondState,
  type TaskArtifact,
} from "@/api";
import type { LocalOpsReportEntry } from "@/sync/outbox";
import { agentsByRoom, agentWaitingOnYou, visible } from "@/features/approvals/model";
import { handoffLine } from "@opensecond/ext-browser/model";
import { useBrowserDevice } from "@/features/browser/browserDevice";
import { useBrowserInput } from "@/features/browser/useBrowserInput";
import { chipText } from "@/features/ember/picker";
import { resolveActiveRuntime, summarizeRuntime } from "@/features/ember/runtime";
import { RuntimeSheet } from "@/features/ember/RuntimeSheet";
import { TargetSheet } from "@/features/ember/TargetSheet";
import { folderSuggestions, isTargetOffline } from "@/features/ember/target";
import { chatTitle, composerPrompt, customEmberName, emberCalled, emberName } from "@/features/ember/name";
import { mainRoom } from "@/config";
import { inBackground } from "@/log";
import { useOpenLink } from "@/navigation/links";
import { resolveChatBack } from "@/navigation/openChat";
import type { ChatTeammateContext, RootScreenProps } from "@/navigation/types";
import {
  actionsStore,
  api,
  chatStore,
  draftStore,
  liteStore,
  liveStore,
  prefsStore,
  probeInternetConnectivity,
  roomSyncStore,
  serverHttp,
  syncEngine,
  talkStore,
} from "@/services";
import { selectActionGone } from "@/state/actions";
import { setActiveAnswerPeekRoom } from "@/state/answerPeek";
import { connectionDiagnosis, offlineReason } from "@/state/connection";
import { selectDraftAttachments, selectDraftQuotes, selectDraftText } from "@/state/drafts";
import {
  useActions,
  useActiveAgentIds,
  useLiveTurns,
  useChat,
  useConnection,
  useDraftStore,
  useFallback,
  useLite,
  useLive,
  useMirror,
  usePrefs,
  useRoomNotificationsStore,
  useRoomSync,
  useServerKey,
  useSession,
  useTalk,
} from "@/state/hooks";
import { isRoomWorking, liveLine } from "@/state/live";
import { runOptimisticDecisionResponse } from "@/state/optimisticMutations";
import {
  useAddGroupMembers,
  useApplySettings,
  useAssignThread,
  useCancelDelegation,
  useDeleteRoom,
  useMachineSummary,
  useMentionCandidates,
  useOpenAgentDm,
  useOpenSecondState,
  useMessagePin,
  usePicker,
  usePools,
  useProviders,
  useRoomLive,
  useRoomOpenRefresh,
  useSetRoomTarget,
  useThread,
  useThreadDelegations,
} from "@/state/queries";
import { queryKeys } from "@/state/query";
import { useSpaces } from "@/state/spaces";
import { selectRoomNotificationPrefs } from "@/state/roomNotifications";
import { delivered } from "@/state/talk";
import {
  matchRoomViewOverride,
  renderIsolatedContribution,
  useRoomViewOverrides,
  type MobileRoomViewOverrideContext,
} from "@/plugins/contributions";
import { useTheme } from "@/theme";
import {
  Button,
  ErrorState,
  GlassCircle,
  Icon,
  Loading,
  MentionAvatar,
  Screen,
  Sheet,
  TeammateAvatar,
  Text,
  TextField,
  VEIL_FADE,
  castRoleFor,
  floatingBarBottom,
  useBarInsets,
  useSeeThrough,
  type MentionMeta,
} from "@/ui";
import { isDefaultRoomNotificationPrefs, isRoomMuted } from "@/features/notifications/model";
import { ConnectionPill, useConnectionStatus } from "@/features/connection/ConnectionPill";
import { isUnreachable } from "@/features/connection/connectionStatus";
import { EmberLiteView, LiteRepliesTray } from "@/features/lite/EmberLiteView";
import { openTask as navigateOpenTask, resolveThreadRoom } from "@/navigation/openTask";
import { AgentConfigSheet } from "@/features/agents/AgentConfigSheet";
import { HandoffBanner, PausedBanner } from "./Banners";
import { roomApprovalAsk } from "./agentSurfaces";
import { BranchSheet } from "./BranchSheet";
import { AddExternalSheet, RosterSheet, confirmDeleteChannel } from "./ChannelSheets";
import { agentsHere, assistantName, canDeleteChannel, isBounded, keepsRosters, rosterName, rosterOf } from "./channels";
import { liveAgentLabel, workingRosterIds } from "./liveAgents";
import { handleOf, mentionCandidates, type MentionCandidate } from "./mentions";
import {
  chatFace,
  chatHeaderLeftState,
  chatMenuItems,
  countUnreadOtherRooms,
  formatSessionMetaLine,
  type ChatMenuItem,
} from "./chatHeader";
import { ChatTitle } from "./ChatTitle";
import { ChatTopBar } from "./ChatTopBar";
import { ColdOpenPreview } from "./ColdOpenPreview";
import { Composer } from "./Composer";
import { HatchBotSheet } from "./HatchBotSheet";
import { MoveDeviceSheet, type MoveDeviceOption } from "./MoveDeviceSheet";
import {
  deriveNewThreadTitle,
  loadNewThreadDraftPrefs,
  projectLabelFromPath,
  saveNewThreadDraftPrefs,
  type NewThreadDraftPrefs,
} from "./newThreadPrefs";
import { formatDeviceLiveness } from "@opensecond/client-sync/modelPicker";
import { ContextDetailSheet } from "./ContextDetailSheet";
import { clampContextPercent, hasDisplayableContext } from "./contextFormat";
import { copyDraftFor } from "@/features/tasks/copyDraft";
import { hasOpenInlineDecision } from "./decisionCards";
import { computeChatBottomInset } from "./composerSurface";
import { IssueQuickChips } from "./IssueQuickChips";
import { ISSUES_CHANNEL_DEFAULT_ICON, isIssuesChannel, issueQuickChips } from "./issuesChannel";
import { IssuesBoardView } from "@/features/issues/IssuesBoardView";
import { submitBoardIssueReport } from "@/features/issues/reportBoardIssue";
import { MessageList } from "./MessageList";
import { NeedsYouInline } from "./NeedsYouInline";
import { NodeDetailsSheet } from "./NodeDetailsSheet";
import { computeChatTopInset } from "./pinnedMessages";
import { PinnedMessagesBar } from "./PinnedMessagesBar";
import { PinnedMessagesSheet } from "./PinnedMessagesSheet";
import { QueuedTray } from "./QueuedTray";
import { QuoteSelectionSheet } from "./QuoteSelectionSheet";
import { formatOpsTime } from "./opsBlocks";
import { ReportToOpsSheet } from "./ReportToOpsSheet";
import { quoteExcerptOf, quoteOf } from "./rows";
import { listedSpaceIssues, listedThreads, threadsTone } from "./roomThreads";
import { opensecondStatus } from "./status";
import { ThreadAssigneeSheet } from "./ThreadAssigneeSheet";
import { resolveThreadLiveLine, threadComposerPlaceholder } from "./threadChatModel";
import { ThreadDecisionInline, ThreadInfoSheet } from "./ThreadSecondScreenSheets";
import { buildThreadPillSummary } from "./threadSecondScreen";
import type { ThreadsContextTab } from "./threadsContext";
import { TrackIssueSheet, type DuplicateCandidateView } from "./TrackIssueSheet";
import { useSeen } from "./useSeen";
import { WarmChat } from "./warmChat";

const EMPTY_TYPING_STATES: Readonly<Record<string, LiveTypingState>> = {};
const EMPTY_CHAT: readonly ChatMsg[] = [];
const EMPTY_SCHEDULED: ScheduledMessageItem[] = [];
function isIosPlatform(): boolean {
  try {
    return (RN as { Platform?: { OS?: string } }).Platform?.OS === "ios";
  } catch {
    return false;
  }
}
const IS_IOS_PLATFORM = isIosPlatform();
const LazyInAppPhotoGallery = lazy(() => import("./InAppPhotoGallery").then((m) => ({ default: m.InAppPhotoGallery })));
const useIsomorphicLayoutEffect = typeof window !== "undefined" ? useLayoutEffect : useEffect;

/** Main or a project's room: its conversation, OpenSecond's step while it works, and the message box. */
export function ChatScreen({ route, navigation }: RootScreenProps<"Chat">) {
  const held = usePrefs((s) => s.room);
  const warmLook = usePrefs((s) => s.look) === "warm";
  const asked = route.params?.room;
  const isNewThread = route.params?.newThread === true && asked === undefined;
  const newThreadSpaceId = route.params?.spaceId ?? null;
  const newThreadAgentId = route.params?.agentId ?? null;
  const room = asked ?? held;
  const [galleryOpen, setGalleryOpen] = useState(false);
  const [pendingPhotoUris, setPendingPhotoUris] = useState<string[]>([]);
  const [hatchBotOpen, setHatchBotOpen] = useState(false);
  const [moveDeviceOpen, setMoveDeviceOpen] = useState(false);
  const [dismissedBotIds, setDismissedBotIds] = useState<ReadonlySet<string>>(() => new Set());
  const [draftPrefs, setDraftPrefs] = useState<NewThreadDraftPrefs>({ projectPath: null, deviceId: null, worktree: false });
  const [draftProjectPickerOpen, setDraftProjectPickerOpen] = useState(false);
  const [draftDevicePickerOpen, setDraftDevicePickerOpen] = useState(false);
  const [draftSelection, setDraftSelection] = useState<ModelSelection | null>(null);
  const [draftText, setDraftText] = useState("");
  const [creatingThread, setCreatingThread] = useState(false);
  const focused = useIsFocused();
  useEffect(() => {
    setActiveAnswerPeekRoom(focused && !isNewThread ? room : null);
    return () => {
      if (focused) setActiveAnswerPeekRoom(null);
    };
  }, [focused, isNewThread, room]);
  useEffect(() => {
    if (focused && !isNewThread) {
      syncEngine?.setActiveRoomId?.(room);
      if (asked !== undefined && asked !== prefsStore.getState().room) {
        prefsStore.getState().setRoom(asked);
      }
    }
  }, [asked, focused, isNewThread, room]);
  useEffect(() => {
    if (!isNewThread) return;
    let active = true;
    inBackground(
      loadNewThreadDraftPrefs().then((loaded) => {
        if (active) setDraftPrefs(loaded);
      }),
      "ChatScreen: loadNewThreadDraftPrefs",
    );
    return () => {
      active = false;
    };
  }, [isNewThread]);

  const state = useOpenSecondState(room);
  const diagnosis = useConnection(connectionDiagnosis);
  const noInternet = diagnosis === "offline_no_internet";
  const slowConnecting = diagnosis === "slow_connecting";
  const serverAsleep = diagnosis === "server_unreachable";
  const offline = useConnection(offlineReason);
  const onFallback = useFallback((s) => s.using === "fallback");
  const hasServer = useSession((s) => s.serverUrl !== null);
  const mobileFirstLite = useLite((s) => s.mobileFirstMode);
  const liteSending = useLite((s) => s.sending);
  const homeName = usePrefs((s) => s.homeDeviceName) ?? "Home";
  const emberLiteActive = !noInternet && !slowConnecting && (mobileFirstLite || !hasServer || (serverAsleep && !onFallback));
  const data = state.data;
  // Just switched, the state on hand is the last room's until the next answer.
  const here = data !== undefined && (data.room === null || data.room === undefined || data.room === room);
  const storeChat = useChat((s) => s.chats[room]);
  const mirrorRevision = useMirror((s) => s.revision ?? 0);
  const cachedRoom = useMemo(
    () => (storeChat === undefined && mirrorRevision >= 0 ? syncEngine?.readCachedRoomChat?.(room) : undefined),
    [room, storeChat, mirrorRevision],
  );
  const chat = storeChat ?? cachedRoom?.messages;
  const complete = useChat((s) => s.complete[room] ?? false);

  useIsomorphicLayoutEffect(() => {
    if (mirrorRevision >= 0) {
      syncEngine?.hydrateRoom?.(room, undefined, cachedRoom);
    }
  }, [room, mirrorRevision, cachedRoom]);
  const thread = here ? (data?.thread ?? null) : null;
  const threadIssue = thread ? data?.issues?.find((t) => t.id === thread.task) : undefined;
  const threadData = useThread(thread?.room ?? null, thread?.task ?? null, thread?.running === true);
  const threadDetail = threadData.data?.detail ?? null;
  const threadTaskPage = threadData.data?.taskPage;
  const assignThread = useAssignThread(thread?.room ?? null);
  const threadDelegations = useThreadDelegations(thread?.room ?? null, thread != null, thread?.running === true);
  const cancelDelegation = useCancelDelegation(thread?.room ?? null);
  const openAgentDm = useOpenAgentDm();
  const live = useLive((s) => liveLine(s, room, here ? data?.live : null));
  const doingSeq = useLive((s) => s.doingSeq[room] ?? 1);
  const thinkingHeading = useLive((s) => s.thinkingHeading[room] ?? null);
  const handedOffId = useLive((s) => s.handedOffId[room] ?? null);
  const typingStates = useLive((s) => (s.following[room] ? s.typingStateByRoom[room] : undefined) ?? EMPTY_TYPING_STATES);
  const lastOutcome = useLive((s) => s.lastOutcomeByRoom[room] ?? null);
  const working = useLive((s) =>
    isRoomWorking(s, room, {
      here,
      live: data?.live,
      busy: data?.busy,
      threadRunning: thread?.running === true,
    }),
  );
  const queued = useMemo(() => (here ? (data?.queued ?? []) : []), [here, data?.queued]);
  const busySendMode = data?.busySendMode ?? "queue";
  const outboxPending = useMirror((s) => s.pendingByRoom[room]);
  const outboxPendingClientId = useMirror((s) => s.pendingClientIdByRoom[room]);
  const opsReportsByMessage = useMirror((s) => s.opsReportsByMessage);
  const announcedOpsReviewsRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    if (!opsReportsByMessage) return;
    for (const entry of Object.values(opsReportsByMessage)) {
      if (entry?.status === "review" && !announcedOpsReviewsRef.current.has(entry.clientId)) {
        announcedOpsReviewsRef.current.add(entry.clientId);
        try {
          AccessibilityInfo?.announceForAccessibility?.(
            `Review before sending. ${entry.payload.reviewMessage ?? "Check the details before sending."}`,
          );
        } catch {
          // Ignore outside native runtime.
        }
      }
    }
  }, [opsReportsByMessage]);
  const talkPending = useTalk((s) => s.pending[room]);
  const pending = outboxPending ?? talkPending;
  const sent = outboxPending !== undefined ? false : talkPending !== undefined && chat !== undefined && delivered(talkPending, chat);
  const latest = useMemo(() => chat?.findLast((m) => m.id > 0 && !m.mine && !m.event)?.id, [chat]);
  const mirrorRoom = useMirror((s) => s.rooms?.find((r) => r.id === room)?.data);
  const cachedRoomRow = useMemo(
    () => mirrorRoom ?? (mirrorRevision >= 0 ? syncEngine?.getMirrorRoomRow?.(room) : undefined),
    [mirrorRoom, mirrorRevision, room],
  );
  const current = isNewThread ? undefined : (data?.rooms?.find((r) => r.id === room) ?? cachedRoomRow);
  const roomUnread = !isNewThread && ((here && data?.unread === true) || (current?.unread ?? 0) > 0);
  useSeen(room, roomUnread, latest, !isNewThread && chat !== undefined);
  const spaces = useSpaces(!emberLiteActive);
  const activeSpacePref = usePrefs((s) => s.space);
  const machinesQuery = useMachineSummary();
  const deviceOptions = useMemo<MoveDeviceOption[]>(() => {
    const runners = (machinesQuery.data?.machines ?? []).map((m) => {
      const online = m.state === "ok" || m.state === "warn" || m.state === "low";
      return {
        id: m.name,
        label: m.name,
        online,
        lastSeenLabel: online ? null : "Offline",
        isCloud: false,
      };
    });
    return [{ id: "server", label: "Cloud", online: true, isCloud: true }, ...runners];
  }, [machinesQuery.data?.machines]);
  const selectedDraftMachine = draftPrefs.deviceId && draftPrefs.deviceId !== "server" ? draftPrefs.deviceId : null;
  const draftFoldersQuery = useQuery({
    queryKey: queryKeys.folders(selectedDraftMachine ?? ""),
    queryFn: () => api.sessions.folders(selectedDraftMachine ?? "", undefined),
    enabled: isNewThread && selectedDraftMachine !== null && hasServer,
  });
  const draftProjectOptions = useMemo(() => {
    const seen = new Set<string>();
    const out: { path: string | null; label: string }[] = [{ path: null, label: "Any folder" }];
    for (const folder of folderSuggestions(draftFoldersQuery.data)) {
      if (seen.has(folder)) continue;
      seen.add(folder);
      out.push({ path: folder, label: projectLabelFromPath(folder) ?? folder });
    }
    for (const r of data?.rooms ?? []) {
      const pName = r.projectName?.trim();
      if (!pName || seen.has(pName)) continue;
      seen.add(pName);
      out.push({ path: pName, label: pName });
    }
    return out;
  }, [draftFoldersQuery.data, data?.rooms]);
  const selectedDraftDevice = useMemo(() => {
    const id = draftPrefs.deviceId ?? "server";
    return deviceOptions.find((d) => d.id === id) ?? deviceOptions[0]!;
  }, [deviceOptions, draftPrefs.deviceId]);
  const updateDraftPrefs = useCallback((patch: Partial<NewThreadDraftPrefs>) => {
    setDraftPrefs((prev) => {
      const next = { ...prev, ...patch };
      inBackground(saveNewThreadDraftPrefs(next), "ChatScreen: saveNewThreadDraftPrefs");
      return next;
    });
  }, []);
  const scheduledQuery = useQuery<ScheduledMessageItem[]>({
    queryKey: queryKeys.roomScheduled(room),
    enabled: hasServer && !emberLiteActive && !isNewThread,
    staleTime: 10_000,
    retry: (failures, error) => !isUnsupportedThreadRoute(error) && failures < 2,
    queryFn: async ({ signal }) => {
      try {
        const res = await serverHttp.get<{ items?: ScheduledMessageItem[] }>(`/api/rooms/${room}/scheduled`, undefined, { signal });
        return (res?.items ?? []).filter((item) => item.status === "pending");
      } catch (err) {
        if (isUnsupportedThreadRoute(err)) return EMPTY_SCHEDULED;
        throw err;
      }
    },
  });
  const scheduledMessages = isNewThread ? EMPTY_SCHEDULED : (scheduledQuery.data ?? EMPTY_SCHEDULED);
  const issuesRoom = isIssuesChannel(current);
  const routeIssuesView = route.params?.issuesView;
  const [issuesViewOverride, setIssuesViewOverride] = useState<{
    room: number;
    param: "board" | "chat" | undefined;
    view: "board" | "chat";
  } | null>(null);
  const issuesView: "board" | "chat" =
    issuesViewOverride && issuesViewOverride.room === room && issuesViewOverride.param === routeIssuesView
      ? issuesViewOverride.view
      : (routeIssuesView ?? "board");
  const setIssuesView = useCallback(
    (next: "board" | "chat" | ((cur: "board" | "chat") => "board" | "chat")) => {
      setIssuesViewOverride((prev) => {
        const cur = prev && prev.room === room && prev.param === routeIssuesView ? prev.view : (routeIssuesView ?? "board");
        const resolved = typeof next === "function" ? next(cur) : next;
        return { room, param: routeIssuesView, view: resolved };
      });
    },
    [room, routeIssuesView],
  );
  const issuesBoardActive = issuesRoom && issuesView === "board" && !emberLiteActive;
  const gone = useActions(selectActionGone);
  useRoomOpenRefresh(room, focused, current, chat);
  const revealNewestSeq = useRoomSync((s) => s.revealNewestSeq[room] ?? 0);
  const inlineGroupIds = useMemo(() => {
    const ids = new Set<string>();
    for (const msg of chat ?? []) {
      for (const block of msg.blocks ?? []) {
        if (block.kind === "delegation_group" && block.payload && typeof block.payload === "object" && "groupId" in block.payload) {
          ids.add(String((block.payload as DelegationGroupBlock).groupId));
        }
      }
    }
    return ids;
  }, [chat]);
  const liveDelegations = useMemo<DelegationGroupBlock[]>(
    () =>
      (threadDelegations.data?.groups ?? [])
        .filter((g) => !inlineGroupIds.has(g.groupId))
        .map((g) => ({
          groupId: g.groupId,
          parentThreadId: g.parentThreadId,
          summaryTitle: g.summaryTitle ?? null,
          rollupPolicy: g.rollupPolicy,
          completed: g.children.filter((c) => c.state === "completed").length,
          failed: g.children.filter((c) => c.state === "failed").length,
          canceled: g.children.filter((c) => c.state === "canceled").length,
          total: g.expectedCount || g.children.length,
          children: g.children,
        })),
    [inlineGroupIds, threadDelegations.data?.groups],
  );
  const agent = useMemo(() => agentsByRoom(data?.agents).get(room), [data?.agents, room]);
  const dmAgent = useMemo(
    () => agent ?? (room === mainRoom ? data?.agents?.find((a) => a.id === "main") : undefined),
    [agent, data?.agents, room],
  );
  const isDirectDm = current?.kind === "direct" || agent != null || room === mainRoom;
  useRoomLive(room, { delivery: isDirectDm ? LIVE_DELIVERY_STREAMING : LIVE_DELIVERY_BUFFERED });
  const device = useBrowserDevice();
  const handoff = handoffLine(data?.browser, device);
  const threadBrief = useMemo(() => {
    if (!thread) return null;
    const raw = threadIssue?.body ?? threadDetail?.work?.brief ?? threadTaskPage?.body ?? null;
    const trimmed = raw?.trim() ?? "";
    return trimmed.length > 0 ? trimmed : null;
  }, [thread, threadIssue?.body, threadDetail?.work?.brief, threadTaskPage?.body]);
  const pillSummary = useMemo(
    () =>
      thread
        ? buildThreadPillSummary({
            thread,
            issue: threadIssue,
            detail: threadDetail,
            fullTask: threadTaskPage,
            data: here ? data : undefined,
            handoff,
          })
        : null,
    [thread, threadIssue, threadDetail, threadTaskPage, here, data, handoff],
  );
  // The request waiting on you that asks in this room (including inside a thread), inline above the composer.
  const inlineAsk = useMemo(
    () => (thread ? pillSummary?.waitingApproval : roomApprovalAsk(data?.approvals, data?.agents, room, mainRoom)),
    [thread, pillSummary?.waitingApproval, data?.approvals, data?.agents, room],
  );
  const hasInlineDecision = useMemo(() => thread !== null && hasOpenInlineDecision(chat, thread.task), [thread, chat]);
  const name = thread
    ? (threadDetail?.title ?? threadIssue?.title ?? threadTaskPage?.title ?? current?.name ?? "Thread")
    : chatTitle({ main: room === mainRoom, name: current?.name }, agent ? visible(agent.name) : undefined, customEmberName(data));
  // Who notices the room's events and whom the message box writes to: the room's agent, else the ember by its name.
  const noticer = agent ? visible(agent.name) : emberName(data);
  const prompt = thread
    ? thread.running
      ? "Steer this thread…"
      : "Reply to this thread…"
    : composerPrompt(agent ? visible(agent.name) : undefined, current?.project ? current.name : undefined, emberCalled(data));
  const target = here ? data?.roomTarget : null;
  // The room's runtime (target, model, account/usage), its context & node details, each opened from the room menu.
  const [runtimeOpen, setRuntimeOpen] = useState(false);
  const [pickingTarget, setPickingTarget] = useState(false);
  const [contextSheetOpen, setContextSheetOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const loadRuntimeMeta = settingsOpen || runtimeOpen || pickingTarget;
  const picker = usePicker(isNewThread ? 1 : room, loadRuntimeMeta);
  const providers = useProviders(loadRuntimeMeta);
  const pools = usePools(loadRuntimeMeta);
  const activeRuntime = useMemo(
    () => resolveActiveRuntime(picker.data, providers.data, pools.data, target),
    [picker.data, providers.data, pools.data, target],
  );
  const roomContext = here ? (data?.roomContext ?? live?.context ?? null) : null;
  // What the room runs on and how full its context is: rows of the room menu, never a strip over the chat.
  const runtime = useMemo(() => {
    const summary = summarizeRuntime(picker.data, providers.data, pools.data, target);
    return summary && { model: chipText(picker.data) ?? summary.modelLabel, device: summary.targetLabel, limited: summary.limited };
  }, [picker.data, providers.data, pools.data, target]);
  const contextPercent =
    (data?.showContextIndicator ?? true) && hasDisplayableContext(roomContext) ? clampContextPercent(roomContext.percent) : null;
  const status = useMemo(
    () =>
      opensecondStatus(data, working, offline !== null, activeRuntime, undefined, { active: emberLiteActive, noInternet, slowConnecting }),
    [data, working, offline, activeRuntime, emberLiteActive, noInternet, slowConnecting],
  );
  const openSettings = useCallback(() => setSettingsOpen(true), []);
  const openThreads = useCallback(
    (initialTab?: ThreadsContextTab) => {
      if (route.params?.room === undefined) navigation.setParams({ room });
      navigation.navigate("Threads", {
        room,
        ...(initialTab ? { initialTab } : {}),
        ...(issuesRoom ? { mode: "issues" as const } : {}),
      });
    },
    [issuesRoom, navigation, room, route.params?.room],
  );
  const [threadInfoOpen, setThreadInfoOpen] = useState(false);
  const [decisionSheetOpen, setDecisionSheetOpen] = useState(false);
  const [assigneeSheetOpen, setAssigneeSheetOpen] = useState(false);
  const [spinOutOpen, setSpinOutOpen] = useState(false);
  const [spinOutTitle, setSpinOutTitle] = useState("");
  const openThreadInfo = useCallback(() => setThreadInfoOpen(true), []);
  const openAssigneeSheet = useCallback(() => setAssigneeSheetOpen(true), []);
  const [nodeDetailsOpen, setNodeDetailsOpen] = useState(false);
  const [branchMsg, setBranchMsg] = useState<ChatMsg | null>(null);
  const [trackMsg, setTrackMsg] = useState<ChatMsg | null>(null);
  const [quoteMsg, setQuoteMsg] = useState<ChatMsg | null>(null);
  const [reportingState, setReportingState] = useState<{
    message: ChatMsg;
    localEntry?: LocalOpsReportEntry | null;
    previousReportId?: number | null;
  } | null>(null);
  const composerInputRef = useRef<ComponentRef<typeof TextInput>>(null);
  const openRuntime = useCallback(() => setRuntimeOpen(true), []);
  const openTarget = useCallback(() => setPickingTarget(true), []);
  const openContextSheet = useCallback(() => setContextSheetOpen(true), []);
  const openNodeDetails = useCallback(() => setNodeDetailsOpen(true), []);
  const openRoomNotifications = useCallback(
    () => navigation.navigate("RoomNotifications", { room, roomName: name }),
    [name, navigation, room],
  );
  const roomNotifPrefs = useRoomNotificationsStore((s) =>
    selectRoomNotificationPrefs(s, room, (here ? data?.roomNotifications : null) ?? current?.notifications),
  );
  const roomNotifMuted = isRoomMuted(roomNotifPrefs);
  const roomNotifCustomized = !isDefaultRoomNotificationPrefs(roomNotifPrefs);
  const linksCount = here ? (data?.nodeLinks?.length ?? 0) : 0;
  const unreadOtherRooms = useMemo(() => countUnreadOtherRooms(data?.rooms, room), [data?.rooms, room]);
  const setTarget = useSetRoomTarget(room);
  const openRoom = useCallback(
    (targetRoom: number) => {
      prefsStore.getState().setRoom(targetRoom);
      navigation.navigate("Chat", { room: targetRoom });
    },
    [navigation],
  );
  const handleJumpToRoomMessage = useCallback(
    (targetRoom: number, targetMessageId: number) => {
      roomSyncStore.getState().requestJumpToMessage(targetRoom, targetMessageId);
      if (targetRoom !== room) openRoom(targetRoom);
    },
    [openRoom, room],
  );
  const handleOpenOpsReport = useCallback(
    (m: ChatMsg, opts?: { localEntry?: LocalOpsReportEntry | null; previousReportId?: number | null }) => {
      setReportingState({
        message: m,
        localEntry: opts?.localEntry ?? null,
        previousReportId: opts?.previousReportId ?? null,
      });
    },
    [],
  );
  const handleRetryOpsReport = useCallback((clientId: string) => {
    syncEngine?.retryOpsReport?.(clientId);
  }, []);
  const handleReportAgainFromCard = useCallback((block: IncidentReportBlock) => {
    setReportingState({
      message: {
        id: block.source.messageId,
        mine: block.source.authorKind === "owner",
        text: block.source.excerpt,
        time: formatOpsTime(block.source.messageAt),
        at: block.source.messageAt,
      },
      previousReportId: block.reportId,
    });
  }, []);
  const handleAlreadyReported = useCallback(
    (targetRoomId: number, reportMessageId: number) => {
      handleJumpToRoomMessage(targetRoomId, reportMessageId);
      Alert.alert("Already reported", "Opened the existing report.");
    },
    [handleJumpToRoomMessage],
  );
  const handleJumpNotFound = useCallback(() => {
    Alert.alert("The message was deleted");
  }, []);
  const pushThreadRoom = useCallback(
    (targetRoom: number) => {
      if (targetRoom === room) return;
      if (route.params?.room === undefined) navigation.setParams({ room });
      prefsStore.getState().setRoom(targetRoom);
      if (typeof navigation.push === "function") navigation.push("Chat", { room: targetRoom });
      else navigation.navigate("Chat", { room: targetRoom });
    },
    [navigation, room, route.params?.room],
  );
  // This room's threads, behind the header's Threads button; a thread has none of its own.
  const threads = useMemo(
    () => (thread || !here ? [] : issuesRoom ? listedSpaceIssues(data, current?.space ?? null, gone) : listedThreads(data, room)),
    [thread, here, issuesRoom, data, current?.space, gone, room],
  );
  const tone = useMemo(() => threadsTone(threads), [threads]);
  const runOnDevice = useCallback(
    () => navigation.navigate("RunOnDevice", thread ? { task: thread.task, title: threadIssue?.title } : undefined),
    [navigation, thread, threadIssue?.title],
  );
  // The Scope's Agents (its roster), the header's pill and the `@` typeahead's first names.
  const [rosterOpen, setRosterOpen] = useState(false);
  const [invitingOutside, setInvitingOutside] = useState(false);
  const [configAgent, setConfigAgent] = useState<{ id: string; name: string } | null>(null);
  const [selectedMention, setSelectedMention] = useState<MentionMeta | null>(null);
  const [mentionQuery, setMentionQuery] = useState<string | null>(null);
  const [addedMentionCandidates, setAddedMentionCandidates] = useState<MentionCandidate[]>([]);
  const openRoster = useCallback(() => setRosterOpen(true), []);
  const queryClient = useQueryClient();
  const roster = useMemo(() => rosterOf(current, agent?.id), [current, agent?.id]);
  const assistant = assistantName(data);
  const guests = useMemo(
    () => current?.externalConnections ?? (data?.externalConnections ?? []).filter((c) => c.room === room),
    [current?.externalConnections, data?.externalConnections, room],
  );
  const serverCandidates = useMentionCandidates(room, mentionQuery ?? "", !isDirectDm && !emberLiteActive && mentionQuery !== null);
  const addGroupMembers = useAddGroupMembers(room);
  const mentionables = useCallback(
    (query: string): MentionCandidate[] => {
      if (serverCandidates.data && !isDirectDm) {
        const mappedIn: MentionCandidate[] = serverCandidates.data.inGroup.map((c) => ({
          id: c.agentId,
          name: c.name,
          kind: "agent",
          here: true,
          handle: handleOf(c.name),
          mode: c.mode,
          isLead: Boolean(c.isLead),
          isGuest: false,
          homeSpaceName: c.homeSpaceName,
          role: c.role ?? null,
          availabilityStatus: c.availabilityStatus,
          defaultSharePastMessages: c.defaultSharePastMessages,
          fromServer: true,
        }));
        const mappedAdd: MentionCandidate[] = serverCandidates.data.canAdd.map((c) => ({
          id: c.agentId,
          name: c.name,
          kind: "agent",
          here: false,
          handle: handleOf(c.name),
          mode: c.mode,
          isLead: Boolean(c.isLead),
          isGuest: c.isCrossSpaceGuest,
          homeSpaceName: c.homeSpaceName,
          role: c.role ?? null,
          availabilityStatus: c.availabilityStatus,
          defaultSharePastMessages: c.defaultSharePastMessages,
          fromServer: true,
        }));
        const q = query.trim().toLowerCase();
        const combined = [...mappedIn, ...mappedAdd];
        if (!q) return combined;
        if (/\s/.test(q)) return combined.filter((c) => c.name.toLowerCase().startsWith(q));
        return combined.filter((c) =>
          [c.name, c.handle, c.id, c.role ?? "", c.homeSpaceName ?? ""].some((w) => w.toLowerCase().includes(q)),
        );
      }
      const local = mentionCandidates(query, roster, guests, data?.agents, assistant);
      if (addedMentionCandidates.length === 0) return local;
      const seen = new Set(local.map((c) => `${c.kind}:${c.id}`));
      const extra = addedMentionCandidates.filter((c) => !seen.has(`${c.kind}:${c.id}`));
      const combined = [...local, ...extra];
      const q = query.trim().toLowerCase();
      if (!q) return combined;
      if (/\s/.test(q)) return combined.filter((c) => c.name.toLowerCase().startsWith(q));
      return combined.filter((c) => [c.name, c.handle, c.id, c.role ?? "", c.homeSpaceName ?? ""].some((w) => w.toLowerCase().includes(q)));
    },
    [serverCandidates.data, isDirectDm, roster, guests, data?.agents, assistant, addedMentionCandidates],
  );
  const mentionHandles = useMemo(() => {
    const names = roster.map((a) => rosterName(a, data?.agents, assistant));
    const handles = names.map((n) => handleOf(n));
    const ids = roster.map((a) => a.agent);
    return [...new Set([...names, ...handles, ...ids])];
  }, [roster, data?.agents, assistant]);
  // Who is working here now, each Agent apart: the Channel's own turn first, then the others beside it.
  const liveTurnsHere = useLiveTurns(room, here ? data?.live : null);
  const laneTurns = useMemo(() => liveTurnsHere.filter((t) => t !== live), [liveTurnsHere, live]);
  const activeKeys = useActiveAgentIds(room, here ? data?.live : null);
  const ownAgentId = agent?.id ?? null;
  const workingHere = useMemo(() => workingRosterIds(activeKeys, ownAgentId), [activeKeys, ownAgentId]);
  const mentionProfiles = useMemo<MentionMeta[]>(() => {
    const waitingAgents = new Set((data?.approvals ?? []).filter((a) => a.state === "pending" && a.agent).map((a) => a.agent));
    const out: MentionMeta[] = [];
    const seen = new Set<string>();
    const add = (meta: MentionMeta) => {
      const key = `${meta.role === "human" ? "person" : "agent"}:${meta.id ?? meta.handle}`;
      if (seen.has(key)) return;
      seen.add(key);
      out.push(meta);
    };
    for (const a of roster) {
      const label = rosterName(a, data?.agents, assistant);
      const agentRow = data?.agents?.find((row) => row.id === a.agent);
      const presence = waitingAgents.has(a.agent) ? "waiting" : workingHere.has(a.agent) ? "busy" : "online";
      add({
        id: a.agent,
        handle: handleOf(label),
        name: label,
        role: castRoleFor({ id: a.agent, name: label }),
        presence,
        detail: a.agent === "main" ? "Orchestrator" : "Teammate",
        dmRoomId: agentRow?.dmRoomId ?? agentRow?.room ?? null,
      });
    }
    for (const a of data?.agents ?? []) {
      if (!a.enabled) continue;
      const label = a.id === "main" ? assistant : a.name || a.id;
      const presence = waitingAgents.has(a.id) ? "waiting" : workingHere.has(a.id) ? "busy" : "online";
      add({
        id: a.id,
        handle: handleOf(label),
        name: label,
        role: castRoleFor({ id: a.id, name: label }),
        presence,
        detail: a.id === "main" ? "Orchestrator" : "Teammate",
        dmRoomId: a.dmRoomId ?? a.room ?? null,
      });
    }
    for (const c of addedMentionCandidates) {
      if (c.kind !== "agent") continue;
      add({
        id: c.id,
        handle: c.handle,
        name: c.name,
        role: castRoleFor({ id: c.id, name: c.name }),
        presence: waitingAgents.has(c.id) ? "waiting" : workingHere.has(c.id) ? "busy" : "online",
        detail: c.role ?? "Teammate",
        dmRoomId: data?.agents?.find((row) => row.id === c.id)?.dmRoomId ?? null,
      });
    }
    for (const g of guests) {
      const label = g.name?.trim() || g.address;
      add({
        id: g.address,
        handle: handleOf(g.name?.trim() || g.address.split("@")[0]!),
        name: label,
        role: "human",
        presence: "online",
        detail: "Member",
        dmRoomId: null,
      });
    }
    return out;
  }, [roster, guests, data?.agents, data?.approvals, assistant, workingHere, addedMentionCandidates]);
  const handleMentionPress = useCallback(
    (meta: MentionMeta) => {
      if (meta.role !== "human" && meta.id) {
        navigation.navigate("AgentInfo", { id: meta.id, name: meta.name, room });
        return;
      }
      setSelectedMention(meta);
    },
    [navigation, room],
  );
  const agentNames = useMemo(
    () => ({ assistant, ownAgent: ownAgentId, agents: data?.agents, roster }),
    [assistant, ownAgentId, data?.agents, roster],
  );
  const ownLiveAgent = useMemo(() => liveAgentLabel(live, agentNames), [live, agentNames]);
  const laneAgent = useCallback((lane: Live) => liveAgentLabel(lane, agentNames), [agentNames]);
  // The room's Agents, a row of the room menu with their count and how many work now.
  const rosterPill = useMemo(
    () => (emberLiteActive || !current ? null : { count: agentsHere(roster, workingHere), working: workingHere.size }),
    [emberLiteActive, current, roster, workingHere],
  );
  const bounded = thread !== null || (current ? isBounded(current) : false);
  const addToRoster = useCallback(
    (c: MentionCandidate) => {
      if (c.fromServer || (!isDirectDm && !bounded)) {
        const sharePastMessages = c.defaultSharePastMessages ?? !c.isGuest;
        setAddedMentionCandidates((prev) => (prev.some((x) => x.id === c.id) ? prev : [...prev, { ...c, here: true }]));
        inBackground(
          addGroupMembers
            .mutateAsync({
              agentId: c.id,
              mode: "listen",
              sharePastMessages,
            })
            .catch((error: unknown) => Alert.alert("Couldn't add teammate", error instanceof Error ? error.message : undefined)),
          "ChatScreen: 1-tap mention add",
        );
        return;
      }
      Alert.alert(`Add ${c.name} to ${bounded ? "this thread" : `#${current?.name ?? "this channel"}`}?`, undefined, [
        { text: "Not now", style: "cancel" },
        {
          text: "Add",
          onPress: () =>
            inBackground(
              api.scopes
                .setRoster(room, {
                  agents: [
                    ...roster
                      .filter((a) => a.role !== "thread_guest")
                      .map((a) => ({
                        agent: a.agent,
                        mode: a.mode,
                        lanePolicy: a.lanePolicy === "per_agent" ? ("per_agent" as const) : ("per_channel" as const),
                      })),
                    { agent: c.id, mode: "listen" as const },
                  ],
                })
                .then(() => queryClient.invalidateQueries({ queryKey: queryKeys.allStates }))
                .catch((error: unknown) => Alert.alert("Couldn't add it", error instanceof Error ? error.message : undefined)),
              "ChatScreen: add to roster",
            ),
        },
      ]);
    },
    [addGroupMembers, bounded, current?.name, isDirectDm, room, roster, queryClient],
  );
  // The floating chrome is the room's own (ChatTopBar, over the list): no navigation bar over the conversation.
  useLayoutEffect(() => {
    navigation.setOptions({ headerShown: false, title: name });
  }, [navigation, name]);
  const agentWaiting = agent ? agentWaitingOnYou(data, agent.id) : 0;
  const leftState = chatHeaderLeftState(thread, unreadOtherRooms);
  const face = useMemo(
    () =>
      chatFace({
        main: room === mainRoom,
        room,
        name: current?.name ?? name,
        agent: agent ?? null,
        thread: thread !== null,
        icon: roomNotifPrefs.icon ?? (issuesRoom ? ISSUES_CHANNEL_DEFAULT_ICON : null),
        members: current?.agents,
        leadAgentId: current?.leadAgentId,
        agents: data?.agents,
        assistantName: assistant,
      }),
    [
      room,
      current?.name,
      current?.agents,
      current?.leadAgentId,
      name,
      agent,
      thread,
      roomNotifPrefs.icon,
      issuesRoom,
      data?.agents,
      assistant,
    ],
  );
  // Who the room belongs to, to configure: its own agent, or your assistant in the main room; a channel has its roster.
  const ownerId = agent?.id ?? (room === mainRoom ? "main" : null);
  const ownerName = agent ? visible(agent.name) : assistant;
  const openAgent = useCallback((a: { id: string; name: string }) => setConfigAgent(a), []);
  // Inside a thread, plan, outputs, details, and decisions stay in place via compact sheets without bouncing to TaskScreen.
  const taskAsks = thread !== null && (threadIssue?.status === "waiting" || pillSummary?.state === "waiting");
  const deleteRoom = useDeleteRoom();
  const deletable = !thread && canDeleteChannel(current, { mainId: mainRoom, agents: data?.agents });
  const requestDeleteChannel = useCallback(() => {
    if (!current || !deletable) return;
    confirmDeleteChannel(current.name, () => {
      deleteRoom.mutate(room, {
        onSuccess: () => {
          prefsStore.getState().setRoom(mainRoom);
          navigation.setParams({ room: undefined });
          navigation.navigate("Rooms");
        },
        onError: (error) => Alert.alert("Couldn't delete channel", error instanceof Error ? error.message : "Something went wrong."),
      });
    });
  }, [current, deletable, deleteRoom, navigation, room]);
  const menu = useMemo(
    () =>
      chatMenuItems({
        groupInfo: !thread && !isDirectDm && !emberLiteActive,
        agentInfo: !thread && isDirectDm && dmAgent && !emberLiteActive ? { name: visible(dmAgent.name) } : null,
        agent: ownerId && !thread ? { name: ownerName } : null,
        runtime,
        context: contextPercent,
        agents: rosterPill ? { count: rosterPill.count, working: rosterPill.working } : null,
        approvals: agent ? { name: visible(agent.name), waiting: agentWaiting } : null,
        thread: thread ? { asks: taskAsks } : null,
        muted: roomNotifMuted,
        customized: roomNotifCustomized,
        links: linksCount,
        canDelete: deletable,
        canSpinThread: !thread && isDirectDm && Boolean(dmAgent),
      }),
    [
      emberLiteActive,
      ownerId,
      ownerName,
      thread,
      taskAsks,
      runtime,
      contextPercent,
      rosterPill,
      agent,
      agentWaiting,
      roomNotifMuted,
      roomNotifCustomized,
      linksCount,
      deletable,
      isDirectDm,
      dmAgent,
    ],
  );
  const threadAgentId = threadDetail?.assigneeAgentId ?? threadDetail?.agentId ?? threadIssue?.agent ?? agent?.id ?? null;
  const threadAgent = useMemo(
    () => (threadAgentId ? data?.agents?.find((a) => a.id === threadAgentId) : undefined) ?? agent,
    [threadAgentId, data?.agents, agent],
  );
  const threadAgentName = threadAgent ? visible(threadAgent.name) : emberName(data);
  const threadAgentRole = useMemo(
    () => castRoleFor({ id: threadAgent?.id ?? "main", name: threadAgentName }),
    [threadAgent?.id, threadAgentName],
  );
  const threadFace = useMemo(
    () => ({ kind: "one" as const, role: threadAgentRole, lead: threadAgent?.id === "main" }),
    [threadAgentRole, threadAgent?.id],
  );
  const parentRoomName = useMemo(
    () => (thread ? (data?.rooms?.find((r) => r.id === thread.parent)?.name ?? "Chat") : ""),
    [thread, data?.rooms],
  );
  const threadAnchorMsg = threadDetail?.anchorMessage ?? thread?.anchorMessage ?? null;
  const threadOrigin = useMemo(
    () =>
      thread
        ? {
            roomId: thread.parent,
            roomName: threadAnchorMsg?.roomName || parentRoomName,
            at: threadAnchorMsg?.at ?? threadDetail?.createdAt ?? null,
            anchorMessage: threadAnchorMsg,
          }
        : null,
    [thread, threadAnchorMsg, parentRoomName, threadDetail?.createdAt],
  );
  const handleOpenOrigin = useCallback(() => {
    if (!thread) return;
    const targetMsgId = threadAnchorMsg?.id ?? thread.anchor;
    if (targetMsgId != null && targetMsgId > 0) roomSyncStore.getState().requestJumpToMessage(thread.parent, targetMsgId);
    openRoom(thread.parent);
  }, [thread, threadAnchorMsg?.id, openRoom]);
  const currentPlanStep = pillSummary?.plan?.steps?.find((s) => s.state === "doing")?.title ?? null;
  const threadLiveLine = useMemo(
    () =>
      thread
        ? resolveThreadLiveLine({
            doing: live?.doing ?? null,
            planStep: currentPlanStep,
            starting: working && !live?.doing,
          })
        : null,
    [thread, live?.doing, currentPlanStep, working],
  );
  const threadStatusFooter = useMemo(() => {
    if (!thread || working) return null;
    if (pillSummary?.state === "done") return { kind: "done" as const, agentName: threadAgentName };
    if (pillSummary?.state === "failed") return { kind: "stuck" as const, agentName: threadAgentName };
    if (lastOutcome?.kind === "stopped") return { kind: "stopped" as const, agentName: threadAgentName };
    return null;
  }, [thread, working, pillSummary?.state, lastOutcome?.kind, threadAgentName]);
  const onMenu = useCallback(
    (id: ChatMenuItem["id"]) => {
      if (id === "group_info") navigation.navigate("GroupInfo", { room, name });
      else if (id === "agent_info" && dmAgent) navigation.navigate("AgentInfo", { id: dmAgent.id, name: visible(dmAgent.name), room });
      else if (id === "plan" || id === "details") openThreadInfo();
      else if (id === "spin_thread") {
        setSpinOutTitle("");
        setSpinOutOpen(true);
      } else if (id === "agent" && ownerId) openAgent({ id: ownerId, name: ownerName });
      else if (id === "runtime") openRuntime();
      else if (id === "usage") openContextSheet();
      else if (id === "agents") openRoster();
      else if (id === "approvals" && agent) navigation.navigate("Approvals", { agent: agent.id });
      else if (id === "context") openThreads("context");
      else if (id === "notifications") openRoomNotifications();
      else if (id === "node") openNodeDetails();
      else if (id === "device") runOnDevice();
      else if (id === "delete") requestDeleteChannel();
    },
    [
      name,
      room,
      dmAgent,
      openThreadInfo,
      ownerId,
      ownerName,
      openAgent,
      openRuntime,
      openContextSheet,
      openRoster,
      agent,
      navigation,
      openThreads,
      openRoomNotifications,
      openNodeDetails,
      runOnDevice,
      requestDeleteChannel,
    ],
  );

  // Persisted draft text and quotes per server + room so switching agents or restarting never drops half-typed text.
  const activeServerKey = useServerKey();
  const storedText = useDraftStore(useMemo(() => selectDraftText(activeServerKey, room), [activeServerKey, room]));
  const setStoredText = useCallback<Dispatch<SetStateAction<string>>>(
    (change) => draftStore.getState().setDraftText(activeServerKey, room, change),
    [activeServerKey, room],
  );
  const text = isNewThread ? draftText : storedText;
  const setText = isNewThread ? setDraftText : setStoredText;
  // A draft handed over (Talk on a task) fills the box once, then leaves the route so the next Talk fills it again.
  const draft = route.params?.draft;
  const takenDraftRef = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (draft !== undefined && draft !== takenDraftRef.current) {
      takenDraftRef.current = draft;
      setText(draft);
      navigation.setParams({ draft: undefined });
    } else if (draft === undefined) {
      takenDraftRef.current = undefined;
    }
  }, [draft, navigation, setText]);
  // Explicit compose triggers (e.g. New teammate or Ember Lite) open the chat ready to type once.
  const autoFocus = route.params?.autoFocus;
  const takenAutoFocusRef = useRef(false);
  useEffect(() => {
    if (!autoFocus) {
      takenAutoFocusRef.current = false;
      return;
    }
    if (!focused || takenAutoFocusRef.current) return;
    takenAutoFocusRef.current = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const raf = requestAnimationFrame(() => {
      timer = setTimeout(() => {
        composerInputRef.current?.focus();
        navigation.setParams({ autoFocus: undefined });
      }, 120);
    });
    return () => {
      cancelAnimationFrame(raf);
      if (timer !== undefined) clearTimeout(timer);
    };
  }, [focused, autoFocus, navigation]);
  // A teammate adjustment/creation context chip carried from Teammates into the Chief of Staff's chat (W11.3).
  const [teammateContexts, setTeammateContexts] = useState<Record<number, ChatTeammateContext | undefined>>({});
  const activeTeammateContext = teammateContexts[room] ?? null;
  const teammateCtxParam = route.params?.teammateContext;
  const [takenCtx, setTakenCtx] = useState<ChatTeammateContext | undefined>(undefined);
  if (teammateCtxParam !== takenCtx) {
    setTakenCtx(teammateCtxParam);
    if (teammateCtxParam !== undefined) {
      setTeammateContexts((all) => ({ ...all, [room]: teammateCtxParam }));
    }
  }
  useEffect(() => {
    if (teammateCtxParam !== undefined) navigation.setParams({ teammateContext: undefined });
  }, [teammateCtxParam, navigation]);
  const clearTeammateContext = useCallback(() => {
    setTeammateContexts((all) => {
      if (!(room in all)) return all;
      const next = { ...all };
      delete next[room];
      return next;
    });
  }, [room]);
  const activeQuotes = useDraftStore(useMemo(() => selectDraftQuotes(activeServerKey, room), [activeServerKey, room]));
  const activeAttachments = useDraftStore(useMemo(() => selectDraftAttachments(activeServerKey, room), [activeServerKey, room]));
  const setDraftAttachments = useCallback(
    (files: readonly ChatFile[]) => draftStore.getState().setDraftAttachments(activeServerKey, room, files),
    [activeServerKey, room],
  );
  // Flush debounced SQLite drafts immediately on room blur, switch, or unmount.
  useEffect(() => {
    if (!focused) {
      inBackground(draftStore.flush(), "ChatScreen: flush draft on blur");
    }
    return () => {
      inBackground(draftStore.flush(), "ChatScreen: flush draft on unmount");
    };
  }, [focused, room]);
  const removeQuote = useCallback(
    (index: number) => draftStore.getState().removeDraftQuote(activeServerKey, room, index),
    [activeServerKey, room],
  );
  const clearQuotes = useCallback(() => draftStore.getState().setDraftQuotes(activeServerKey, room, []), [activeServerKey, room]);
  const openLink = useOpenLink();
  const browserInput = useBrowserInput();
  const client = useQueryClient();
  const settings = useMutation({
    mutationFn: (change: Parameters<typeof api.settings.apply>[0]) => api.settings.apply(change),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.state(room) }),
  });
  const applySettings = useApplySettings();
  const send = useCallback(
    (words: string, files: ChatFile[]) => {
      if (isNewThread) {
        const clean = words.trim();
        if (!clean && files.length === 0) return;
        if (creatingThread) return;
        setCreatingThread(true);
        const title = deriveNewThreadTitle(clean);
        const deviceId = draftPrefs.deviceId ?? null;
        const isRunner = Boolean(deviceId && deviceId !== "server");
        const inst = draftSelection ? picker.data?.instances.find((i) => i.id === draftSelection.instanceId) : undefined;
        const effortOpt = draftSelection?.options?.find((o) => o.id === "effort")?.value;
        const req: CreateThreadRequest = {
          title,
          initialMessage: clean,
          ...(newThreadSpaceId !== null ? { spaceId: newThreadSpaceId } : activeSpacePref !== null ? { spaceId: activeSpacePref } : {}),
          ...(newThreadAgentId ? { agentId: newThreadAgentId } : {}),
          ...(files.length > 0 ? { files } : {}),
          ...(deviceId ? { device: deviceId } : {}),
          ...(isRunner
            ? {
                target: {
                  machine: deviceId!,
                  cwd: draftPrefs.projectPath ?? "~/",
                  ...(draftPrefs.worktree ? { worktree: true } : {}),
                },
              }
            : {}),
          ...(draftSelection?.instanceId ? { instanceId: draftSelection.instanceId } : {}),
          ...(inst?.driver ? { driver: inst.driver } : {}),
          ...(draftSelection?.model ? { model: draftSelection.model } : {}),
          ...(effortOpt ? { effort: effortOpt } : {}),
          ...(draftSelection?.mode ? { mode: draftSelection.mode } : {}),
        };
        inBackground(
          api.threads
            .create(req)
            .then(async (created) => {
              setDraftText("");
              setDraftSelection(null);
              prefsStore.getState().setRoom(created.id);
              const projectShort = draftPrefs.projectPath?.trim().split(/[\\/]/).filter(Boolean).pop();
              const newRow = {
                id: created.id,
                name: created.title || title,
                unread: 0,
                needs: 0,
                busy: true,
                active: true,
                space: created.spaceId ?? req.spaceId ?? 1,
                kind: "bounded" as const,
                ...(newThreadAgentId ? { assignedAgentId: newThreadAgentId } : {}),
                ...(inst?.driver ? { providerDriver: inst.driver } : {}),
                ...(deviceId
                  ? { deviceName: deviceId, deviceIsCloud: deviceId === "server" }
                  : { deviceName: "Cloud", deviceIsCloud: true }),
                ...(projectShort ? { projectName: projectShort } : {}),
                lastAt: new Date().toISOString(),
                last: clean,
              };
              client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => {
                if (!prev?.rooms) return prev;
                const nextRooms = prev.rooms.some((r) => r.id === created.id)
                  ? prev.rooms.map((r) => (r.id === created.id ? { ...r, ...newRow } : r))
                  : [...prev.rooms, newRow];
                return { ...prev, rooms: nextRooms };
              });
              await Promise.all([
                client.invalidateQueries({ queryKey: queryKeys.allStates }),
                client.invalidateQueries({ queryKey: queryKeys.allThreads }),
              ]);
              if (typeof navigation.replace === "function") {
                navigation.replace("Chat", { room: created.id });
              } else {
                navigation.setParams({ room: created.id, newThread: undefined });
              }
            })
            .catch((err: unknown) => {
              setDraftText(words);
              Alert.alert("Couldn't start thread", err instanceof Error ? err.message : "Try again.");
            })
            .finally(() => {
              setCreatingThread(false);
            }),
          "ChatScreen: createNewThread",
        );
        return;
      }
      if (issuesBoardActive) {
        const clean = words.trim();
        if (!clean) return;
        draftStore.getState().clearDraft(activeServerKey, room);
        inBackground(
          submitBoardIssueReport({
            text: clean,
            spaceId: current?.space ?? undefined,
            channelId: room,
            trackIssue: (req) => api.issues.track(req),
            onSuccessRefresh: () => {
              client.invalidateQueries({ queryKey: queryKeys.allIssuesBoards }).catch(() => undefined);
              client.invalidateQueries({ queryKey: queryKeys.allStates }).catch(() => undefined);
            },
            restoreDraft: (draft) => setText(draft),
            promptDuplicate: (title, message, buttons) => Alert.alert(title, message, buttons),
            showError: (title, message) => Alert.alert(title, message),
          }),
          "ChatScreen: report issue from board",
        );
        return;
      }
      if (emberLiteActive) {
        inBackground(liteStore.getState().send(words), "ChatScreen: send lite");
        draftStore.getState().clearDraft(activeServerKey, room);
        return;
      }
      const sid = syncEngine?.getActiveServerId?.();
      if (sid && syncEngine?.outbox) {
        // Atomic handoff: SQLite inserts optimistic message + outbox entry and clears draft in one transaction.
        syncEngine.outbox.enqueueSendMessage(sid, {
          roomId: room,
          text: words,
          files,
          reply: activeQuotes[0] ?? null,
          quotes: [...activeQuotes],
          isThread: thread !== null,
        });
        draftStore.getState().clearDraft(activeServerKey, room);
        return;
      }
      inBackground(
        talkStore
          .getState()
          .send(room, { text: words, files, reply: activeQuotes[0] ?? null, quotes: activeQuotes, isThread: thread !== null }),
        "ChatScreen: send",
      );
      draftStore.getState().clearDraft(activeServerKey, room);
    },
    [
      activeServerKey,
      activeSpacePref,
      client,
      creatingThread,
      current?.space,
      draftPrefs.deviceId,
      draftPrefs.projectPath,
      draftPrefs.worktree,
      draftSelection,
      emberLiteActive,
      isNewThread,
      issuesBoardActive,
      navigation,
      newThreadAgentId,
      newThreadSpaceId,
      picker.data?.instances,
      room,
      activeQuotes,
      thread,
      setText,
    ],
  );
  const explain = useCallback(
    (m: ChatMsg) => {
      const words = m.text.replace(/\[([^\]]+)\]\([^)]*\)/g, "$1");
      const quote = words.length > 120 ? `${words.slice(0, 120)}…` : words;
      inBackground(
        talkStore.getState().send(room, {
          text: `Explain this in simpler words, with a real example: “${quote}”`,
          files: [],
          isThread: thread !== null,
        }),
        "ChatScreen: send",
      );
    },
    [room, thread],
  );
  const stop = useCallback(() => {
    talkStore.getState().forget(room);
    settings.mutate({ interrupt: true, room });
  }, [room, settings]);
  const handleSendNow = useCallback(
    (messageId: number) => {
      inBackground(
        (async () => {
          try {
            await api.threads.sendNow(room, { messageId });
          } catch (err) {
            if (!isUnsupportedThreadRoute(err)) throw err;
            await api.settings.apply({ queueRunNow: { room, message: messageId } });
          }
          liveStore.getState().clearOutcome(room);
          await Promise.all([
            client.invalidateQueries({ queryKey: queryKeys.thread(room) }),
            client.invalidateQueries({ queryKey: queryKeys.state(room) }),
          ]);
          const page = await api.chat.history(room, { after: 0 });
          chatStore.getState().hold(room, page.chat);
        })().catch((err: unknown) => {
          Alert.alert("Couldn't send now", err instanceof Error ? err.message : "Try again.");
        }),
        "ChatScreen: sendNow",
      );
    },
    [room, client],
  );
  const handleRetryStuck = useCallback(() => {
    if (!thread) return;
    inBackground(
      (async () => {
        try {
          await api.threads.update(room, { start: true });
        } catch (err) {
          if (!isUnsupportedThreadRoute(err)) throw err;
          applySettings.mutate({ taskStart: thread.task });
          return;
        }
        await Promise.all([
          client.invalidateQueries({ queryKey: queryKeys.thread(room) }),
          client.invalidateQueries({ queryKey: queryKeys.state(room) }),
          client.invalidateQueries({ queryKey: queryKeys.allThreads }),
        ]);
      })().catch((err: unknown) => {
        Alert.alert("Couldn't retry", err instanceof Error ? err.message : "Try again.");
      }),
      "ChatScreen: retryStuck",
    );
  }, [thread, room, client, applySettings]);
  const taskStatus = useCallback((id: number) => data?.issues?.find((t) => t.id === id)?.status, [data?.issues]);
  const bars = useBarInsets();
  const seeThrough = useSeeThrough();
  const { colors, warm } = useTheme();
  const safe = useSafeAreaInsets();
  // The floating bar's room at the top, and the composer's lift off the bottom edge: with the box's own 6 under it, 30
  // above the screen's edge over the home indicator, as the frames float it.
  const barBottom = floatingBarBottom(safe.top, warm.circle);
  const topBar = barBottom + 4;
  const footGap = safe.bottom > 0 ? Math.max(4, safe.bottom - 10) : 6;
  const [dock, setDock] = useState(0);
  const [connectionPillHeight, setConnectionPillHeight] = useState(40);
  const [pinnedRoom, setPinnedRoom] = useState(room);
  const [pinnedBarHeight, setPinnedBarHeight] = useState(36);
  const [pinnedSheetOpen, setPinnedSheetOpen] = useState(false);
  const [jumpTarget, setJumpTarget] = useState<{ id: number; seq: number } | null>(null);
  const pinned = useMemo(() => (here ? (data?.pinned ?? []) : []), [here, data?.pinned]);
  const pinnedIds = useMemo(() => new Set(pinned.map((entry) => entry.id)), [pinned]);
  const { pin, unpin } = useMessagePin(room);
  if (room !== pinnedRoom) {
    setPinnedRoom(room);
    setPinnedSheetOpen(false);
    setContextSheetOpen(false);
    setSettingsOpen(false);
    setThreadInfoOpen(false);
    setDecisionSheetOpen(false);
    setPinnedBarHeight(36);
    setJumpTarget(null);
    setTrackMsg(null);
  }
  const pendingJump = useRoomSync((s) => s.jumpTargetByRoom?.[room] ?? null);
  const [takenJump, setTakenJump] = useState<{ id: number; seq: number } | null>(null);
  if (focused && pendingJump && pendingJump !== takenJump) {
    setTakenJump(pendingJump);
    setJumpTarget((cur) => ({ id: pendingJump.id, seq: (cur?.seq ?? 0) + 1 }));
  }
  useEffect(() => {
    if (!focused || !pendingJump) return;
    roomSyncStore.getState().clearJumpToMessage(room, pendingJump.seq);
  }, [focused, pendingJump, room]);
  const jumpToPinned = useCallback((id: number) => {
    setJumpTarget((cur) => ({ id, seq: (cur?.seq ?? 0) + 1 }));
  }, []);
  const handleReply = useCallback(
    (m: ChatMsg) => {
      draftStore.getState().addDraftQuote(activeServerKey, room, quoteOf(m));
      requestAnimationFrame(() => composerInputRef.current?.focus());
    },
    [activeServerKey, room],
  );
  const onDockLayout = useCallback((e: LayoutChangeEvent) => {
    const next = Math.ceil(e.nativeEvent.layout.height);
    setDock((prev) => (prev === next ? prev : next));
  }, []);
  const targetOfflineName = here && isTargetOffline(target) && target ? target.label : null;
  const unreachable = isUnreachable(useConnectionStatus(targetOfflineName, target?.waiting === true));
  // With the keyboard up the box sits right on it (its own 6 above), as before: the lift off the bottom edge gives way.
  const keyboardLift = footGap;
  const keyboardOffset = useMemo(() => ({ closed: 0, opened: keyboardLift }), [keyboardLift]);
  const { bottomInset } = computeChatBottomInset({ barsBottom: bars.bottom + footGap, dockHeight: dock });
  const { teammateContextTop, connectionPillTop, pinnedBarTop, barsBottom, topInset } = computeChatTopInset({
    barsTop: bars.top + topBar,
    hasTeammateContext: Boolean(activeTeammateContext),
    hasConnectionPill: unreachable,
    connectionPillHeight,
    hasThreadPills: false,
    threadPillsHeight: 0,
    pinnedCount: pinned.length,
    pinnedBarHeight,
    veilFade: VEIL_FADE,
  });
  const openLiveScreen = useCallback(() => {
    const targetScreen = pillSummary?.liveScreen;
    if (!targetScreen) return;
    if (targetScreen.kind === "cloudVm") {
      navigation.navigate("LiveScreen", { vmId: targetScreen.vmId, hostname: targetScreen.hostname });
    } else {
      navigation.navigate("Browser");
    }
  }, [navigation, pillSummary?.liveScreen]);
  const openThreadOutputFile = useCallback(
    (a: TaskArtifact) => {
      if (a.kind === "link" || /^https?:\/\//.test(a.url)) void Linking.openURL(a.url).catch(() => undefined);
      else navigation.navigate("File", { path: a.url, name: a.name, kind: a.kind === "video" ? "video" : a.thumb ? "image" : "file" });
    },
    [navigation],
  );
  const openRelatedTask = useCallback(
    (targetId: number) => {
      if (route.params?.room === undefined) navigation.setParams({ room });
      const targetRoom = resolveThreadRoom(data, targetId);
      navigateOpenTask(navigation, prefsStore.getState().setRoom, targetId, targetRoom, targetRoom !== room ? { push: true } : undefined);
    },
    [data, navigation, room, route.params?.room],
  );

  // Before anything of the room is here, the list shows why (its own empty state), so the list is mounted from the first
  // frame (MessageList). The message box is mounted too, hidden, so its height is known before the first message: the
  // newest one then lands above it instead of moving up once the box is measured.
  const hasHardWaitingError = noInternet || (state.isError && Boolean(offline));
  const coldOpenRoom = !emberLiteActive && chat === undefined && !hasHardWaitingError ? current : undefined;
  const waiting =
    !emberLiteActive && chat === undefined ? (
      noInternet ? (
        <ErrorState
          message="No internet connection"
          onRetry={() => {
            inBackground(probeInternetConnectivity(true), "ChatScreen: probe internet");
            inBackground(state.refetch(), "ChatScreen: refetch");
          }}
        />
      ) : state.isError && offline ? (
        <ErrorState message={offline} onRetry={() => inBackground(state.refetch(), "ChatScreen: refetch")} />
      ) : coldOpenRoom ? (
        <ColdOpenPreview
          roomName={coldOpenRoom.name}
          last={coldOpenRoom.last}
          lastAt={coldOpenRoom.lastAt}
          lastMine={coldOpenRoom.lastMine}
          authorName={noticer}
        />
      ) : data === undefined ? (
        slowConnecting ? (
          <Loading label="Slow connection · Reconnecting…" />
        ) : (
          <Loading label="Reaching OpenSecond" />
        )
      ) : undefined
    ) : undefined;
  const hideComposer = !isNewThread && waiting !== undefined && coldOpenRoom === undefined;

  const listInsets = useMemo(() => ({ top: topInset, bottom: bottomInset }), [topInset, bottomInset]);
  const handleLoadEarlier = useCallback(() => chatStore.getState().loadEarlier(room), [room]);
  const handleRetrySend = useCallback(() => {
    const sid = syncEngine?.getActiveServerId?.();
    if (sid && outboxPendingClientId && syncEngine?.outbox) {
      syncEngine.outbox.retryItem(sid, outboxPendingClientId);
      return;
    }
    inBackground(talkStore.getState().retry(room), "ChatScreen: retry");
  }, [outboxPendingClientId, room]);
  const handlePin = useCallback(
    (m: ChatMsg) =>
      pin.mutate(m, {
        onError: (err) => Alert.alert("Couldn't pin message", err instanceof Error ? err.message : "Try again."),
      }),
    [pin],
  );
  const handleUnpin = useCallback(
    (m: ChatMsg) =>
      unpin.mutate(m.id, {
        onError: (err) => Alert.alert("Couldn't unpin message", err instanceof Error ? err.message : "Try again."),
      }),
    [unpin],
  );
  const handleQuickReply = useCallback((words: string) => send(words, []), [send]);
  const handleDismissOutcome = useCallback(() => liveStore.getState().clearOutcome(room), [room]);
  const handleRetryOutcome = useCallback(() => {
    const lastUser = [...(chat ?? [])].reverse().find((m) => m.mine && !m.event && m.text.trim());
    liveStore.getState().clearOutcome(room);
    if (lastUser) send(lastUser.text, []);
  }, [chat, room, send]);
  const handlePullBack = useCallback(
    async (messageId: number) => {
      try {
        const result = await serverHttp.post<PullBackResult>(`/api/messages/${messageId}/pull-back`, {});
        if (result.recalled) {
          if (result.text) {
            setText((prev) => (prev.trim() === "" ? result.text : `${result.text}\n${prev}`));
          }
          const page = await api.chat.history(room, { after: 0 });
          chatStore.getState().hold(room, page.chat);
        }
      } catch (err) {
        Alert.alert("Couldn't pull back message", err instanceof Error ? err.message : "Try again.");
      }
    },
    [room, setText],
  );
  const handlePressMemoryAttribution = useCallback(
    (items: readonly MemoryAttributionItem[]) => {
      const targetItem = items.find((item) => item.roomId != null && item.roomId > 0);
      if (targetItem?.roomId != null) {
        navigation.navigate("Chat", { room: targetItem.roomId });
      }
    },
    [navigation],
  );
  const handleActionPrompt = useCallback(
    async (_block: ActionPromptBlockData, actionId: string, label: string, messageId?: number) => {
      if (messageId == null || messageId <= 0) return;
      await serverHttp.post(`/api/messages/${messageId}/actions/${encodeURIComponent(actionId)}`, { label });
      const page = await api.chat.history(room, { after: 0 });
      chatStore.getState().hold(room, page.chat);
      inBackground(client.invalidateQueries({ queryKey: queryKeys.state(room) }), "ChatScreen: actionPrompt");
    },
    [client, room],
  );
  const handleConnectHatchedBot = useCallback(() => {
    navigation.navigate("Apps");
  }, [navigation]);
  const handleOpenHatchedBotChat = useCallback(
    (bot: BotHatchedBlockData) => {
      if (bot.dmRoomId != null && bot.dmRoomId > 0) {
        navigation.navigate("Chat", { room: bot.dmRoomId });
      }
    },
    [navigation],
  );
  const handleDismissHatchedBot = useCallback((bot: BotHatchedBlockData) => {
    setDismissedBotIds((prev) => {
      const next = new Set(prev);
      next.add(bot.agentId);
      return next;
    });
  }, []);
  const handleScheduleSend = useCallback(
    (sendAt: string) => {
      const clean = text.trim();
      if (!clean && activeAttachments.length === 0) return;
      inBackground(
        serverHttp
          .post("/api/talk", { room, text: clean, files: [...activeAttachments], sendAt })
          .then(() => {
            draftStore.getState().clearDraft(activeServerKey, room);
            return client.invalidateQueries({ queryKey: queryKeys.roomScheduled(room) });
          })
          .catch((err: unknown) => {
            Alert.alert("Couldn't schedule message", err instanceof Error ? err.message : "Try again.");
          }),
        "ChatScreen: scheduleSend",
      );
    },
    [activeAttachments, activeServerKey, client, room, text],
  );
  const handleCancelScheduled = useCallback(
    (id: number) => {
      inBackground(
        serverHttp
          .delete(`/api/scheduled/${id}`)
          .then(() => client.invalidateQueries({ queryKey: queryKeys.roomScheduled(room) }))
          .catch((err: unknown) => {
            Alert.alert("Couldn't cancel scheduled message", err instanceof Error ? err.message : "Try again.");
          }),
        "ChatScreen: cancelScheduled",
      );
    },
    [client, room],
  );
  const handleSendWithMode = useCallback(
    (mode: "interrupt" | "queue") => {
      const clean = text.trim();
      if (!clean && activeAttachments.length === 0) return;
      if (isNewThread) {
        send(clean, [...activeAttachments]);
        return;
      }
      inBackground(
        serverHttp
          .post("/api/talk", { room, text: clean, files: [...activeAttachments], mode })
          .then(() => {
            draftStore.getState().clearDraft(activeServerKey, room);
            return client.invalidateQueries({ queryKey: queryKeys.state(room) });
          })
          .catch((err: unknown) => {
            Alert.alert("Couldn't send message", err instanceof Error ? err.message : "Try again.");
          }),
        "ChatScreen: sendWithMode",
      );
    },
    [activeAttachments, activeServerKey, client, isNewThread, room, send, text],
  );
  const handleMoveDevice = useCallback(
    async (deviceId: string) => {
      await api.http.post(`/api/threads/${room}/move-device`, { device: deviceId });
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
        client.invalidateQueries({ queryKey: queryKeys.roomTarget(room) }),
        client.invalidateQueries({ queryKey: queryKeys.roomPicker(room) }),
        client.invalidateQueries({ queryKey: queryKeys.thread(room) }),
      ]);
    },
    [client, room],
  );
  const handleAddModelsPath = useCallback(
    (pathId: AddModelsPathId) => {
      if (pathId === "api_key") {
        navigation.navigate("Credentials");
      } else if (pathId === "local_device") {
        navigation.navigate("Providers");
      } else {
        navigation.navigate("AddProvider");
      }
    },
    [navigation],
  );
  const sessionMeta = useMemo(() => (isNewThread ? null : formatSessionMetaLine(current)), [current, isNewThread]);
  const handleConsumePendingPhotoUris = useCallback(() => setPendingPhotoUris([]), []);
  const handleOpenGallery = useCallback(() => setGalleryOpen(true), []);
  const handleCloseGallery = useCallback(() => setGalleryOpen(false), []);
  const handleSelectGalleryPhotos = useCallback((uris: string[]) => setPendingPhotoUris(uris), []);
  const handleCancelDelegation = useCallback(
    (parentThreadId: number) => {
      cancelDelegation.mutate(
        { threadId: parentThreadId, request: { mode: "cascade" } },
        {
          onError: (err) => Alert.alert("Couldn't cancel delegation", err instanceof Error ? err.message : "Try again."),
        },
      );
    },
    [cancelDelegation],
  );
  const handlePickDecision = useCallback(
    async (block: DecisionCardBlock, choice: string) => {
      const targetRoom = block.threadId ?? room;
      const targetTask = block.taskId ?? thread?.task ?? null;
      if (block.draft) {
        copyDraftFor(choice, { question: block.question, options: block.options, draft: block.draft });
      }
      if (block.sessionId) {
        await talkStore.getState().send(targetRoom, { text: choice, files: [], isThread: true });
        return;
      }
      let failure: unknown = null;
      const ok = await runOptimisticDecisionResponse({
        api,
        queryClient,
        chat: chatStore,
        roomId: room,
        threadRoom: targetRoom,
        taskId: targetTask,
        choice,
        onError: (_msg, err) => {
          failure = err;
        },
      });
      if (!ok) {
        if (targetTask != null && isUnsupportedThreadRoute(failure)) {
          actionsStore.getState().decide(targetTask, choice);
          return;
        }
        throw failure instanceof Error ? failure : new Error("Could not record your answer");
      }
      inBackground(
        api.chat.history(room, { after: 0 }).then((page) => chatStore.getState().hold(room, page.chat)),
        "ChatScreen: decision history",
      );
    },
    [queryClient, room, thread?.task],
  );
  const refreshIssueViews = useCallback(
    (targetRoom?: number) => {
      inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "ChatScreen: issue states");
      inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allThreads }), "ChatScreen: issue threads");
      inBackground(
        api.chat.history(room, { after: 0 }).then((page) => chatStore.getState().hold(room, page.chat)),
        "ChatScreen: issue history",
      );
      if (targetRoom != null && targetRoom !== room) {
        inBackground(
          api.chat.history(targetRoom, { after: 0 }).then((page) => chatStore.getState().hold(targetRoom, page.chat)),
          "ChatScreen: target issue history",
        );
      }
    },
    [queryClient, room],
  );
  const handleCheckDuplicate = useCallback(async (candidateText: string, spaceId: number | null): Promise<DuplicateCandidateView[]> => {
    const res = await api.issues.checkDuplicate({ text: candidateText, spaceId: spaceId ?? undefined });
    return (res.duplicates ?? []).map((d) => ({ id: d.id, key: d.key, title: d.title, status: d.status }));
  }, []);
  const handleTrackIssue = useCallback(
    async (params: {
      messageId: number;
      text: string;
      spaceId: number | null;
      channelId: number;
      mergeIntoTaskId?: number;
      forceNew?: boolean;
    }) => {
      const reply = await api.issues.track({
        messageId: params.messageId,
        text: params.text,
        spaceId: params.spaceId ?? undefined,
        channelId: params.channelId,
        mergeIntoTaskId: params.mergeIntoTaskId,
        forceNew: params.forceNew,
      });
      refreshIssueViews(reply.issuesRoom ?? undefined);
    },
    [refreshIssueViews],
  );
  const handleOpenIssueThread = useCallback(
    (_taskId: number, key: string, threadRoom: number | null) => {
      if (threadRoom != null) {
        pushThreadRoom(threadRoom);
        return;
      }
      if (issuesRoom) {
        send(`How is ${key}?`, []);
        return;
      }
      const spaceIssuesRoom = data?.rooms?.find(
        (r) => isIssuesChannel(r) && (current?.space == null || r.space == null || r.space === current.space),
      );
      if (spaceIssuesRoom) {
        navigation.navigate("Chat", { room: spaceIssuesRoom.id, draft: `How is ${key}?` });
      }
    },
    [current, data?.rooms, issuesRoom, navigation, pushThreadRoom, send],
  );
  const handlePickIssueDecision = useCallback(
    (taskId: number, threadRoom: number | null, choice: string) => {
      inBackground(
        runOptimisticDecisionResponse({
          api,
          queryClient,
          chat: chatStore,
          roomId: room,
          threadRoom,
          taskId,
          choice,
          onError: (msg) => Alert.alert("Answer not sent", msg),
        }).then((ok) => {
          if (ok) refreshIssueViews();
        }),
        "ChatScreen: issue decision",
      );
    },
    [queryClient, refreshIssueViews, room],
  );
  const handleResolveDuplicate = useCallback(
    (messageId: number, action: "merge" | "create_new") => {
      inBackground(
        api.issues.resolveDuplicate({ messageId, action }).then((reply) => refreshIssueViews(reply.issuesRoom ?? undefined)),
        "ChatScreen: resolve duplicate",
      );
    },
    [refreshIssueViews],
  );
  const quickChips = useMemo(() => (issuesRoom ? issueQuickChips(data?.agents) : []), [issuesRoom, data?.agents]);

  const roomViewOverrides = useRoomViewOverrides();
  const roomViewOverrideContext = useMemo<MobileRoomViewOverrideContext>(
    () => ({
      roomId: room,
      room: current,
      spaceId: current?.space ?? null,
      topInset,
      bottomInset,
      isThread: thread !== null,
      isNewThread,
      emberLiteActive,
      navigation,
      routeParams: route.params,
    }),
    [room, current, topInset, bottomInset, thread, isNewThread, emberLiteActive, navigation, route.params],
  );
  const activeRoomOverride = useMemo(
    () => (!emberLiteActive && !isNewThread ? matchRoomViewOverride(roomViewOverrides, roomViewOverrideContext) : null),
    [emberLiteActive, isNewThread, roomViewOverrides, roomViewOverrideContext],
  );
  const [roomOverrideModeState, setRoomOverrideModeState] = useState<{
    room: number;
    overrideId: string;
    mode: string;
  } | null>(null);
  const defaultOverrideMode = activeRoomOverride?.value.defaultMode ?? activeRoomOverride?.value.modes?.[0]?.id ?? "default";
  const activeOverrideMode =
    activeRoomOverride &&
    roomOverrideModeState &&
    roomOverrideModeState.room === room &&
    roomOverrideModeState.overrideId === activeRoomOverride.id
      ? roomOverrideModeState.mode
      : defaultOverrideMode;
  const handleChangeOverrideMode = useCallback(
    (nextMode: string) => {
      if (!activeRoomOverride) return;
      setRoomOverrideModeState({ room, overrideId: activeRoomOverride.id, mode: nextMode });
    },
    [activeRoomOverride, room],
  );
  const overrideBody = useMemo(() => {
    if (!activeRoomOverride) return null;
    return renderIsolatedContribution(activeRoomOverride.pluginId, `room-view-override:${activeRoomOverride.id}`, () =>
      activeRoomOverride.value.renderBody(roomViewOverrideContext, activeOverrideMode),
    );
  }, [activeRoomOverride, roomViewOverrideContext, activeOverrideMode]);
  const overrideHeaderToggle = useMemo(() => {
    if (!activeRoomOverride) return null;
    if (activeRoomOverride.value.renderHeaderToggle) {
      return renderIsolatedContribution(
        activeRoomOverride.pluginId,
        `room-view-toggle:${activeRoomOverride.id}`,
        () => activeRoomOverride.value.renderHeaderToggle!(roomViewOverrideContext, activeOverrideMode, handleChangeOverrideMode),
        true,
      );
    }
    const modes = activeRoomOverride.value.modes;
    if (!modes || modes.length < 2) return null;
    const currentIdx = Math.max(
      0,
      modes.findIndex((m) => m.id === activeOverrideMode),
    );
    const nextOption = modes[(currentIdx + 1) % modes.length]!;
    return (
      <GlassCircle
        testID={`room-override-toggle-${activeRoomOverride.id}`}
        label={`Switch to ${nextOption.label}`}
        onPress={() => handleChangeOverrideMode(nextOption.id)}
      >
        <Icon name={(nextOption.icon as Parameters<typeof Icon>[0]["name"]) ?? "swap-horizontal-outline"} size={20} color={colors.text} />
      </GlassCircle>
    );
  }, [activeRoomOverride, roomViewOverrideContext, activeOverrideMode, handleChangeOverrideMode, colors.text]);
  const chatSlotContext = useMemo(
    () => ({ roomId: room, room: current, isThread: thread !== null, isNewThread }),
    [room, current, thread, isNewThread],
  );

  const onBack = useCallback(() => {
    const navState = typeof navigation.getState === "function" ? navigation.getState() : undefined;
    const previousRoute = navState && navState.index > 0 ? navState.routes[navState.index - 1] : undefined;
    const action = resolveChatBack({
      threadParent: thread?.parent ?? null,
      canGoBack: typeof navigation.canGoBack === "function" ? navigation.canGoBack() : false,
      previousRoute,
    });
    if (action.kind === "goBack") {
      if (action.parentRoom !== undefined) prefsStore.getState().setRoom(action.parentRoom);
      navigation.goBack();
    } else if (action.kind === "openRoom") {
      openRoom(action.room);
    } else {
      navigation.navigate("Tabs", { screen: "Home" });
    }
  }, [navigation, openRoom, thread?.parent]);

  return (
    <WarmChat.Provider value={warmLook}>
      <Screen padded={false} underBars>
        {emberLiteActive && chat === undefined ? (
          <EmberLiteView
            mode={hasServer ? "asleep" : "mobileFirst"}
            homeName={homeName}
            topInset={topInset}
            bottomInset={bottomInset}
            onQuickNote={() => navigation.navigate("QuickNote")}
            onOpenDevices={() => navigation.navigate("Machines")}
            onLinkComputer={() => navigation.navigate("AddServer", { role: "server" })}
            onOpenAccount={() => navigation.navigate("Account")}
            onStarter={setText}
          />
        ) : overrideBody !== null ? (
          overrideBody
        ) : issuesBoardActive ? (
          <IssuesBoardView
            roomId={room}
            spaceId={current?.space ?? null}
            topInset={topInset}
            bottomInset={bottomInset}
            onOpenIssue={(threadId, key, title) =>
              navigation.navigate("IssueDetail", { threadId, key, title, spaceId: current?.space ?? null, hostRoomId: room })
            }
            onOpenOlderIssues={() => navigation.navigate("OlderIssues", { spaceId: current?.space ?? null, hostRoomId: room })}
          />
        ) : (
          <MessageList
            room={isNewThread ? 0 : room}
            noticer={noticer}
            chat={isNewThread ? EMPTY_CHAT : chat}
            pending={isNewThread ? undefined : pending}
            delivered={isNewThread ? false : sent}
            working={isNewThread ? false : working}
            doing={isNewThread ? null : (live?.doing ?? null)}
            doingSeq={doingSeq}
            steps={isNewThread ? undefined : live?.steps}
            groups={isNewThread ? undefined : live?.groups}
            subagents={isNewThread ? undefined : live?.subagents}
            thinkingSteps={isNewThread ? undefined : live?.thinkingSteps}
            liveText={isNewThread ? "" : (live?.text ?? "")}
            thinking={isNewThread ? null : (live?.thinking ?? null)}
            thinkingHeading={isNewThread ? null : (live?.thinkingHeading ?? thinkingHeading)}
            startedAt={isNewThread ? null : (live?.startedAt ?? null)}
            turnId={isNewThread ? null : (live?.turn ?? null)}
            handedOffId={isNewThread ? null : handedOffId}
            typingStates={isNewThread ? EMPTY_TYPING_STATES : typingStates}
            screenFocused={focused}
            agent={isNewThread ? null : ownLiveAgent}
            lanes={isNewThread ? undefined : laneTurns}
            laneAgent={laneAgent}
            hasEarlier={!isNewThread && ((here && data?.earlier === true) || (!here && cachedRoom?.hasEarlier === true)) && !complete}
            onLoadEarlier={handleLoadEarlier}
            onReply={handleReply}
            onQuoteText={setQuoteMsg}
            onRetry={handleRetrySend}
            onLink={openLink}
            onExplain={explain}
            onBranch={setBranchMsg}
            onTrackIssue={!issuesRoom && !emberLiteActive && !isNewThread ? setTrackMsg : undefined}
            onOpenIssueThread={handleOpenIssueThread}
            onPickIssueDecision={handlePickIssueDecision}
            onResolveDuplicate={handleResolveDuplicate}
            onPressMemoryAttribution={handlePressMemoryAttribution}
            onActionPrompt={handleActionPrompt}
            onConnectHatchedBot={handleConnectHatchedBot}
            onOpenHatchedBotChat={handleOpenHatchedBotChat}
            onDismissHatchedBot={handleDismissHatchedBot}
            dismissedBotIds={dismissedBotIds}
            onPullBack={emberLiteActive || isNewThread ? undefined : handlePullBack}
            onOpenThread={pushThreadRoom}
            pinnedIds={pinnedIds}
            onPin={handlePin}
            onUnpin={handleUnpin}
            jumpTarget={jumpTarget}
            revealNewestSeq={revealNewestSeq}
            onStarter={setText}
            projectName={isNewThread ? projectLabelFromPath(draftPrefs.projectPath) : undefined}
            onPickProject={isNewThread ? () => setDraftProjectPickerOpen(true) : undefined}
            deviceLabel={isNewThread ? selectedDraftDevice.label : undefined}
            deviceOnline={isNewThread ? selectedDraftDevice.online : undefined}
            deviceIsCloud={isNewThread ? selectedDraftDevice.isCloud : undefined}
            deviceLastSeenLabel={isNewThread ? selectedDraftDevice.lastSeenLabel : undefined}
            onPickDevice={isNewThread ? () => setDraftDevicePickerOpen(true) : undefined}
            worktree={isNewThread ? draftPrefs.worktree : undefined}
            onToggleWorktree={isNewThread ? () => updateDraftPrefs({ worktree: !draftPrefs.worktree }) : undefined}
            onQuickReply={handleQuickReply}
            taskStatus={taskStatus}
            keyboardOffset={keyboardLift}
            insets={listInsets}
            waiting={isNewThread ? undefined : waiting}
            mentionHandles={mentionHandles}
            mentions={mentionProfiles}
            onMentionPress={handleMentionPress}
            agents={data?.agents ?? undefined}
            issues={data?.issues ?? undefined}
            rooms={data?.rooms ?? undefined}
            roomRow={current}
            isDirectDm={isDirectDm}
            liveDelegations={liveDelegations}
            lastOutcome={lastOutcome}
            onDismissOutcome={handleDismissOutcome}
            onRetryOutcome={handleRetryOutcome}
            onCancelDelegation={handleCancelDelegation}
            onPickDecision={handlePickDecision}
            canReport={Boolean(thread ? (threadDetail?.canReport ?? current?.canReport) : current?.canReport)}
            opsReportsByMessage={opsReportsByMessage}
            serverUnreachable={serverAsleep}
            onReportToOps={handleOpenOpsReport}
            onRetryOpsReport={handleRetryOpsReport}
            onReportAgainFromCard={handleReportAgainFromCard}
            onJumpToRoomMessage={handleJumpToRoomMessage}
            onJumpNotFound={handleJumpNotFound}
            threadBrief={threadBrief}
            isThread={thread !== null}
            threadAgentName={threadAgentName}
            threadAgentRole={threadAgentRole}
            threadOrigin={threadOrigin}
            onOpenOrigin={handleOpenOrigin}
            onOpenThreadInfo={openThreadInfo}
            threadLiveLine={threadLiveLine}
            threadStatusFooter={threadStatusFooter}
            onRetryStuck={handleRetryStuck}
            onSendNow={handleSendNow}
            threadQueuedItems={thread ? queued : undefined}
          />
        )}
        {/* The floating top bar and its veil over the list (it stacks at 30); the bars pinned under it (a computer
            out of reach, pins) stack above its veil (31). */}
        <ChatTopBar
          left={leftState}
          onBack={onBack}
          onBackLong={() => navigation.navigate("Rooms")}
          title={
            isNewThread ? (
              <ChatTitle
                name="New thread"
                subtitle={draftSelection ? draftSelection.model : "Pick model or start typing"}
                showChevron
                status={status}
                face={face}
                working={false}
                hint="Opens model picker for this new thread"
                onPress={openRuntime}
              />
            ) : thread ? (
              <ChatTitle
                name={threadAgentName}
                subtitle={name}
                sessionMeta={sessionMeta}
                showChevron
                status={status}
                agent={threadAgent}
                face={threadFace}
                working={working}
                hint="Opens thread info"
                onPress={openThreadInfo}
                onPressDevice={room > 1 ? () => setMoveDeviceOpen(true) : undefined}
              />
            ) : (
              <ChatTitle
                name={name}
                sessionMeta={room > 1 ? sessionMeta : null}
                status={status}
                agent={agent}
                face={face}
                working={working}
                hint={!isDirectDm ? "Opens group info" : dmAgent ? "Opens agent info" : undefined}
                onPress={
                  !emberLiteActive && !isDirectDm
                    ? () => navigation.navigate("GroupInfo", { room, name })
                    : !emberLiteActive && dmAgent
                      ? () => navigation.navigate("AgentInfo", { id: dmAgent.id, name: visible(dmAgent.name), room })
                      : openSettings
                }
                onPressDevice={room > 1 ? () => setMoveDeviceOpen(true) : undefined}
              />
            )
          }
          right={
            overrideHeaderToggle !== null
              ? { kind: "custom", element: overrideHeaderToggle }
              : isNewThread || thread
                ? { kind: "none" }
                : issuesRoom
                  ? { kind: "issuesToggle", mode: issuesView, onPress: () => setIssuesView((v) => (v === "board" ? "chat" : "board")) }
                  : { kind: "threads", tone, onPress: () => openThreads() }
          }
          menu={menu}
          menuOpen={settingsOpen}
          onMenuOpen={setSettingsOpen}
          onMenu={onMenu}
          below={barsBottom - barBottom}
          headerSlotContext={chatSlotContext}
        />
        {activeTeammateContext ? (
          <View pointerEvents="box-none" style={[styles.contextStrip, { top: teammateContextTop }]}>
            <View testID="chat-teammate-context" style={styles.contextPill}>
              {activeTeammateContext.kind === "adjust" ? (
                <>
                  <Text style={[styles.contextMuted, { color: colors.textTertiary }]}>Adjusting</Text>
                  <TeammateAvatar
                    role={castRoleFor({ id: activeTeammateContext.agentId ?? "", name: activeTeammateContext.agentName ?? "" })}
                    name={activeTeammateContext.agentName ?? "Teammate"}
                    size={18}
                  />
                  <Text numberOfLines={1} style={[styles.contextName, { color: colors.text }]}>
                    {activeTeammateContext.agentName ?? "Teammate"}
                  </Text>
                </>
              ) : (
                <Text numberOfLines={1} style={[styles.contextName, { color: colors.text }]}>
                  New teammate
                </Text>
              )}
              <Text numberOfLines={1} style={[styles.contextMuted, { color: colors.textTertiary }]}>
                {`· ${activeTeammateContext.spaceName}`}
              </Text>
              <Pressable
                testID="chat-teammate-context-dismiss"
                onPress={clearTeammateContext}
                accessibilityRole="button"
                accessibilityLabel="Clear teammate context"
                hitSlop={8}
                style={styles.contextClose}
              >
                <Icon name="close" size={12} color={colors.textTertiary} />
              </Pressable>
            </View>
          </View>
        ) : null}
        {unreachable ? (
          <View style={{ position: "absolute", zIndex: 31, left: 0, right: 0, top: connectionPillTop }}>
            <ConnectionPill
              targetOfflineName={targetOfflineName}
              targetWaiting={target?.waiting === true}
              busy={setTarget.isPending}
              onRetry={hasServer ? () => inBackground(state.refetch(), "ChatScreen: refetch") : undefined}
              onServerOnce={() => setTarget.mutate({ serverOnce: true })}
              onChangeTarget={openTarget}
              onHeightChange={setConnectionPillHeight}
            />
          </View>
        ) : null}
        {pinned.length > 0 ? (
          <View style={{ position: "absolute", zIndex: 31, left: 0, right: 0, top: pinnedBarTop }}>
            <PinnedMessagesBar
              pinned={pinned}
              assistantName={noticer}
              onJump={jumpToPinned}
              onOpenList={() => setPinnedSheetOpen(true)}
              onHeightChange={setPinnedBarHeight}
            />
          </View>
        ) : null}
        {/* What scrolls under the message box fades into the page's ground at the foot, as under the top bar. */}
        <FootVeil ground={colors.background} height={footGap + 64} />
        {/* The message box floats over the list's end, in glass, so the conversation scrolls under it. Where nothing is
          see-through (Android, Reduce Transparency) the dock is solid, so no message shows through its gaps. */}
        <KeyboardStickyView
          offset={keyboardOffset}
          style={[
            styles.dock,
            { bottom: bars.bottom + footGap },
            !seeThrough && { backgroundColor: colors.background },
            hideComposer && styles.hidden,
          ]}
          pointerEvents={hideComposer ? "none" : "auto"}
          accessibilityElementsHidden={hideComposer}
          importantForAccessibility={hideComposer ? "no-hide-descendants" : "auto"}
          onLayout={onDockLayout}
        >
          <View style={styles.accessory}>
            {here && data?.on === false && <PausedBanner onResume={() => settings.mutate({ on: true })} resuming={settings.isPending} />}
            {handoff && (
              <HandoffBanner
                line={handoff}
                onOpen={() => navigation.navigate("Browser")}
                onDismiss={() =>
                  browserInput.mutate({ kind: "handback" }, { onError: (error) => Alert.alert("Couldn't dismiss it", error.message) })
                }
                dismissing={browserInput.isPending}
              />
            )}
            {emberLiteActive && chat !== undefined ? <LiteRepliesTray onOpenAccount={() => navigation.navigate("Account")} /> : null}
            {thread && pillSummary?.waitingDecision && (!hasInlineDecision || decisionSheetOpen) ? (
              <ThreadDecisionInline
                room={room}
                taskId={thread.task}
                decision={pillSummary.waitingDecision}
                decideBy={threadIssue?.decideBy ?? threadTaskPage?.decideBy}
                updated={threadIssue?.updated ?? threadTaskPage?.updated ?? ""}
                artifacts={threadIssue?.artifacts ?? threadTaskPage?.artifacts ?? []}
                expanded={decisionSheetOpen}
                onExpandedChange={setDecisionSheetOpen}
                hideCard={hasInlineDecision}
              />
            ) : null}
            {inlineAsk ? (
              <NeedsYouInline
                key={inlineAsk.id}
                approval={inlineAsk}
                agents={data?.agents ?? []}
                onReview={(id) => navigation.navigate("Approval", { id })}
              />
            ) : null}
            {!thread && queued.length > 0 ? (
              <QueuedTray
                items={queued}
                busy={settings.isPending}
                onRunNow={(id) => settings.mutate({ queueRunNow: { room, message: id } })}
                onCancel={(id) => settings.mutate({ queueCancel: { room, message: id } })}
                onEdit={(id, text) => settings.mutateAsync({ queueEdit: { room, message: id, text } }).then(() => undefined)}
              />
            ) : null}
          </View>
          {issuesRoom && !issuesBoardActive && !emberLiteActive && chat !== undefined && quickChips.length > 0 ? (
            <IssueQuickChips chips={quickChips} onPick={(chip) => send(chip, [])} />
          ) : null}
          <Composer
            text={text}
            setText={setText}
            inputRef={composerInputRef}
            placeholder={
              emberLiteActive
                ? "Message Ember Lite…"
                : thread
                  ? threadComposerPlaceholder(threadAgentName, Boolean(inlineAsk || hasInlineDecision || pillSummary?.waitingDecision))
                  : issuesBoardActive
                    ? "Report something"
                    : issuesRoom
                      ? "Report or ask anything"
                      : activeTeammateContext
                        ? activeTeammateContext.kind === "adjust"
                          ? `Tell ${noticer} what to adjust…`
                          : `Tell ${noticer} who you need…`
                        : prompt
            }
            quotes={activeQuotes}
            onRemoveQuote={removeQuote}
            onClearQuotes={clearQuotes}
            draftAttachments={activeAttachments}
            onDraftAttachmentsChange={setDraftAttachments}
            dictation={data?.voice === true}
            working={emberLiteActive ? liteSending : working}
            keepStopVisible={thread !== null}
            busySendMode={busySendMode}
            onStop={stop}
            onSend={send}
            disabled={hideComposer || (emberLiteActive && liteSending)}
            hidden={hideComposer}
            onQuickNote={() => navigation.navigate("QuickNote")}
            mentionables={emberLiteActive ? undefined : mentionables}
            onMentionQueryChange={emberLiteActive || isDirectDm ? undefined : setMentionQuery}
            onMentionOutside={addToRoster}
            onInviteOutside={bounded ? () => setInvitingOutside(true) : undefined}
            onNewBot={emberLiteActive ? undefined : () => setHatchBotOpen(true)}
            onScheduleSend={isNewThread || emberLiteActive ? undefined : handleScheduleSend}
            onSendWithMode={isNewThread || emberLiteActive ? undefined : handleSendWithMode}
            scheduledMessages={scheduledMessages}
            onCancelScheduled={handleCancelScheduled}
            onOpenGallery={IS_IOS_PLATFORM ? handleOpenGallery : undefined}
            pendingPhotoUris={pendingPhotoUris}
            onConsumedPendingPhotoUris={handleConsumePendingPhotoUris}
            slotContext={chatSlotContext}
          />
          {IS_IOS_PLATFORM && galleryOpen ? (
            <Suspense fallback={null}>
              <LazyInAppPhotoGallery visible={galleryOpen} onSelectPhotos={handleSelectGalleryPhotos} onClose={handleCloseGallery} />
            </Suspense>
          ) : null}
        </KeyboardStickyView>
        <RosterSheet
          visible={rosterOpen}
          onClose={() => setRosterOpen(false)}
          room={current ? { ...current, agents: roster, kind: bounded ? "bounded" : (current.kind ?? "ongoing") } : undefined}
          editable={keepsRosters(data)}
          agents={data?.agents}
          assistant={assistant}
          working={workingHere}
          onOpenAgent={(a) => {
            setRosterOpen(false);
            openAgent(a);
          }}
          onInviteOutside={() => {
            setRosterOpen(false);
            setInvitingOutside(true);
          }}
          onDeleteChannel={
            deletable
              ? () => {
                  setRosterOpen(false);
                  requestDeleteChannel();
                }
              : undefined
          }
        />
        <AgentConfigSheet
          visible={configAgent !== null}
          agentId={configAgent?.id ?? "main"}
          agentName={configAgent?.name ?? ownerName}
          room={room}
          onClose={() => setConfigAgent(null)}
          onOpenDetails={(a) => navigation.navigate("AgentDetail", { id: a.id, name: a.name })}
        />
        <AddExternalSheet
          visible={invitingOutside}
          onClose={() => setInvitingOutside(false)}
          rooms={current ? [current] : []}
          initialRoom={room}
        />
        <RuntimeSheet
          visible={runtimeOpen}
          room={isNewThread ? 1 : room}
          roomName={isNewThread ? "New thread" : name}
          targetBadge={isNewThread ? null : target}
          isRunningThread={!isNewThread && Boolean(thread || current?.kind === "bounded")}
          draftSelection={isNewThread ? draftSelection : undefined}
          onDraftSelectionChange={isNewThread ? setDraftSelection : undefined}
          onAddModelsPath={handleAddModelsPath}
          onClose={() => setRuntimeOpen(false)}
          onChangeTarget={() => {
            setRuntimeOpen(false);
            setPickingTarget(true);
          }}
          onOpenPool={(poolId) => navigation.navigate("PoolEditor", { id: poolId })}
          onOpenFailoverHistory={(params) => navigation.navigate("FailoverHistory", params)}
        />
        <HatchBotSheet
          visible={hatchBotOpen}
          onClose={() => setHatchBotOpen(false)}
          spaceId={newThreadSpaceId ?? current?.space ?? undefined}
          roomId={isNewThread ? undefined : room}
          onConnect={() => navigation.navigate("Apps")}
          onOpenChat={(bot) => {
            if (bot.dmRoomId != null && bot.dmRoomId > 0) {
              navigation.navigate("Chat", { room: bot.dmRoomId });
            }
          }}
          onLater={() => setHatchBotOpen(false)}
        />
        <MoveDeviceSheet
          visible={moveDeviceOpen}
          onClose={() => setMoveDeviceOpen(false)}
          threadId={room}
          currentDevice={target?.machine ?? "server"}
          devices={deviceOptions}
          onMoveDevice={handleMoveDevice}
        />
        {isNewThread ? (
          <>
            <Sheet visible={draftProjectPickerOpen} title="Project" onClose={() => setDraftProjectPickerOpen(false)}>
              <View style={{ paddingHorizontal: 18, paddingBottom: 20, gap: 4 }}>
                {draftProjectOptions.map((opt) => {
                  const selected = draftPrefs.projectPath === opt.path;
                  return (
                    <Pressable
                      key={opt.path ?? "__any__"}
                      testID={`new-thread-project-${opt.path ?? "any"}`}
                      onPress={() => {
                        updateDraftPrefs({ projectPath: opt.path });
                        setDraftProjectPickerOpen(false);
                      }}
                      accessibilityRole="button"
                      accessibilityState={{ selected }}
                      style={({ pressed }) => [
                        {
                          minHeight: 48,
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 12,
                          paddingHorizontal: 10,
                          borderRadius: 12,
                          backgroundColor: pressed ? colors.surfaceL3 : selected ? colors.surfaceRaised : "transparent",
                        },
                      ]}
                    >
                      <Icon name="folder-outline" size={18} color={selected ? colors.accent : colors.textSecondary} />
                      <Text
                        numberOfLines={1}
                        style={{ flex: 1, color: selected ? colors.accent : colors.text, fontWeight: selected ? "600" : "500" }}
                      >
                        {opt.label}
                      </Text>
                      {selected ? <Icon name="checkmark" size={18} color={colors.accent} /> : null}
                    </Pressable>
                  );
                })}
              </View>
            </Sheet>
            <Sheet visible={draftDevicePickerOpen} title="Device" onClose={() => setDraftDevicePickerOpen(false)}>
              <View style={{ paddingHorizontal: 18, paddingBottom: 20, gap: 4 }}>
                {deviceOptions.map((opt) => {
                  const selected = (draftPrefs.deviceId ?? "server") === opt.id;
                  const liveness = formatDeviceLiveness(opt.online, opt.lastSeenLabel, opt.isCloud);
                  return (
                    <Pressable
                      key={opt.id}
                      testID={`new-thread-device-${opt.id}`}
                      onPress={() => {
                        updateDraftPrefs({ deviceId: opt.id });
                        setDraftDevicePickerOpen(false);
                      }}
                      accessibilityRole="button"
                      accessibilityState={{ selected }}
                      style={({ pressed }) => [
                        {
                          minHeight: 52,
                          flexDirection: "row",
                          alignItems: "center",
                          gap: 12,
                          paddingHorizontal: 10,
                          borderRadius: 12,
                          backgroundColor: pressed ? colors.surfaceL3 : selected ? colors.surfaceRaised : "transparent",
                        },
                      ]}
                    >
                      <Icon
                        name={opt.isCloud ? "cloud-outline" : "laptop-outline"}
                        size={18}
                        color={selected ? colors.accent : colors.textSecondary}
                      />
                      <View style={{ flex: 1, minWidth: 0 }}>
                        <Text
                          numberOfLines={1}
                          style={{ color: selected ? colors.accent : colors.text, fontWeight: selected ? "600" : "500" }}
                        >
                          {opt.label}
                        </Text>
                        <Text variant="caption" tone="secondary" numberOfLines={1}>
                          {liveness}
                        </Text>
                      </View>
                      {selected ? <Icon name="checkmark" size={18} color={colors.accent} /> : null}
                    </Pressable>
                  );
                })}
              </View>
            </Sheet>
          </>
        ) : null}
        <TargetSheet visible={pickingTarget} room={room} roomName={name} onClose={() => setPickingTarget(false)} />
        <ContextDetailSheet
          visible={contextSheetOpen}
          usage={roomContext}
          onClose={() => setContextSheetOpen(false)}
          onHide={() => {
            applySettings.mutate({ showContextIndicator: false });
            setContextSheetOpen(false);
          }}
        />
        <NodeDetailsSheet
          visible={nodeDetailsOpen}
          room={room}
          roomName={name}
          data={here ? data : undefined}
          onClose={() => setNodeDetailsOpen(false)}
          onOpenRoom={openRoom}
        />
        <BranchSheet message={branchMsg} onClose={() => setBranchMsg(null)} onBranched={pushThreadRoom} />
        <ReportToOpsSheet
          message={reportingState?.message ?? null}
          roomId={room}
          roomName={current?.name ?? name}
          spaceName={spaces.data?.spaces?.find((s) => s.id === current?.space)?.name}
          localEntry={reportingState?.localEntry ?? null}
          previousReportId={reportingState?.previousReportId ?? null}
          noInternet={noInternet}
          serverUnreachable={serverAsleep}
          onFallback={onFallback}
          onClose={() => setReportingState(null)}
          onJumpToRoomMessage={handleJumpToRoomMessage}
          onAlreadyReported={handleAlreadyReported}
        />
        <TrackIssueSheet
          message={trackMsg}
          spaceId={current?.space ?? null}
          roomId={room}
          existingIssues={data?.issues}
          checkDuplicate={handleCheckDuplicate}
          onTrack={handleTrackIssue}
          onClose={() => setTrackMsg(null)}
        />
        <QuoteSelectionSheet
          message={quoteMsg}
          onClose={() => setQuoteMsg(null)}
          onQuote={(msg, excerpt) => {
            const next = quoteExcerptOf(msg, excerpt);
            if (next) {
              draftStore.getState().addDraftQuote(activeServerKey, room, next);
              setQuoteMsg(null);
              requestAnimationFrame(() => composerInputRef.current?.focus());
            }
          }}
        />
        <PinnedMessagesSheet
          visible={pinnedSheetOpen && pinned.length > 0}
          pinned={pinned}
          assistantName={noticer}
          onClose={() => setPinnedSheetOpen(false)}
          onJump={jumpToPinned}
          onUnpin={(id) => unpin.mutate(id)}
        />
        {thread && pillSummary ? (
          <>
            <ThreadInfoSheet
              visible={threadInfoOpen}
              onClose={() => setThreadInfoOpen(false)}
              room={room}
              taskId={thread.task}
              title={name}
              agentName={threadAgentName}
              agentRole={threadAgentRole}
              issue={threadIssue}
              fullTask={threadTaskPage}
              data={here ? data : undefined}
              summary={pillSummary}
              pinnedCount={pinned.length}
              onOpenAssignee={openAssigneeSheet}
              onOpenFile={openThreadOutputFile}
              onOpenRelatedTask={openRelatedTask}
              onOpenLiveScreen={openLiveScreen}
              onOpenNotifications={openRoomNotifications}
              onOpenPins={() => setPinnedSheetOpen(true)}
              onOpenNodeDetails={openNodeDetails}
              onRunOnDevice={runOnDevice}
              onAnswer={pillSummary.waitingDecision ? () => setDecisionSheetOpen(true) : undefined}
            />
            <ThreadAssigneeSheet
              visible={assigneeSheetOpen}
              spaceId={threadDetail?.spaceId ?? current?.space ?? 1}
              assigneeKind={pillSummary.assigneeKind}
              assigneeAgentId={pillSummary.assigneeAgentId}
              agents={data?.agents ?? []}
              onAssign={(req) => assignThread.mutateAsync(req)}
              onRefreshThread={() => threadData.refetch()}
              onClose={() => setAssigneeSheetOpen(false)}
            />
          </>
        ) : null}
        {!thread && isDirectDm && dmAgent ? (
          <Sheet
            visible={spinOutOpen}
            title={`New thread with ${visible(dmAgent.name)}`}
            onClose={() => setSpinOutOpen(false)}
            footer={
              <Button
                label="Start thread"
                loading={openAgentDm.isPending}
                disabled={!spinOutTitle.trim()}
                onPress={() => {
                  const title = spinOutTitle.trim();
                  if (!title) return;
                  openAgentDm
                    .mutateAsync({ id: dmAgent.id, request: { spinOutThread: { title, assignToSelf: true } } })
                    .then((res) => {
                      setSpinOutOpen(false);
                      if (res.threadId != null) pushThreadRoom(res.threadId);
                    })
                    .catch((err: unknown) => {
                      Alert.alert("Couldn't start thread", err instanceof Error ? err.message : "Try again.");
                    });
                }}
              />
            }
          >
            <View style={{ padding: 16 }}>
              <TextField
                testID="dm-spinout-title-input"
                value={spinOutTitle}
                onChangeText={setSpinOutTitle}
                placeholder="e.g. Audit retry headers"
                accessibilityLabel="Thread title"
              />
            </View>
          </Sheet>
        ) : null}
        {selectedMention ? (
          <Sheet
            visible
            title={`@${selectedMention.name}`}
            onClose={() => setSelectedMention(null)}
            left={
              selectedMention.role !== "human" && selectedMention.id
                ? {
                    label: "View info",
                    onPress: () => {
                      const targetId = selectedMention.id!;
                      const targetName = selectedMention.name;
                      setSelectedMention(null);
                      navigation.navigate("AgentInfo", { id: targetId, name: targetName, room });
                    },
                  }
                : undefined
            }
            right={
              selectedMention.dmRoomId != null
                ? {
                    label: "Send DM",
                    strong: true,
                    onPress: () => {
                      const targetRoom = selectedMention.dmRoomId!;
                      setSelectedMention(null);
                      openRoom(targetRoom);
                    },
                  }
                : undefined
            }
          >
            <View style={{ flexDirection: "row", alignItems: "center", gap: 12, paddingVertical: 8 }}>
              <MentionAvatar role={selectedMention.role} name={selectedMention.name} size={36} presence={selectedMention.presence} />
              <View style={{ flex: 1, gap: 2 }}>
                <Text variant="headline">{selectedMention.name}</Text>
                <Text variant="footnote" tone="secondary">
                  {selectedMention.detail ?? (selectedMention.role === "human" ? "Member" : "Teammate")}
                  {selectedMention.presence
                    ? ` · ${selectedMention.presence === "waiting" ? "Waiting for you" : selectedMention.presence === "busy" ? "Busy" : "Online"}`
                    : ""}
                </Text>
              </View>
            </View>
          </Sheet>
        ) : null}
      </Screen>
    </WarmChat.Provider>
  );
}

/** The foot's veil: the page's ground rising from the bottom edge, so the newest messages fade out under the composer. */
function FootVeil({ ground, height }: { ground: string; height: number }) {
  return (
    <View pointerEvents="none" style={[styles.foot, { height }]}>
      <Svg width="100%" height="100%">
        <Defs>
          <LinearGradient id="chat-foot-veil" x1="0" y1="0" x2="0" y2="1">
            <Stop offset="0" stopColor={ground} stopOpacity={0} />
            <Stop offset="0.48" stopColor={ground} stopOpacity={0.78} />
            <Stop offset="0.84" stopColor={ground} stopOpacity={1} />
          </LinearGradient>
        </Defs>
        <Rect width="100%" height="100%" fill="url(#chat-foot-veil)" />
      </Svg>
    </View>
  );
}

const styles = StyleSheet.create({
  foot: { position: "absolute", left: 0, right: 0, bottom: 0 },
  dock: { position: "absolute", zIndex: 32, left: 0, right: 0 },
  hidden: { opacity: 0 },
  accessory: { gap: 8, paddingHorizontal: 16 },
  contextStrip: { position: "absolute", zIndex: 31, left: 16, right: 16, alignItems: "center" },
  contextPill: { flexDirection: "row", alignItems: "center", gap: 6, paddingHorizontal: 12, paddingVertical: 5, maxWidth: "100%" },
  contextMuted: { fontSize: 13, lineHeight: 17, fontWeight: "500" },
  contextName: { fontSize: 13, lineHeight: 17, fontWeight: "600", flexShrink: 1 },
  contextClose: { marginLeft: 2, padding: 2 },
});
