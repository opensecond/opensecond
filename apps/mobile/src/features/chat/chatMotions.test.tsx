import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createAnswerPeekEvent } from "@opensecond/client-sync/chatMotions";
import type { Notification } from "expo-notifications";
import type { ChatMsg } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type HookSlot = unknown;

const harness = vi.hoisted(() => ({
  useCustomHooks: false,
  hookSlots: [] as HookSlot[],
  hookCursor: 0,
  effectSlots: [] as { deps: unknown[] | undefined; cleanup?: () => void }[],
  effectCursor: 0,
  effects: [] as { fn: () => void | (() => void); slotIndex: number }[],
  pressables: new Map<string, () => void>(),
  serverImageOnSize: new Map<string, () => void>(),
  serverImages: [] as Record<string, unknown>[],
  traceRowProps: [] as Record<string, unknown>[],
  flashListProps: null as Record<string, unknown> | null,
  scrollToOffset: vi.fn(),
  scrollToIndex: vi.fn(async () => undefined),
  hapticCalls: 0,
  layoutAnimCalls: 0,
}));

function resetHarness() {
  for (const slot of harness.effectSlots) slot.cleanup?.();
  harness.hookSlots.length = 0;
  harness.hookCursor = 0;
  harness.effectSlots.length = 0;
  harness.effectCursor = 0;
  harness.effects.length = 0;
  harness.pressables.clear();
  harness.serverImageOnSize.clear();
  harness.serverImages = [];
  harness.traceRowProps = [];
  harness.flashListProps = null;
  harness.scrollToOffset.mockReset();
  harness.scrollToIndex.mockReset();
  harness.hapticCalls = 0;
  harness.layoutAnimCalls = 0;
}

function beginRender() {
  harness.hookCursor = 0;
  harness.effectCursor = 0;
  harness.effects.length = 0;
  harness.pressables.clear();
  harness.serverImageOnSize.clear();
  harness.serverImages = [];
  harness.traceRowProps = [];
}

function flushEffects() {
  const pending = harness.effects.splice(0, harness.effects.length);
  for (const eff of pending) {
    const slot = harness.effectSlots[eff.slotIndex];
    slot?.cleanup?.();
    const cleanup = eff.fn();
    if (slot) slot.cleanup = typeof cleanup === "function" ? cleanup : undefined;
  }
}

function depsChanged(prev: unknown[] | undefined, next: unknown[] | undefined): boolean {
  if (!prev || !next) return true;
  if (prev.length !== next.length) return true;
  return next.some((value, idx) => !Object.is(value, prev[idx]));
}

vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  const scheduleEffect = (fn: () => void | (() => void), deps?: unknown[]) => {
    const slotIndex = harness.effectCursor++;
    const slot = (harness.effectSlots[slotIndex] ??= { deps: undefined });
    if (!deps || slot.deps === undefined || depsChanged(slot.deps, deps)) {
      slot.deps = deps;
      harness.effects.push({ fn, slotIndex });
    }
  };
  return {
    ...actual,
    useState: <T,>(initial: T | (() => T)) => {
      if (!harness.useCustomHooks) return actual.useState(initial);
      const idx = harness.hookCursor++;
      if (!(idx in harness.hookSlots)) {
        harness.hookSlots[idx] = typeof initial === "function" ? (initial as () => T)() : initial;
      }
      const setState = (next: T | ((prev: T) => T)) => {
        const prev = harness.hookSlots[idx] as T;
        harness.hookSlots[idx] = typeof next === "function" ? (next as (prev: T) => T)(prev) : next;
      };
      return [harness.hookSlots[idx] as T, setState] as const;
    },
    useRef: <T,>(initial: T) => {
      if (!harness.useCustomHooks) return actual.useRef(initial);
      const idx = harness.hookCursor++;
      if (!(idx in harness.hookSlots)) harness.hookSlots[idx] = { current: initial };
      return harness.hookSlots[idx] as { current: T };
    },
    useMemo: <T,>(fn: () => T, deps: unknown[]) => {
      if (!harness.useCustomHooks) return actual.useMemo(fn, deps);
      const idx = harness.hookCursor++;
      const prev = harness.hookSlots[idx] as { value: T; deps: unknown[] } | undefined;
      if (!prev || depsChanged(prev.deps, deps)) {
        const value = fn();
        harness.hookSlots[idx] = { value, deps };
        return value;
      }
      return prev.value;
    },
    useCallback: <T extends (...args: never[]) => unknown>(fn: T, deps: readonly unknown[]): T => {
      if (!harness.useCustomHooks) return actual.useCallback(fn, deps);
      const idx = harness.hookCursor++;
      const prev = harness.hookSlots[idx] as { fn: T; deps: readonly unknown[] } | undefined;
      if (!prev || depsChanged(prev.deps as unknown[], deps as unknown[])) {
        harness.hookSlots[idx] = { fn, deps };
        return fn;
      }
      return prev.fn;
    },
    useEffect: (fn: () => void | (() => void), deps?: unknown[]) => {
      if (!harness.useCustomHooks) return actual.useEffect(fn, deps);
      scheduleEffect(fn, deps);
    },
    useLayoutEffect: (fn: () => void | (() => void), deps?: unknown[]) => {
      if (!harness.useCustomHooks) return actual.useLayoutEffect(fn, deps);
      scheduleEffect(fn, deps);
    },
  };
});

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  Dimensions: { get: () => ({ width: 390, height: 844 }) },
  AccessibilityInfo: { isReduceMotionEnabled: async () => false },
  LayoutAnimation: {
    configureNext: () => {
      harness.layoutAnimCalls += 1;
    },
    Presets: { easeInEaseOut: {} },
  },
  Linking: {
    openURL: vi.fn(async () => undefined),
    getInitialURL: vi.fn(async () => null),
    addEventListener: vi.fn(() => ({ remove: vi.fn() })),
  },
  StyleSheet: {
    create: <T,>(styles: T) => styles,
    hairlineWidth: 1,
    absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 },
  },
  View: ({ children, testID, style }: { children?: ReactNode; testID?: string; style?: unknown }) => (
    <div data-testid={testID} data-style={JSON.stringify(style)}>
      {children}
    </div>
  ),
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
  ScrollView: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Modal: ({ children, visible }: { children?: ReactNode; visible?: boolean }) => (visible ? <div data-modal="true">{children}</div> : null),
  ActivityIndicator: () => <i data-spinner="true" />,
  Pressable: ({
    children,
    testID,
    onPress,
    disabled,
    accessibilityState,
    style,
  }: {
    children?: ReactNode;
    testID?: string;
    onPress?: () => void;
    disabled?: boolean;
    accessibilityState?: { expanded?: boolean };
    style?: unknown;
  }) => {
    if (testID && onPress && !disabled) harness.pressables.set(testID, onPress);
    const resolvedStyle = typeof style === "function" ? (style as (s: { pressed: boolean }) => unknown)({ pressed: false }) : style;
    return (
      <button
        type="button"
        data-testid={testID}
        data-expanded={accessibilityState?.expanded !== undefined ? String(accessibilityState.expanded) : undefined}
        data-style={JSON.stringify(resolvedStyle)}
        disabled={disabled}
      >
        {children}
      </button>
    );
  },
}));

vi.mock("react-native-reanimated", () => ({
  default: {
    View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  },
  SlideInUp: { duration: () => undefined },
  SlideOutUp: { duration: () => undefined },
  useReducedMotion: () => false,
}));

vi.mock("expo-haptics", () => ({
  ImpactFeedbackStyle: { Light: "Light" },
  impactAsync: async () => {
    harness.hapticCalls += 1;
  },
}));

