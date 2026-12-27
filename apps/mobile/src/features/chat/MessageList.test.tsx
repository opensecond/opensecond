import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatMsg } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = Record<string, unknown>;
type ListItem = { kind: string; key: string; msg?: ChatMsg };

const captured = vi.hoisted(() => ({
  flashListProps: null as Props | null,
  swipeProps: [] as Props[],
  callbackDeps: new Map<unknown, readonly unknown[] | undefined>(),
  buttonPresses: new Map<string, () => void>(),
  scrollViewProps: null as Props | null,
  scrollToOffset: vi.fn(),
  scrollToIndex: vi.fn(async () => undefined),
  useCustomHooks: false,
  hookSlots: [] as unknown[],
  hookCursor: 0,
  dirty: false,
  effects: [] as { fn: () => void | (() => void); deps: unknown[] | undefined; cleanup?: () => void }[],
  effectSlots: [] as { deps: unknown[] | undefined; cleanup?: () => void }[],
  effectCursor: 0,
}));

function resetHookState() {
  for (const slot of captured.effectSlots) slot.cleanup?.();
  captured.hookSlots.length = 0;
  captured.hookCursor = 0;
  captured.dirty = false;
  captured.effects.length = 0;
  captured.effectSlots.length = 0;
  captured.effectCursor = 0;
}

function flushEffects() {
  const pending = captured.effects.splice(0, captured.effects.length);
  for (const effect of pending) {
    effect.cleanup?.();
    const nextCleanup = effect.fn();
    effect.cleanup = typeof nextCleanup === "function" ? nextCleanup : undefined;
  }
}

function depsChanged(prev: unknown[] | undefined, next: unknown[] | undefined): boolean {
  if (!prev || !next) return true;
  if (prev.length !== next.length) return true;
  return next.some((value, idx) => !Object.is(value, prev[idx]));
}

vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  const runEffect = (fn: () => void | (() => void), deps?: unknown[]) => {
    const idx = captured.effectCursor++;
    const slot = (captured.effectSlots[idx] ??= { deps: undefined });
    if (!deps || slot.deps === undefined || depsChanged(slot.deps, deps)) {
      slot.deps = deps;
      const entry = { fn, deps, cleanup: slot.cleanup };
      captured.effects.push({
        fn: () => {
          const cleanup = fn();
          slot.cleanup = typeof cleanup === "function" ? cleanup : undefined;
          return slot.cleanup;
        },
        deps,
        cleanup: entry.cleanup,
      });
    }
  };
  return {
    ...actual,
    useState: <T,>(initial: T | (() => T)) => {
      if (!captured.useCustomHooks) return actual.useState(initial);
      const idx = captured.hookCursor++;
      if (!(idx in captured.hookSlots)) {
        captured.hookSlots[idx] = typeof initial === "function" ? (initial as () => T)() : initial;
      }
      const setState = (next: T | ((prev: T) => T)) => {
        const prev = captured.hookSlots[idx] as T;
        const resolved = typeof next === "function" ? (next as (prev: T) => T)(prev) : next;
        if (!Object.is(prev, resolved)) {
          captured.hookSlots[idx] = resolved;
          captured.dirty = true;
        }
      };
      return [captured.hookSlots[idx] as T, setState];
    },
    useRef: <T,>(initial: T) => {
      if (!captured.useCustomHooks) return actual.useRef(initial);
      const idx = captured.hookCursor++;
      if (!(idx in captured.hookSlots)) {
        captured.hookSlots[idx] = { current: initial };
      }
      return captured.hookSlots[idx] as { current: T };
    },
    useMemo: <T,>(fn: () => T, deps: unknown[]) => {
      if (!captured.useCustomHooks) return actual.useMemo(fn, deps);
      const idx = captured.hookCursor++;
      const prev = captured.hookSlots[idx] as { value: T; deps: unknown[] } | undefined;
      if (!prev || depsChanged(prev.deps, deps)) {
        const value = fn();
        captured.hookSlots[idx] = { value, deps };
        return value;
      }
      return prev.value;
    },
    useCallback: <T extends (...args: never[]) => unknown>(fn: T, deps: readonly unknown[]): T => {
      captured.callbackDeps.set(fn, deps);
      if (!captured.useCustomHooks) return actual.useCallback(fn, deps);
      const idx = captured.hookCursor++;
      const prev = captured.hookSlots[idx] as { fn: T; deps: readonly unknown[] } | undefined;
      if (!prev || depsChanged(prev.deps as unknown[], deps as unknown[])) {
        captured.hookSlots[idx] = { fn, deps };
        return fn;
      }
      return prev.fn;
    },
    useEffect: (fn: () => void | (() => void), deps?: unknown[]) => {
      if (!captured.useCustomHooks) return actual.useEffect(fn, deps);
      runEffect(fn, deps);
    },
    useLayoutEffect: (fn: () => void | (() => void), deps?: unknown[]) => {
      if (!captured.useCustomHooks) return actual.useLayoutEffect(fn, deps);
      runEffect(fn, deps);
    },
  };
});

