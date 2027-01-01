import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState, type DragEvent, type ReactNode } from "react";
import type { ChatMsg, IncidentReportBlock, Live, LiveTypingState, PinnedMessage, QueuedMessage } from "@/api/types.ts";
import { formatOpsTime } from "./opsBlocks.ts";
import type { DesktopOpsOutboxEntry } from "./opsOutbox.ts";
import { useToast, Icon, TEAMMATE_CAST } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { OWN_LIVE_KEY, liveAgentKey } from "@/state/liveStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import type { FailedOutgoing } from "@/state/workspaceStore.ts";
import { PluginErrorBoundary } from "@/plugins/PluginErrorBoundary.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import {
  RoomOverrideHeaderToggle,
  safeContributionCall,
  useRoomViewOverride,
  useRoomViewOverrideMode,
} from "@/plugins/contributionSockets.tsx";
import { clearFirstChat, isFirstChat } from "@/features/onboarding/firstChat.ts";
import { agentDmRoomId, isDirectDmRoom, roomAgent } from "@/features/shell/sidebarRooms.ts";
import { TaskSplitPane } from "@/features/workStrip/TaskSplitPane.tsx";
import { useFocusAvailable } from "@/features/workStrip/workStripItems.ts";
import { setFocusOpen, setFocusPeek, useRoomStrip, useWorkStripState } from "@/features/workStrip/workStripStore.ts";
import { AskHome } from "./agent/AskHome.tsx";
import { RoomAsks } from "./agent/RoomAsks.tsx";
import { Composer, classifyAttachmentKind } from "./Composer.tsx";
const LazyBranchTaskDialog = lazy(() => import("./BranchTaskDialog.tsx").then((m) => ({ default: m.BranchTaskDialog })));
import { GreetingStrip } from "./GreetingStrip.tsx";
import { isIssuesChannel, linkedIssueIdOf } from "@/features/issues/issuesChannel.ts";
import { useIssuesRoomView } from "@/features/issues/issuesBoardStore.ts";
import type { TrackDuplicateView } from "@/features/issues/TrackIssueDialog.tsx";
import { useWorkspaceSpaces } from "@/features/shell/spaces.ts";
import { ROOM_ISLAND_CLEARANCE, RoomIsland } from "./RoomIsland.tsx";
import { useRoomIsland } from "./roomIslandStore.ts";
import { MessageList } from "./MessageList.tsx";
import type { AttributedLive } from "./agent/workingGroup.ts";
import { liveAgentOf } from "./agent/liveAgents.ts";
import { QueuedMessagesTray } from "./QueuedMessagesTray.tsx";
import { ReportSplitPane } from "./ReportSplitPane.tsx";
import { TraceDrawer } from "./TraceDrawer.tsx";
import { openRoomSidebarThread, useRoomSidebar, useRoomSidebarHosted } from "./sidebar/roomSidebarStore.ts";

const LazyMultiAgentDock = lazy(() => import("./multiAgent/MultiAgentDock.tsx").then((m) => ({ default: m.MultiAgentDock })));
const LazyRoomRightSidebarSplit = lazy(() => import("./sidebar/RoomRightSidebar.tsx").then((m) => ({ default: m.RoomRightSidebarSplit })));
const LazyReportToOpsDialog = lazy(() => import("./ReportToOpsDialog.tsx").then((m) => ({ default: m.ReportToOpsDialog })));
const LazyTrackIssueDialog = lazy(() => import("@/features/issues/TrackIssueDialog.tsx").then((m) => ({ default: m.TrackIssueDialog })));
const LazyIssueQuickChips = lazy(() => import("@/features/issues/IssueQuickChips.tsx").then((m) => ({ default: m.IssueQuickChips })));
const LazyIssuesBoardView = lazy(() => import("@/features/issues/IssuesBoardView.tsx").then((m) => ({ default: m.IssuesBoardView })));

