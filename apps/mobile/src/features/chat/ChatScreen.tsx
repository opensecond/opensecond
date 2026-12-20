import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ComponentRef,
  type Dispatch,
  type ReactElement,
  type SetStateAction,
} from "react";
import { Alert, Platform, Pressable, StyleSheet, View, type LayoutChangeEvent, type TextInput } from "react-native";
import { useBottomTabBarHeight } from "react-native-bottom-tabs";
import { KeyboardStickyView } from "react-native-keyboard-controller";
import Animated, {
  Easing,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withRepeat,
  withSequence,
  withTiming,
} from "react-native-reanimated";
import {
  taskKey,
  type AgentRow,
  type ChatFile,
  type ChatMsg,
  type ChatQuote,
  type Live,
  type OpenSecondState,
  type ThreadMeta,
} from "@/api";
import { agentsByRoom, agentWaitingOnYou, visible, waitingWords } from "@/features/approvals/model";
import { handoffLine } from "@/features/browser/browser";
import { useBrowserDevice } from "@/features/browser/browserDevice";
import { RuntimeBar } from "@/features/ember/RuntimeBar";
import { resolveActiveRuntime } from "@/features/ember/runtime";
import { RuntimeSheet } from "@/features/ember/RuntimeSheet";
import { TargetSheet } from "@/features/ember/TargetSheet";
import { isTargetOffline } from "@/features/ember/target";
import { chatTitle, composerPrompt, customEmberName, emberCalled, emberName } from "@/features/ember/name";
import { mainRoom } from "@/config";
import { inBackground } from "@/log";
import { useOpenLink } from "@/navigation/links";
import type { TabScreenProps } from "@/navigation/types";
import { api, chatStore, liteStore, prefsStore, talkStore } from "@/services";
import { offlineReason } from "@/state/connection";
import {
  useActiveAgentIds,
  useLiveTurns,
  useChat,
  useConnection,
  useFallback,
  useLite,
  useLive,
  usePrefs,
  useRoomNotificationsStore,
  useSession,
  useTalk,
} from "@/state/hooks";
import { isRoomWorking, liveLine } from "@/state/live";
import {
  useApplySettings,
  useOpenSecondState,
  useMessagePin,
  usePicker,
  usePools,
  useProviders,
  useRoomLive,
  useSetRoomTarget,
} from "@/state/queries";
import { queryKeys } from "@/state/query";
import { selectRoomNotificationPrefs } from "@/state/roomNotifications";
import { delivered } from "@/state/talk";
import { useTheme } from "@/theme";
import { ErrorState, Icon, Loading, Screen, Text, useBarInsets, useSeeThrough } from "@/ui";
import { isDefaultRoomNotificationPrefs, isRoomMuted } from "@/features/notifications/model";
import { ConnectionPill, useConnectionStatus } from "@/features/connection/ConnectionPill";
import { EmberLiteView, LiteRepliesTray } from "@/features/lite/EmberLiteView";
import { liveWork, type LiveWorkItem } from "@/features/liveWork/liveWork";
import { LiveWorkPill, LiveWorkSheet } from "@/features/liveWork/LiveWorkPill";
import { openTask, resolveThreadRoom } from "@/navigation/openTask";
import { HandoffBanner, PausedBanner } from "./Banners";
import { roomApprovalAsk } from "./agentSurfaces";
import { BranchSheet } from "./BranchSheet";
import { AddExternalSheet, RosterSheet } from "./ChannelSheets";
import { assistantName, isBounded, rosterName } from "./channels";
import { StackedFace } from "./AgentMarks";
import { liveAgentLabel, workingFirst, workingRosterIds } from "./liveAgents";
import { stackedFaces } from "./workingTurns";
import { handleOf, mentionCandidates, type MentionCandidate } from "./mentions";
import { chatHeaderLeftState, countUnreadOtherRooms } from "./chatHeader";
import { ChatTitle } from "./ChatTitle";
import { headerItems } from "@/navigation/headerButtons";
import { Composer } from "./Composer";
import { ContextDetailSheet } from "./ContextDetailSheet";
import { ThreadsContextSheet } from "./ThreadsContextSheet";
import { hasDisplayableContext } from "./contextFormat";
import { computeChatBottomInset } from "./composerSurface";
import { setDraft } from "./composerText";
import { LivePlanDock } from "./LivePlanDock";
import { MessageList } from "./MessageList";
import { NeedsYouInline } from "./NeedsYouInline";
import { NodeDetailsSheet } from "./NodeDetailsSheet";
import { computeChatTopInset } from "./pinnedMessages";
import { PinnedMessagesBar } from "./PinnedMessagesBar";
import { PinnedMessagesSheet } from "./PinnedMessagesSheet";
import { QueuedTray } from "./QueuedTray";
import { QuoteSelectionSheet } from "./QuoteSelectionSheet";
import { appendChatQuote, removeChatQuote } from "./quoteSelection";
import { quoteExcerptOf, quoteOf } from "./rows";
import { liveKeys, roomThreads, type RoomThread } from "./roomThreads";
import { islandStore, islandVisible, useIslandHide } from "./islandStore";
import { IslandRestoreRing, ROOM_ISLAND_CLEARANCE, RoomIsland } from "./RoomIsland";
import { opensecondStatus } from "./status";
import { TaskThreadBar } from "./TaskThreadBar";
import { useSeen } from "./useSeen";

const EMPTY_QUOTES: readonly ChatQuote[] = [];