vi.mock("expo-clipboard", () => ({ setStringAsync: vi.fn(async () => undefined) }));

vi.mock("@shopify/flash-list", () => ({
  FlashList: (props: Props & { data: ListItem[]; renderItem: (info: { item: ListItem }) => ReactNode }) => {
    captured.flashListProps = props;
    if (props.ref && typeof props.ref === "object" && "current" in props.ref) {
      (props.ref as { current: unknown }).current = {
        scrollToOffset: captured.scrollToOffset,
        scrollToIndex: captured.scrollToIndex,
      };
    }
    return (
      <div data-testid="flash-list">
        {props.data.map((item) => (
          <div key={item.key} data-key={item.key}>
            {props.renderItem({ item })}
          </div>
        ))}
      </div>
    );
  },
}));

vi.mock("react-native", () => ({
  ActivityIndicator: ({ size, color }: { size?: string; color?: string }) => (
    <span data-testid="activity-indicator" data-size={size} data-color={color} />
  ),
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Pressable: ({ children, testID, onPress }: { children?: ReactNode; testID?: string; onPress?: () => void }) => (
    <button type="button" data-testid={testID} onClick={onPress}>
      {children}
    </button>
  ),
}));

vi.mock("react-native-keyboard-controller", () => ({
  KeyboardChatScrollView: ({ children, ...rest }: { children?: ReactNode } & Props) => {
    captured.scrollViewProps = rest;
    return <div>{children}</div>;
  },
  KeyboardEvents: { addListener: () => ({ remove: vi.fn() }) },
}));

vi.mock("react-native-reanimated", () => ({
  default: { View: ({ children }: { children?: ReactNode }) => <div>{children}</div> },
  FadeIn: { duration: () => undefined },
  FadeInDown: { duration: () => undefined },
  useReducedMotion: () => true,
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/theme", () => ({
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400, reducedFade: 120 },
  EASE_OUT: undefined,
  makeUpwardSettle: () => undefined,
  useTheme: () => ({
    colors: {
      surface: "#111111",
      surfaceL2: "#161616",
      surfaceL3: "#202020",
      border: "#222222",
      borderLight: "#1E1E1E",
      borderDefault: "#2A2A2A",
      bubbleMine: "#282828",
      onBubbleMine: "#FFFFFF",
      bubbleTheirs: "#171717",
      bubbleTheirsEdge: "#2A2A2A",
      accent: "#3366FF",
      done: "#22AA66",
      danger: "#DD4444",
      text: "#FFFFFF",
      textSecondary: "#BBBBBB",
      textTertiary: "#888888",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999, bubble: 22, composer: 28 },
    warm: { userBubble: "#332E27" },
  }),
}));
vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  Button: ({ label, onPress }: { label: string; onPress?: () => void }) => {
    if (onPress) captured.buttonPresses.set(label, onPress);
    return (
      <button type="button" onClick={onPress}>
        {label}
      </button>
    );
  },
  Icon: () => null,
  Loading: ({ label }: { label: string }) => <div>{label}</div>,
  Markdown: ({ text }: { text: string }) => <div data-testid="markdown-body">{text}</div>,
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));
vi.mock("@/ui/markdownParse", () => ({ copyText: (text: string) => text }));
vi.mock("./Bubbles", () => ({
  AssistantBubble: ({ messageId, text }: { messageId?: number; text: string }) => (
    <div data-testid={`assistant-${messageId ?? "none"}`}>{text}</div>
  ),
  Stamp: () => null,
  UserBubble: ({ text }: { text: string }) => <div data-testid="user-bubble">{text}</div>,
}));
vi.mock("./EventBatch", () => ({ EventBatch: ({ text }: { text: string }) => <div>{text}</div> }));
vi.mock("./ThreadUpdateRow", () => ({
  ThreadUpdateRow: ({ message }: { message: ChatMsg }) => <div data-testid={`thread-update-${message.id}`}>{message.text}</div>,
  ThreadUpdateFold: ({ id, msgs }: { id: string; msgs: readonly ChatMsg[] }) => (
    <div data-testid={`thread-update-fold-${id}`}>{`${msgs.length} finished`}</div>
  ),
}));
vi.mock("./ProposalCards", () => ({ ProposalCards: () => <div data-testid="proposal-cards" /> }));
vi.mock("./QuickReplies", () => ({
  QuickReplies: ({ replies }: { replies: readonly { label: string }[] }) => (
    <div data-testid="quick-replies">{replies.map((r) => r.label).join(",")}</div>
  ),
}));
vi.mock("./SwipeReplyRow", () => ({
  SwipeReplyRow: ({ children, ...rest }: { children?: ReactNode } & Props) => {
    captured.swipeProps.push(rest);
    return <div>{children}</div>;
  },
}));
vi.mock("./warmChat", () => ({ useWarmChat: () => false }));
vi.mock("./LivingHairBot", () => ({
  LivingHairBot: ({ name }: { name: string }) => <div data-testid="living-hair-bot">{name}</div>,
}));
vi.mock("./Welcome", () => ({ Welcome: () => <div data-testid="welcome" /> }));
vi.mock("./WorkingGroup", () => ({
  SETTLE_TOTAL_MS: 680,
  LiveTurns: () => <div data-testid="live-turns" />,
  TurnOutcomeRow: () => <div data-testid="turn-outcome" />,
}));