vi.mock("expo-application", () => ({ getIosPushNotificationServiceEnvironmentAsync: vi.fn(async () => "production") }));
vi.mock("expo-device", () => ({ isDevice: true }));
vi.mock("expo-notifications", () => ({
  AndroidImportance: { LOW: 2, DEFAULT: 3, HIGH: 4, MAX: 5 },
  setNotificationHandler: vi.fn(),
  getLastNotificationResponse: vi.fn(() => null),
  addNotificationResponseReceivedListener: vi.fn(() => ({ remove: vi.fn() })),
}));
vi.mock("expo-clipboard", () => ({ setStringAsync: vi.fn(async () => undefined) }));
vi.mock("@react-navigation/native", () => ({ useNavigation: () => ({ navigate: vi.fn() }) }));
vi.mock("@tanstack/react-query", () => ({ QueryClient: class {}, useQuery: () => ({ data: undefined }) }));
vi.mock("@shopify/flash-list", async () => {
  const React = await import("react");
  const FlashListMock = React.forwardRef(function FlashListMock(props: Record<string, unknown>, ref) {
    harness.flashListProps = props;
    if (ref && typeof ref === "object" && "current" in ref) {
      (ref as { current: unknown }).current = {
        scrollToOffset: harness.scrollToOffset,
        scrollToIndex: harness.scrollToIndex,
      };
    }
    return <div data-testid="flash-list" />;
  });
  return { FlashList: FlashListMock };
});
vi.mock("react-native-keyboard-controller", () => ({
  KeyboardChatScrollView: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  KeyboardEvents: { addListener: () => ({ remove: () => undefined }) },
}));

vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/features/files/fileOut", () => ({ readText: vi.fn(async () => "") }));
vi.mock("@/features/files/ServerImage", () => ({
  ServerImage: (props: Record<string, unknown>) => {
    harness.serverImages.push(props);
    const path = String(props.path ?? "");
    if (typeof props.onImageSize === "function") {
      harness.serverImageOnSize.set(path, () =>
        (props.onImageSize as (s: { width: number; height: number }) => void)({ width: 100, height: 100 }),
      );
    }
    return <img data-path={path} alt="" />;
  },
}));
vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
  makeUpwardSettle: () => undefined,
  useTheme: () => ({
    scheme: "light",
    colors: {
      text: "#111111",
      textSecondary: "#666666",
      textTertiary: "#888888",
      accent: "#E0501E",
      accentSoft: "#FDECE6",
      surface: "#FFFFFF",
      surfaceRaised: "#F5F5F5",
      border: "#DDDDDD",
      done: "#1E7F4F",
      danger: "#B3261E",
      onBubbleMine: "#111111",
    },
    radius: { sm: 6, md: 10, lg: 16, pill: 999, bubble: 22, composer: 28 },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    warm: { userBubble: "#EEE8DD" },
  }),
}));
vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  Button: () => null,
  Face: () => null,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Loading: () => null,
  Markdown: ({ text }: { text: string }) => <div>{text}</div>,
  TeammateAvatar: () => null,
  Text: ({ children, testID }: { children?: ReactNode; testID?: string }) => <span data-testid={testID}>{children}</span>,
}));
vi.mock("./TraceRow", () => ({
  TraceRow: (props: Record<string, unknown>) => {
    harness.traceRowProps.push(props);
    return <div data-testid="trace-row-stub" />;
  },
}));
vi.mock("./warmChat", () => ({ useWarmChat: () => true }));
vi.mock("./QuoteView", () => ({ QuoteView: () => null }));
vi.mock("./RefChips", () => ({ RefChips: () => null }));
vi.mock("./ThreadUpdateRow", () => ({ ThreadUpdateRow: () => null, ThreadUpdateFold: () => null }));
vi.mock("./AnchorThreadLine", () => ({ AnchorThreadLine: () => null }));
vi.mock("./DelegationGroupCard", () => ({ DelegationGroupCard: () => null }));
vi.mock("./chatCard", () => ({ chatInk: () => "#111111" }));
vi.mock("./EventBatch", () => ({ EventBatch: () => null }));
vi.mock("./GroupEventPill", () => ({ GroupEventPill: () => null }));
vi.mock("./ProposalCards", () => ({ ProposalCards: () => null }));
vi.mock("./QuickReplies", () => ({ QuickReplies: () => null }));
vi.mock("./SwipeReplyRow", () => ({ SwipeReplyRow: ({ children }: { children?: ReactNode }) => <div>{children}</div> }));
vi.mock("./Welcome", () => ({ Welcome: () => null }));
vi.mock("./LivingHairBot", () => ({ LivingHairBot: () => null }));
vi.mock("./ColdOpenPreview", () => ({ ColdOpenPreview: () => null }));
vi.mock("./WorkingGroup", () => ({ LiveTurns: () => null, SETTLE_TOTAL_MS: 200, TurnOutcomeRow: () => null }));
vi.mock("@/features/agents/spaceTeammates", () => ({ avatarTileBg: () => "#EEEEEE" }));

