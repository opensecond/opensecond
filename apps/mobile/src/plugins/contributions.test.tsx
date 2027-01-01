import {
  CONTRIBUTION_POINT_AVATAR_DECORATORS,
  CONTRIBUTION_POINT_MESSAGE_DECORATORS,
  CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES,
  createClientKernel,
  type AvatarDecoratorContribution,
  type ClientPlugin,
  type MessageDecoratorContribution,
  type RoomViewOverrideContribution,
} from "@opensecond/client-kernel";
import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { HomeRow } from "@/features/team/model";
import { setLogSink, type LogSink } from "@/log";
import type { MobileAvatarDecoratorContext, MobileMessageDecoratorContext, MobileRoomViewOverrideContext } from "./contributions";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type MockProps = {
  children?: ReactNode;
  testID?: string;
  accessibilityLabel?: string;
  onPress?: () => void;
} & Record<string, unknown>;

const pressHandlers = new Map<string, () => void>();

vi.mock("expo-clipboard", () => ({ setStringAsync: vi.fn(async () => undefined) }));
vi.mock("expo-haptics", () => ({
  impactAsync: vi.fn(async () => undefined),
  notificationAsync: vi.fn(async () => undefined),
  ImpactFeedbackStyle: { Light: "Light" },
  NotificationFeedbackType: { Success: "Success" },
}));
vi.mock("react-native", () => ({
  AccessibilityInfo: { announceForAccessibility: vi.fn() },
  ActivityIndicator: () => <span data-spinner="true" />,
  Alert: { alert: vi.fn() },
  Animated: {
    Value: class {
      interpolate() {
        return "0%";
      }
      setValue() {}
    },
    timing: () => ({ start: () => undefined, stop: () => undefined }),
    View: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  },
  Easing: { linear: (v: number) => v },
  Linking: { openURL: vi.fn(async () => undefined) },
  Platform: { OS: "ios", Version: "26" },
  StyleSheet: { create: <T,>(s: T) => s, hairlineWidth: 0.5 },
  View: ({ children, testID, accessibilityLabel }: MockProps) => (
    <div data-testid={testID} aria-label={accessibilityLabel}>
      {children}
    </div>
  ),
  ScrollView: ({ children, testID }: MockProps) => <div data-testid={testID}>{children}</div>,
  TextInput: ({ testID }: MockProps) => <input data-testid={testID} />,
  Pressable: ({ children, testID, accessibilityLabel, onPress }: MockProps) => {
    if (testID && onPress) pressHandlers.set(testID, onPress);
    return (
      <button type="button" data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </button>
    );
  },
  Text: ({ children, testID }: MockProps) => <span data-testid={testID}>{children}</span>,
}));
vi.mock("react-native-reanimated", () => ({
  default: { View: ({ children }: { children?: ReactNode }) => <div>{children}</div> },
  useAnimatedStyle: (fn: () => unknown) => fn(),
  useReducedMotion: () => true,
  useSharedValue: (v: number) => ({ value: v }),
  withSequence: (a: number) => a,
  withTiming: (v: number) => v,
}));
vi.mock("react-native-svg", () => ({
  default: ({ children, testID }: MockProps) => <svg data-testid={testID}>{children}</svg>,
  Svg: ({ children, testID }: MockProps) => <svg data-testid={testID}>{children}</svg>,
  Circle: () => null,
  Defs: () => null,
  Ellipse: () => null,
  G: () => null,
  Line: () => null,
  LinearGradient: () => null,
  Path: () => null,
  RadialGradient: () => null,
  Rect: () => null,
  Stop: () => null,
  Text: () => null,
}));
vi.mock("@/theme", () => ({
  minTap: 44,
  monoFont: "monospace",
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
  SPRING_PRESS: { damping: 24, stiffness: 420, mass: 0.7 },
  useTheme: () => ({
    scheme: "light",
    colors: {
      text: "#1B1712",
      textSecondary: "#645B50",
      textTertiary: "#706659",
      accent: "#E0501E",
      accentSoft: "#FDECE6",
      onAccent: "#FFFFFF",
      surface: "#FFFFFF",
      surfaceRaised: "#F4F0E9",
      surfaceL3: "#F5F0E7",
      background: "#F8F6F2",
      border: "#E7E1D7",
      borderLight: "#F0EBE3",
      borderDefault: "#E7E1D7",
      danger: "#C4382A",
      done: "#1E7F4F",
      needsYou: "#9A5B00",
      onBubbleMine: "#111111",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, bubble: 22, pill: 999 },
    borderWidth: 0.5,
    type: {
      largeTitle: { fontSize: 30, lineHeight: 36, fontWeight: "700" },
      title: { fontSize: 22, lineHeight: 28, fontWeight: "700" },
      headline: { fontSize: 17, lineHeight: 22, fontWeight: "600" },
      body: { fontSize: 17, lineHeight: 22, fontWeight: "400" },
      chat: { fontSize: 14.5, lineHeight: 22, fontWeight: "400" },
      callout: { fontSize: 15, lineHeight: 20, fontWeight: "400" },
      footnote: { fontSize: 13, lineHeight: 18, fontWeight: "400" },
      caption: { fontSize: 12, lineHeight: 16, fontWeight: "400" },
    },
    warm: {
      paper: "#FFFFFF",
      userBubble: "#EEE8DD",
      sun: "#FFB84D",
      sunPressed: "#FFA92B",
      sunInk: "#1B1712",
      sunSoft: "#FFEFD6",
      sunFill: "#FFF6E4",
      sunLine: "rgba(224, 148, 30, 0.42)",
      waitingInk: "#1B1712",
      work: "#2F7FCB",
      okDot: "#3BA56E",
      ringNeeds: "#FFB84D",
      ringMoving: "#3BA56E",
      ringUpNext: "rgba(40, 28, 12, 0.20)",
      ringTrack: "#E7E1D7",
      chipBg: "#F4F0E9",
      chipSelectedBg: "#FFE9C2",
      chipSelectedInk: "#8A5200",
      mintBg: "#E9F7F0",
      mintLine: "rgba(31, 122, 77, 0.18)",
      mintInk: "#17603C",
      circle: 44,
    },
  }),
}));
vi.mock("@/ui", async () => {
  const { Markdown } = await import("@/ui/Markdown");
  const { StageTag } = await import("@/ui/StageTag");
  const { HOLD_CONFIRM_MS, holdProgress, holdRemainingLabel, isHoldComplete, shortHoldMessage } = await import("@/ui/holdConfirm");
  const stub = (name: string) =>
    function Stub({ children, testID }: { children?: ReactNode; testID?: string }) {
      return (
        <div data-stub={name} data-testid={testID}>
          {children}
        </div>
      );
    };
  return {
    ActionSheet: stub("ActionSheet"),
    AgentMentionChip: ({ name, testID }: { name: string; testID?: string }) => <span data-testid={testID}>@{name}</span>,
    Button: stub("Button"),
    Card: stub("Card"),
    Chip: stub("Chip"),
    Face: () => null,
    GroupAvatar: stub("GroupAvatar"),
    HOLD_CONFIRM_MS,
    HoldToConfirmButton: stub("HoldToConfirmButton"),
    Icon: ({ name }: { name: string }) => <i data-icon={name} />,
    Markdown,
    MintUndoStrip: stub("MintUndoStrip"),
    NeedsYouHeader: stub("NeedsYouHeader"),
    Segmented: stub("Segmented"),
    Sheet: stub("Sheet"),
    StageTag,
    TeammateAvatar: ({ name }: { name?: string }) => <span data-avatar={name} />,
    Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
    UNDO_WINDOW_MS: 5_000,
    formatWaitingMinutes: () => ({ label: "Waiting <1 min", aged: false }),
    holdProgress,
    holdRemainingLabel,
    isHoldComplete,
    shortHoldMessage,
  };
});
vi.mock("@/features/files/ServerImage", () => ({ ServerImage: () => null }));
vi.mock("@/features/chat/warmChat", () => ({ useWarmChat: () => true }));
vi.mock("@/features/chat/TraceRow", () => ({ TraceRow: () => null }));
vi.mock("@/features/chat/Attachments", () => ({ Attachments: () => null }));
vi.mock("@/features/chat/QuoteView", () => ({ QuoteView: () => null }));
vi.mock("@/features/chat/RefChips", () => ({ RefChips: () => null }));
vi.mock("@/features/chat/ThreadUpdateRow", () => ({ ThreadUpdateRow: () => null }));
vi.mock("@/features/chat/AnchorThreadLine", () => ({ AnchorThreadLine: () => null }));
vi.mock("@/features/chat/DelegationGroupCard", () => ({ DelegationGroupCard: () => null }));
vi.mock("@/features/chat/chatCard", () => ({ chatInk: () => "#111111" }));
vi.mock("@/features/agents/spaceTeammates", () => ({ avatarTileBg: () => "#EEEEEE" }));

