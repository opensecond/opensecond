import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MessageBlock } from "@/api";
import type {
  ActionPromptBlockData,
  BotHatchedBlockData,
  MemoryAttributionItem,
  SpawnedThreadBlockData,
} from "@opensecond/client-sync/mentionsAndActions";
import { HATCH_SUGGESTION_CHIPS } from "@opensecond/client-sync/mentionsAndActions";
import type { MentionCandidate } from "./mentions";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

interface CapturedElement {
  type: string;
  props: Record<string, unknown>;
}

const captured: CapturedElement[] = [];

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 0, right: 0, bottom: 16, left: 0 }),
}));

vi.mock("expo-clipboard", () => ({
  setStringAsync: vi.fn(async () => undefined),
}));

vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(async () => undefined),
  ImpactFeedbackStyle: { Light: "light" },
}));

vi.mock("@/log", () => ({
  inBackground: vi.fn(),
}));

const mockApiPost = vi.hoisted(() => vi.fn());
vi.mock("@/services", () => ({
  api: {
    http: {
      post: mockApiPost,
    },
  },
}));

vi.mock("@/theme", () => ({
  minTap: 44,
  monoFont: "monospace",
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
  SPRING_PRESS: { damping: 24, stiffness: 420, mass: 0.7 },
  useTheme: () => ({
    scheme: "dark",
    colors: {
      text: "#F5F2EC",
      textSecondary: "#B0ACA6",
      textTertiary: "#94908A",
      accent: "#FFB84D",
      accentSoft: "#3A2E1C",
      surface: "#141414",
      surfaceRaised: "#212121",
      surfaceL2: "#191919",
      surfaceL3: "#212121",
      border: "#2A2A2A",
      borderDefault: "#3C3C3C",
      borderLight: "#2A2A2A",
      danger: "#F87171",
      warning: "#FFB84D",
      done: "#5FC48D",
      needsYou: "#FFB84D",
      onBubbleMine: "#F5F2EC",
      statusError: "#F87171",
      statusErrorBg: "#311B1B",
      statusErrorText: "#FCA5A5",
      statusWarning: "#FFB84D",
      statusWarningBg: "#3A2E1C",
      statusWarningText: "#FFD58E",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, bubble: 22, pill: 999 },
    warm: {
      sun: "#FFB84D",
      sunPressed: "#E6A23C",
      sunInk: "#1B1712",
      work: "#7CC4F8",
      mintBg: "#182320",
      mintLine: "rgba(127,217,174,0.20)",
      mintInk: "#A9E8CB",
      userBubble: "#2E2E2E",
    },
    type: {
      largeTitle: { fontSize: 30, lineHeight: 36, fontWeight: "700" },
      title: { fontSize: 22, lineHeight: 28, fontWeight: "700" },
      headline: { fontSize: 17, lineHeight: 22, fontWeight: "600" },
      body: { fontSize: 17, lineHeight: 22, fontWeight: "400" },
      chat: { fontSize: 16, lineHeight: 22.5, fontWeight: "400" },
      callout: { fontSize: 15, lineHeight: 20, fontWeight: "400" },
      footnote: { fontSize: 13, lineHeight: 18, fontWeight: "400" },
      caption: { fontSize: 12, lineHeight: 16, fontWeight: "400" },
    },
  }),
}));

vi.mock("react-native-reanimated", () => ({
  default: {
    View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  },
  FadeIn: { duration: () => undefined },
  useReducedMotion: () => true,
}));

vi.mock("react-native-svg", () => {
  const noop = () => null;
  return {
    default: noop,
    Svg: noop,
    Circle: noop,
    Defs: noop,
    Ellipse: noop,
    G: noop,
    LinearGradient: noop,
    Path: noop,
    RadialGradient: noop,
    Stop: noop,
  };
});

