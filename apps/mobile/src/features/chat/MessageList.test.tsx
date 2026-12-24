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
  flatListProps: null as Props | null,
  scrollToOffset: vi.fn(),
}));

vi.mock("expo-clipboard", () => ({ setStringAsync: vi.fn(async () => undefined) }));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Pressable: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
  FlatList: (props: Props & { data: ListItem[]; renderItem: (info: { item: ListItem }) => ReactNode }) => {
    captured.flatListProps = props;
    if (props.ref && typeof props.ref === "object" && "current" in props.ref) {
      (props.ref as { current: unknown }).current = { scrollToOffset: captured.scrollToOffset };
    }
    return (
      <div data-testid="flat-list">
        {props.data.map((item) => (
          <div key={item.key} data-key={item.key}>
            {props.renderItem({ item })}
          </div>
        ))}
      </div>
    );
  },
}));

vi.mock("react-native-keyboard-controller", () => ({
  KeyboardChatScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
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
    colors: { surface: "#111111", border: "#222222", accent: "#3366FF" },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16 },
  }),
}));
vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  Button: ({ label }: { label: string }) => <button type="button">{label}</button>,
  Icon: () => null,
  Loading: ({ label }: { label: string }) => <div>{label}</div>,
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
vi.mock("./ProposalCards", () => ({ ProposalCards: () => <div data-testid="proposal-cards" /> }));
vi.mock("./QuickReplies", () => ({
  QuickReplies: ({ replies }: { replies: readonly { label: string }[] }) => (
    <div data-testid="quick-replies">{replies.map((r) => r.label).join(",")}</div>
  ),
}));
vi.mock("./SwipeReplyRow", () => ({ SwipeReplyRow: ({ children }: { children?: ReactNode }) => <div>{children}</div> }));
vi.mock("./warmChat", () => ({ useWarmChat: () => false }));
vi.mock("./Welcome", () => ({ Welcome: () => <div data-testid="welcome" /> }));
vi.mock("./WorkingGroup", () => ({
  LiveTurns: () => <div data-testid="live-turns" />,
  TurnOutcomeRow: () => <div data-testid="turn-outcome" />,
}));

const { MessageList } = await import("./MessageList");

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
  return { html, flatList: captured.flatListProps! };
}

describe("MessageList scroll wiring", () => {
  beforeEach(() => {
    captured.flatListProps = null;
    captured.scrollToOffset.mockClear();
  });

  it("keeps maintainVisibleContentPosition always mounted with frame-accurate scroll throttling", () => {
    const { flatList } = renderList();
    expect(flatList.inverted).toBe(true);
    expect(flatList.maintainVisibleContentPosition).toEqual({ minIndexForVisible: 0 });
    expect(flatList.scrollEventThrottle).toBe(16);
    expect(typeof flatList.onScroll).toBe("function");
    expect(typeof flatList.onScrollBeginDrag).toBe("function");
    expect(typeof flatList.onScrollEndDrag).toBe("function");
    expect(typeof flatList.onMomentumScrollBegin).toBe("function");
    expect(typeof flatList.onMomentumScrollEnd).toBe("function");
    expect(typeof flatList.onContentSizeChange).toBe("function");
  });

  it("places the newest assistant message at index 0 with quick replies rendered on it", () => {
    const { html, flatList } = renderList();
    const data = flatList.data as ListItem[];
    expect(data.map((item) => item.key)).toEqual(["3", "2", "1"]);
    expect(html).toContain('data-testid="quick-replies">Sounds good</div>');
  });

  it("keeps index 0 anchored while working and pinned so streaming updates do not jitter", () => {
    const { flatList } = renderList({ working: true, doing: "Checking" });
    const data = flatList.data as ListItem[];
    expect(data.map((item) => item.key)).toEqual(["working", "3", "2", "1"]);
    expect(flatList.maintainVisibleContentPosition).toEqual({ minIndexForVisible: 0 });
  });

  it("does not scroll back to newest during the endDrag-to-momentumBegin gap on an upward flick", () => {
    const { flatList } = renderList();
    const onScrollBeginDrag = flatList.onScrollBeginDrag as () => void;
    const onScrollEndDrag = flatList.onScrollEndDrag as (e: unknown) => void;
    const onContentSizeChange = flatList.onContentSizeChange as (w: number, h: number) => void;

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
    const { flatList } = renderList();
    const onScrollBeginDrag = flatList.onScrollBeginDrag as () => void;
    const onScrollEndDrag = flatList.onScrollEndDrag as (e: unknown) => void;
    const onContentSizeChange = flatList.onContentSizeChange as (w: number, h: number) => void;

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

  it("includes liveSplit in FlatList extraData so streaming updates re-render the working row", () => {
    const first = renderList({ working: true, doing: "Thinking", liveText: "Hello" }).flatList.extraData as {
      liveSplit: unknown;
    };
    const second = renderList({ working: true, doing: "Thinking", liveText: "Hello world" }).flatList.extraData as {
      liveSplit: unknown;
    };
    expect(first.liveSplit).toBeDefined();
    expect(second.liveSplit).not.toEqual(first.liveSplit);
  });
});