/** Main or a project's room: its conversation, OpenSecond's step while it works, and the message box. */
export function ChatScreen({ route, navigation }: TabScreenProps<"Chat">) {
  const held = usePrefs((s) => s.room);
  const asked = route.params?.room;
  const room = asked ?? held;
  useEffect(() => {
    if (asked !== undefined && asked !== prefsStore.getState().room) prefsStore.getState().setRoom(asked);
  }, [asked]);

  const state = useOpenSecondState(room);
  useRoomLive(room);
  const offline = useConnection(offlineReason);
  const onFallback = useFallback((s) => s.using === "fallback");
  const hasServer = useSession((s) => s.serverUrl !== null);
  const mobileFirstLite = useLite((s) => s.mobileFirstMode);
  const liteSending = useLite((s) => s.sending);
  const homeName = usePrefs((s) => s.homeDeviceName) ?? "Home";
  const emberLiteActive = mobileFirstLite || !hasServer || (offline !== null && !onFallback);
  const data = state.data;
  // Just switched, the state on hand is the last room's until the next answer.
  const here = data !== undefined && (data.room === null || data.room === undefined || data.room === room);
  const chat = useChat((s) => s.chats[room]);
  const complete = useChat((s) => s.complete[room] ?? false);
  const thread = here ? (data?.thread ?? null) : null;
  const threadIssue = thread ? data?.issues?.find((t) => t.id === thread.task) : undefined;
  const live = useLive((s) => liveLine(s, room, here ? data?.live : null));
  const doingSeq = useLive((s) => s.doingSeq[room] ?? 1);
  const thinkingHeading = useLive((s) => s.thinkingHeading[room] ?? null);
  const handedOffId = useLive((s) => s.handedOffId[room] ?? null);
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
  const pending = useTalk((s) => s.pending[room]);
  const sent = pending !== undefined && chat !== undefined && delivered(pending, chat);
  const latest = useMemo(() => chat?.findLast((m) => !m.mine && !m.event)?.id, [chat]);
  useSeen(room, here && data?.unread === true, latest);

  const current = data?.rooms?.find((r) => r.id === room);
  const agent = useMemo(() => agentsByRoom(data?.agents).get(room), [data?.agents, room]);
  // The request waiting on you that asks in this room, inline above the composer (task threads keep theirs).
  const inlineAsk = useMemo(
    () => (thread ? undefined : roomApprovalAsk(data?.approvals, data?.agents, room, mainRoom)),
    [thread, data?.approvals, data?.agents, room],
  );
  const name = thread
    ? `${threadIssue?.key ?? taskKey(thread.task)} · ${threadIssue?.title ?? current?.name ?? "Task thread"}`
    : chatTitle({ main: room === mainRoom, name: current?.name }, agent ? visible(agent.name) : undefined, customEmberName(data));
  // Who notices the room's events and whom the message box writes to: the room's agent, else the ember by its name.
  const noticer = agent ? visible(agent.name) : emberName(data);
  const prompt = thread
    ? thread.running
      ? "Steer this task…"
      : "Continue this task…"
    : composerPrompt(agent ? visible(agent.name) : undefined, current?.project ? current.name : undefined, emberCalled(data));
  const target = here ? data?.roomTarget : null;
  const picker = usePicker(room);
  const providers = useProviders();
  const pools = usePools();
  const activeRuntime = useMemo(
    () => resolveActiveRuntime(picker.data, providers.data, pools.data, target),
    [picker.data, providers.data, pools.data, target],
  );
  const roomContext = here ? (data?.roomContext ?? live?.context ?? null) : null;
  const showContextIndicator = data?.showContextIndicator ?? true;
  const status = useMemo(
    () => opensecondStatus(data, working, offline !== null, activeRuntime, undefined, { active: emberLiteActive }),
    [data, working, offline, activeRuntime, emberLiteActive],
  );
  // The room's unified runtime strip (target, model, account/usage) & node details.
  const [runtimeOpen, setRuntimeOpen] = useState(false);
  const [pickingTarget, setPickingTarget] = useState(false);
  const [contextSheetOpen, setContextSheetOpen] = useState(false);
  const [threadsContextOpen, setThreadsContextOpen] = useState(false);
  const openThreadsContext = useCallback(() => setThreadsContextOpen(true), []);
  const [nodeDetailsOpen, setNodeDetailsOpen] = useState(false);
  const [branchMsg, setBranchMsg] = useState<ChatMsg | null>(null);
  const [quoteMsg, setQuoteMsg] = useState<ChatMsg | null>(null);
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
  // Your ember's work running anywhere (the header's live pill), and this room's own agent threads (the strip on top).
  const liveItems = useMemo(() => liveWork(data), [data]);
  const [liveOpen, setLiveOpen] = useState(false);
  const openLive = useCallback(() => setLiveOpen(true), []);
  const threads = useMemo(() => (thread || !here ? [] : roomThreads(data, room)), [thread, here, data, room]);
  const runOnDevice = useCallback(
    () => navigation.navigate("RunOnDevice", thread ? { task: thread.task, title: threadIssue?.title } : undefined),
    [navigation, thread, threadIssue?.title],
  );
  const openLiveItem = useCallback(
    (item: LiveWorkItem) => {
      setLiveOpen(false);
      if (item.task != null) {
        openTask(navigation, prefsStore.getState().setRoom, item.task, item.threadRoom ?? resolveThreadRoom(data, item.task));
      } else if (item.session) {
        navigation.navigate("Session", { id: item.session, title: item.title });
      }
    },
    [navigation, data],
  );
  const openRoomThread = useCallback(
    (t: RoomThread) => {
      if (t.task != null && t.id.startsWith("task:")) navigation.navigate("Task", { id: t.task });
      else if (t.session) navigation.navigate("Session", { id: t.session, title: t.title });
    },
    [navigation],
  );
  // The island: live threads only, less the finished ones you cleared; hidden until something new goes live.
  const islandHide = useIslandHide(room);
  const islandThreads = useMemo(
    () => threads.filter((t) => !(t.finished && t.task != null && islandHide.cleared.has(t.task))),
    [threads, islandHide.cleared],
  );
  const islandKeys = useMemo(() => liveKeys(islandThreads), [islandThreads]);
  const islandShown = islandThreads.length > 0 && islandVisible(islandKeys, islandHide.keys);
  useEffect(() => {
    // Back because something new went live: forget the hide, so it doesn't vanish again when that run ends.
    if (islandHide.keys && islandShown) islandStore.show(room);
  }, [islandHide.keys, islandShown, room]);
  const hideIsland = useCallback(
    () =>
      islandStore.hide(
        room,
        islandKeys,
        islandThreads.flatMap((t) => (t.finished && t.task != null ? [t.task] : [])),
      ),
    [room, islandKeys, islandThreads],
  );
  const islandRing = useMemo(
    () =>
      !thread && !islandShown && islandKeys.length > 0 ? (
        <IslandRestoreRing threads={islandThreads} onPress={() => islandStore.show(room)} />
      ) : null,
    [thread, islandShown, islandKeys.length, islandThreads, room],
  );
  // The Scope's Agents (its roster), the header's pill and the `@` typeahead's first names.
  const [rosterOpen, setRosterOpen] = useState(false);
  const [invitingOutside, setInvitingOutside] = useState(false);
  const openRoster = useCallback(() => setRosterOpen(true), []);
  const queryClient = useQueryClient();
  const roster = useMemo(() => current?.agents ?? [], [current?.agents]);
  const assistant = assistantName(data);
  const guests = useMemo(
    () => current?.externalConnections ?? (data?.externalConnections ?? []).filter((c) => c.room === room),
    [current?.externalConnections, data?.externalConnections, room],
  );
  const mentionables = useCallback(
    (query: string) => mentionCandidates(query, roster, guests, data?.agents, assistant),
    [roster, guests, data?.agents, assistant],
  );
  const mentionHandles = useMemo(
    () => roster.map((a) => handleOf(rosterName(a, data?.agents, assistant))).concat(roster.map((a) => a.agent)),
    [roster, data?.agents, assistant],
  );
  // Who is working here now, each Agent apart: the Channel's own turn first, then the others beside it.
  const liveTurnsHere = useLiveTurns(room, here ? data?.live : null);
  const laneTurns = useMemo(() => liveTurnsHere.filter((t) => t !== live), [liveTurnsHere, live]);
  const activeKeys = useActiveAgentIds(room, here ? data?.live : null);
  const ownAgentId = agent?.id ?? null;
  const workingHere = useMemo(() => workingRosterIds(activeKeys, ownAgentId), [activeKeys, ownAgentId]);
  const agentNames = useMemo(
    () => ({ assistant, ownAgent: ownAgentId, agents: data?.agents, roster }),
    [assistant, ownAgentId, data?.agents, roster],
  );
  const ownLiveAgent = useMemo(() => liveAgentLabel(live, agentNames), [live, agentNames]);
  const laneAgent = useCallback((lane: Live) => liveAgentLabel(lane, agentNames), [agentNames]);
  // The pill's faces: up to three of the Channel's Agents, those working now first.
  const rosterFaces = useMemo(
    () => stackedFaces(workingFirst(roster, workingHere)).shown.map((a) => ({ id: a.agent, name: rosterName(a, data?.agents, assistant) })),
    [roster, workingHere, data?.agents, assistant],
  );
  const rosterPill = useMemo(
    () => (emberLiteActive ? null : { count: roster.length, onPress: openRoster, working: workingHere.size, faces: rosterFaces }),
    [emberLiteActive, roster.length, openRoster, workingHere.size, rosterFaces],
  );
  const bounded = thread !== null || (current ? isBounded(current) : false);
  const addToRoster = useCallback(
    (c: MentionCandidate) =>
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
                    { agent: c.id, mode: "active" as const },
                  ],
                })
                .then(() => queryClient.invalidateQueries({ queryKey: queryKeys.allStates }))
                .catch((error: unknown) => Alert.alert("Couldn't add it", error instanceof Error ? error.message : undefined)),
              "ChatScreen: add to roster",
            ),
        },
      ]),
    [bounded, current?.name, room, roster, queryClient],
  );
  useChatHeader(
    navigation,
    name,
    status,
    data,
    agent,
    openNodeDetails,
    linksCount,
    openRoomNotifications,
    roomNotifMuted,
    roomNotifCustomized,
    unreadOtherRooms,
    liveItems,
    openLive,
    runOnDevice,
    thread,
    thread ? () => openRoom(thread.parent) : undefined,
    thread ? () => navigation.navigate("Task", { id: thread.task, details: true }) : undefined,
    islandRing,
    rosterPill,
    openThreadsContext,
  );

  // A draft per room: what's half typed in one room stays there when you switch, and isn't sent to the next.
  const [drafts, setDrafts] = useState<Record<number, string>>({});
  const text = drafts[room] ?? "";
  const setText = useCallback<Dispatch<SetStateAction<string>>>((change) => setDrafts((all) => setDraft(all, room, change)), [room]);
  // A draft handed over (Talk on a task) fills the box once, then leaves the route so the next Talk fills it again.
  const draft = route.params?.draft;
  const [taken, setTaken] = useState<string | undefined>(undefined);
  if (draft !== taken) {
    setTaken(draft);
    if (draft !== undefined) setText(draft);
  }
  useEffect(() => {
    if (draft !== undefined) navigation.setParams({ draft: undefined });
  }, [draft, navigation]);
  // Quotes belong to the room you picked them in: another room starts with none.
  const [quotedByRoom, setQuotedByRoom] = useState<Record<number, ChatQuote[]>>({});
  const activeQuotes = quotedByRoom[room] ?? EMPTY_QUOTES;
  const removeQuote = useCallback(
    (index: number) =>
      setQuotedByRoom((all) => {
        const nextList = removeChatQuote(all[room] ?? [], index);
        if (nextList.length === 0) {
          const next = { ...all };
          delete next[room];
          return next;
        }
        return { ...all, [room]: nextList };
      }),
    [room],
  );
  const clearQuotes = useCallback(
    () =>
      setQuotedByRoom((all) => {
        if (!(room in all)) return all;
        const next = { ...all };
        delete next[room];
        return next;
      }),
    [room],
  );
  const openLink = useOpenLink();
  const device = useBrowserDevice();
  const handoff = handoffLine(data?.browser, device);
  const client = useQueryClient();
  const settings = useMutation({
    mutationFn: (change: Parameters<typeof api.settings.apply>[0]) => api.settings.apply(change),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.state(room) }),
  });
  const applySettings = useApplySettings();
  const stopSession = useMutation({
    mutationFn: (id: string) => api.sessions.stop(id),
    onError: (error) => Alert.alert("Couldn't stop it", error instanceof Error ? error.message : undefined),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.state(room) }),
  });
  const stopThread = useCallback(
    (t: RoomThread) => {
      if (t.task != null && t.id.startsWith("task:")) settings.mutate({ taskStop: t.task });
      else if (t.session) stopSession.mutate(t.session);
    },
    [settings, stopSession],
  );

  const send = useCallback(
    (words: string, files: ChatFile[]) => {
      if (emberLiteActive) {
        inBackground(liteStore.getState().send(words), "ChatScreen: send lite");
        clearQuotes();
        return;
      }
      inBackground(
        talkStore
          .getState()
          .send(room, { text: words, files, reply: activeQuotes[0] ?? null, quotes: activeQuotes, isThread: thread !== null }),
        "ChatScreen: send",
      );
      clearQuotes();
    },
    [emberLiteActive, room, activeQuotes, clearQuotes, thread],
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
  const taskStatus = useCallback((id: number) => data?.issues?.find((t) => t.id === id)?.status, [data?.issues]);
  // The keyboard rises over the tab bar: the message box and the newest messages move up by its height less the bar's.
  const tabBar = useBottomTabBarHeight();
  const bars = useBarInsets();
  const seeThrough = useSeeThrough();
  const { colors } = useTheme();
  const [dock, setDock] = useState(0);
  const [connectionPillHeight, setConnectionPillHeight] = useState(40);
  const [runtimeBarHeight, setRuntimeBarHeight] = useState(36);
  const [threadBarHeight, setThreadBarHeight] = useState(0);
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
    setPinnedBarHeight(36);
    setJumpTarget(null);
  }
  const jumpToPinned = useCallback((id: number) => {
    setJumpTarget((cur) => ({ id, seq: (cur?.seq ?? 0) + 1 }));
  }, []);
  const handleReply = useCallback(
    (m: ChatMsg) => {
      const next = quoteOf(m);
      setQuotedByRoom((all) => ({ ...all, [room]: appendChatQuote(all[room] ?? [], next) }));
      requestAnimationFrame(() => composerInputRef.current?.focus());
    },
    [room],
  );
  const onDockLayout = useCallback((e: LayoutChangeEvent) => {
    const next = Math.ceil(e.nativeEvent.layout.height);
    setDock((prev) => (prev === next ? prev : next));
  }, []);
  const showContextPill = showContextIndicator && hasDisplayableContext(roomContext);
  const hasRuntimeBar = Boolean(picker.data || target || showContextPill);
  const targetOfflineName = here && isTargetOffline(target) && target ? target.label : null;
  const connectionStatus = useConnectionStatus(targetOfflineName, target?.waiting === true);
  const keyboardOffset = useMemo(() => ({ closed: 0, opened: tabBar }), [tabBar]);
  const { bottomInset } = computeChatBottomInset({ barsBottom: bars.bottom, dockHeight: dock });
  const { runtimeBarTop, threadBarTop, pinnedBarTop, topInset } = computeChatTopInset({
    barsTop: bars.top,
    hasConnectionPill: connectionStatus !== null,
    connectionPillHeight,
    hasRuntimeBar,
    runtimeBarHeight,
    hasThreadBar: Boolean(thread) || islandShown,
    // The room's island floats; the list only keeps its compact pill's clearance free, and none once it is hidden.
    threadBarHeight: thread ? threadBarHeight : islandShown ? ROOM_ISLAND_CLEARANCE : 0,
    pinnedCount: pinned.length,
    pinnedBarHeight,
  });

  // Before anything of the room is here, the list shows why (its own empty state), so the list is mounted from the first
  // frame (MessageList). The message box is mounted too, hidden, so its height is known before the first message: the
  // newest one then lands above it instead of moving up once the box is measured.
  const waiting =
    !emberLiteActive && data === undefined && chat === undefined ? (
      state.isError && offline ? (
        <ErrorState message={offline} onRetry={() => inBackground(state.refetch(), "ChatScreen: refetch")} />
      ) : (
        <Loading label="Reaching OpenSecond" />
      )
    ) : undefined;

  return (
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
      ) : (
        <MessageList
          room={room}
          noticer={noticer}
          chat={chat}
          pending={pending}
          delivered={sent}
          working={working}
          doing={live?.doing ?? null}
          doingSeq={doingSeq}
          steps={live?.steps}
          groups={live?.groups}
          subagents={live?.subagents}
          liveText={live?.text ?? ""}
          thinking={live?.thinking ?? null}
          thinkingHeading={live?.thinkingHeading ?? thinkingHeading}
          startedAt={live?.startedAt ?? null}
          turnId={live?.turn ?? null}
          handedOffId={handedOffId}
          agent={ownLiveAgent}
          lanes={laneTurns}
          laneAgent={laneAgent}
          hasEarlier={here && data?.earlier === true && !complete}
          onLoadEarlier={() => chatStore.getState().loadEarlier(room)}
          onReply={handleReply}
          onQuoteText={setQuoteMsg}
          onRetry={() => inBackground(talkStore.getState().retry(room), "ChatScreen: retry")}
          onLink={openLink}
          onExplain={explain}
          onBranch={setBranchMsg}
          onOpenThread={openRoom}
          pinnedIds={pinnedIds}
          onPin={(m) => pin.mutate(m)}
          onUnpin={(m) => unpin.mutate(m.id)}
          jumpTarget={jumpTarget}
          onStarter={setText}
          onQuickReply={(words) => send(words, [])}
          taskStatus={taskStatus}
          keyboardOffset={tabBar}
          insets={{ top: topInset, bottom: bottomInset }}
          waiting={waiting}
          mentionHandles={mentionHandles}
        />
      )}
      {connectionStatus ? (
        <View style={{ position: "absolute", left: 0, right: 0, top: bars.top }}>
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
      {hasRuntimeBar ? (
        <View style={{ position: "absolute", left: 0, right: 0, top: runtimeBarTop }}>
          <RuntimeBar
            picker={picker.data}
            providers={providers.data}
            pools={pools.data}
            target={target}
            contextUsage={roomContext}
            showContextIndicator={showContextIndicator}
            onPress={openRuntime}
            onPressContext={openContextSheet}
            onHeightChange={setRuntimeBarHeight}
          />
        </View>
      ) : null}
      {thread ? (
        <View style={{ position: "absolute", left: 0, right: 0, top: threadBarTop }}>
          <TaskThreadBar
            thread={thread}
            stateIssue={threadIssue}
            onStop={stop}
            onOpenTask={() => navigation.navigate("Task", { id: thread.task, details: true })}
            onOpenFile={(artifact) =>
              navigation.navigate("File", {
                path: artifact.url,
                name: artifact.name,
                kind: artifact.kind === "video" ? "video" : artifact.kind === "image" ? "image" : "file",
              })
            }
            onHeightChange={setThreadBarHeight}
          />
        </View>
      ) : null}
      {pinned.length > 0 ? (
        <View style={{ position: "absolute", left: 0, right: 0, top: pinnedBarTop }}>
          <PinnedMessagesBar
            pinned={pinned}
            assistantName={noticer}
            onJump={jumpToPinned}
            onOpenList={() => setPinnedSheetOpen(true)}
            onHeightChange={setPinnedBarHeight}
          />
        </View>
      ) : null}
      {/* Above the pinned bar, so the island's open card floats over it. */}
      {!thread && islandShown ? (
        <View pointerEvents="box-none" style={{ position: "absolute", left: 0, right: 0, bottom: 0, top: threadBarTop }}>
          <RoomIsland key={room} threads={islandThreads} roomName={name} onOpen={openRoomThread} onHide={hideIsland} onStop={stopThread} />
        </View>
      ) : null}
      {/* The message box floats over the list's end, in glass, so the conversation scrolls under it. Where nothing is
          see-through (Android, Reduce Transparency) the dock is solid, so no message shows through its gaps. */}
      <KeyboardStickyView
        offset={keyboardOffset}
        style={[
          styles.dock,
          { bottom: bars.bottom },
          !seeThrough && { backgroundColor: colors.background },
          waiting !== undefined && styles.hidden,
        ]}
        pointerEvents={waiting === undefined ? "auto" : "none"}
        accessibilityElementsHidden={waiting !== undefined}
        importantForAccessibility={waiting === undefined ? "auto" : "no-hide-descendants"}
        onLayout={onDockLayout}
      >
        <View style={styles.accessory}>
          {here && data?.on === false && <PausedBanner onResume={() => settings.mutate({ on: true })} resuming={settings.isPending} />}
          {handoff && <HandoffBanner line={handoff} onOpen={() => navigation.navigate("Browser")} />}
          {live?.plan && live.plan.length > 0 ? <LivePlanDock items={live.plan} /> : null}
          {emberLiteActive && chat !== undefined ? <LiteRepliesTray onOpenAccount={() => navigation.navigate("Account")} /> : null}
          {inlineAsk ? (
            <NeedsYouInline
              key={inlineAsk.id}
              approval={inlineAsk}
              agents={data?.agents ?? []}
              onReview={(id) => navigation.navigate("Approval", { id })}
            />
          ) : null}
          {queued.length > 0 ? (
            <QueuedTray
              items={queued}
              busy={settings.isPending}
              onRunNow={(id) => settings.mutate({ queueRunNow: { room, message: id } })}
              onCancel={(id) => settings.mutate({ queueCancel: { room, message: id } })}
              onEdit={(id, text) => settings.mutateAsync({ queueEdit: { room, message: id, text } }).then(() => undefined)}
            />
          ) : null}
        </View>
        <Composer
          text={text}
          setText={setText}
          inputRef={composerInputRef}
          placeholder={emberLiteActive ? "Message Ember Lite…" : prompt}
          quotes={activeQuotes}
          onRemoveQuote={removeQuote}
          onClearQuotes={clearQuotes}
          dictation={data?.voice === true}
          working={emberLiteActive ? liteSending : working}
          busySendMode={busySendMode}
          onStop={stop}
          onSend={send}
          disabled={waiting !== undefined || (emberLiteActive && liteSending)}
          hidden={waiting !== undefined}
          onQuickNote={() => navigation.navigate("QuickNote")}
          mentionables={emberLiteActive ? undefined : mentionables}
          onMentionOutside={addToRoster}
          onInviteOutside={bounded ? () => setInvitingOutside(true) : undefined}
        />
      </KeyboardStickyView>
      <RosterSheet
        visible={rosterOpen}
        onClose={() => setRosterOpen(false)}
        room={current ? { ...current, kind: bounded ? "bounded" : (current.kind ?? "ongoing") } : undefined}
        agents={data?.agents}
        assistant={assistant}
        working={workingHere}
        onInviteOutside={() => {
          setRosterOpen(false);
          setInvitingOutside(true);
        }}
      />
      <AddExternalSheet
        visible={invitingOutside}
        onClose={() => setInvitingOutside(false)}
        rooms={current ? [current] : []}
        initialRoom={room}
      />
      <RuntimeSheet
        visible={runtimeOpen}
        room={room}
        roomName={name}
        targetBadge={target}
        onClose={() => setRuntimeOpen(false)}
        onChangeTarget={() => {
          setRuntimeOpen(false);
          setPickingTarget(true);
        }}
        onOpenPool={(poolId) => navigation.navigate("PoolEditor", { id: poolId })}
        onOpenFailoverHistory={(params) => navigation.navigate("FailoverHistory", params)}
      />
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
      <ThreadsContextSheet
        visible={threadsContextOpen}
        onClose={() => setThreadsContextOpen(false)}
        threads={threads}
        plan={live?.plan}
        usage={roomContext}
        agents={roster.map((a) => rosterName(a, data?.agents, assistant))}
        onOpenThread={(t) => {
          setThreadsContextOpen(false);
          openRoomThread(t);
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
      <LiveWorkSheet
        visible={liveOpen && liveItems.length > 0}
        items={liveItems}
        onClose={() => setLiveOpen(false)}
        onOpen={openLiveItem}
        onAllActivity={() => {
          setLiveOpen(false);
          navigation.navigate("Machines");
        }}
      />
      <BranchSheet message={branchMsg} onClose={() => setBranchMsg(null)} onBranched={openRoom} />
      <QuoteSelectionSheet
        message={quoteMsg}
        onClose={() => setQuoteMsg(null)}
        onQuote={(msg, excerpt) => {
          const next = quoteExcerptOf(msg, excerpt);
          if (next) {
            setQuotedByRoom((all) => ({ ...all, [room]: appendChatQuote(all[room] ?? [], next) }));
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
    </Screen>
  );
}

/**
 * The room's name and OpenSecond's status as the title (a tap lists the rooms); the sessions running now on the right. In an
 * agent's room the title says it's an agent and who it works for, and how many of its requests wait on you sit beside the
 * sessions (as every other count), opening that agent's whole list.
 */
function useChatHeader(
  navigation: TabScreenProps<"Chat">["navigation"],
  name: string,
  status: ReturnType<typeof opensecondStatus>,
  data: OpenSecondState | undefined,
  agent: AgentRow | undefined,
  onNodeDetails: () => void,
  linksCount: number,
  onRoomNotifications: () => void,
  roomNotifMuted: boolean,
  roomNotifCustomized: boolean,
  unreadOtherRooms: number,
  liveItems: readonly LiveWorkItem[],
  onOpenLive: () => void,
  onRunOnDevice: () => void,
  thread: ThreadMeta | null,
  onBackToParent?: () => void,
  onOpenThreadTask?: () => void,
  islandRing?: ReactElement | null,
  roster?: { count: number; onPress: () => void; working?: number; faces?: readonly { id: string; name: string }[] } | null,
  onThreadsContext?: () => void,
) {
  const { colors, radius, spacing } = useTheme();
  const waiting = agent ? agentWaitingOnYou(data, agent.id) : 0;
  // Your ember's running work sits in the live pill (gone at rest); a run on a device starts from the room it belongs to.
  useLayoutEffect(() => {
    // A hidden island waits here as a small ring, beside the live pill.
    const livePill = islandRing ? (
      <View style={{ flexDirection: "row", alignItems: "center", gap: 6 }}>
        {islandRing}
        <LiveWorkPill items={liveItems} onPress={onOpenLive} />
      </View>
    ) : (
      <LiveWorkPill items={liveItems} onPress={onOpenLive} />
    );
    const runDevice = (
      <Pressable
        onPress={onRunOnDevice}
        testID="room-run-on-device"
        accessibilityRole="button"
        accessibilityLabel="Run on device"
        hitSlop={ios ? 8 : undefined}
        style={ios ? { marginRight: spacing.lg } : styles.action}
      >
        <Icon name="laptop-outline" size={ios ? undefined : 24} color={colors.text} />
      </Pressable>
    );
    const approvals = agent ? (
      <Pressable
        onPress={() => navigation.navigate("Approvals", { agent: agent.id })}
        accessibilityRole="button"
        accessibilityLabel={`${visible(agent.name)}'s approvals, ${waitingWords(waiting)}`}
        hitSlop={ios ? 8 : undefined}
        style={ios ? { marginRight: spacing.lg } : styles.action}
      >
        <Icon
          name="shield-checkmark-outline"
          size={ios ? undefined : 24}
          color={colors.text}
          weight={waiting > 0 ? "duotone" : "regular"}
        />
        {waiting > 0 && (
          <View style={[ios ? styles.badge : styles.actionBadge, { backgroundColor: colors.needsYou, borderColor: colors.surface }]}>
            <Text variant="caption" weight="600" style={[!ios && styles.badgeText, { color: colors.onFocal }]}>
              {waiting}
            </Text>
          </View>
        )}
      </Pressable>
    ) : null;
    const nodeDetails = (
      <Pressable
        onPress={onNodeDetails}
        accessibilityRole="button"
        accessibilityLabel="Node card and links"
        hitSlop={ios ? 8 : undefined}
        style={ios ? { marginRight: spacing.lg } : styles.action}
      >
        <Icon name="layers-outline" size={ios ? undefined : 24} color={colors.text} weight={linksCount > 0 ? "duotone" : "regular"} />
        {linksCount > 0 && (
          <View style={[ios ? styles.badge : styles.actionBadge, { backgroundColor: colors.accent, borderColor: colors.surface }]}>
            <Text variant="caption" weight="600" style={[!ios && styles.badgeText, { color: colors.onAccent }]}>
              {linksCount}
            </Text>
          </View>
        )}
      </Pressable>
    );
    const threadsContext = onThreadsContext ? (
      <Pressable
        onPress={onThreadsContext}
        testID="room-threads-context"
        accessibilityRole="button"
        accessibilityLabel="Threads and context"
        hitSlop={ios ? 8 : undefined}
        style={ios ? { marginRight: spacing.lg } : styles.action}
      >
        <Icon name="list-outline" size={ios ? undefined : 24} color={colors.text} />
      </Pressable>
    ) : null;
    const roomNotifications = (
      <Pressable
        onPress={onRoomNotifications}
        accessibilityRole="button"
        accessibilityLabel={roomNotifMuted ? "Room notifications, muted" : "Room notifications"}
        hitSlop={ios ? 8 : undefined}
        style={ios ? { marginRight: spacing.lg } : styles.action}
      >
        <Icon
          name={roomNotifMuted ? "notifications-off-outline" : "notifications-outline"}
          size={ios ? undefined : 24}
          color={roomNotifMuted ? colors.textTertiary : roomNotifCustomized ? colors.accent : colors.text}
          weight={!roomNotifMuted && roomNotifCustomized ? "duotone" : "regular"}
        />
      </Pressable>
    );
    // The Agents in this Channel, as a pill with their count: a tap opens the roster sheet.
    const busyAgents = roster?.working ?? 0;
    const agentsLabel = roster ? `Agents in this channel, ${roster.count}${busyAgents > 0 ? `, ${busyAgents} working now` : ""}` : "";
    const agentsPill = roster ? (
      <Pressable
        onPress={roster.onPress}
        testID="room-agents-pill"
        accessibilityRole="button"
        accessibilityLabel={agentsLabel}
        hitSlop={ios ? 8 : undefined}
        style={({ pressed }) => [
          styles.agentsPill,
          {
            borderColor: colors.border,
            backgroundColor: colors.surfaceRaised,
            borderRadius: radius.pill,
            marginRight: ios ? spacing.md : spacing.xs,
            opacity: pressed ? 0.72 : 1,
          },
        ]}
      >
        {roster.faces && roster.faces.length > 0 ? (
          // Their faces overlap in clean cutouts, with no ring of their own: one quiet dot says when any of them works.
          <View testID="room-agents-faces" style={styles.faces}>
            {roster.faces.map((f, i) => (
              <StackedFace key={f.id} id={f.id} name={f.name} size={18} first={i === 0} />
            ))}
          </View>
        ) : (
          <Icon name="people-outline" size={15} color={colors.text} />
        )}
        <Text variant="caption" weight="600" style={styles.tabular}>
          {roster.count}
        </Text>
        {busyAgents > 0 ? <WorkingDot /> : null}
      </Pressable>
    ) : null;
    const leftState = chatHeaderLeftState(thread && onBackToParent ? thread : null, unreadOtherRooms);
    navigation.setOptions({
      // The title is a button with its chevron, centred as on iOS. Android's toolbar starts a custom title at its left,
      // where the title's own centred row (ChatTitle) left a short room name floating part way across the bar.
      headerTitleAlign: "center",
      headerLeft:
        leftState.kind === "threadBack" && onBackToParent
          ? () => (
              <Pressable
                onPress={onBackToParent}
                accessibilityRole="button"
                accessibilityLabel={leftState.accessibilityLabel}
                hitSlop={8}
                style={{ flexDirection: "row", alignItems: "center", gap: 2, paddingLeft: ios ? 4 : 0 }}
              >
                <Icon name="chevron-back" size={18} color={colors.accent} />
                <Text variant="callout" tone="accent" numberOfLines={1} style={{ maxWidth: 110 }}>
                  {leftState.label}
                </Text>
              </Pressable>
            )
          : () => (
              <Pressable
                onPress={() => navigation.navigate("Home")}
                onLongPress={() => navigation.navigate("Rooms")}
                testID="chat-header-rooms-button"
                accessibilityRole="button"
                accessibilityLabel={leftState.accessibilityLabel}
                accessibilityHint="Goes back to your team; a long press opens the channel switcher"
                hitSlop={8}
                style={({ pressed }) => [
                  styles.roomsBtn,
                  {
                    backgroundColor: colors.surfaceRaised,
                    borderColor: colors.border,
                    borderRadius: radius.pill,
                    paddingHorizontal: spacing.sm + 2,
                    paddingVertical: 5,
                    marginLeft: ios ? 4 : 0,
                    opacity: pressed ? 0.72 : 1,
                  },
                ]}
              >
                <Icon name="chevron-back" size={15} color={colors.text} />
                <Text variant="footnote" weight="600" numberOfLines={1}>
                  {leftState.label}
                </Text>
                {leftState.kind === "rooms" && leftState.unreadCount > 0 ? (
                  <View style={[styles.roomsUnreadBadge, { backgroundColor: colors.focal }]}>
                    <Text variant="caption" weight="600" style={[styles.badgeText, { color: colors.onFocal }]}>
                      {leftState.unreadCount > 99 ? "99+" : leftState.unreadCount}
                    </Text>
                  </View>
                ) : null}
              </Pressable>
            ),
      headerTitle: () => (
        <ChatTitle
          name={name}
          status={status}
          agent={agent}
          onPress={thread && onOpenThreadTask ? onOpenThreadTask : () => navigation.navigate("Rooms")}
        />
      ),
      // iOS 26 on: UIKit's own bar button items, centred on the bar and sized like its other controls, with UIKit's badge
      // (headerButtons.ts). Before iOS 26 there is no glass around a custom view and no bar item badge: the view as it was.
      ...(nativeBarItems
        ? {
            unstable_headerRightItems: () =>
              headerItems(
                [
                  ...(roster
                    ? [
                        {
                          id: "room-agents",
                          symbol: "person.2" as const,
                          label: agentsLabel,
                          onPress: roster.onPress,
                          count: roster.count,
                          badge: { color: colors.onAccent, background: colors.accent },
                        },
                      ]
                    : []),
                  ...(agent
                    ? [
                        {
                          id: "approvals",
                          symbol: "checkmark.shield" as const,
                          label: `${visible(agent.name)}'s approvals, ${waitingWords(waiting)}`,
                          onPress: () => navigation.navigate("Approvals", { agent: agent.id }),
                          count: waiting,
                          badge: { color: colors.onFocal, background: colors.needsYou },
                        },
                      ]
                    : []),
                  ...(onThreadsContext
                    ? [{ id: "threads-context", symbol: "sidebar.right" as const, label: "Threads and context", onPress: onThreadsContext }]
                    : []),
                  {
                    id: "room-notifications",
                    symbol: roomNotifMuted ? ("bell.slash" as const) : ("bell" as const),
                    label: roomNotifMuted ? "Room notifications, muted" : "Room notifications",
                    onPress: onRoomNotifications,
                  },
                  {
                    id: "node-details",
                    symbol: "rectangle.stack" as const,
                    label: "Node card and links",
                    onPress: onNodeDetails,
                    count: linksCount,
                    badge: { color: colors.onAccent, background: colors.accent },
                  },
                  {
                    id: "run-on-device",
                    symbol: "laptopcomputer" as const,
                    label: "Run on device",
                    onPress: onRunOnDevice,
                  },
                ],
                colors.text,
                liveItems.length > 0 || islandRing ? livePill : undefined,
              ),
          }
        : {
            headerRight: () => (
              <View style={styles.actions}>
                {livePill}
                {agentsPill}
                {approvals}
                {threadsContext}
                {roomNotifications}
                {nodeDetails}
                {runDevice}
              </View>
            ),
          }),
    });
  }, [
    navigation,
    name,
    status,
    liveItems,
    onOpenLive,
    onRunOnDevice,
    colors,
    radius,
    spacing,
    agent,
    waiting,
    onNodeDetails,
    linksCount,
    onRoomNotifications,
    roomNotifMuted,
    roomNotifCustomized,
    unreadOtherRooms,
    thread,
    onBackToParent,
    onOpenThreadTask,
    islandRing,
    roster,
    onThreadsContext,
  ]);
}

/** One small dot in the text colour, softly breathing while an Agent in the Channel works (steady when motion is reduced). */
function WorkingDot() {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const breath = useSharedValue(1);
  useEffect(() => {
    if (reduced) {
      cancelAnimation(breath);
      breath.value = 1;
      return;
    }
    breath.value = withRepeat(
      withSequence(
        withTiming(0.35, { duration: 1200, easing: Easing.inOut(Easing.sin) }),
        withTiming(1, { duration: 1200, easing: Easing.inOut(Easing.sin) }),
      ),
      -1,
      false,
    );
    return () => cancelAnimation(breath);
  }, [reduced, breath]);
  const style = useAnimatedStyle(() => ({ opacity: breath.value }));
  return (
    <View testID="room-agents-working" style={styles.workingDot}>
      <Animated.View style={[styles.workingCore, { backgroundColor: colors.text }, style]} />
    </View>
  );
}

const ios = Platform.OS === "ios";
/** UIBarButtonItem badges, and the glass a custom header view gets wrapped in, are iOS 26's. */
const nativeBarItems = ios && Number.parseInt(String(Platform.Version), 10) >= 26;

const styles = StyleSheet.create({
  dock: { position: "absolute", left: 0, right: 0 },
  hidden: { opacity: 0 },
  accessory: { gap: 8, paddingHorizontal: 12 },
  actions: { flexDirection: "row", alignItems: "center" },
  agentsPill: {
    flexDirection: "row",
    alignItems: "center",
    gap: 4,
    paddingHorizontal: 8,
    paddingVertical: 4,
    borderWidth: StyleSheet.hairlineWidth,
  },
  tabular: { fontVariant: ["tabular-nums"] },
  workingDot: { width: 8, height: 8, marginLeft: 2, alignItems: "center", justifyContent: "center" },
  workingCore: { width: 6, height: 6, borderRadius: 3 },
  faces: { flexDirection: "row", alignItems: "center", marginVertical: -3 },
  roomsBtn: {
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
    borderWidth: StyleSheet.hairlineWidth,
  },
  roomsUnreadBadge: {
    minWidth: 16,
    height: 16,
    borderRadius: 8,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 4,
  },
  badge: {
    position: "absolute",
    top: -6,
    right: -10,
    minWidth: 18,
    height: 18,
    borderRadius: 9,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 4,
  },
  // Android's toolbar clips an action to its own bounds, so the action is Material's 48dp square with the 24dp icon in
  // its middle, and the badge sits inside it on the icon's top end, ringed in the bar's color so it reads apart from
  // the icon's outline.
  action: { width: 48, height: 48, alignItems: "center", justifyContent: "center" },
  actionBadge: {
    position: "absolute",
    top: 4,
    right: 2,
    minWidth: 20,
    height: 20,
    borderRadius: 10,
    borderWidth: 2,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 3,
  },
  badgeText: { fontSize: 11, lineHeight: 13, includeFontPadding: false, textAlign: "center" },
});