const { matchAvatarDecorators, matchMessageDecorators, matchRoomViewOverride, renderIsolatedContribution, resolveAvatarDecoratorBadge } =
  await import("./contributions");
const { getMobileHostUiPrimitives, useMobileHostUiKit } = await import("./mobileHostUiKit");
const { AssistantBubble, UserBubble } = await import("@/features/chat/Bubbles");
const { HomeRowView } = await import("@/features/team/HomeParts");
const uiBarrel = await import("@/ui");
const uiHold = await import("@/ui/HoldToConfirmButton");
const uiMint = await import("@/ui/MintUndoStrip");
const uiHeader = await import("@/ui/NeedsYouHeader");
const uiStage = await import("@/ui/StageTag");
const legacyHold = await import("@/features/needsYou/HoldToConfirmButton");
const legacyMint = await import("@/features/needsYou/MintUndoStrip");
const legacyHeader = await import("@/features/needsYou/NeedsYouHeader");

let prevSink: LogSink | null = null;
afterEach(() => {
  pressHandlers.clear();
  if (prevSink) {
    setLogSink(prevSink);
    prevSink = null;
  }
});

function makeRow(extra: Partial<HomeRow> = {}): HomeRow {
  return {
    key: "teammate:5",
    room: 5,
    name: "Juniper",
    kind: "teammate",
    role: "coder",
    agentId: "juniper",
    icon: null,
    state: "idle",
    preview: "Ready to review",
    waiting: 0,
    waitingPreview: null,
    unread: 0,
    lastAt: null,
    space: 1,
    ...extra,
  };
}