const { Attachments } = await import("./Attachments");
const { PhotoSlices } = await import("./PhotoSlices");
const { AnswerPeekBanner } = await import("./AnswerPeekBanner");
const { AssistantBubble } = await import("./Bubbles");
const { MessageList } = await import("./MessageList");
const { clearAnswerPeekHistory, handleForegroundNotification } = await import("@/push/native");

function makeImage(idx: number) {
  return {
    name: `photo-${idx}.jpg`,
    url: `/uploads/photo-${idx}.jpg`,
    kind: "image" as const,
    width: 1200,
    height: 900,
    thumbhash: null,
  };
}

function makeMsg(id: number, mine: boolean, text: string, extra?: Partial<ChatMsg>): ChatMsg {
  return {
    id,
    mine,
    text,
    time: "10:00",
    at: "2026-12-31T10:00:00Z",
    ...extra,
  };
}

function makeNotification(data: Record<string, unknown>): Notification {
  return {
    date: Date.now(),
    request: {
      identifier: "n1",
      content: { title: "Room", body: "Reply", data },
      trigger: null,
    },
  } as unknown as Notification;
}

describe("chatMotions UI & push dedup (#22, #14, #13, #10, #19)", () => {
  beforeEach(() => {
    resetHarness();
    clearAnswerPeekHistory();
    harness.useCustomHooks = false;
  });

  afterEach(() => {
    vi.useRealTimers();
    harness.useCustomHooks = false;
  });

  it("renders PhotoSlices for 2+ images, keeps single image intact, and shows +N overflow past 6", () => {
    beginRender();
    const singleHtml = renderToStaticMarkup(<Attachments files={[makeImage(1)]} />);
    expect(singleHtml).not.toContain("mobile-photo-slices");
    expect(harness.serverImages).toHaveLength(1);

    beginRender();
    const fourHtml = renderToStaticMarkup(<Attachments files={[makeImage(1), makeImage(2), makeImage(3), makeImage(4)]} />);
    expect(fourHtml).toContain('data-testid="mobile-photo-slices"');
    expect(fourHtml).not.toContain("mobile-photo-slices-overflow");
    expect(harness.serverImages.map((img) => img.thumbWidth)).toEqual([240, 240, 240, 240]);

    beginRender();
    const eightHtml = renderToStaticMarkup(<PhotoSlices files={Array.from({ length: 8 }, (_, i) => makeImage(i + 1))} />);
    expect(eightHtml).toContain('data-testid="mobile-photo-slices-overflow"');
    expect(eightHtml).toContain("+2");
    expect(harness.serverImages).toHaveLength(6);
  });

  it("expands a non-active slice on first tap, opens swipeable lightbox on second tap, navigates prev/next, and closes", async () => {
    harness.useCustomHooks = true;
    const files = [makeImage(1), makeImage(2), makeImage(3), makeImage(4)];
    const render = () => {
      beginRender();
      return renderToStaticMarkup(<PhotoSlices files={files} />);
    };

    const html1 = render();
    expect(html1).toContain('data-testid="mobile-photo-slice-0" data-expanded="true"');
    expect(html1).toContain('data-testid="mobile-photo-slice-1" data-expanded="false"');
    expect(html1).not.toContain("mobile-photo-slices-lightbox");

    // First tap on non-active slice 1 expands it instead of opening lightbox.
    harness.pressables.get("mobile-photo-slice-1")!();
    const html2 = render();
    expect(html2).toContain('data-testid="mobile-photo-slice-1" data-expanded="true"');
    expect(html2).toContain('data-testid="mobile-photo-slice-0" data-expanded="false"');
    expect(html2).not.toContain("mobile-photo-slices-lightbox");
    expect(harness.layoutAnimCalls).toBe(1);

    // Second tap on active slice 1 opens full-screen lightbox at 2 / 4.
    harness.pressables.get("mobile-photo-slice-1")!();
    const html3 = render();
    expect(html3).toContain('data-testid="mobile-photo-slices-lightbox"');
    expect(html3).toContain("2 / 4");

    // Next advances to 3 / 4; Prev returns to 2 / 4; Close dismisses modal.
    harness.pressables.get("mobile-photo-slices-next")!();
    expect(render()).toContain("3 / 4");

    harness.pressables.get("mobile-photo-slices-prev")!();
    expect(render()).toContain("2 / 4");

    harness.pressables.get("mobile-photo-slices-close")!();
    expect(render()).not.toContain("mobile-photo-slices-lightbox");
  });

  it("removes crossfade veil once thumbnail reports image size (#19)", () => {
    harness.useCustomHooks = true;
    const files = [makeImage(1), makeImage(2)];
    const render = () => {
      beginRender();
      return renderToStaticMarkup(<PhotoSlices files={files} />);
    };

    const initial = render();
    expect(initial).toContain("mobile-image-crossfade-veil");

    harness.serverImageOnSize.get("/uploads/photo-1.jpg")!();
    harness.serverImageOnSize.get("/uploads/photo-2.jpg")!();
    const afterLoad = render();
    expect(afterLoad).not.toContain("mobile-image-crossfade-veil");
  });

  it("renders AnswerPeekBanner, auto-dismisses after 5s, handles tap/dismiss, and suppresses duplicate foreground pushes (#14)", async () => {
    vi.useFakeTimers();
    harness.useCustomHooks = true;
    const now = Date.now();
    const event = createAnswerPeekEvent({
      activeRoomId: 1,
      incomingRoomId: 42,
      roomTitle: "Design Review",
      authorName: "Nova",
      preview: "Updated the spacing tokens.",
      messageId: 901,
      nowMs: now,
    });
    expect(event).not.toBeNull();

    const onOpenRoom = vi.fn();
    const onDismiss = vi.fn();

    beginRender();
    const html = renderToStaticMarkup(<AnswerPeekBanner event={event} onOpenRoom={onOpenRoom} onDismiss={onDismiss} />);
    flushEffects();

    expect(html).toContain('data-testid="mobile-answer-peek-banner"');
    expect(html).toContain("Design Review · Nova");
    expect(html).toContain("Updated the spacing tokens.");

    // Matching foreground push is suppressed (no double-notify banner/sound).
    const dupBehavior = await handleForegroundNotification(makeNotification({ room_id: 42, message_id: 901 }));
    expect(dupBehavior.shouldShowBanner).toBe(false);
    expect(dupBehavior.shouldPlaySound).toBe(false);

    // Different room or message id still shows normally.
    const otherRoomBehavior = await handleForegroundNotification(makeNotification({ room_id: 7, message_id: 901 }));
    expect(otherRoomBehavior.shouldShowBanner).toBe(true);

    // Tapping banner opens room and dismisses; dismiss button calls onDismiss.
    harness.pressables.get("mobile-answer-peek-open")!();
    expect(onOpenRoom).toHaveBeenCalledWith(42);
    expect(onDismiss).toHaveBeenCalledTimes(1);

    harness.pressables.get("mobile-answer-peek-dismiss")!();
    expect(onDismiss).toHaveBeenCalledTimes(2);

    // Auto-dismisses after 5s.
    vi.advanceTimersByTime(5_000);
    expect(onDismiss).toHaveBeenCalledTimes(3);
  });

  it("shows scrolled-up Done / New reply pill in MessageList and scrolls to bottom on tap (#13)", () => {
    harness.useCustomHooks = true;
    const baseChat: ChatMsg[] = [makeMsg(1, true, "Hi"), makeMsg(2, false, "First reply")];

    const render = (chat: ChatMsg[], working: boolean) => {
      beginRender();
      return renderToStaticMarkup(
        <MessageList
          room={1}
          noticer="OpenSecond"
          chat={chat}
          pending={undefined}
          delivered
          working={working}
          doing={null}
          hasEarlier={false}
          onLoadEarlier={async () => undefined}
          onReply={vi.fn()}
          onRetry={vi.fn()}
          onLink={vi.fn()}
          onExplain={vi.fn()}
          onStarter={vi.fn()}
          taskStatus={() => undefined}
          keyboardOffset={0}
          insets={{ top: 0, bottom: 0 }}
        />,
      );
    };

    render(baseChat, true);
    flushEffects();

    // Scroll away from bottom (inverted list: offset > threshold).
    (harness.flashListProps!.onScrollBeginDrag as () => void)();
    (harness.flashListProps!.onScroll as (e: unknown) => void)({
      nativeEvent: { contentOffset: { y: 400 }, contentInset: { top: 0 } },
    });

    // One new assistant message arrives while still working -> "New reply".
    const html1 = render([...baseChat, makeMsg(3, false, "Working update")], true);
    flushEffects();
    expect(html1).toBeTruthy();
    const htmlNewReply = render([...baseChat, makeMsg(3, false, "Working update")], true);
    expect(htmlNewReply).toContain('data-testid="mobile-scrolled-up-done-pill"');
    expect(htmlNewReply).toContain("New reply");

    // Turn settles -> "Done".
    render([...baseChat, makeMsg(3, false, "All finished!")], false);
    flushEffects();
    const htmlDone = render([...baseChat, makeMsg(3, false, "All finished!")], false);
    expect(htmlDone).toContain('data-testid="mobile-scrolled-up-done-pill"');
    expect(htmlDone).toContain("Done");

    // Another reply arrives -> "2 new replies".
    render([...baseChat, makeMsg(3, false, "All finished!"), makeMsg(4, false, "Follow-up")], false);
    flushEffects();
    const htmlMulti = render([...baseChat, makeMsg(3, false, "All finished!"), makeMsg(4, false, "Follow-up")], false);
    expect(htmlMulti).toContain("2 new replies");

    // Tapping pill clears it and scrolls back to newest.
    harness.pressables.get("mobile-scrolled-up-done-pill")!();
    const htmlCleared = render([...baseChat, makeMsg(3, false, "All finished!"), makeMsg(4, false, "Follow-up")], false);
    expect(htmlCleared).not.toContain("mobile-scrolled-up-done-pill");
  });

  it("renders folded work summary while preserving TraceRow in AssistantBubble (#10)", () => {
    beginRender();
    const htmlWithTrace = renderToStaticMarkup(
      <AssistantBubble
        messageId={55}
        at="2026-12-31T10:00:12Z"
        text="Updated the layout."
        workedMs={12_000}
        trace={{ steps: 5, files: 3, added: 42, removed: 9, commands: 2 }}
        onLink={vi.fn()}
        taskStatus={() => undefined}
      />,
    );
    expect(htmlWithTrace).toContain('data-testid="mobile-folded-work-summary"');
    expect(htmlWithTrace).toContain("Worked for 12s · 3 files +42 -9");
    expect(htmlWithTrace).toContain('data-testid="trace-row-stub"');
    expect(harness.traceRowProps).toHaveLength(1);
    expect(harness.traceRowProps[0]).toMatchObject({ messageId: 55, workedMs: 12_000 });

    beginRender();
    const htmlNoTrace = renderToStaticMarkup(
      <AssistantBubble messageId={56} text="Plain reply." onLink={vi.fn()} taskStatus={() => undefined} />,
    );
    expect(htmlNoTrace).not.toContain("mobile-folded-work-summary");
    expect(htmlNoTrace).not.toContain("trace-row-stub");
  });
});
