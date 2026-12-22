import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ChatMsg } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = Record<string, unknown>;
type ListItem = { kind: string; key: string; msg?: ChatMsg };

const captured = vi.hoisted(() => ({ flatListProps: null as Props | null }));

vi.mock("expo-clipboard", () => ({ setStringAsync: vi.fn(async () => undefined) }));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Pressable: ({ children }: { children?: ReactNode }) => <button type="button">{children}</button>,
  FlatList: (props: Props & { data: ListItem[]; renderItem: (info: { item: ListItem }) => ReactNode }) => {
    captured.flatListProps = props;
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
  FadeInDown: { duration: () => undefined },
  useReducedMotion: () => true,
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/theme", () => ({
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
vi.mock("./WorkingGroup", () => ({ LiveTurns: () => <div data-testid="live-turns" /> }));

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
  });

  it("wires all scroll, drag, momentum, and content-size handlers on the inverted FlatList without MVCP while pinned", () => {
    const { flatList } = renderList();
    expect(flatList.inverted).toBe(true);
    expect(flatList.maintainVisibleContentPosition).toBeUndefined();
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

  it("keeps the newest assistant message directly behind the live working row while working", () => {
    const { flatList } = renderList({ working: true, doing: "Checking" });
    const data = flatList.data as ListItem[];
    expect(data.map((item) => item.key)).toEqual(["working", "3", "2", "1"]);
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