describe("Mobile Phase 3 contribution sockets", () => {
  it("resolves roomViewOverrides by priority and fault-isolates broken matchers and renderers", () => {
    const kernel = createClientKernel({ platform: "mobile" });
    const plugin: ClientPlugin = {
      manifest: {
        id: "board-ext",
        name: "Board Ext",
        version: "0.1.0",
        description: "Test room view override",
        platforms: ["mobile"],
        capabilities: ["ui_slots"],
      },
      setup(ctx) {
        const broken: RoomViewOverrideContribution<MobileRoomViewOverrideContext, ReactNode> = {
          id: "broken",
          matches() {
            throw new Error("boom in matcher");
          },
          renderBody() {
            return <div>never</div>;
          },
        };
        const board: RoomViewOverrideContribution<MobileRoomViewOverrideContext, ReactNode> = {
          id: "board",
          defaultMode: "board",
          modes: [
            { id: "board", label: "Board" },
            { id: "chat", label: "Chat" },
          ],
          matches(c) {
            return c.roomId === 99;
          },
          renderBody(c, mode) {
            return mode === "board" ? <div data-testid={`board-${c.roomId}`}>Board View</div> : null;
          },
        };
        ctx.registerContribution(CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES, "broken", broken, 100);
        ctx.registerContribution(CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES, "board", board, 50);
      },
    };
    kernel.registerPlugin(plugin);

    const entries = kernel.resolveRoomViewOverrides<MobileRoomViewOverrideContext, ReactNode>();
    const ctx = {
      roomId: 99,
      room: undefined,
      spaceId: 1,
      topInset: 80,
      bottomInset: 60,
      isThread: false,
      isNewThread: false,
      emberLiteActive: false,
      navigation: {} as MobileRoomViewOverrideContext["navigation"],
      routeParams: { room: 99 },
    };

    const matched = matchRoomViewOverride(entries, ctx);
    expect(matched?.id).toBe("board");

    const boardHtml = renderToStaticMarkup(
      renderIsolatedContribution(matched!.pluginId, "room-view-override:board", () =>
        matched!.value.renderBody(ctx, "board"),
      ) as ReactElement,
    );
    expect(boardHtml).toContain('data-testid="board-99"');
    expect(boardHtml).toContain("Board View");

    // Switching back to chat mode returns null so ChatScreen falls back to MessageList.
    expect(
      renderIsolatedContribution(matched!.pluginId, "room-view-override:board", () => matched!.value.renderBody(ctx, "chat")),
    ).toBeNull();
  });

  it("mounts avatarDecorators (ring, badge, popover) on HomeRowView and emits zero decorator UI when unregistered", () => {
    const emptyKernel = createClientKernel({ platform: "mobile" });
    const row = makeRow();
    const plainHtml = renderToStaticMarkup(<HomeRowView row={row} kernel={emptyKernel} onPress={() => undefined} />);
    expect(plainHtml).not.toContain("home-row-decorator-ring-5");
    expect(plainHtml).not.toContain("home-row-decorator-badge-5");

    const kernel = createClientKernel({ platform: "mobile" });
    const openedPopovers: number[] = [];
    kernel.registerPlugin({
      manifest: {
        id: "avatar-ext",
        name: "Avatar Ext",
        version: "0.1.0",
        description: "Test avatar decorator",
        platforms: ["mobile"],
        capabilities: ["ui_slots"],
      },
      setup(ctx) {
        const decorator: AvatarDecoratorContribution<MobileAvatarDecoratorContext, ReactNode> = {
          id: "status-ring",
          matches: (c) => c.roomId === 5,
          getBadge: () => ({ count: 3, tone: "warn", label: "3 waiting" }),
          renderRing: (c) => <div data-testid={`custom-ring-${c.roomId}`}>Ring:{c.row.name}</div>,
          renderPopover: (c) => <div data-testid={`custom-popover-${c.roomId}`}>Popover</div>,
        };
        ctx.registerContribution(CONTRIBUTION_POINT_AVATAR_DECORATORS, "status-ring", decorator, 20);
      },
    });

    const decorators = kernel.resolveAvatarDecorators<MobileAvatarDecoratorContext, ReactNode>();
    const matched = matchAvatarDecorators(decorators, { row, roomId: 5, agentId: "juniper", kind: "teammate" });
    expect(matched).toHaveLength(1);
    expect(resolveAvatarDecoratorBadge(matched, { row, roomId: 5, agentId: "juniper", kind: "teammate" })?.badge).toEqual({
      count: 3,
      tone: "warn",
      label: "3 waiting",
    });

    const decoratedHtml = renderToStaticMarkup(
      <HomeRowView
        row={row}
        kernel={kernel}
        onPress={() => undefined}
        onOpenAvatarPopover={(popover) => openedPopovers.push(popover.context.roomId)}
      />,
    );
    expect(decoratedHtml).toContain('data-testid="home-row-decorator-ring-5"');
    expect(decoratedHtml).toContain('data-testid="custom-ring-5"');
    expect(decoratedHtml).toContain('data-testid="home-row-decorator-badge-5"');
    expect(decoratedHtml).toContain(">3<");

    pressHandlers.get("home-row-decorator-ring-5")?.();
    expect(openedPopovers).toEqual([5]);
  });

  it("mounts messageDecorators footers on AssistantBubble and UserBubble with zero overhead when unregistered", () => {
    const emptyKernel = createClientKernel({ platform: "mobile" });
    const plainAssistant = renderToStaticMarkup(
      <AssistantBubble messageId={11} roomId={7} text="Hello" kernel={emptyKernel} onLink={() => undefined} taskStatus={() => undefined} />,
    );
    expect(plainAssistant).not.toContain("msg-footer-");

    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerPlugin({
      manifest: {
        id: "msg-ext",
        name: "Msg Ext",
        version: "0.1.0",
        description: "Test message decorator",
        platforms: ["mobile"],
        capabilities: ["ui_slots"],
      },
      setup(ctx) {
        const decorator: MessageDecoratorContribution<MobileMessageDecoratorContext, ReactNode> = {
          id: "receipt",
          matches: (c) => c.roomId === 7 && c.messageId != null,
          renderFooter: (c) => <div data-testid={`msg-footer-${c.messageId}`}>{c.mine ? "user-footer" : "assistant-footer"}</div>,
          renderRow: (c) => (c.event ? <div data-testid={`msg-event-row-${c.messageId}`}>EventRow</div> : null),
        };
        ctx.registerContribution(CONTRIBUTION_POINT_MESSAGE_DECORATORS, "receipt", decorator, 10);
      },
    });

    const decorators = kernel.resolveMessageDecorators<MobileMessageDecoratorContext, ReactNode>();
    expect(matchMessageDecorators(decorators, { roomId: 7, messageId: 11, text: "Hello", mine: false })).toHaveLength(1);

    const assistantHtml = renderToStaticMarkup(
      <AssistantBubble messageId={11} roomId={7} text="Hello" kernel={kernel} onLink={() => undefined} taskStatus={() => undefined} />,
    );
    expect(assistantHtml).toContain('data-testid="msg-footer-11"');
    expect(assistantHtml).toContain("assistant-footer");

    const userHtml = renderToStaticMarkup(
      <UserBubble messageId={12} roomId={7} text="Hi there" kernel={kernel} onLink={() => undefined} />,
    );
    expect(userHtml).toContain('data-testid="msg-footer-12"');
    expect(userHtml).toContain("user-footer");
  });

  it("isolates throwing renderers without crashing the host component", () => {
    prevSink = setLogSink(() => undefined);
    const out = renderIsolatedContribution("faulty", "bad-slot", () => {
      throw new Error("render failure");
    });
    expect(out).toBeNull();
  });
});

