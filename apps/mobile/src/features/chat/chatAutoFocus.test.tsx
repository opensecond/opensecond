import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createStore } from "zustand";
import type { OpenSecondState } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = Record<string, unknown>;
type Cleanup = (() => void) | void;

const effects: (() => Cleanup)[] = [];
const cleanups: (() => void)[] = [];
const rafs = new Map<number, FrameRequestCallback>();
let nextRafId = 1;

const shown = vi.hoisted(() => ({
  focus: vi.fn(),
  state: undefined as unknown,
  mirror: {
    pendingByRoom: {} as Record<number, unknown>,
    pendingClientIdByRoom: {} as Record<number, string | undefined>,
    opsReportsByMessage: {} as Record<number, unknown>,
  },
}));

vi.mock("react", async (importOriginal) => {
  const mod = await importOriginal<typeof import("react")>();
  return {
    ...mod,
    useEffect: (fn: () => Cleanup) => {
      effects.push(fn);
    },
  };
});

function piece(name: string) {
  return function Piece() {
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
  StyleSheet: { create: <T,>(s: T) => s },
  View: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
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
vi.mock("@react-native-async-storage/async-storage", () => ({
  default: { getItem: vi.fn(async () => null), setItem: vi.fn(async () => undefined) },
}));
vi.mock("@/state/answerPeek", () => ({ setActiveAnswerPeekRoom: vi.fn() }));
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
    useChat: (select: (s: unknown) => unknown) => select({ chats: { 1: [] }, complete: {} }),
    useConnection: () => null,
    useFallback: holding({ using: "primary" }),
    useLite: holding({ mobileFirstMode: false, sending: false }),
    useLive: (select: (s: unknown) => unknown) => select(live.getState()),
    useMirror: (select: (s: unknown) => unknown) => select(shown.mirror),
    usePrefs: holding({ room: 1, look: "warm", homeDeviceName: null }),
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
    flush: vi.fn(async () => undefined),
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
    getActiveServerId: () => "machine:test",
    setActiveRoomId: vi.fn(),
    outbox: { retryItem: vi.fn() },
  },
  talkStore: {},
  prefsStore: { getState: () => ({ room: 1, setRoom: vi.fn() }) },
  roomSyncStore: { getState: () => ({ clearJumpToMessage: vi.fn(), requestJumpToMessage: vi.fn() }) },
}));
vi.mock("@/features/browser/browserDevice", () => ({ useBrowserDevice: () => null }));
vi.mock("@/features/browser/useBrowserInput", () => ({ useBrowserInput: () => ({ mutate: vi.fn(), isPending: false }) }));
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
  ChatTopBar: ({ title }: Props & { title: ReactNode }) => <header>{title}</header>,
}));
vi.mock("./Composer", () => ({
  Composer: (props: { inputRef?: { current: { focus: () => void } | null } }) => {
    if (props.inputRef) props.inputRef.current = { focus: shown.focus };
    return <i data-piece="Composer" />;
  },
}));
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
  ThreadPlanSheet: piece("ThreadPlanSheet"),
  ThreadOutputsDetailsSheet: piece("ThreadOutputsDetailsSheet"),
  ThreadDecisionInline: piece("ThreadDecisionInline"),
}));
vi.mock("./useSeen", () => ({ useSeen: vi.fn() }));

const { ChatScreen } = await import("./ChatScreen");

function flushEffects() {
  for (const fn of effects) {
    const cleanup = fn();
    if (typeof cleanup === "function") cleanups.push(cleanup);
  }
}

function flushRafs() {
  const pending = [...rafs.values()];
  rafs.clear();
  for (const cb of pending) cb(0);
}

beforeEach(() => {
  vi.useFakeTimers();
  effects.length = 0;
  cleanups.length = 0;
  rafs.clear();
  nextRafId = 1;
  shown.focus.mockReset();
  shown.state = {
    room: 1,
    rooms: [{ id: 1, name: "Main" }],
    pinned: [],
    issues: [],
  } as unknown as OpenSecondState;
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    const id = nextRafId++;
    rafs.set(id, cb);
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    rafs.delete(id);
  });
});

afterEach(() => {
  for (const cleanup of cleanups) cleanup();
  cleanups.length = 0;
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("ChatScreen autoFocus route param", () => {
  it("does not focus the composer or clear autoFocus when opened without autoFocus", () => {
    const setParams = vi.fn();
    renderToStaticMarkup(
      <ChatScreen
        {...({
          route: { params: { room: 1 } },
          navigation: { navigate: vi.fn(), goBack: vi.fn(), setOptions: vi.fn(), setParams },
        } as unknown as Parameters<typeof ChatScreen>[0])}
      />,
    );
    flushEffects();
    flushRafs();
    vi.advanceTimersByTime(200);

    expect(shown.focus).not.toHaveBeenCalled();
    expect(setParams).not.toHaveBeenCalledWith({ autoFocus: undefined });
  });

  it("focuses the composer once and clears autoFocus for explicit compose triggers", () => {
    const setParams = vi.fn();
    renderToStaticMarkup(
      <ChatScreen
        {...({
          route: { params: { room: 1, autoFocus: true } },
          navigation: { navigate: vi.fn(), goBack: vi.fn(), setOptions: vi.fn(), setParams },
        } as unknown as Parameters<typeof ChatScreen>[0])}
      />,
    );
    flushEffects();
    flushRafs();
    vi.advanceTimersByTime(120);

    expect(shown.focus).toHaveBeenCalledOnce();
    expect(setParams).toHaveBeenCalledWith({ autoFocus: undefined });
  });
});
