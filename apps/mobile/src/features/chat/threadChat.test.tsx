import { CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES, type RoomViewOverrideContribution } from "@opensecond/client-kernel";
import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createStore } from "zustand";
import type { Issue, OpenSecondState, PinnedMessage, ThreadMeta } from "@/api";
import type { MobileRoomViewOverrideContext } from "@/plugins/contributions";
import { mobileKernel } from "@/plugins/kernel";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = Record<string, unknown>;
const shown = vi.hoisted(() => ({
  props: new Map<string, Record<string, unknown>>(),
  state: undefined as unknown,
  mirror: {
    pendingByRoom: {} as Record<number, unknown>,
    pendingClientIdByRoom: {} as Record<number, string | undefined>,
    opsReportsByMessage: {} as Record<number, unknown>,
  },
  retryItem: vi.fn(),
  activeServerId: "machine:test" as string | null,
  chat: [] as unknown[],
}));

/** A piece of the room that isn't under test: it only notes that it was drawn, and with what. */
function piece(name: string) {
  return function Piece(props: Props) {
    shown.props.set(name, props);
    return <i data-piece={name} />;
  };
}

vi.mock("expo-clipboard", () => ({ setStringAsync: vi.fn(async () => undefined) }));
vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(async () => undefined),
  ImpactFeedbackStyle: { Light: "Light" },
}));
vi.mock("react-native", () => ({
  Alert: { alert: vi.fn() },
  StyleSheet: { create: <T,>(s: T) => s },
  View: ({ children, style }: { children?: ReactNode; style?: unknown }) => <div data-style={JSON.stringify(style)}>{children}</div>,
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
vi.mock("@tanstack/react-query", () => ({
  useMutation: () => ({ mutate: vi.fn(), isPending: false }),
  useQuery: () => ({ data: undefined }),
  useQueryClient: () => ({ invalidateQueries: vi.fn() }),
}));
vi.mock("@/config", () => ({ mainRoom: 1 }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/navigation/links", () => ({ useOpenLink: () => vi.fn() }));
vi.mock("@/theme", () => ({ useTheme: () => ({ colors: { background: "#0C0C0C" }, warm: { circle: 44, capsule: 44 } }) }));
vi.mock("@/ui", () => ({
  Button: piece("Button"),
  ErrorState: piece("ErrorState"),
  Loading: piece("Loading"),
  Screen: ({ children }: { children?: ReactNode }) => <main>{children}</main>,
  Sheet: piece("Sheet"),
  TextField: piece("TextField"),
  VEIL_FADE: 20,
  castRoleFor: () => "coder",
  floatingBarBottom: (top: number, circle: number) => top + 4 + circle,
  useBarInsets: () => ({ top: 0, bottom: 0 }),
  useSeeThrough: () => true,
}));
vi.mock("@/ui/cast", () => ({ castRoleFor: () => "coder" }));
vi.mock("@/state/hooks", async () => {
  const { createLiveStore } = await import("@/state/live");
  const live = createLiveStore();
  const holding = (state: object) => {
    const store = createStore(() => state);
    return (select: (s: unknown) => unknown) => select(store.getState());
  };
  return {
    useActions: () => new Set<number>(),
    useActiveAgentIds: () => new Set<string>(),
    useLiveTurns: () => [],
    useChat: (select: (s: unknown) => unknown) => select({ chats: { 40: shown.chat }, complete: {} }),
    useConnection: () => null,
    useFallback: holding({ using: "primary" }),
    useLite: holding({ mobileFirstMode: false, sending: false }),
    useLive: (select: (s: unknown) => unknown) => select(live.getState()),
    useMirror: (select: (s: unknown) => unknown) => select(shown.mirror),
    usePrefs: holding({ room: 40, look: "warm", homeDeviceName: null }),
    useRoomNotificationsStore: () => ({}),
    useRoomSync: (select: (s: unknown) => unknown) => select({ revealNewestSeq: {}, jumpTargetByRoom: {} }),
    useServerKey: () => "https://opensecond.example",
    useDraftStore: holding({ byServer: {} }),
    useSession: holding({ serverUrl: "https://opensecond.example" }),
    useTalk: holding({ pending: {} }),
  };
});
vi.mock("@/state/query", () => ({
  queryKeys: {
    allStates: ["states"],
    state: (room: number) => ["state", room],
    folders: (machine: string) => ["folders", machine],
    roomScheduled: (room: number) => ["rooms", room, "scheduled"],
  },
}));
vi.mock("@react-native-async-storage/async-storage", () => ({
  default: { getItem: vi.fn(async () => null), setItem: vi.fn(async () => undefined) },
}));
vi.mock("@/state/answerPeek", () => ({ setActiveAnswerPeekRoom: vi.fn() }));
vi.mock("@/state/roomNotifications", () => ({ selectRoomNotificationPrefs: vi.fn() }));
vi.mock("@/features/notifications/model", () => ({ isDefaultRoomNotificationPrefs: () => true, isRoomMuted: () => false }));
vi.mock("@/state/queries", () => {
  const change = () => ({ mutate: vi.fn(), isPending: false });
  const nothing = () => ({ data: undefined });
  return {
    useApplySettings: change,
    useDeleteRoom: change,
    useMachineSummary: nothing,
    useOpenSecondState: () => ({ data: shown.state, isError: false, refetch: vi.fn() }),
    useMessagePin: () => ({ pin: change(), unpin: change() }),
    usePicker: nothing,
    usePools: nothing,
    useProviders: nothing,
    useRoomLive: vi.fn(),
    useRoomOpenRefresh: vi.fn(),
    useSetRoomTarget: change,
    useTask: () => ({ data: undefined, isLoading: false, refetch: vi.fn() }),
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
  chatStore: {},
  draftStore: {
    getState: () => ({
      setDraftText: vi.fn(),
      setDraftQuotes: vi.fn(),
      addDraftQuote: vi.fn(),
      removeDraftQuote: vi.fn(),
      clearDraft: vi.fn(),
      clearServerDrafts: vi.fn(),
    }),
  },
  liteStore: {},
  syncEngine: {
    getActiveServerId: () => shown.activeServerId,
    outbox: { retryItem: shown.retryItem },
  },
  talkStore: {},
  prefsStore: { getState: () => ({ room: 40, setRoom: vi.fn() }) },
  roomSyncStore: { getState: () => ({ clearJumpToMessage: vi.fn(), requestJumpToMessage: vi.fn() }) },
}));
vi.mock("@/plugins/browser/browserDevice", () => ({ useBrowserDevice: () => null }));
vi.mock("@/plugins/browser/useBrowserInput", () => ({ useBrowserInput: () => ({ mutate: vi.fn(), isPending: false }) }));
vi.mock("@/features/ember/RuntimeSheet", () => ({ RuntimeSheet: () => null }));
vi.mock("@/features/ember/TargetSheet", () => ({ TargetSheet: () => null }));
vi.mock("@/features/connection/ConnectionPill", () => ({ ConnectionPill: piece("ConnectionPill"), useConnectionStatus: () => null }));
vi.mock("@/features/lite/EmberLiteView", () => ({ EmberLiteView: piece("EmberLiteView"), LiteRepliesTray: piece("LiteRepliesTray") }));
vi.mock("./Banners", () => ({ HandoffBanner: piece("HandoffBanner"), PausedBanner: piece("PausedBanner") }));
vi.mock("./BranchSheet", () => ({ BranchSheet: () => null }));
vi.mock("./HatchBotSheet", () => ({ HatchBotSheet: () => null }));
vi.mock("./MoveDeviceSheet", () => ({ MoveDeviceSheet: () => null }));
vi.mock("./ReportToOpsSheet", () => ({ ReportToOpsSheet: () => null }));
vi.mock("@/features/agents/AgentConfigSheet", () => ({ AgentConfigSheet: () => null }));
vi.mock("./ChannelSheets", () => ({ AddExternalSheet: () => null, RosterSheet: () => null }));
vi.mock("./ChatTitle", () => ({ ChatTitle: piece("ChatTitle") }));
vi.mock("./ChatTopBar", () => ({
  ChatTopBar: ({ title, ...props }: Props & { title: ReactNode }) => {
    shown.props.set("ChatTopBar", props);
    return <header>{title}</header>;
  },
}));
vi.mock("./Composer", () => ({ Composer: piece("Composer") }));
vi.mock("./ContextDetailSheet", () => ({ ContextDetailSheet: () => null }));
vi.mock("./LivePlanDock", () => ({ LivePlanDock: piece("LivePlanDock") }));
vi.mock("./MessageList", () => ({ MessageList: piece("MessageList") }));
vi.mock("./NeedsYouInline", () => ({ NeedsYouInline: piece("NeedsYouInline") }));
vi.mock("./NodeDetailsSheet", () => ({ NodeDetailsSheet: () => null }));
vi.mock("./PinnedMessagesBar", () => ({ PinnedMessagesBar: piece("PinnedMessagesBar") }));
vi.mock("./PinnedMessagesSheet", () => ({ PinnedMessagesSheet: () => null }));
vi.mock("./QueuedTray", () => ({ QueuedTray: piece("QueuedTray") }));
vi.mock("./QuoteSelectionSheet", () => ({ QuoteSelectionSheet: () => null }));
vi.mock("./ThreadAssigneeSheet", () => ({ ThreadAssigneeSheet: piece("ThreadAssigneeSheet") }));
vi.mock("./ThreadPillBar", () => ({ ThreadPillBar: piece("ThreadPillBar") }));
vi.mock("./ThreadSecondScreenSheets", () => ({
  ThreadInfoSheet: piece("ThreadInfoSheet"),
  ThreadDecisionInline: piece("ThreadDecisionInline"),
}));
vi.mock("./useSeen", () => ({ useSeen: vi.fn() }));

const { ChatScreen } = await import("./ChatScreen");

const thread: ThreadMeta = { room: 40, task: 12, parent: 2, parentName: "Launch", anchor: 9, running: true };
const issue = { id: 12, key: "NS-12", title: "Launch page", status: "working", plan: { done: 3, total: 8 } } as unknown as Issue;
const navigate = vi.fn();
const goBack = vi.fn();
const setParams = vi.fn();

interface NavOverrides {
  canGoBack?: () => boolean;
  getState?: () => { index: number; routes: { name: string; params?: Record<string, unknown> }[] };
  push?: (screen: string, params?: Record<string, unknown>) => void;
}

/** Draws the room or thread; gives the pieces on the page in order, with the props each was drawn with in `shown`. */
function open({
  asks = false,
  pinned = [],
  threadValue = thread,
  routeParams = { room: 40 },
  nav = {},
  browser,
}: {
  asks?: boolean;
  pinned?: PinnedMessage[];
  threadValue?: ThreadMeta | null;
  routeParams?: { room?: number };
  nav?: NavOverrides;
  browser?: OpenSecondState["browser"];
} = {}) {
  shown.state = {
    room: 40,
    thread: threadValue,
    rooms: [],
    pinned,
    issues: [asks ? { ...issue, status: "waiting" } : issue],
    ...(browser ? { browser } : {}),
  } as unknown as OpenSecondState;
  const props = {
    route: { params: routeParams },
    navigation: { navigate, goBack, setOptions: vi.fn(), setParams, ...nav },
  };
  const html = renderToStaticMarkup(<ChatScreen {...(props as unknown as Parameters<typeof ChatScreen>[0])} />);
  return { html, pieces: [...html.matchAll(/data-piece="(\w+)"/g)].map((m) => m[1]) };
}
const drawn = <T,>(name: string) => shown.props.get(name) as T;
const listTop = () => drawn<{ insets: { top: number } }>("MessageList").insets.top;
const topBar = () =>
  drawn<{
    below: number;
    left: { kind: string; label: string };
    right: { kind: string; waiting: boolean };
    menu: { id: string; label: string }[];
    onMenu: (id: string) => void;
    onBack: () => void;
  }>("ChatTopBar");
// The status bar (59), the bar's own gap and circle (4 + 44), then the air under it (4).
const UNDER_BAR = 59 + 4 + 44 + 4;

describe("an open thread's conversation", () => {
  beforeEach(() => {
    shown.props.clear();
    shown.mirror = { pendingByRoom: {}, pendingClientIdByRoom: {}, opsReportsByMessage: {} };
    shown.retryItem.mockClear();
    navigate.mockClear();
    goBack.mockClear();
    setParams.mockClear();
  });

  it("holds the messages, calm two-line header with no pill bar or menu, info sheet, and message box", () => {
    const { pieces } = open();
    expect(pieces).toEqual(["MessageList", "ChatTitle", "Composer", "ThreadInfoSheet", "ThreadAssigneeSheet"]);
    expect(topBar().left).toMatchObject({ kind: "threadBack", label: "Launch" });
    expect(topBar().right).toEqual({ kind: "none" });
    const title = drawn<{ name: string; subtitle?: string; showChevron?: boolean }>("ChatTitle");
    expect(title.subtitle).toBe("Launch page");
    expect(title.showChevron).toBe(true);
    const list = drawn<{ isThread?: boolean; threadOrigin?: { roomId: number; roomName: string }; threadLiveLine?: string }>("MessageList");
    expect(list.isThread).toBe(true);
    expect(list.threadOrigin).toMatchObject({ roomId: 2 });
    expect(list.threadLiveLine).toBeTruthy();
    topBar().onBack();
    expect(navigate).toHaveBeenCalledWith("Chat", { room: 2 });
  });

  it("starts the messages right below the top bar and its veil's fade without a pinned pill bar", () => {
    open();
    expect(listTop()).toBe(UNDER_BAR + 20);
    expect(topBar().below).toBe(4);
  });

  it("moves them down further for messages pinned in the thread", () => {
    const { pieces } = open({ pinned: [{ id: 5, text: "Ship on Tuesday", mine: true }] as unknown as PinnedMessage[] });
    expect(pieces).toEqual(["MessageList", "ChatTitle", "PinnedMessagesBar", "Composer", "ThreadInfoSheet", "ThreadAssigneeSheet"]);
    expect(listTop()).toBe(UNDER_BAR + 36 + 20);
  });

  it("opens the unified info sheet from the title instead of bouncing to TaskScreen", () => {
    open();
    drawn<{ onPress: () => void }>("ChatTitle").onPress();
    expect(navigate).not.toHaveBeenCalledWith("Task", expect.anything());
  });

  it("keeps the header menu removed in threads and routes menu actions to the info sheet", () => {
    open();
    expect(topBar().right).toEqual({ kind: "none" });
    const { onMenu } = topBar();
    onMenu("plan");
    onMenu("details");
    expect(navigate).not.toHaveBeenCalledWith("Task", expect.anything());
  });

  it("hides the pill bar, shows inline decision card, and switches composer placeholder when waiting on your answer", () => {
    shown.chat = [];
    const { pieces } = open({ asks: true });
    expect(topBar().right).toEqual({ kind: "none" });
    expect(pieces).not.toContain("ThreadPillBar");
    // Decision card mounts as fallback when issue carries a decision with no inline bubble card.
    shown.state = {
      room: 40,
      thread,
      rooms: [],
      pinned: [],
      issues: [{ ...issue, status: "waiting", decision: { question: "Ship?", options: ["Yes", "No"] } }],
    } as unknown as OpenSecondState;
    const html2 = renderToStaticMarkup(
      <ChatScreen
        {...({
          route: { params: { room: 40 } },
          navigation: { navigate, goBack, setOptions: vi.fn(), setParams: vi.fn() },
        } as unknown as Parameters<typeof ChatScreen>[0])}
      />,
    );
    expect(html2).toContain('data-piece="ThreadDecisionInline"');
    expect(drawn<{ placeholder: string }>("Composer").placeholder).toMatch(/^Or answer .+ here$/);

    // When an open ask-linked DecisionCardBlock is already inline in chat, the floating overlay is suppressed.
    shown.chat = [
      {
        id: 77,
        mine: false,
        text: "Ship?",
        time: "now",
        at: "2026-11-05T11:24:00Z",
        blocks: [{ kind: "decision", payload: { askId: 77, taskId: 12, question: "Ship?", options: ["Yes", "No"], state: "open" } }],
      },
    ];
    const htmlInline = renderToStaticMarkup(
      <ChatScreen
        {...({
          route: { params: { room: 40 } },
          navigation: { navigate, goBack, setOptions: vi.fn(), setParams: vi.fn() },
        } as unknown as Parameters<typeof ChatScreen>[0])}
      />,
    );
    expect(htmlInline).not.toContain('data-piece="ThreadDecisionInline"');
    shown.chat = [];
  });

  it("keeps Stop visible beside Send in the message box while the thread's turn runs and hides QueuedTray", () => {
    shown.state = {
      room: 40,
      thread,
      rooms: [],
      pinned: [],
      queued: [{ id: 91, text: "Check mobile too", at: "2026-12-26T12:00:00Z" }],
      issues: [issue],
    } as unknown as OpenSecondState;
    const html = renderToStaticMarkup(
      <ChatScreen
        {...({
          route: { params: { room: 40 } },
          navigation: { navigate, goBack, setOptions: vi.fn(), setParams: vi.fn() },
        } as unknown as Parameters<typeof ChatScreen>[0])}
      />,
    );
    const box = drawn<{ working: boolean; keepStopVisible?: boolean; placeholder: string; onStop: unknown }>("Composer");
    expect(box.working).toBe(true);
    expect(box.keepStopVisible).toBe(true);
    expect(box.placeholder).toMatch(/^Message /);
    expect(box.onStop).toBeTypeOf("function");
    expect(html).not.toContain('data-piece="QueuedTray"');
    const list = drawn<{ threadQueuedItems?: readonly { id: number }[]; onSendNow?: unknown }>("MessageList");
    expect(list.threadQueuedItems?.map((q) => q.id)).toEqual([91]);
    expect(list.onSendNow).toBeTypeOf("function");
  });

  it("pops back to the parent room when the thread was pushed over it", () => {
    open({
      nav: {
        canGoBack: () => true,
        getState: () => ({
          index: 2,
          routes: [{ name: "Tabs" }, { name: "Chat", params: { room: 2 } }, { name: "Chat", params: { room: 40 } }],
        }),
      },
    });
    topBar().onBack();
    expect(goBack).toHaveBeenCalledOnce();
    expect(navigate).not.toHaveBeenCalled();
  });

  it("opens the parent room explicitly when the thread was deep-linked directly over Tabs", () => {
    open({
      nav: {
        canGoBack: () => true,
        getState: () => ({
          index: 1,
          routes: [{ name: "Tabs" }, { name: "Chat", params: { room: 40 } }],
        }),
      },
    });
    topBar().onBack();
    expect(goBack).not.toHaveBeenCalled();
    expect(navigate).toHaveBeenCalledWith("Chat", { room: 2 });
  });

  it("pops a normal room when possible and falls back to Home when at root", () => {
    open({ threadValue: null, nav: { canGoBack: () => true } });
    topBar().onBack();
    expect(goBack).toHaveBeenCalledOnce();
    expect(navigate).not.toHaveBeenCalled();

    goBack.mockClear();
    open({ threadValue: null, nav: { canGoBack: () => false } });
    topBar().onBack();
    expect(goBack).not.toHaveBeenCalled();
    expect(navigate).toHaveBeenCalledWith("Tabs", { screen: "Home" });
  });

  it("renders optimistic outbox pending sends and routes Retry to syncEngine.outbox.retryItem", () => {
    shown.mirror = {
      pendingByRoom: {
        40: {
          text: "Queued offline",
          files: [],
          reply: null,
          quotes: [],
          after: 10,
          note: "Not sent: offline",
          failed: true,
        },
      },
      pendingClientIdByRoom: { 40: "cid-40" },
      opsReportsByMessage: {},
    };
    open({ threadValue: null });
    const list = drawn<{ pending?: { text: string; failed: boolean; note: string | null }; delivered: boolean; onRetry: () => void }>(
      "MessageList",
    );
    expect(list.pending).toMatchObject({ text: "Queued offline", failed: true, note: "Not sent: offline" });
    expect(list.delivered).toBe(false);
    list.onRetry();
    expect(shown.retryItem).toHaveBeenCalledWith("machine:test", "cid-40");
  });

  it("navigates to the pushed Threads screen from a room header and stamps room param when omitted", () => {
    open({ threadValue: null, routeParams: { room: 40 } });
    const right = topBar().right as unknown as { kind: string; onPress: () => void };
    expect(right.kind).toBe("threads");
    right.onPress();
    expect(setParams).not.toHaveBeenCalled();
    expect(navigate).toHaveBeenCalledWith("Threads", { room: 40 });

    navigate.mockClear();
    setParams.mockClear();
    open({ threadValue: null, routeParams: {} });
    (topBar().right as unknown as { onPress: () => void }).onPress();
    expect(setParams).toHaveBeenCalledWith({ room: 40 });
    expect(navigate).toHaveBeenCalledWith("Threads", { room: 40 });
  });

  it("mounts roomViewOverrides alternate body and header toggle on ChatScreen and passes slot contexts", () => {
    const pluginId = "test-room-override";
    mobileKernel.registerPlugin({
      manifest: {
        id: pluginId,
        name: "Test Room Override",
        version: "0.1.0",
        description: "Supplies an alternate room body and header toggle",
        platforms: ["mobile"],
        capabilities: ["ui_slots"],
      },
      setup(ctx) {
        const override: RoomViewOverrideContribution<MobileRoomViewOverrideContext, ReactNode> = {
          id: "board-view",
          defaultMode: "board",
          modes: [
            { id: "board", label: "Board" },
            { id: "chat", label: "Chat" },
          ],
          matches: (c) => c.roomId === 40,
          renderBody: (c, mode) => <section data-testid={`ext-room-body-${c.roomId}-${mode}`}>Extension Room Body</section>,
          renderHeaderToggle: (_c, mode) => <button data-testid={`ext-room-toggle-${mode}`}>Toggle</button>,
        };
        ctx.registerContribution(CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES, "board-view", override, 100);
      },
    });
    try {
      const { html, pieces } = open({ threadValue: null, routeParams: { room: 40 } });
      expect(html).toContain('data-testid="ext-room-body-40-board"');
      expect(pieces).not.toContain("MessageList");
      const bar = drawn<{ right: { kind: string; element?: ReactElement }; headerSlotContext?: Record<string, unknown> }>("ChatTopBar");
      expect(bar.right.kind).toBe("custom");
      expect(renderToStaticMarkup(bar.right.element!)).toContain('data-testid="ext-room-toggle-board"');
      expect(bar.headerSlotContext).toMatchObject({ roomId: 40, isThread: false, isNewThread: false });
      const composer = drawn<{ slotContext?: Record<string, unknown> }>("Composer");
      expect(composer.slotContext).toMatchObject({ roomId: 40, isThread: false, isNewThread: false });
    } finally {
      mobileKernel.unregisterPlugin(pluginId);
    }

    // After unregistering, ChatScreen cleanly falls back to MessageList with standard Threads header button.
    const { pieces: plainPieces } = open({ threadValue: null, routeParams: { room: 40 } });
    expect(plainPieces).toContain("MessageList");
    expect((topBar().right as unknown as { kind: string }).kind).toBe("threads");
  });

  it("gates Composer onQuickNote on whether the diary plugin is enabled", () => {
    const wasEnabled = mobileKernel.isPluginEnabled("diary");
    try {
      mobileKernel.enablePlugin("diary");
      open({ threadValue: null, routeParams: { room: 40 } });
      const enabledComposer = drawn<{ onQuickNote?: () => void }>("Composer");
      expect(enabledComposer.onQuickNote).toBeTypeOf("function");
      enabledComposer.onQuickNote!();
      expect(navigate).toHaveBeenCalledWith("QuickNote");

      navigate.mockClear();
      mobileKernel.disablePlugin("diary");
      open({ threadValue: null, routeParams: { room: 40 } });
      const disabledComposer = drawn<{ onQuickNote?: () => void }>("Composer");
      expect(disabledComposer.onQuickNote).toBeUndefined();
      expect(navigate).not.toHaveBeenCalled();
    } finally {
      if (wasEnabled) mobileKernel.enablePlugin("diary");
      else mobileKernel.disablePlugin("diary");
    }
  });

  it("gates HandoffBanner on whether the browser plugin is enabled", () => {
    const wasEnabled = mobileKernel.isPluginEnabled("browser");
    const browser: OpenSecondState["browser"] = {
      connected: true,
      url: "https://example.com",
      title: "Bank",
      control: "owner",
      device: "",
      handoff: "Sign in",
    };
    try {
      mobileKernel.enablePlugin("browser");
      const enabled = open({ threadValue: null, routeParams: { room: 40 }, browser });
      expect(enabled.pieces).toContain("HandoffBanner");

      mobileKernel.disablePlugin("browser");
      const disabled = open({ threadValue: null, routeParams: { room: 40 }, browser });
      expect(disabled.pieces).not.toContain("HandoffBanner");
    } finally {
      if (wasEnabled) mobileKernel.enablePlugin("browser");
      else mobileKernel.disablePlugin("browser");
    }
  });
});