const EMPTY_MESSAGES: readonly ChatMsg[] = [];
/** The browser preview's Home & Reno, where `?demo=1` shows the multi-teammate chat (W4.3). */
const MULTI_AGENT_DEMO_ROOM = 5;
const EMPTY_PINNED: readonly PinnedMessage[] = [];
const EMPTY_QUEUED: readonly QueuedMessage[] = [];
const EMPTY_FAILED: readonly FailedOutgoing[] = [];
const EMPTY_LANES: Readonly<Record<string, Live>> = {};
const EMPTY_TYPING_STATES: Readonly<Record<string, LiveTypingState>> = {};
export interface ChatRoomViewProps {
  roomId: number;
  isMac: boolean;
  onOpenExternal: (url: string) => void;
}

/** Complete flagship chat workspace view combining pinned bar, virtualized list, LiveTurnV3, queue, composer, and HTML report pane. */
export function ChatRoomView({ roomId, isMac, onOpenExternal }: ChatRoomViewProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();

  const state = useWorkspace((s) => s.state);
  const spaces = useWorkspace((s) => s.spaces);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const onboardingVersion = useWorkspace((s) => s.onboardingVersion);
  const client = useWorkspace((s) => s.getClient());
  const onboardingSeededRef = useRef<number | null>(null);
  const messages = useWorkspace((s) => s.roomMessages[roomId] ?? EMPTY_MESSAGES);
  const pinned = useWorkspace((s) => s.pinnedByRoom[roomId] ?? EMPTY_PINNED);
  const queued = useWorkspace((s) => s.queuedByRoom[roomId] ?? EMPTY_QUEUED);
  const liveTurn = useWorkspace((s) => s.liveTurn);
  const liveLanes = useWorkspace((s) => (s.liveState.following[roomId] ? s.liveState.lanes[roomId] : undefined) ?? EMPTY_LANES);
  const typingStates = useWorkspace(
    (s) => (s.liveState.following[roomId] ? s.liveState.typingStateByRoom[roomId] : undefined) ?? EMPTY_TYPING_STATES,
  );
  const handedOffId = useWorkspace((s) => s.liveState.handedOffId[roomId] ?? null);
  const lastOutcome = useWorkspace((s) => s.liveState.lastOutcomeByRoom[roomId] ?? null);
  const failedSends = useWorkspace((s) => s.failedSends[roomId] ?? EMPTY_FAILED);
  const opsOutboxByMessage = useWorkspace((s) => s.opsOutboxByMessage);
  const hasEarlier = useWorkspace((s) => Boolean(s.roomHasEarlier[roomId]));
  const loadingEarlier = useWorkspace((s) => Boolean(s.loadingEarlier[roomId]));
  const jumpRequest = useWorkspace((s) => s.jumpRequest);
  const multiAgentDemo = useWarmDemo() && roomId === MULTI_AGENT_DEMO_ROOM;
  useEffect(() => {
    if (!multiAgentDemo) return;
    import("./multiAgent/multiAgentDemo.ts").then((m) => m.seedMultiAgentDemo(store, roomId)).catch(() => undefined);
  }, [multiAgentDemo, roomId, store]);

  const [dragOver, setDragOver] = useState(false);
  const [branchingMessage, setBranchingMessage] = useState<ChatMsg | null>(null);
  const [reportingState, setReportingState] = useState<{
    message: ChatMsg;
    localEntry?: DesktopOpsOutboxEntry | null;
    previousReportId?: number | null;
  } | null>(null);
  const [reviewAnnouncement, setReviewAnnouncement] = useState("");
  const announcedReviewsRef = useRef<Set<string>>(new Set());
  useEffect(() => {
    for (const entry of Object.values(opsOutboxByMessage)) {
      if (entry.status === "review" && !announcedReviewsRef.current.has(entry.clientId)) {
        announcedReviewsRef.current.add(entry.clientId);
        setReviewAnnouncement(`Review before sending. ${entry.payload.reviewMessage ?? "Check the details before sending."}`);
      }
    }
  }, [opsOutboxByMessage]);
  const [trackDup, setTrackDup] = useState<{
    message: ChatMsg;
    duplicate: TrackDuplicateView;
    anchorRect: { top: number; left: number; right: number; bottom: number } | null;
  } | null>(null);
  const [trackBusy, setTrackBusy] = useState(false);
  const [focusCreateRequested, setFocusCreateRequested] = useState(false);
  const { sharedSpaces, activeSpaceId } = useWorkspaceSpaces();
  // The Focus rail's state lives with the room's work strip: the header's Focus chip toggles it, and a docked task
  // tucks it away (a click on the chip then peeks it over the chat).
  const hasRightRailPlugin = useFocusAvailable();
  const focusOpen = useWorkStripState((s) => s.focusOpen);
  const focusPeek = useWorkStripState((s) => s.focusPeek);
  const stripOpen = useWorkStripState((s) => s.openRoom === roomId);
  const sidebarHosted = useRoomSidebarHosted();
  const roomSidebarOpen = useRoomSidebar((s) => s.open);
  const { split } = useRoomStrip(roomId);
  const focusShown = (split != null ? focusPeek : focusOpen) && !roomSidebarOpen;

  const closeFocus = useCallback(() => {
    if (split != null) setFocusPeek(false);
    else setFocusOpen(false);
    setFocusCreateRequested(false);
  }, [split]);

  useEffect(() => {
    if (!focusShown) setFocusCreateRequested(false);
  }, [focusShown]);

  useEffect(() => {
    const handler = (evt: Event) => {
      const custom = evt as CustomEvent<{ roomId?: number; openCreate?: boolean }>;
      if (!custom.detail?.roomId || custom.detail.roomId === roomId) {
        if (split != null) setFocusPeek(true);
        else setFocusOpen(true);
        if (custom.detail?.openCreate) {
          setFocusCreateRequested(true);
        }
      }
    };
    window.addEventListener("opensecond:focus-rail-open", handler);
    return () => window.removeEventListener("opensecond:focus-rail-open", handler);
  }, [roomId, split]);

  const room = state?.rooms?.find((r) => r.id === roomId) ?? state?.rooms?.[0];
  const issuesRoom = isIssuesChannel(room);
  const issuesView = useIssuesRoomView(roomId);
  const roomOverrideEntry = useRoomViewOverride(roomId, room);
  const roomOverrideDefaultMode = roomOverrideEntry?.value.defaultMode ?? roomOverrideEntry?.value.modes?.[0]?.id ?? "default";
  const [roomOverrideMode, setRoomOverrideMode] = useRoomViewOverrideMode(
    roomId,
    roomOverrideEntry?.value.id ?? null,
    roomOverrideDefaultMode,
  );
  const roomOverrideBody = useMemo(() => {
    if (!roomOverrideEntry) return null;
    const rendered = safeContributionCall(() => roomOverrideEntry.value.renderBody({ roomId, room }, roomOverrideMode));
    return rendered === false ? null : rendered;
  }, [room, roomId, roomOverrideEntry, roomOverrideMode]);
  const standaloneOverrideToggle =
    !sidebarHosted &&
    roomOverrideEntry &&
    (roomOverrideEntry.value.renderHeaderToggle || (roomOverrideEntry.value.modes?.length ?? 0) > 1) ? (
      <div
        data-testid={`room-override-standalone-header-${roomOverrideEntry.value.id}`}
        className="flex shrink-0 items-center justify-end border-b border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-4 py-2"
      >
        <RoomOverrideHeaderToggle
          entry={roomOverrideEntry}
          context={{ roomId, room }}
          mode={roomOverrideMode}
          onChangeMode={setRoomOverrideMode}
          compact
        />
      </div>
    ) : null;
  const enteringUnread = useWorkspace((s) =>
    s.enteringRoomUnread?.roomId === roomId ? s.enteringRoomUnread.count : (s.state?.rooms?.find((r) => r.id === roomId)?.unread ?? 0),
  );
  const agent = roomAgent(roomId, state?.rooms ?? [], state?.agents);
  const isDirectDm = isDirectDmRoom(room, state?.agents);
  const roomName =
    (agent && agentDmRoomId(agent) === roomId ? agent.name : room?.name) ?? (roomId === 1 ? "OpenSecond" : `Room #${roomId}`);
  const authorLabel = agent?.name ?? state?.emberName?.name ?? "OpenSecond";
  const authorRole = castRoleFor(agent ?? { id: "main" });
  // The Lead says so after its name; a teammate named for its role ("Coder") doesn't repeat it.
  const authorTitle = agent ? (TEAMMATE_CAST[authorRole].label === agent.name ? null : TEAMMATE_CAST[authorRole].label) : "Lead";
  const isWorking = Boolean(liveTurn || (state?.room === roomId && state.busy));
  // Each Agent's live turn with whose it is: the room's own first, then the others working beside it.
  const liveTurns = useMemo<AttributedLive[]>(() => {
    const lanes = Object.values(liveLanes).sort((a, b) => (a.turn ?? 0) - (b.turn ?? 0));
    return [...(liveTurn ? [liveTurn] : []), ...lanes].map((live) => ({
      live,
      agent: liveAgentOf(live, state, roomId),
      typingState: typingStates[liveAgentKey(live)] ?? (live === liveTurn ? typingStates[OWN_LIVE_KEY] : undefined) ?? null,
    }));
  }, [liveTurn, liveLanes, state, roomId, typingStates]);
  const pinnedIds = new Set(pinned.map((p) => p.id));
  const isEmptyRoom = messages.length === 0 && liveTurns.length === 0 && failedSends.length === 0;
  // With the room's strip open above the card, live work lives there: nothing floats over the chat.
  const hasIsland = useRoomIsland(roomId).visible && !stripOpen;
  const composerInputRef = useRef<HTMLTextAreaElement | null>(null);

  // The First Chat welcome ends once the main room has a message.
  useEffect(() => {
    if (!isEmptyRoom && roomId === 1) clearFirstChat();
  }, [isEmptyRoom, roomId]);

  // Live onboarding: fetch checklist state and idempotently seed `# Main` when empty.
  useEffect(() => {
    if (connectionMode !== "live" || !client || typeof client.getOnboarding !== "function" || roomId !== 1) return undefined;
    let active = true;
    client
      .getOnboarding()
      .then((res) => {
        if (!active || !res || !Array.isArray(res.steps)) return;
        store.getState().setOnboardingState(res);
        if (
          isEmptyRoom &&
          onboardingSeededRef.current !== roomId &&
          !res.dismissed &&
          !res.firstChatSeededAt &&
          (isFirstChat() || res.stage === "new")
        ) {
          onboardingSeededRef.current = roomId;
          client
            .seedOnboarding()
            .then((seedRes) => {
              if (!active || !seedRes) return;
              if (seedRes.seeded && seedRes.message) {
                store.getState().appendRoomMessages(roomId, [seedRes.message]);
              }
              if (seedRes.state && Array.isArray(seedRes.state.steps)) {
                store.getState().setOnboardingState(seedRes.state);
              }
            })
            .catch(() => undefined);
        }
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, [client, connectionMode, isEmptyRoom, onboardingVersion, roomId, store]);

  // Suggestions, templates and card escapes only ever prefill the composer; sending stays with the user.
  const prefillComposer = useCallback(
    (text: string) => {
      store.getState().setDraft(roomId, text);
      requestAnimationFrame(() => {
        const el = composerInputRef.current;
        if (!el) return;
        el.focus();
        el.setSelectionRange(text.length, text.length);
      });
    },
    [store, roomId],
  );

  const composer = (
    <Composer
      roomId={roomId}
      roomName={roomName}
      isMac={isMac}
      isWorking={isWorking}
      voiceSupported={state?.voice !== false}
      variant={isEmptyRoom ? "stacked" : "compact"}
      placeholder={issuesRoom ? "Report or ask anything" : undefined}
      inputRef={composerInputRef}
    />
  );

  const anchorRectForMessage = (messageId: number) => {
    const el = document.querySelector<HTMLElement>(`[data-testid="chat-message-${messageId}"]`);
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return { top: r.top, left: r.left, right: r.right, bottom: r.bottom };
  };

  const trackNewLocal = (msg: ChatMsg) => {
    const nextId = Math.max(1000, ...(state?.issues ?? []).map((i) => i.id)) + 1;
    const key = `T-${nextId}`;
    store.setState((cur) => {
      if (!cur.state) return cur;
      const issue = {
        id: nextId,
        key,
        title: msg.text.trim().slice(0, 90),
        body: msg.text.trim(),
        status: "working" as const,
        owner: "assistant" as const,
        channelId: roomId,
        spaceId: activeSpaceId,
        priority: 0,
        today: false,
        updated: new Date().toISOString(),
      };
      return {
        state: {
          ...cur.state,
          issues: [issue, ...(cur.state.issues ?? [])],
        },
      };
    });
    pushToast({ title: `Logged as ${key}`, tone: "success" });
  };

  const handleTrackAsIssue = (msg: ChatMsg) => {
    const existingId = linkedIssueIdOf(msg);
    if (existingId != null) {
      openRoomSidebarThread(roomId, `task:${existingId}`);
      return;
    }
    const anchorRect = anchorRectForMessage(msg.id);
    if (!client?.trackIssue || connectionMode === "preview") {
      import("@/features/issues/localDuplicates.ts")
        .then(({ findLocalDuplicates }) => {
          const localDup = findLocalDuplicates(msg.text, state?.issues, activeSpaceId, sharedSpaces.length > 0)[0];
          if (localDup) {
            setTrackDup({
              message: msg,
              duplicate: {
                id: localDup.id,
                key: localDup.key,
                title: localDup.title,
                status: localDup.status,
                agentName: localDup.agentName,
              },
              anchorRect,
            });
          } else {
            trackNewLocal(msg);
          }
        })
        .catch(() => {
          trackNewLocal(msg);
        });
      return;
    }
    client
      .trackIssue({ messageId: msg.id, text: msg.text, spaceId: activeSpaceId, channelId: roomId, forceNew: false })
      .then((res) => {
        if (res.duplicateFound && res.duplicate) {
          setTrackDup({
            message: msg,
            duplicate: {
              id: res.duplicate.id,
              key: res.duplicate.key,
              title: res.duplicate.title,
              status: res.duplicate.status,
              agentName: res.duplicate.agentName ?? null,
              isRunning: res.duplicate.isRunning ?? null,
            },
            anchorRect,
          });
          return;
        }
        store
          .getState()
          .refreshRoomState(roomId)
          .catch(() => undefined);
        pushToast({ title: res.key ? `Logged as ${res.key}` : "Logged in # issues", tone: "success" });
      })
      .catch(() => {
        import("@/features/issues/localDuplicates.ts")
          .then(({ findLocalDuplicates }) => {
            const localDup = findLocalDuplicates(msg.text, state?.issues, activeSpaceId, sharedSpaces.length > 0)[0];
            if (localDup) {
              setTrackDup({
                message: msg,
                duplicate: {
                  id: localDup.id,
                  key: localDup.key,
                  title: localDup.title,
                  status: localDup.status,
                  agentName: localDup.agentName,
                },
                anchorRect,
              });
              return;
            }
            pushToast({ title: "Could not track issue", tone: "danger" });
          })
          .catch(() => {
            pushToast({ title: "Could not track issue", tone: "danger" });
          });
      });
  };

  const resolveTrackDuplicate = async (mode: "merge" | "new") => {
    if (!trackDup || trackBusy) return;
    setTrackBusy(true);
    try {
      if (!client?.trackIssue || connectionMode === "preview") {
        if (mode === "merge") {
          pushToast({ title: `Added yours to ${trackDup.duplicate.key}`, tone: "success" });
        } else {
          trackNewLocal(trackDup.message);
        }
        setTrackDup(null);
        return;
      }
      const res = await client.trackIssue({
        messageId: trackDup.message.id,
        text: trackDup.message.text,
        spaceId: activeSpaceId,
        channelId: roomId,
        ...(mode === "merge" ? { mergeIntoTaskId: trackDup.duplicate.id } : { forceNew: true }),
      });
      setTrackDup(null);
      await store.getState().refreshRoomState(roomId);
      pushToast({
        title:
          mode === "merge"
            ? `Added yours to ${res.key ?? trackDup.duplicate.key}`
            : res.key
              ? `Logged as ${res.key}`
              : "Logged in # issues",
        tone: "success",
      });
    } catch (err) {
      pushToast({ title: "Could not update issue", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setTrackBusy(false);
    }
  };

  const handleDragOver = (e: DragEvent<HTMLDivElement>) => {
    if (e.dataTransfer?.types?.includes("Files")) {
      e.preventDefault();
      if (!dragOver) setDragOver(true);
    }
  };

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    setDragOver(false);
    const files = e.dataTransfer?.files;
    if (!files || files.length === 0) return;
    for (const file of Array.from(files)) {
      store
        .getState()
        .uploadAndAttach(roomId, file, file.name, classifyAttachmentKind(file.name, file.type), file.type || undefined)
        .catch(() => undefined);
    }
  };

  // Chat ◫ Task: the docked task sits beside the chat (and its Focus peek), on the room's own hairline.
  const dockTask = (chat: ReactNode) =>
    split != null ? (
      <TaskSplitPane roomId={roomId} taskId={split} isMac={isMac} onOpenExternal={onOpenExternal}>
        {chat}
      </TaskSplitPane>
    ) : (
      chat
    );

  const body = (
    <ReportSplitPane onOpenExternal={onOpenExternal}>
      {standaloneOverrideToggle}
      {roomOverrideEntry && roomOverrideBody !== null ? (
        <div
          data-testid={`room-override-body-${roomOverrideEntry.value.id}`}
          className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]"
        >
          <PluginErrorBoundary
            pluginId={roomOverrideEntry.pluginId}
            pluginName={roomOverrideEntry.pluginId}
            slotId={`room-override:${roomOverrideEntry.value.id}`}
          >
            {roomOverrideBody}
          </PluginErrorBoundary>
        </div>
      ) : issuesRoom && issuesView === "board" ? (
        <Suspense
          fallback={
            <div className="flex flex-1 items-center justify-center bg-[var(--eh-bg)] text-body text-[var(--eh-text-faint)]">
              Loading board…
            </div>
          }
        >
          <LazyIssuesBoardView roomId={roomId} />
        </Suspense>
      ) : (
        dockTask(
          <div className="relative flex min-h-0 flex-1 overflow-hidden">
            <div
              onDragOver={handleDragOver}
              onDragLeave={() => setDragOver(false)}
              onDrop={handleDrop}
              className="relative flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]"
            >
              {dragOver && (
                <div className="pointer-events-none absolute inset-3 z-40 flex flex-col items-center justify-center gap-2 rounded-[16px] border-2 border-dashed border-[var(--eh-text)] bg-[var(--eh-surface-popover)]/95 text-[var(--eh-text)]">
                  <Icon name="upload" className="h-6 w-6 text-[var(--eh-text)]" />
                  <span className="text-body font-semibold">Drop files to attach to {roomName}</span>
                </div>
              )}

              {!stripOpen && <RoomIsland roomId={roomId} roomName={roomName} />}

              <GreetingStrip roomId={roomId} />

              {isEmptyRoom ? (
                <AskHome
                  roomId={roomId}
                  roomName={roomName}
                  onPrefill={prefillComposer}
                  onFocusComposer={() => composerInputRef.current?.focus()}
                  composer={
                    <>
                      <RoomAsks roomId={roomId} onPrefill={prefillComposer} />
                      {issuesRoom && (
                        <Suspense fallback={null}>
                          <LazyIssueQuickChips
                            agents={state?.agents}
                            onSelect={(prompt) => {
                              store
                                .getState()
                                .sendPrompt(roomId, prompt)
                                .catch((err) => {
                                  pushToast({
                                    title: "Could not send",
                                    description: err instanceof Error ? err.message : "Error",
                                    tone: "danger",
                                  });
                                });
                            }}
                          />
                        </Suspense>
                      )}

                      {composer}
                    </>
                  }
                />
              ) : (
                <>
                  <MessageList
                    roomId={roomId}
                    roomName={roomName}
                    unreadCount={enteringUnread}
                    authorLabel={authorLabel}
                    authorRole={authorRole}
                    authorTitle={authorTitle}
                    isDirectDm={isDirectDm}
                    messages={messages}
                    pinnedIds={pinnedIds}
                    liveTurn={liveTurn}
                    liveTurns={liveTurns}
                    handedOffId={handedOffId}
                    failedSends={failedSends}
                    hasEarlier={hasEarlier}
                    loadingEarlier={loadingEarlier}
                    jumpRequest={jumpRequest}
                    onClearJumpRequest={() => store.getState().clearJumpRequest()}
                    onLoadEarlier={() => store.getState().loadEarlier(roomId)}
                    onReply={(target) => store.getState().addReplyTarget(roomId, target)}
                    onJumpToMessage={(messageId) => {
                      store
                        .getState()
                        .jumpToMessage(roomId, messageId)
                        .catch(() => undefined);
                    }}
                    onPinToggle={async (messageId, currentlyPinned) => {
                      if (currentlyPinned) {
                        await store.getState().unpinMessage(roomId, messageId);
                      } else {
                        await store.getState().pinMessage(roomId, messageId);
                      }
                    }}
                    onRetryFailed={(localId) => {
                      store
                        .getState()
                        .retryFailedSend(roomId, localId)
                        .catch((err) => {
                          pushToast({ title: "Retry failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
                        });
                    }}
                    onDismissFailed={(localId) => store.getState().dismissFailedSend(roomId, localId)}
                    onOpenReport={(title, url) => {
                      store
                        .getState()
                        .openReport(title, url)
                        .catch(() => undefined);
                    }}
                    onOpenTrace={(messageId) => {
                      store
                        .getState()
                        .openTrace(messageId)
                        .catch(() => undefined);
                    }}
                    onBranchAsTask={(msg) => setBranchingMessage(msg)}
                    canReport={Boolean(room?.canReport)}
                    opsOutboxByMessage={opsOutboxByMessage}
                    serverUnreachable={connectionMode === "offline"}
                    onReportToOps={(msg, opts) =>
                      setReportingState({
                        message: msg,
                        localEntry: opts?.localEntry ?? null,
                        previousReportId: opts?.previousReportId ?? null,
                      })
                    }
                    onRetryOpsReport={(msgId) => store.getState().retryOpsReport(msgId)}
                    onReportAgainFromCard={(block: IncidentReportBlock) =>
                      setReportingState({
                        message: {
                          id: block.source.messageId,
                          mine: block.source.authorKind === "owner",
                          text: block.source.excerpt,
                          time: formatOpsTime(block.source.messageAt),
                          at: block.source.messageAt,
                        },
                        previousReportId: block.reportId,
                      })
                    }
                    onTrackAsIssue={handleTrackAsIssue}
                    onPullBackText={prefillComposer}
                    onExplainSimply={(prompt) => {
                      store
                        .getState()
                        .sendPrompt(roomId, prompt)
                        .catch((err) => {
                          pushToast({
                            title: "Could not send explanation request",
                            description: err instanceof Error ? err.message : "Error",
                            tone: "danger",
                          });
                        });
                    }}
                    onQuickReply={(messageId, text) => {
                      store.getState().dropQuickReplies(roomId, messageId);
                      store
                        .getState()
                        .sendPrompt(roomId, text)
                        .catch((err) => {
                          pushToast({ title: "Could not send", description: err instanceof Error ? err.message : "Error", tone: "danger" });
                        });
                    }}
                    onNavigate={(target) => store.getState().navigate(target)}
                    onOpenExternal={onOpenExternal}
                    onOpenThread={(t) => openRoomSidebarThread(roomId, t.task > 0 ? `task:${t.task}` : `room:${t.room}`)}
                    onConnectHut={() => store.getState().navigate({ kind: "connect" })}
                    connectionMode={connectionMode}
                    isMac={isMac}
                    topClearance={hasIsland ? ROOM_ISLAND_CLEARANCE : undefined}
                    lastOutcome={lastOutcome}
                    onDismissOutcome={() => store.getState().liveState.clearOutcome(roomId)}
                    onRetryOutcome={() => {
                      const lastUser = [...messages].reverse().find((m) => m.mine && !m.event && m.text.trim());
                      store.getState().liveState.clearOutcome(roomId);
                      if (lastUser) {
                        store
                          .getState()
                          .sendPrompt(roomId, lastUser.text)
                          .catch((err) => {
                            pushToast({ title: "Retry failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
                          });
                      }
                    }}
                  />

                  <QueuedMessagesTray
                    queued={queued}
                    onRunNow={(id) => store.getState().runQueuedNow(roomId, id)}
                    onCancel={(id) => store.getState().cancelQueued(roomId, id)}
                    onEdit={(id, text) => store.getState().editQueued(roomId, id, text)}
                  />

                  <RoomAsks roomId={roomId} onPrefill={prefillComposer} />

                  {multiAgentDemo && (
                    <Suspense fallback={null}>
                      <LazyMultiAgentDock roomName={roomName} />
                    </Suspense>
                  )}

                  {issuesRoom && (
                    <Suspense fallback={null}>
                      <LazyIssueQuickChips
                        agents={state?.agents}
                        onSelect={(prompt) => {
                          store
                            .getState()
                            .sendPrompt(roomId, prompt)
                            .catch((err) => {
                              pushToast({
                                title: "Could not send",
                                description: err instanceof Error ? err.message : "Error",
                                tone: "danger",
                              });
                            });
                        }}
                      />
                    </Suspense>
                  )}

                  {composer}
                </>
              )}

              <TraceDrawer />

              {branchingMessage && (
                <Suspense fallback={null}>
                  <LazyBranchTaskDialog message={branchingMessage} onClose={() => setBranchingMessage(null)} />
                </Suspense>
              )}
              <div aria-live="polite" className="sr-only">
                {reviewAnnouncement}
              </div>
              {reportingState && (
                <Suspense fallback={null}>
                  <LazyReportToOpsDialog
                    message={reportingState.message}
                    roomId={roomId}
                    roomName={roomName}
                    spaceName={spaces.find((s) => s.id === room?.space)?.name}
                    localEntry={reportingState.localEntry ?? null}
                    previousReportId={reportingState.previousReportId ?? null}
                    onClose={() => setReportingState(null)}
                  />
                </Suspense>
              )}
              {trackDup && (
                <Suspense fallback={null}>
                  <LazyTrackIssueDialog
                    message={trackDup.message}
                    duplicate={trackDup.duplicate}
                    anchorRect={trackDup.anchorRect}
                    busy={trackBusy}
                    onSameThing={() => {
                      resolveTrackDuplicate("merge").catch(() => undefined);
                    }}
                    onIsNew={() => {
                      resolveTrackDuplicate("new").catch(() => undefined);
                    }}
                    onClose={() => setTrackDup(null)}
                  />
                </Suspense>
              )}
            </div>
            {hasRightRailPlugin && focusShown && (
              <PluginSlot
                slot="chat.rightRail"
                context={{
                  roomId,
                  forceExpanded: true,
                  openCreate: focusCreateRequested,
                  onClose: closeFocus,
                }}
                // Docked task beside the chat: Focus peeks over the chat's right edge instead of squeezing it.
                className={
                  split != null
                    ? "absolute top-0 right-0 bottom-0 z-30 flex min-h-0 overflow-hidden shadow-[var(--eh-shadow-lg)]"
                    : "flex h-full min-h-0 shrink-0 overflow-hidden"
                }
              />
            )}
          </div>,
        )
      )}
    </ReportSplitPane>
  );

  if (!sidebarHosted && roomSidebarOpen) {
    return (
      <Suspense fallback={body}>
        <LazyRoomRightSidebarSplit roomId={roomId} isMac={isMac} onOpenExternal={onOpenExternal}>
          {body}
        </LazyRoomRightSidebarSplit>
      </Suspense>
    );
  }

  return body;
}