describe("Lifted Mobile UI primitives and MobileHostUiKit", () => {
  it("exports HoldToConfirmButton, MintUndoStrip, NeedsYouHeader, and StageTag from @/ui/* and re-exports legacy paths", () => {
    expect(uiHold.HoldToConfirmButton).toBe(legacyHold.HoldToConfirmButton);
    expect(uiMint.MintUndoStrip).toBe(legacyMint.MintUndoStrip);
    expect(uiMint.UNDO_WINDOW_MS).toBe(legacyMint.UNDO_WINDOW_MS);
    expect(uiHeader.NeedsYouHeader).toBe(legacyHeader.NeedsYouHeader);
    expect(uiHeader.formatWaitingMinutes).toBe(legacyHeader.formatWaitingMinutes);
    expect(uiStage.StageTag).toBeTypeOf("function");

    const html = renderToStaticMarkup(
      <div>
        <uiHold.HoldToConfirmButton label="Pay $24" onConfirm={() => undefined} testID="hold-btn" />
        <uiMint.MintUndoStrip label="Approved" remainingSec={4} onUndo={() => undefined} />
        <uiHeader.NeedsYouHeader agentName="Juniper" context="Deploy" askedAt={new Date().toISOString()} />
        <uiStage.StageTag word="Alpha" />
      </div>,
    );
    expect(html).toContain('data-testid="hold-btn"');
    expect(html).toContain("Pay $24");
    expect(html).toContain('data-testid="needs-you-undo-strip"');
    expect(html).toContain("Undo (4s)");
    expect(html).toContain('data-testid="needs-you-card-header"');
    expect(html).toContain("@Juniper");
    expect(html).toContain("Alpha");
  });

  it("exposes all shared generic UI primitives on MobileHostUiKit", () => {
    const primitives = getMobileHostUiPrimitives();
    for (const key of [
      "HoldToConfirmButton",
      "MintUndoStrip",
      "NeedsYouHeader",
      "ActionSheet",
      "Sheet",
      "Chip",
      "StageTag",
      "Button",
      "Card",
      "Text",
      "Icon",
      "Segmented",
    ] as const) {
      expect(primitives[key], key).toBeTypeOf("function");
    }

    let capturedKit: ReturnType<typeof useMobileHostUiKit> | null = null;
    function Probe() {
      capturedKit = useMobileHostUiKit();
      return null;
    }
    renderToStaticMarkup(<Probe />);
    expect(capturedKit).not.toBeNull();
    expect(capturedKit!.HoldToConfirmButton).toBe(uiBarrel.HoldToConfirmButton);
    expect(capturedKit!.MintUndoStrip).toBe(uiBarrel.MintUndoStrip);
    expect(capturedKit!.NeedsYouHeader).toBe(uiBarrel.NeedsYouHeader);
    expect(capturedKit!.StageTag).toBe(uiBarrel.StageTag);
    expect(capturedKit!.Segmented).toBe(uiBarrel.Segmented);
    expect(capturedKit!.theme.scheme).toBe("light");
  });
});