vi.mock("react-native", () => {
  const flattenStyle = (style: unknown): Record<string, unknown> | undefined => {
    if (!style) return undefined;
    if (Array.isArray(style)) {
      return Object.assign({}, ...(style.flat(Infinity) as unknown[]).filter(Boolean));
    }
    return style as Record<string, unknown>;
  };

  const makeHost = (tag: string) => {
    const Host = ({ children, ...props }: { children?: ReactNode } & Record<string, unknown>) => {
      captured.push({ type: tag, props: { ...props, children } });
      const resolvedStyle =
        typeof props.style === "function"
          ? flattenStyle((props.style as (state: { pressed: boolean }) => unknown)({ pressed: false }))
          : flattenStyle(props.style);
      return (
        <div
          data-tag={tag}
          data-testid={props.testID as string | undefined}
          data-color={resolvedStyle?.color as string | undefined}
          data-min-height={resolvedStyle?.minHeight as number | undefined}
          data-max-height={resolvedStyle?.maxHeight as number | undefined}
          data-keyboard={props.keyboardShouldPersistTaps as string | undefined}
        >
          {children}
        </div>
      );
    };
    Host.displayName = `Mock${tag}`;
    return Host;
  };

  return {
    ActivityIndicator: makeHost("ActivityIndicator"),
    KeyboardAvoidingView: makeHost("KeyboardAvoidingView"),
    Linking: { openURL: vi.fn(async () => undefined) },
    Modal: ({ visible, children }: { visible?: boolean; children?: ReactNode }) => (visible ? <div>{children}</div> : null),
    Platform: { OS: "ios" },
    Pressable: makeHost("Pressable"),
    ScrollView: makeHost("ScrollView"),
    StyleSheet: { hairlineWidth: 1, create: <T,>(s: T) => s },
    Text: makeHost("Text"),
    TextInput: makeHost("TextInput"),
    View: makeHost("View"),
  };
});

vi.mock("@/ui", async () => {
  const actualChip = await vi.importActual<typeof import("@/ui/AgentMentionChip")>("@/ui/AgentMentionChip");
  const cast = await vi.importActual<typeof import("@/ui/cast")>("@/ui/cast");
  const { Markdown } = await import("@/ui/Markdown");
  return {
    ...actualChip,
    ...cast,
    Face: () => null,
    Icon: ({ name }: { name: string }) => <span data-icon={name} />,
    Markdown,
    MentionAvatar: ({ name }: { name: string }) => <span data-avatar={name} />,
    TeammateAvatar: ({ name }: { name: string }) => <span data-teammate-avatar={name} />,
    Text: ({ children, testID, style }: { children?: ReactNode; testID?: string; style?: unknown }) => {
      const styleObj = Array.isArray(style)
        ? Object.assign({}, ...(style.flat(Infinity) as unknown[]).filter(Boolean))
        : ((style as Record<string, unknown> | undefined) ?? undefined);
      return (
        <span data-testid={testID} data-color={styleObj?.color as string | undefined}>
          {children}
        </span>
      );
    },
  };
});

vi.mock("@/features/files/ServerImage", () => ({ ServerImage: () => null }));
vi.mock("./warmChat", () => ({ useWarmChat: () => true }));
vi.mock("./TraceRow", () => ({ TraceRow: () => null }));
vi.mock("./Attachments", () => ({ Attachments: () => null }));
vi.mock("./QuoteView", () => ({ QuoteView: () => null }));
vi.mock("./RefChips", () => ({ RefChips: () => null }));
vi.mock("./ThreadUpdateRow", () => ({ ThreadUpdateRow: () => null }));
vi.mock("./AnchorThreadLine", () => ({ AnchorThreadLine: () => null }));
vi.mock("./DelegationGroupCard", () => ({ DelegationGroupCard: () => null }));
vi.mock("./chatCard", () => ({ chatInk: () => ({ card: "#1E1C19", card2: "#282522", line: "#333", line2: "#444" }) }));
vi.mock("@/features/agents/spaceTeammates", () => ({ avatarTileBg: () => "#222" }));

const { MentionList } = await import("./MentionList");
const { HatchBotSheet } = await import("./HatchBotSheet");
const { MoveDeviceSheet } = await import("./MoveDeviceSheet");
const { ActionPromptBlockView, BotHatchedBlockView, MemoryAttributionLine, SpawnedThreadBlockView } = await import("./Phase3Blocks");
const { AssistantBubble } = await import("./Bubbles");