const { MessageList, getMessageListItemType } = await import("./MessageList");

const msg = (id: number, mine: boolean, text: string, extra: Partial<ChatMsg> = {}): ChatMsg => ({
  id,
  mine,
  text,
  time: "01:00",
  at: "2026-12-22T01:00:00.000Z",
  ...extra,
});

function renderList(overrides: Partial<Parameters<typeof MessageList>[0]> = {}) {
  const props: Parameters<typeof MessageList>[0] = {
    room: 1,
    noticer: "Assistant",
    chat: [
      msg(1, true, "First question"),
      msg(2, false, "Older answer"),
      msg(3, false, "Latest answer", { suggestedReplies: [{ label: "Sounds good" }] }),
    ],
    pending: undefined,
    delivered: true,
    working: false,
    doing: null,
    hasEarlier: false,
    onLoadEarlier: async () => undefined,
    onReply: vi.fn(),
    onRetry: vi.fn(),
    onLink: vi.fn(),
    onExplain: vi.fn(),
    onStarter: vi.fn(),
    onQuickReply: vi.fn(),
    taskStatus: () => undefined,
    keyboardOffset: 0,
    insets: { top: 64, bottom: 96 },
    ...overrides,
  };
  const html = renderToStaticMarkup(<MessageList {...props} />);
  return { html, flashList: captured.flashListProps! };
}

