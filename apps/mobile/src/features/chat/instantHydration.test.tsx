import { QueryClient } from "@tanstack/react-query";
import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createApi, OpenSecondHttp, type ChatMsg, type OpenSecondState, type RoomRow } from "@/api";
import { createMirrorDb, type MirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createChatStore } from "@/state/chat";
import { createConnectionStore } from "@/state/connection";
import { createLiveStore } from "@/state/live";
import { queryKeys } from "@/state/query";
import { createRoomSyncStore } from "@/state/roomSync";
import { createSyncEngine, type MirrorStoreState, type SyncEngine } from "@/sync";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = Record<string, unknown>;

const harness = vi.hoisted(() => ({
  captured: new Map<string, Props>(),
  chatStore: null as unknown as ReturnType<typeof createChatStore>,
  syncEngine: null as unknown as SyncEngine,
  queryClient: null as unknown as QueryClient,
  liveStore: null as unknown as ReturnType<typeof createLiveStore>,
  connectionStore: null as unknown as ReturnType<typeof createConnectionStore>,
  roomSyncStore: null as unknown as ReturnType<typeof createRoomSyncStore>,
  pendingStateData: undefined as OpenSecondState | undefined,
  stateIsError: false,
  fallbackUsing: "primary" as "primary" | "fallback",
  activeRoom: 1,
}));

function capture(name: string) {
  return function Captured(props: Props) {
    harness.captured.set(name, props);
    return <i data-piece={name} />;
  };
}