describe("MentionList scrollable 60+ bots and pinned + New bot", () => {
  beforeEach(() => {
    captured.length = 0;
  });

  it("renders all 65 candidates without capping at 6, uses 44px rows, bounded ScrollView, colored @Name, and pinned + New bot footer", () => {
    const items: MentionCandidate[] = Array.from({ length: 65 }, (_, i) => ({
      id: `bot-${i}`,
      name: `Bot ${i}`,
      kind: "agent",
      here: i < 40,
      handle: `Bot-${i}`,
    }));
    const onPick = vi.fn();
    const onNewBot = vi.fn();

    const html = renderToStaticMarkup(<MentionList items={items} onPick={onPick} onNewBot={onNewBot} />);

    // All 65 bots rendered (no .slice(0, 6) cap)
    expect(html).toContain('data-testid="mention-candidate-bot-0"');
    expect(html).toContain('data-testid="mention-candidate-bot-39"');
    expect(html).toContain('data-testid="mention-candidate-bot-40"');
    expect(html).toContain('data-testid="mention-candidate-bot-64"');
    expect(html).toContain("@Bot 0");
    expect(html).toContain("@Bot 64");

    // Bounded ScrollView with keyboardShouldPersistTaps="always"
    expect(html).toContain('data-testid="mention-list-scroll"');
    expect(html).toContain('data-keyboard="always"');
    expect(html).toContain('data-max-height="264"');

    // Crisp 44px minimum row height
    const candidateRows = captured.filter(
      (el) => el.type === "Pressable" && typeof el.props.testID === "string" && el.props.testID.startsWith("mention-candidate-"),
    );
    expect(candidateRows).toHaveLength(65);
    const firstStyle = (candidateRows[0]!.props.style as (state: { pressed: boolean }) => unknown[])({ pressed: false }).flat(Infinity);
    expect(firstStyle).toEqual(expect.arrayContaining([expect.objectContaining({ minHeight: 44 })]));

    // Pinned + New bot footer fires callback
    expect(html).toContain('data-testid="mobile-mention-new-bot-btn"');
    expect(html).toContain("+ New bot");
    const newBotBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-mention-new-bot-btn");
    expect(newBotBtn).toBeDefined();
    (newBotBtn!.props.onPress as () => void)();
    expect(onNewBot).toHaveBeenCalledTimes(1);

    // Footer is outside ScrollView
    expect(html.indexOf('data-testid="mobile-mention-new-bot-btn"')).toBeGreaterThan(html.indexOf('data-testid="mention-list-scroll"'));
  });

  it("still renders + New bot when items are empty", () => {
    const html = renderToStaticMarkup(<MentionList items={[]} onPick={vi.fn()} onNewBot={vi.fn()} />);
    expect(html).toContain('data-testid="mobile-mention-new-bot-btn"');
    expect(html).not.toContain('data-testid="mention-list-scroll"');
  });
});

describe("HatchBotSheet zero-form flow", () => {
  beforeEach(() => {
    captured.length = 0;
    mockApiPost.mockReset();
  });

  it("renders heading, 3 starter chips, input, and submit button", () => {
    const html = renderToStaticMarkup(<HatchBotSheet visible onClose={vi.fn()} />);
    expect(html).toContain("What should your new bot do?");
    expect(html).toContain('data-testid="mobile-hatch-bot-input"');
    expect(html).toContain('data-testid="mobile-hatch-bot-submit"');
    expect(HATCH_SUGGESTION_CHIPS.length).toBeGreaterThanOrEqual(3);
    for (const chip of HATCH_SUGGESTION_CHIPS.slice(0, 3)) {
      expect(html).toContain(chip);
    }
  });

  it("renders inline hatched bot preview with Connect, Open chat, and Later actions", () => {
    const hatched: BotHatchedBlockData = {
      kind: "bot_hatched",
      agentId: "ci-watch",
      name: "CI Watcher",
      purpose: "Summarizes failing builds and links logs.",
      dmRoomId: 42,
      suggestedConnector: "github",
    };
    const onConnect = vi.fn();
    const onOpenChat = vi.fn();
    const onLater = vi.fn();
    const onClose = vi.fn();

    const html = renderToStaticMarkup(
      <HatchBotSheet visible onClose={onClose} initialHatched={hatched} onConnect={onConnect} onOpenChat={onOpenChat} onLater={onLater} />,
    );

    expect(html).toContain('data-testid="mobile-hatch-bot-preview"');
    expect(html).toContain("CI Watcher");
    expect(html).toContain("Summarizes failing builds and links logs.");
    expect(html).toContain("Connect");
    expect(html).toContain("Open chat");
    expect(html).toContain("Later");

    const connectBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-hatch-bot-connect");
    const openChatBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-hatch-bot-open-chat");
    const laterBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-hatch-bot-later");

    (connectBtn!.props.onPress as () => void)();
    (openChatBtn!.props.onPress as () => void)();
    (laterBtn!.props.onPress as () => void)();

    expect(onConnect).toHaveBeenCalledWith(hatched);
    expect(onOpenChat).toHaveBeenCalledWith(hatched);
    expect(onLater).toHaveBeenCalledWith(hatched);
  });
});