describe("MessageList FlashList wiring", () => {
  beforeEach(() => {
    captured.flashListProps = null;
    captured.swipeProps.length = 0;
    captured.callbackDeps.clear();
    captured.buttonPresses.clear();
    captured.scrollViewProps = null;
    captured.scrollToOffset.mockClear();
    captured.scrollToIndex.mockClear();
    captured.useCustomHooks = false;
    resetHookState();
  });

  it("keeps maintainVisibleContentPosition always mounted with frame-accurate scroll throttling", () => {
    const { flashList } = renderList();
    expect(flashList.inverted).toBe(true);
    expect(flashList.maintainVisibleContentPosition).toEqual({ disabled: false });
    expect(flashList.overrideProps).toEqual({ maintainVisibleContentPosition: { minIndexForVisible: 0 } });
    expect(flashList.scrollEventThrottle).toBe(16);
    expect(typeof flashList.getItemType).toBe("function");
    expect(typeof flashList.ItemSeparatorComponent).toBe("function");
    expect(typeof flashList.onScroll).toBe("function");
    expect(typeof flashList.onScrollBeginDrag).toBe("function");
    expect(typeof flashList.onScrollEndDrag).toBe("function");
    expect(typeof flashList.onMomentumScrollBegin).toBe("function");
    expect(typeof flashList.onMomentumScrollEnd).toBe("function");
    expect(typeof flashList.onContentSizeChange).toBe("function");
    expect(typeof flashList.onEndReached).toBe("function");
    expect(flashList.onEndReachedThreshold).toBe(1.5);
  });

  it("places the newest assistant message at index 0 with quick replies rendered on it", () => {
    const { html, flashList } = renderList();
    const data = flashList.data as ListItem[];
    expect(data.map((item) => item.key)).toEqual(["3", "2", "1"]);
    const keyExtractor = flashList.keyExtractor as (item: ListItem) => string;
    expect(data.map(keyExtractor)).toEqual(["3", "2", "1"]);
    expect(captured.swipeProps.map((p) => p.recycleKey)).toEqual([3, 2, 1]);
    expect(html).toContain('data-testid="quick-replies">Sounds good</div>');
  });

  it("keeps index 0 anchored while working and pinned so streaming updates do not jitter", () => {
    const { flashList } = renderList({ working: true, doing: "Checking" });
    const data = flashList.data as ListItem[];
    expect(data.map((item) => item.key)).toEqual(["working", "3", "2", "1"]);
    expect(flashList.overrideProps).toEqual({ maintainVisibleContentPosition: { minIndexForVisible: 0 } });
  });

  it("does not scroll back to newest during the endDrag-to-momentumBegin gap on an upward flick", () => {
    const { flashList } = renderList();
    const onScrollBeginDrag = flashList.onScrollBeginDrag as () => void;
    const onScrollEndDrag = flashList.onScrollEndDrag as (e: unknown) => void;
    const onContentSizeChange = flashList.onContentSizeChange as (w: number, h: number) => void;

    onScrollBeginDrag();
    onScrollEndDrag({
      nativeEvent: {
        contentOffset: { x: 0, y: 70 },
        contentInset: { top: 0, bottom: 0, left: 0, right: 0 },
        velocity: { x: 0, y: 1.8 },
        targetContentOffset: { x: 0, y: 480 },
      },
    });
    onContentSizeChange(390, 1400);

    expect(captured.scrollToOffset).not.toHaveBeenCalled();
  });

  it("does not scroll back to newest when content grows after a small upward drag within NEAR_NEWEST", () => {
    const { flashList } = renderList();
    const onScrollBeginDrag = flashList.onScrollBeginDrag as () => void;
    const onScrollEndDrag = flashList.onScrollEndDrag as (e: unknown) => void;
    const onContentSizeChange = flashList.onContentSizeChange as (w: number, h: number) => void;

    onScrollBeginDrag();
    onScrollEndDrag({
      nativeEvent: {
        contentOffset: { x: 0, y: 80 },
        contentInset: { top: 0, bottom: 0, left: 0, right: 0 },
        velocity: { x: 0, y: 0 },
        targetContentOffset: { x: 0, y: 80 },
      },
    });
    onContentSizeChange(390, 1400);

    expect(captured.scrollToOffset).not.toHaveBeenCalled();
  });

  it("includes liveSplit in FlashList extraData so streaming updates re-render the working row", () => {
    const first = renderList({ working: true, doing: "Thinking", liveText: "Hello" }).flashList.extraData as {
      liveSplit: unknown;
    };
    const second = renderList({ working: true, doing: "Thinking", liveText: "Hello world" }).flashList.extraData as {
      liveSplit: unknown;
    };
    expect(first.liveSplit).toBeDefined();
    expect(second.liveSplit).not.toEqual(first.liveSplit);
  });

  it("classifies all eight FlashList recycling buckets cleanly", () => {
    expect(getMessageListItemType({ kind: "pending", key: "pending" })).toBe("pending");
    expect(getMessageListItemType({ kind: "working", key: "working" })).toBe("working");
    expect(getMessageListItemType({ kind: "outcome", key: "outcome" })).toBe("outcome");
    expect(getMessageListItemType({ kind: "events", key: "10", text: "ev", ids: [10], stamp: null })).toBe("event_batch");
    expect(
      getMessageListItemType({
        kind: "groupEvent",
        key: "11",
        msg: msg(11, false, "Joined"),
        block: { kind: "member_added", text: "Joined" },
        stamp: null,
      }),
    ).toBe("group_event");
    expect(getMessageListItemType({ kind: "message", key: "1", msg: msg(1, true, "Hi"), stamp: null })).toBe("user");
    expect(getMessageListItemType({ kind: "message", key: "2", msg: msg(2, false, "Hello"), stamp: null })).toBe("assistant");
    expect(
      getMessageListItemType({
        kind: "message",
        key: "4",
        msg: msg(4, false, 'Thread "Fix cards" finished: Done', {
          event: true,
          rollup: { room: 42, task: 12, key: "K-12", title: "Fix cards", trigger: "done" },
        }),
        stamp: null,
      }),
    ).toBe("thread_update");
    expect(
      getMessageListItemType({
        kind: "threadUpdateFold",
        key: "fold-4",
        msgs: [
          msg(4, false, "One", { event: true, rollup: { room: 42, task: 12, key: "K-12", title: "One", trigger: "done" } }),
          msg(5, false, "Two", { event: true, rollup: { room: 43, task: 13, key: "K-13", title: "Two", trigger: "done" } }),
          msg(6, false, "Three", { event: true, rollup: { room: 44, task: 14, key: "K-14", title: "Three", trigger: "done" } }),
        ],
        ids: [4, 5, 6],
        stamp: null,
      }),
    ).toBe("thread_update_fold");
    expect(
      getMessageListItemType({
        kind: "message",
        key: "3",
        msg: msg(3, false, "Photo", { files: [{ id: 1, kind: "image", name: "a.png", url: "/uploads/a.png" } as never] }),
        stamp: null,
      }),
    ).toBe("media");
  });

  it("keeps renderScrollComponent referentially stable across keyboardOffset and message updates", () => {
    const first = renderList({ keyboardOffset: 0 }).flashList.renderScrollComponent as (props: Props) => ReactElement;
    expect(typeof first).toBe("function");
    expect(captured.callbackDeps.get(first)).toEqual([]);
    renderToStaticMarkup(first({}));
    expect(captured.scrollViewProps).toMatchObject({ inverted: true, offset: 0 });

    const second = renderList({
      keyboardOffset: 44,
      chat: [msg(1, true, "First"), msg(2, false, "Second")],
    }).flashList.renderScrollComponent as (props: Props) => ReactElement;
    expect(captured.callbackDeps.get(second)).toEqual([]);
    renderToStaticMarkup(second({}));
    expect(captured.scrollViewProps).toMatchObject({ inverted: true, offset: 44 });
  });

  it("shows thread origin header and anchor message without raw brief card, and filters legacy worker brief messages", () => {
    const empty = renderList({
      chat: [],
      isThread: true,
      threadOrigin: {
        roomId: 2,
        roomName: "Product",
        at: "2026-12-26T10:15:00Z",
        anchorMessage: {
          id: 50,
          room: 2,
          roomName: "Product",
          mine: true,
          text: "Original request text",
          at: "2026-12-26T10:15:00Z",
          files: [],
        },
      },
      threadBrief: "Full backlog description for the thread.",
    });
    expect(empty.flashList.ListEmptyComponent).toBeDefined();
    expect(empty.flashList.ListFooterComponent).toBeUndefined();
    const emptyHtml = renderToStaticMarkup(empty.flashList.ListEmptyComponent as ReactElement);
    expect(emptyHtml).not.toContain('data-testid="thread-brief-card"');
    expect(emptyHtml).toContain('data-testid="thread-origin-header"');
    expect(emptyHtml).toContain("Product");
    expect(emptyHtml).toContain('data-testid="thread-origin-message"');
    expect(emptyHtml).toContain("Original request text");

    const populated = renderList({
      hasEarlier: false,
      isThread: true,
      chat: [
        msg(10, false, "# T-12: Task\n\nUpdate this task's state and plan only through the MCP task/plan tools."),
        msg(11, false, "Looking at this now."),
        msg(12, true, "Can it handle typos?", { queued: true }),
      ],
      working: true,
      threadAgentName: "Sam",
      threadLiveLine: "Checking search index",
      threadOrigin: { roomId: 2, roomName: "Product", at: "2026-12-26T10:15:00Z", anchorMessage: null },
      onSendNow: vi.fn(),
    });
    const html = populated.html;
    expect(html).not.toContain("MCP task/plan tools");
    expect(html).toContain("Looking at this now.");
    expect(html).toContain('data-testid="thread-live-line"');
    expect(html).toContain("Checking search index");
    expect(html).toContain('data-testid="queued-waiting-row"');
    expect(html).toContain("Waiting for Sam to finish");
    expect(html).toContain('data-testid="queued-send-now"');
    expect(html).toContain("Send now");

    const doneView = renderList({
      isThread: true,
      working: false,
      chat: [msg(11, false, "All done.")],
      threadStatusFooter: { kind: "done", agentName: "Sam" },
    });
    expect(doneView.html).toContain('data-testid="thread-status-done"');
    expect(doneView.html).toContain("Finished");

    const stuckView = renderList({
      isThread: true,
      working: false,
      chat: [msg(11, false, "Hit an error.")],
      threadStatusFooter: { kind: "stuck", agentName: "Sam" },
      onRetryStuck: vi.fn(),
    });
    expect(stuckView.html).toContain('data-testid="thread-status-stuck"');
    expect(stuckView.html).toContain("Sam is stuck");
    expect(stuckView.html).toContain('data-testid="thread-status-retry"');

    const stoppedWithQueue = renderList({
      isThread: true,
      working: false,
      chat: [msg(12, true, "Follow up", { queued: true })],
      lastOutcome: {
        kind: "stopped",
        turn: 1,
        at: "2026-12-26T12:00:00Z",
        agentId: "sam",
        agentName: "Sam",
        partialText: "",
        detail: null,
      },
      threadStatusFooter: { kind: "stopped", agentName: "Sam" },
      onSendNow: vi.fn(),
    });
    expect(stoppedWithQueue.html).toContain("Not read yet");
    expect(stoppedWithQueue.html).not.toContain('data-testid="thread-status-stopped"');
    expect(stoppedWithQueue.html).not.toContain("Stopped by you");
  });

  it("auto-paginates via onEndReached with an in-flight guard and compact ActivityIndicator, without a manual Show earlier button", async () => {
    captured.useCustomHooks = true;
    const renderStateful = (overrides: Partial<Parameters<typeof MessageList>[0]>) => {
      let result!: ReturnType<typeof renderList>;
      for (let i = 0; i < 5; i += 1) {
        captured.hookCursor = 0;
        captured.effectCursor = 0;
        captured.dirty = false;
        result = renderList(overrides);
        if (!captured.dirty) break;
      }
      flushEffects();
      return result;
    };

    let resolveLoad!: () => void;
    const onLoadEarlier = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveLoad = resolve;
        }),
    );

    const idle = renderStateful({ hasEarlier: true, onLoadEarlier });
    expect(idle.flashList.ListFooterComponent).toBeUndefined();

    // First onEndReached starts loading; second immediate trigger is ignored by in-flight guard.
    (idle.flashList.onEndReached as () => void)();
    (idle.flashList.onEndReached as () => void)();
    expect(onLoadEarlier).toHaveBeenCalledTimes(1);

    const loadingView = renderStateful({ hasEarlier: true, onLoadEarlier });
    const footerHtml = renderToStaticMarkup(loadingView.flashList.ListFooterComponent as ReactElement);
    expect(footerHtml).toContain('data-testid="earlier-loading"');
    expect(footerHtml).toContain('data-testid="activity-indicator"');
    expect(footerHtml).not.toContain("Show earlier messages");
    expect(footerHtml).not.toContain("Retry earlier messages");

    // Guard still blocks duplicate triggers across re-renders while promise is pending.
    (loadingView.flashList.onEndReached as () => void)();
    expect(onLoadEarlier).toHaveBeenCalledTimes(1);

    resolveLoad();
    await Promise.resolve();
    await Promise.resolve();

    const settled = renderStateful({ hasEarlier: true, onLoadEarlier });
    expect(settled.flashList.ListFooterComponent).toBeUndefined();

    // No-op when hasEarlier is false, opening (chat undefined), or empty chat.
    const noMore = renderStateful({ hasEarlier: false, onLoadEarlier });
    (noMore.flashList.onEndReached as () => void)();
    const openingView = renderStateful({ hasEarlier: true, chat: undefined, onLoadEarlier });
    (openingView.flashList.onEndReached as () => void)();
    const emptyView = renderStateful({ hasEarlier: true, chat: [], onLoadEarlier });
    (emptyView.flashList.onEndReached as () => void)();
    expect(onLoadEarlier).toHaveBeenCalledTimes(1);
  });

  it("backs off on loadEarlier failure, shows Retry earlier messages, and resets on retry, room change, or prepend", async () => {
    captured.useCustomHooks = true;
    const renderStateful = (overrides: Partial<Parameters<typeof MessageList>[0]>) => {
      let result!: ReturnType<typeof renderList>;
      for (let i = 0; i < 5; i += 1) {
        captured.hookCursor = 0;
        captured.effectCursor = 0;
        captured.dirty = false;
        result = renderList(overrides);
        if (!captured.dirty) break;
      }
      flushEffects();
      return result;
    };

    let shouldFail = true;
    const onLoadEarlier = vi.fn(async () => {
      if (shouldFail) throw new Error("network down");
    });

    const baseChat = [msg(10, true, "Older"), msg(11, false, "Newer")];
    const initial = renderStateful({ room: 1, chat: baseChat, hasEarlier: true, onLoadEarlier });
    (initial.flashList.onEndReached as () => void)();
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();

    const failed = renderStateful({ room: 1, chat: baseChat, hasEarlier: true, onLoadEarlier });
    const retryHtml = renderToStaticMarkup(failed.flashList.ListFooterComponent as ReactElement);
    expect(retryHtml).toContain('data-testid="earlier-retry"');
    expect(retryHtml).toContain("Retry earlier messages");

    // Scroll events do not spin while earlierFailed is true.
    (failed.flashList.onEndReached as () => void)();
    (failed.flashList.onEndReached as () => void)();
    expect(onLoadEarlier).toHaveBeenCalledTimes(1);

    // Prepending older messages resets earlierFailed so auto-pagination resumes.
    const prepended = renderStateful({
      room: 1,
      chat: [msg(9, false, "Even older"), ...baseChat],
      hasEarlier: true,
      onLoadEarlier,
    });
    expect(prepended.flashList.ListFooterComponent).toBeUndefined();
    (prepended.flashList.onEndReached as () => void)();
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
    expect(onLoadEarlier).toHaveBeenCalledTimes(2);

    // Switching rooms also resets earlierFailed.
    const switched = renderStateful({ room: 2, chat: baseChat, hasEarlier: true, onLoadEarlier });
    expect(switched.flashList.ListFooterComponent).toBeUndefined();
    (switched.flashList.onEndReached as () => void)();
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
    expect(onLoadEarlier).toHaveBeenCalledTimes(3);

    // Manual retry recovers cleanly and hides the retry button once resolved.
    const failedAgain = renderStateful({ room: 2, chat: baseChat, hasEarlier: true, onLoadEarlier });
    renderToStaticMarkup(failedAgain.flashList.ListFooterComponent as ReactElement);
    shouldFail = false;
    captured.buttonPresses.get("Retry earlier messages")?.();
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
    expect(onLoadEarlier).toHaveBeenCalledTimes(4);

    const recovered = renderStateful({ room: 2, chat: baseChat, hasEarlier: true, onLoadEarlier });
    expect(recovered.flashList.ListFooterComponent).toBeUndefined();
  });

  it("renders a calm zero-spinner ColdOpenPreview when opening with cached roomRow metadata", () => {
    const view = renderList({
      chat: undefined,
      waiting: undefined,
      roomRow: {
        id: 7,
        kind: "ongoing",
        name: "Design",
        last: "Updated the spacing tokens",
        lastAt: "2026-12-22T01:00:00.000Z",
        lastMine: false,
      },
    });
    const emptyHtml = renderToStaticMarkup(view.flashList.ListEmptyComponent as ReactElement);
    expect(emptyHtml).toContain('data-testid="chat-cold-open-preview"');
    expect(emptyHtml).toContain('data-testid="chat-cold-open-skeleton"');
    expect(emptyHtml).toContain('data-testid="chat-cold-open-last-preview"');
    expect(emptyHtml).toContain("Updated the spacing tokens");
    expect(emptyHtml).not.toContain("Opening the chat");
    expect(emptyHtml).not.toContain('data-testid="activity-indicator"');
  });
});