vi.mock("expo-clipboard", () => ({ setStringAsync: vi.fn(async () => undefined) }));
vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(async () => undefined),
  ImpactFeedbackStyle: { Light: "Light" },
}));
vi.mock("react-native", () => ({
  AccessibilityInfo: { announceForAccessibility: vi.fn() },
  Alert: { alert: vi.fn() },
  Linking: { openURL: vi.fn(async () => undefined) },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
}));
vi.mock("react-native-keyboard-controller", () => ({
  KeyboardStickyView: ({ children }: { children?: ReactNode }) => <footer>{children}</footer>,
}));
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 59, bottom: 34, left: 0, right: 0 }) }));
vi.mock("react-native-svg", () => {
  const none = () => null;
  return { default: none, Defs: none, LinearGradient: none, Rect: none, Stop: none };
});
vi.mock("@react-navigation/native", () => ({ useIsFocused: () => true }));
vi.mock("@tanstack/react-query", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@tanstack/react-query")>();
  return {
    ...actual,
    useMutation: () => ({ mutate: vi.fn(), isPending: false }),
    useQuery: () => ({ data: undefined }),
    useQueryClient: () => harness.queryClient,
  };
});
vi.mock("@/config", () => ({ mainRoom: 1 }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/navigation/links", () => ({ useOpenLink: () => vi.fn() }));
vi.mock("@/theme", () => ({
  useTheme: () => ({
    colors: {
      background: "#0C0C0C",
      surface: "#161616",
      surfaceL2: "#181818",
      surfaceL3: "#242424",
      borderLight: "#202020",
      bubbleMine: "#282828",
      onBubbleMine: "#FFFFFF",
      bubbleTheirs: "#181818",
      bubbleTheirsEdge: "#2A2A2A",
      text: "#FFFFFF",
      textSecondary: "#BBBBBB",
      textTertiary: "#888888",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999, bubble: 22, composer: 28 },
    warm: { circle: 44, capsule: 44, userBubble: "#332E27" },
  }),
}));
vi.mock("@/ui", () => ({
  Button: capture("Button"),
  ErrorState: capture("ErrorState"),
  Loading: capture("Loading"),
  Screen: ({ children }: { children?: ReactNode }) => <main>{children}</main>,
  Sheet: capture("Sheet"),
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  TextField: capture("TextField"),
  VEIL_FADE: 20,
  castRoleFor: () => "coder",
  floatingBarBottom: (top: number, circle: number) => top + 4 + circle,
  useBarInsets: () => ({ top: 0, bottom: 0 }),
  useSeeThrough: () => true,
}));
vi.mock("@/state/hooks", () => ({
  useActions: () => new Set<number>(),
  useActiveAgentIds: () => new Set<string>(),
  useLiveTurns: () => [],
  useChat: <T,>(select: (s: ReturnType<typeof harness.chatStore.getState>) => T) => select(harness.chatStore.getState()),
  useConnection: <T,>(select: (s: ReturnType<typeof harness.connectionStore.getState>) => T) => select(harness.connectionStore.getState()),
  useFallback: <T,>(select: (s: { using: string }) => T) => select({ using: harness.fallbackUsing }),
  useLite: <T,>(select: (s: { mobileFirstMode: boolean; sending: boolean }) => T) => select({ mobileFirstMode: false, sending: false }),
  useLive: <T,>(select: (s: ReturnType<typeof harness.liveStore.getState>) => T) => select(harness.liveStore.getState()),
  useMirror: <T,>(select: (s: MirrorStoreState) => T) => select(harness.syncEngine.mirrorStore.getState()),
  usePrefs: <T,>(select: (s: { room: number; look: string; homeDeviceName: string | null }) => T) =>
    select({ room: harness.activeRoom, look: "warm", homeDeviceName: null }),
  useRoomNotificationsStore: () => ({}),
  useRoomSync: <T,>(select: (s: ReturnType<typeof harness.roomSyncStore.getState>) => T) => select(harness.roomSyncStore.getState()),
  useServerKey: () => "machine:instant",
  useDraftStore: <T,>(select: (s: { byServer: Record<string, never> }) => T) => select({ byServer: {} }),
  useSession: <T,>(select: (s: { serverUrl: string | null }) => T) => select({ serverUrl: "https://home.example.com" }),
  useTalk: <T,>(select: (s: { pending: Record<number, undefined> }) => T) => select({ pending: {} }),
}));
vi.mock("@/state/roomNotifications", () => ({ selectRoomNotificationPrefs: vi.fn() }));
vi.mock("@/state/spaces", () => ({ useSpaces: () => ({ data: undefined }) }));
vi.mock("@react-native-async-storage/async-storage", () => ({
  default: { getItem: vi.fn(async () => null), setItem: vi.fn(async () => undefined) },
}));
vi.mock("@/state/answerPeek", () => ({ setActiveAnswerPeekRoom: vi.fn() }));
vi.mock("@/features/notifications/model", () => ({ isDefaultRoomNotificationPrefs: () => true, isRoomMuted: () => false }));
vi.mock("@/state/queries", () => {
  const change = () => ({ mutate: vi.fn(), isPending: false });
  const nothing = () => ({ data: undefined });
  return {
    useApplySettings: change,
    useDeleteRoom: change,
    useMachineSummary: nothing,
    useOpenSecondState: () => ({ data: harness.pendingStateData, isError: harness.stateIsError, refetch: vi.fn() }),
    useMessagePin: () => ({ pin: change(), unpin: change() }),
    usePicker: nothing,
    usePools: nothing,
    useProviders: nothing,
    useRoomLive: vi.fn(),
    useRoomOpenRefresh: vi.fn(),
    useSetRoomTarget: change,
    useThread: () => ({ data: undefined, isLoading: false, refetch: vi.fn() }),
    useAssignThread: () => ({ mutateAsync: vi.fn(), isPending: false }),
    useThreadDelegations: () => ({ data: undefined, isLoading: false, refetch: vi.fn() }),
    useCancelDelegation: () => ({ mutate: vi.fn(), isPending: false }),
    useOpenAgentDm: () => ({ mutateAsync: vi.fn(), isPending: false }),
    useMentionCandidates: () => ({ data: undefined, isPending: false }),
    useAddGroupMembers: () => ({ mutateAsync: vi.fn(), isPending: false }),
  };
});
vi.mock("@/services", () => ({
  actionsStore: { getState: () => ({ decide: vi.fn() }) },
  api: {},
  get chatStore() {
    return harness.chatStore;
  },
  draftStore: {
    getState: () => ({
      setDraftText: vi.fn(),
      setDraftQuotes: vi.fn(),
      addDraftQuote: vi.fn(),
      removeDraftQuote: vi.fn(),
      clearDraft: vi.fn(),
      clearServerDrafts: vi.fn(),
    }),
    flush: vi.fn(async () => undefined),
  },
  liteStore: {},
  liveStore: { getState: () => ({ clearOutcome: vi.fn() }) },
  prefsStore: { getState: () => ({ room: harness.activeRoom, setRoom: vi.fn() }) },
  probeInternetConnectivity: vi.fn(async () => true),
  roomSyncStore: { getState: () => ({ clearJumpToMessage: vi.fn(), requestJumpToMessage: vi.fn() }) },
  get syncEngine() {
    return harness.syncEngine;
  },
  talkStore: {},
}));
vi.mock("@/features/browser/browserDevice", () => ({ useBrowserDevice: () => null }));
vi.mock("@/features/browser/useBrowserInput", () => ({ useBrowserInput: () => ({ mutate: vi.fn(), isPending: false }) }));
vi.mock("@/features/ember/RuntimeSheet", () => ({ RuntimeSheet: () => null }));
vi.mock("@/features/ember/TargetSheet", () => ({ TargetSheet: () => null }));
vi.mock("@/features/connection/ConnectionPill", () => ({ ConnectionPill: capture("ConnectionPill"), useConnectionStatus: () => null }));
vi.mock("@/features/lite/EmberLiteView", () => ({
  EmberLiteView: capture("EmberLiteView"),
  LiteRepliesTray: capture("LiteRepliesTray"),
}));
vi.mock("./Banners", () => ({ HandoffBanner: capture("HandoffBanner"), PausedBanner: capture("PausedBanner") }));
vi.mock("./BranchSheet", () => ({ BranchSheet: () => null }));
vi.mock("./HatchBotSheet", () => ({ HatchBotSheet: () => null }));
vi.mock("./MoveDeviceSheet", () => ({ MoveDeviceSheet: () => null }));
vi.mock("./ReportToOpsSheet", () => ({ ReportToOpsSheet: () => null }));
vi.mock("@/features/agents/AgentConfigSheet", () => ({ AgentConfigSheet: () => null }));
vi.mock("./ChannelSheets", () => ({ AddExternalSheet: () => null, RosterSheet: () => null }));
vi.mock("./ChatTitle", () => ({ ChatTitle: capture("ChatTitle") }));
vi.mock("./ChatTopBar", () => ({
  ChatTopBar: ({ title, ...props }: Props & { title: ReactNode }) => {
    harness.captured.set("ChatTopBar", props);
    return <header>{title}</header>;
  },
}));
vi.mock("./Composer", () => ({ Composer: capture("Composer") }));
vi.mock("./ContextDetailSheet", () => ({ ContextDetailSheet: () => null }));
vi.mock("./LivePlanDock", () => ({ LivePlanDock: capture("LivePlanDock") }));
vi.mock("./MessageList", () => ({ MessageList: capture("MessageList") }));
vi.mock("./NeedsYouInline", () => ({ NeedsYouInline: capture("NeedsYouInline") }));
vi.mock("./NodeDetailsSheet", () => ({ NodeDetailsSheet: () => null }));
vi.mock("./PinnedMessagesBar", () => ({ PinnedMessagesBar: capture("PinnedMessagesBar") }));
vi.mock("./PinnedMessagesSheet", () => ({ PinnedMessagesSheet: () => null }));
vi.mock("./QueuedTray", () => ({ QueuedTray: capture("QueuedTray") }));
vi.mock("./QuoteSelectionSheet", () => ({ QuoteSelectionSheet: () => null }));
vi.mock("./ThreadAssigneeSheet", () => ({ ThreadAssigneeSheet: capture("ThreadAssigneeSheet") }));
vi.mock("./ThreadPillBar", () => ({ ThreadPillBar: capture("ThreadPillBar") }));
vi.mock("./ThreadSecondScreenSheets", () => ({
  ThreadPlanSheet: capture("ThreadPlanSheet"),
  ThreadOutputsDetailsSheet: capture("ThreadOutputsDetailsSheet"),
  ThreadDecisionInline: capture("ThreadDecisionInline"),
}));
vi.mock("./useSeen", () => ({ useSeen: vi.fn() }));

const { ChatScreen } = await import("./ChatScreen");

function makeEngine(mirror: MirrorDb) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const http = new OpenSecondHttp({
    baseUrl: () => "https://home.example.com",
    fetch: () => Promise.resolve(new Response(JSON.stringify({}), { status: 404 })),
    auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
  });
  const api = createApi(http);
  const chatStore = createChatStore(api);
  const engine = createSyncEngine({
    mirror,
    api,
    queryClient,
    chatStore,
    isForeground: () => true,
    canNetwork: () => false,
  });
  return { queryClient, chatStore, engine };
}

function makeRoom(id: number, name: string, extra: Partial<RoomRow> = {}): RoomRow {
  return {
    id,
    name,
    space: 1,
    kind: "ongoing",
    visibility: "private",
    active: true,
    busy: false,
    needs: 0,
    project: null,
    unread: 0,
    ...extra,
  };
}

function makeMsg(id: number, text: string, mine = false): ChatMsg {
  return {
    id,
    text,
    mine,
    at: `2026-12-25T10:${String(id % 60).padStart(2, "0")}:00Z`,
    time: "now",
  };
}

const nav = {
  setOptions: vi.fn(),
  setParams: vi.fn(),
  navigate: vi.fn(),
  push: vi.fn(),
  goBack: vi.fn(),
  canGoBack: () => true,
} as unknown as Parameters<typeof ChatScreen>[0]["navigation"];

describe("instant frame-0 local chat & task-thread hydration", () => {
  let adapter: ReturnType<typeof createNodeSqliteAdapter>;
  let mirror: MirrorDb;
  const sid = "machine:instant";

  beforeEach(() => {
    harness.captured.clear();
    harness.pendingStateData = undefined;
    harness.stateIsError = false;
    harness.fallbackUsing = "primary";
    harness.activeRoom = 1;
    harness.liveStore = createLiveStore();
    harness.connectionStore = createConnectionStore();
    harness.roomSyncStore = createRoomSyncStore();
    adapter = createNodeSqliteAdapter(":memory:");
    mirror = createMirrorDb(adapter);
    const created = makeEngine(mirror);
    harness.queryClient = created.queryClient;
    harness.chatStore = created.chatStore;
    harness.syncEngine = created.engine;
  });

  afterEach(() => {
    harness.syncEngine.dispose();
    adapter.closeSync();
  });

  it("renders a cached second room on frame 0 without mutating chatStore during render, then merges newer messages silently", () => {
    mirror.upsertRooms(sid, [
      makeRoom(1, "Main", { lastId: 100, last: "Main msg", lastAt: "2026-12-25T10:00:00Z" }),
      makeRoom(2, "Design", { lastId: 202, last: "Cached design msg", lastAt: "2026-12-25T10:05:00Z" }),
    ]);
    mirror.upsertMessages(sid, 1, [makeMsg(100, "Main msg")], { hasEarlier: false });
    mirror.upsertMessages(sid, 2, [makeMsg(201, "Older design"), makeMsg(202, "Cached design msg", true)], { hasEarlier: true });

    // Cold hydrate only startup room 1; room 2 stays absent from chatStore.
    harness.syncEngine.hydrateSync(sid, 1);
    expect(harness.chatStore.getState().chats[1]?.map((m) => m.id)).toEqual([100]);
    expect(harness.chatStore.getState().chats[2]).toBeUndefined();

    // Frame-0 render of room 2 while /api/state is still pending (data === undefined).
    renderToStaticMarkup(<ChatScreen route={{ key: "Chat-2", name: "Chat", params: { room: 2 } }} navigation={nav} />);
    const listProps = harness.captured.get("MessageList");
    expect((listProps?.chat as ChatMsg[] | undefined)?.map((m) => m.id)).toEqual([201, 202]);
    expect(listProps?.waiting).toBeUndefined();
    expect(listProps?.hasEarlier).toBe(true);
    // Zero render-phase store mutation: chatStore is still undefined until layout effect runs.
    expect(harness.chatStore.getState().chats[2]).toBeUndefined();

    // Layout effect hydrates chatStore synchronously before paint / room-open refresh.
    harness.syncEngine.hydrateRoom(2);
    expect(harness.chatStore.getState().chats[2]?.map((m) => m.id)).toEqual([201, 202]);

    // Network response arrives later and silently merges a newer message without blanking.
    harness.chatStore.getState().hold(2, [makeMsg(202, "Cached design msg", true), makeMsg(203, "Fresh from server")]);
    harness.captured.clear();
    renderToStaticMarkup(<ChatScreen route={{ key: "Chat-2", name: "Chat", params: { room: 2 } }} navigation={nav} />);
    expect((harness.captured.get("MessageList")?.chat as ChatMsg[] | undefined)?.map((m) => m.id)).toEqual([201, 202, 203]);
  });

  it("renders a previously-visited task thread at 0 ms after cold restart without leaking thread metadata onto Main", () => {
    // Session 1 visits task thread room 40 and persists its state and messages into SQLite.
    const threadState: OpenSecondState = {
      on: true,
      room: 40,
      busy: false,
      unread: false,
      earlier: false,
      rooms: [
        makeRoom(1, "Main", { lastId: 10, lastAt: "2026-12-25T09:00:00Z" }),
        makeRoom(40, "Auth retry thread", {
          kind: "bounded",
          parent: 1,
          task: 7,
          lastId: 402,
          last: "Patched headers",
          lastAt: "2026-12-25T11:00:00Z",
        }),
      ],
      thread: { room: 40, parent: 1, parentName: "Main", task: 7, anchor: 9, running: true },
      chat: [makeMsg(401, "Investigating retries"), makeMsg(402, "Patched headers")],
    } as unknown as OpenSecondState;
    harness.syncEngine.ingestLegacyState(sid, 40, threadState);
    harness.syncEngine.ingestLegacyState(sid, 1, {
      ...threadState,
      room: 1,
      thread: null,
      chat: [makeMsg(10, "Back in main")],
    });
    harness.syncEngine.dispose();

    // Cold restart with brand-new chatStore, queryClient, and syncEngine over the SAME SQLite db.
    const restarted = makeEngine(mirror);
    harness.queryClient = restarted.queryClient;
    harness.chatStore = restarted.chatStore;
    harness.syncEngine = restarted.engine;
    harness.syncEngine.hydrateSync(sid, 1);
    expect(harness.chatStore.getState().chats[40]).toBeUndefined();

    // Navigate straight to task thread 40 while /api/state is pending.
    renderToStaticMarkup(<ChatScreen route={{ key: "Chat-40", name: "Chat", params: { room: 40 } }} navigation={nav} />);
    const listProps = harness.captured.get("MessageList");
    expect((listProps?.chat as ChatMsg[] | undefined)?.map((m) => m.id)).toEqual([401, 402]);
    expect(listProps?.waiting).toBeUndefined();

    // Thread metadata projects cleanly for room 40 (with running cleared at rest) and does NOT leak to room 1.
    expect(harness.syncEngine.seedState(40, sid)?.state.thread).toMatchObject({
      room: 40,
      parent: 1,
      parentName: "Main",
      task: 7,
      running: false,
    });
    expect(harness.syncEngine.seedState(1, sid)?.state.thread).toBeNull();
    // Stash queryClient expectation cleanly.
    expect(harness.queryClient.getQueryData(queryKeys.state(1))).toBeDefined();
  });

  it("renders a zero-spinner cold-open preview with latest message for cached-metadata uncached rooms and keeps confirmed empty rooms instant", () => {
    mirror.applySyncEnvelope(
      sid,
      {
        seq: 5,
        hasMore: false,
        rooms: [
          // Room 99 has server activity (lastId=500) but no cached messages -> stays undefined with calm preview.
          makeRoom(99, "Uncached busy room", { lastId: 500, last: "Unread stuff", lastAt: "2026-12-25T10:00:00Z" }),
          // Room 98 has metadata activity but no text preview -> skeleton only, no spinner.
          makeRoom(98, "Previewless room", { lastId: 450, lastAt: "2026-12-25T09:00:00Z" }),
          // Room 50 has no messages/activity in full bootstrap -> confirmed synced-empty.
          makeRoom(50, "Brand new empty room"),
        ],
      },
      'W/"sync:v1:5"',
      { isBootstrap: true },
    );
    harness.syncEngine.hydrateSync(sid, 50);

    // Room 99: uncached -> shows calm cold-open preview + cached title + interactive composer (no spinner).
    expect(harness.syncEngine.readCachedRoomChat(99, sid)).toBeUndefined();
    renderToStaticMarkup(<ChatScreen route={{ key: "Chat-99", name: "Chat", params: { room: 99 } }} navigation={nav} />);
    const busyWaitingHtml = renderToStaticMarkup(harness.captured.get("MessageList")?.waiting as ReactElement);
    expect(harness.captured.get("MessageList")?.chat).toBeUndefined();
    expect(busyWaitingHtml).toContain('data-testid="chat-cold-open-preview"');
    expect(busyWaitingHtml).toContain('data-testid="chat-cold-open-skeleton"');
    expect(busyWaitingHtml).toContain('data-testid="chat-cold-open-last-preview"');
    expect(busyWaitingHtml).toContain("Unread stuff");
    expect(busyWaitingHtml).not.toContain("Reaching OpenSecond");
    expect(busyWaitingHtml).not.toContain("Opening the chat");
    expect(harness.captured.get("ChatTitle")?.name).toBe("Uncached busy room");
    expect(harness.captured.get("Composer")?.disabled).toBe(false);
    expect(harness.captured.get("Composer")?.hidden).toBe(false);

    // Room 98: cached metadata without last text -> skeleton preview without last-preview bubble, composer interactive.
    harness.captured.clear();
    renderToStaticMarkup(<ChatScreen route={{ key: "Chat-98", name: "Chat", params: { room: 98 } }} navigation={nav} />);
    const previewlessWaitingHtml = renderToStaticMarkup(harness.captured.get("MessageList")?.waiting as ReactElement);
    expect(previewlessWaitingHtml).toContain('data-testid="chat-cold-open-preview"');
    expect(previewlessWaitingHtml).toContain('data-testid="chat-cold-open-skeleton"');
    expect(previewlessWaitingHtml).not.toContain('data-testid="chat-cold-open-last-preview"');
    expect(harness.captured.get("Composer")?.disabled).toBe(false);
    expect(harness.captured.get("Composer")?.hidden).toBe(false);

    // Room 50: confirmed synced-empty -> opens immediately with [].
    harness.captured.clear();
    expect(harness.syncEngine.readCachedRoomChat(50, sid)).toEqual({ messages: [], hasEarlier: false });
    renderToStaticMarkup(<ChatScreen route={{ key: "Chat-50", name: "Chat", params: { room: 50 } }} navigation={nav} />);
    expect(harness.captured.get("MessageList")?.chat).toEqual([]);
    expect(harness.captured.get("MessageList")?.waiting).toBeUndefined();
    expect(harness.captured.get("Composer")?.disabled).toBe(false);
    expect(harness.captured.get("Composer")?.hidden).toBe(false);
  });

  it("preserves ErrorState for no-internet and offline failures and Loading for completely unknown rooms", () => {
    mirror.upsertRooms(sid, [makeRoom(99, "Uncached busy room", { lastId: 500, last: "Unread stuff", lastAt: "2026-12-25T10:00:00Z" })]);
    harness.syncEngine.hydrateSync(sid, 1);

    // No internet -> ErrorState, composer hidden/disabled even when room metadata exists.
    harness.connectionStore.getState().setOsOnline(false);
    renderToStaticMarkup(<ChatScreen route={{ key: "Chat-99", name: "Chat", params: { room: 99 } }} navigation={nav} />);
    const noInternetWaiting = harness.captured.get("MessageList")?.waiting as ReactElement;
    expect(renderToStaticMarkup(noInternetWaiting)).toContain('data-piece="ErrorState"');
    expect(harness.captured.get("Composer")?.disabled).toBe(true);
    expect(harness.captured.get("Composer")?.hidden).toBe(true);

    // Server unreachable error on fallback (emberLite inactive) -> ErrorState, composer hidden/disabled.
    harness.captured.clear();
    harness.fallbackUsing = "fallback";
    harness.connectionStore = createConnectionStore();
    harness.connectionStore.getState().noteFailure("Can't reach OpenSecond", 1_000, { failureKind: "home_offline" });
    harness.connectionStore.getState().noteFailure("Can't reach OpenSecond", 15_000, { failureKind: "home_offline" });
    harness.stateIsError = true;
    renderToStaticMarkup(<ChatScreen route={{ key: "Chat-99", name: "Chat", params: { room: 99 } }} navigation={nav} />);
    const offlineWaiting = harness.captured.get("MessageList")?.waiting as ReactElement;
    expect(renderToStaticMarkup(offlineWaiting)).toContain('data-piece="ErrorState"');
    expect(harness.captured.get("Composer")?.disabled).toBe(true);
    expect(harness.captured.get("Composer")?.hidden).toBe(true);

    // Completely unknown room while online -> Reaching OpenSecond spinner, composer hidden/disabled.
    harness.captured.clear();
    harness.fallbackUsing = "primary";
    harness.connectionStore = createConnectionStore();
    harness.stateIsError = false;
    renderToStaticMarkup(<ChatScreen route={{ key: "Chat-777", name: "Chat", params: { room: 777 } }} navigation={nav} />);
    const unknownWaiting = harness.captured.get("MessageList")?.waiting as ReactElement;
    expect(unknownWaiting.props).toMatchObject({ label: "Reaching OpenSecond" });
    expect(renderToStaticMarkup(unknownWaiting)).toContain('data-piece="Loading"');
    expect(harness.captured.get("Composer")?.disabled).toBe(true);
    expect(harness.captured.get("Composer")?.hidden).toBe(true);
  });
});