describe("MoveDeviceSheet", () => {
  beforeEach(() => {
    captured.length = 0;
  });

  it("lists Cloud (Always on) and runner devices with liveness labels and confirmation feedback", () => {
    const onMoveDevice = vi.fn();
    const html = renderToStaticMarkup(
      <MoveDeviceSheet
        visible
        threadId={7}
        currentDevice="server"
        onClose={vi.fn()}
        onMoveDevice={onMoveDevice}
        initialConfirmation="Session moved to Studio Mac"
        devices={[
          { id: "mac-studio", label: "Studio Mac", online: true },
          { id: "linux-box", label: "Workstation", online: false, lastSeenLabel: "2h ago" },
        ]}
      />,
    );

    expect(html).toContain("Move this session to…");
    expect(html).toContain("Cloud (Always on)");
    expect(html).toContain("Studio Mac");
    expect(html).toContain("On now");
    expect(html).toContain("Workstation");
    expect(html).toContain("Off · 2h ago");
    expect(html).toContain('data-testid="mobile-move-device-confirmation"');
    expect(html).toContain("Session moved to Studio Mac");

    const macBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-move-device-option-mac-studio");
    expect(macBtn).toBeDefined();
    (macBtn!.props.onPress as () => void)();
    expect(onMoveDevice).toHaveBeenCalledWith("mac-studio");
  });
});

describe("Phase3Blocks and Bubbles integration", () => {
  beforeEach(() => {
    captured.length = 0;
  });

  it("renders open and resolved action_prompt blocks", () => {
    const openBlock: ActionPromptBlockData = {
      kind: "action_prompt",
      prompt: "Archive the finished sprint?",
      actions: [
        { id: "archive", label: "Archive", style: "primary" },
        { id: "keep", label: "Keep open", style: "secondary" },
      ],
    };
    const onAction = vi.fn();
    const openHtml = renderToStaticMarkup(<ActionPromptBlockView block={openBlock} messageId={11} onAction={onAction} />);
    expect(openHtml).toContain('data-testid="mobile-action-prompt-block"');
    expect(openHtml).toContain("Archive the finished sprint?");
    expect(openHtml).toContain("Archive");
    expect(openHtml).toContain("Keep open");

    const archiveBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-action-prompt-btn-archive");
    (archiveBtn!.props.onPress as () => void)();
    expect(onAction).toHaveBeenCalledWith(openBlock, "archive", "Archive", 11);

    const resolvedHtml = renderToStaticMarkup(
      <ActionPromptBlockView
        block={{ ...openBlock, resolvedActionId: "archive", resolvedLabel: "Archive" }}
        messageId={11}
        onAction={onAction}
      />,
    );
    expect(resolvedHtml).toContain('data-testid="mobile-action-prompt-resolved"');
    expect(resolvedHtml).toContain("Archive");
  });

  it("renders spawned_thread block and handles tap", () => {
    const block: SpawnedThreadBlockData = {
      kind: "spawned_thread",
      threadId: 99,
      title: "Fix mobile CI",
      status: "running",
      agentName: "Coder",
      summary: "Checking failing snapshot tests.",
    };
    const onOpenThread = vi.fn();
    const html = renderToStaticMarkup(<SpawnedThreadBlockView block={block} onOpenThread={onOpenThread} />);
    expect(html).toContain('data-testid="mobile-spawned-thread-block"');
    expect(html).toContain("On it, in its own thread");
    expect(html).toContain("Fix mobile CI");
    expect(html).toContain("Coder · running");

    const card = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-spawned-thread-block");
    (card!.props.onPress as () => void)();
    expect(onOpenThread).toHaveBeenCalledWith(99);
  });

  it("renders bot_hatched block and fires Connect/Open chat/Later handlers", () => {
    const block: BotHatchedBlockData = {
      kind: "bot_hatched",
      agentId: "inbox-bot",
      name: "Inbox Helper",
      purpose: "Triages daily emails.",
      suggestedConnector: "gmail",
    };
    const onConnect = vi.fn();
    const onOpenChat = vi.fn();
    const onLater = vi.fn();
    const html = renderToStaticMarkup(
      <BotHatchedBlockView block={block} onConnect={onConnect} onOpenChat={onOpenChat} onLater={onLater} />,
    );
    expect(html).toContain('data-testid="mobile-bot-hatched-block"');
    expect(html).toContain("Inbox Helper");
    expect(html).toContain("Triages daily emails.");
    expect(html).toContain("Suggested: connect gmail");

    const connectBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-bot-hatched-connect");
    const openBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-bot-hatched-open-chat");
    const laterBtn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-bot-hatched-later");
    (connectBtn!.props.onPress as () => void)();
    (openBtn!.props.onPress as () => void)();
    (laterBtn!.props.onPress as () => void)();
    expect(onConnect).toHaveBeenCalledWith(block);
    expect(onOpenChat).toHaveBeenCalledWith(block);
    expect(onLater).toHaveBeenCalledWith(block);
  });

  it("renders tappable MemoryAttributionLine only when attributions are non-empty", () => {
    expect(renderToStaticMarkup(<MemoryAttributionLine items={[]} />)).toBe("");

    const items: MemoryAttributionItem[] = [{ roomId: 7, label: "Launch thread", snippet: "Ship on Friday." }];
    const onPress = vi.fn();
    const html = renderToStaticMarkup(<MemoryAttributionLine items={items} onPress={onPress} />);
    expect(html).toContain('data-testid="mobile-memory-attribution-line"');
    expect(html).toContain("Remembered from Launch thread");

    const btn = captured.find((el) => el.type === "Pressable" && el.props.testID === "mobile-memory-attribution-line");
    (btn!.props.onPress as () => void)();
    expect(onPress).toHaveBeenCalledWith(items);
  });

  it("renders action_prompt, spawned_thread, bot_hatched blocks and recalledFrom line inside AssistantBubble", () => {
    const blocks = [
      {
        kind: "action_prompt",
        payload: {
          prompt: "Send the summary?",
          actions: [
            { id: "send", label: "Send" },
            { id: "skip", label: "Skip" },
          ],
        },
      },
      {
        kind: "spawned_thread",
        payload: { threadId: 55, title: "Draft release notes", status: "running" },
      },
      {
        kind: "bot_hatched",
        payload: { agentId: "notes-bot", name: "Notes Bot", purpose: "Captures meeting notes." },
      },
    ] as unknown as MessageBlock[];

    const recalledFrom: MemoryAttributionItem[] = [{ roomId: 12, label: "Planning notes" }];
    const html = renderToStaticMarkup(
      <AssistantBubble
        messageId={202}
        at="2026-12-31T10:00:00Z"
        text="Here is what I started for you."
        blocks={blocks}
        recalledFrom={recalledFrom}
        onLink={vi.fn()}
        taskStatus={() => undefined}
        onOpenThread={vi.fn()}
        onActionPrompt={vi.fn()}
        onConnectHatchedBot={vi.fn()}
        onOpenHatchedBotChat={vi.fn()}
        onDismissHatchedBot={vi.fn()}
        onPressMemoryAttribution={vi.fn()}
      />,
    );

    expect(html).toContain('data-testid="mobile-action-prompt-block"');
    expect(html).toContain('data-testid="mobile-spawned-thread-block"');
    expect(html).toContain('data-testid="mobile-bot-hatched-block"');
    expect(html).toContain('data-testid="mobile-memory-attribution-line"');
    expect(html).toContain("Remembered from Planning notes");
  });
});
