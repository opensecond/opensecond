import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { StorySession } from "./storyModel";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const env = vi.hoisted(() => ({
  reduced: false,
  scheme: "dark" as "light" | "dark",
  window: { width: 393, height: 852, fontScale: 1, scale: 3 },
  press: new Map<string, () => void>(),
  panHandlers: {} as Record<string, unknown>,
  modalAnim: undefined as string | undefined,
  pointerEvents: new Map<string, string>(),
}));

type Props = { children?: ReactNode; testID?: string; pointerEvents?: string; style?: unknown } & Record<string, unknown>;

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 } },
  useWindowDimensions: () => env.window,
  View: ({ children, testID, pointerEvents, style }: Props) => {
    if (pointerEvents && testID) env.pointerEvents.set(testID, pointerEvents);
    return (
      <div data-testid={testID} data-pointer-events={pointerEvents} data-style={style ? JSON.stringify(style) : undefined}>
        {children}
      </div>
    );
  },
  Pressable: ({ children, testID, onPress, disabled }: Props & { onPress?: () => void; disabled?: boolean }) => {
    if (testID && onPress) env.press.set(testID, onPress);
    const body = typeof children === "function" ? (children as (s: { pressed: boolean }) => ReactNode)({ pressed: false }) : children;
    return (
      <button data-testid={testID} disabled={disabled}>
        {body}
      </button>
    );
  },
  Modal: ({ children, animationType }: Props & { animationType?: string }) => {
    env.modalAnim = animationType;
    return <div data-modal-anim={animationType}>{children}</div>;
  },
  PanResponder: {
    create: (config: Record<string, unknown>) => {
      env.panHandlers = config;
      return { panHandlers: {} };
    },
  },
}));

vi.mock("react-native-reanimated", () => ({
  default: {
    View: ({ children, testID, style }: Props) => (
      <div data-testid={testID} data-style={style ? JSON.stringify(style) : undefined}>
        {children}
      </div>
    ),
  },
  useAnimatedStyle: (fn: () => unknown) => fn(),
  useReducedMotion: () => env.reduced,
  useSharedValue: (v: number) => {
    const sv = {
      value: v,
      set: (next: number) => {
        sv.value = next;
      },
    };
    return sv;
  },
  withSequence: (a: number) => a,
  withTiming: (v: number) => v,
}));

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 48, bottom: 34, left: 0, right: 0 }),
}));

vi.mock("@/features/chat/LivingHairBot", () => ({
  LivingHairBot: ({
    role,
    happy,
    still,
    size,
    orbSize,
  }: {
    role: string;
    happy: boolean;
    still?: boolean;
    size?: number;
    orbSize?: number;
  }) => <i data-bot={role} data-happy={String(happy)} data-still={String(Boolean(still))} data-size={size} data-orb-size={orbSize} />,
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    scheme: env.scheme,
    colors: {
      background: env.scheme === "dark" ? "#11100E" : "#FAF7F2",
      surface: env.scheme === "dark" ? "#1B1917" : "#FFFFFF",
      text: env.scheme === "dark" ? "#F7F3ED" : "#1B1712",
      textSecondary: env.scheme === "dark" ? "#BEB5A8" : "#5F564B",
      danger: "#E05252",
    },
    warm: {
      sun: "#FFB84D",
      sunPressed: "#FFA92B",
      sunInk: "#1B1712",
      ringUpNext: env.scheme === "dark" ? "rgba(255,255,255,.24)" : "rgba(40,28,12,.20)",
      storySurface:
        env.scheme === "dark"
          ? { lead: "#2A2012", coder: "#17242F", scout: "#211C33", everyday: "#301B18", guard: "#152820" }
          : { lead: "#FBEBCF", coder: "#DCEBF7", scout: "#E9E3FB", everyday: "#FBE1DC", guard: "#DCF3E7" },
    },
  }),
}));

vi.mock("@/ui", () => ({
  GlassPill: ({ children }: Props) => <div>{children}</div>,
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  TeammateAvatar: ({ role }: { role: string }) => <b data-avatar={role} />,
  Text: ({
    children,
    testID,
    numberOfLines,
    maxFontSizeMultiplier,
  }: Props & { numberOfLines?: number; maxFontSizeMultiplier?: number }) => (
    <span data-testid={testID} data-lines={numberOfLines} data-max-scale={maxFontSizeMultiplier}>
      {children}
    </span>
  ),
}));

const { IssueStoryModal, STORY_PAN_CONFIG } = await import("./IssueStoryModal");

const needsSession: StorySession = {
  teammateId: "maya",
  index: 0,
  confirmation: null,
  queue: [
    {
      taskId: 42,
      key: "T-42",
      title: "Ship login fix?",
      body: "Ready to merge",
      state: "needs",
      teammateId: "maya",
      teammateName: "Maya",
      role: "coder",
      threadRoom: 12,
      chatRoom: 10,
      decision: { question: "Ship login fix?", options: ["Ship it", "Hold it"], recommend: 0 },
      options: [
        { label: "Ship it", choiceValue: "Ship it", recommended: true },
        { label: "Hold it", choiceValue: "Hold it", recommended: false },
      ],
    },
  ],
};

beforeEach(() => {
  env.reduced = false;
  env.scheme = "dark";
  env.window = { width: 393, height: 852, fontScale: 1, scale: 3 };
  env.press.clear();
  env.panHandlers = {};
  env.modalAnim = undefined;
  env.pointerEvents.clear();
});

describe("IssueStoryModal touch safety", () => {
  it("never lets the swipe-down PanResponder capture taps, only intentional downward drags", () => {
    expect(STORY_PAN_CONFIG.shouldStart()).toBe(false);
    // Tap or horizontal flick never starts dismissal drag.
    expect(STORY_PAN_CONFIG.shouldMove(0, 0)).toBe(false);
    expect(STORY_PAN_CONFIG.shouldMove(3, 6)).toBe(false);
    expect(STORY_PAN_CONFIG.shouldMove(40, 20)).toBe(false);
    // Clear vertical downward drag starts dismissal drag.
    expect(STORY_PAN_CONFIG.shouldMove(4, 24)).toBe(true);
    expect(STORY_PAN_CONFIG.shouldDismiss(40, 0.2)).toBe(false);
    expect(STORY_PAN_CONFIG.shouldDismiss(90, 0.1)).toBe(true);
    expect(STORY_PAN_CONFIG.shouldDismiss(20, 0.9)).toBe(true);
  });

  it("wires explicit left/right side tap zones and marks center hero content pointerEvents='none'", () => {
    const onPrev = vi.fn();
    const onNext = vi.fn();
    const onClose = vi.fn();
    const html = renderToStaticMarkup(
      <IssueStoryModal
        session={needsSession}
        onPrev={onPrev}
        onNext={onNext}
        onClose={onClose}
        onAnswer={async () => undefined}
        onOpenChat={() => undefined}
        onAutoAdvance={() => undefined}
      />,
    );
    expect(html).toContain('data-testid="story-tap-prev"');
    expect(html).toContain('data-testid="story-tap-next"');
    expect(html).toContain('data-pointer-events="none"');
    expect(html).toContain('data-testid="story-option-0"');
    expect(html).toContain('data-testid="story-option-1"');
    expect(html).toContain("#17242F");
    expect(html).toContain('data-still="true"');
    expect(html).toContain('data-size="204" data-orb-size="204"');
    expect(html).toContain('data-testid="story-title" data-lines="2" data-max-scale="1.35"');
    expect(html).toContain('data-testid="story-body" data-lines="3" data-max-scale="1.6"');
    // Short uncut question hides the quiet "Open the chat" link.
    expect(html).not.toContain('data-testid="story-open-chat"');

    env.press.get("story-tap-prev")!();
    env.press.get("story-tap-next")!();
    env.press.get("story-close")!();
    expect(onPrev).toHaveBeenCalledOnce();
    expect(onNext).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("uses Morning surface in light theme, respects Reduce Motion, and swaps to Open the chat for non-waiting issues", () => {
    env.scheme = "light";
    env.reduced = true;
    const movingSession: StorySession = {
      teammateId: "theo",
      index: 0,
      confirmation: null,
      queue: [
        {
          taskId: 43,
          key: "T-43",
          title: "Running tests",
          body: "2m left",
          state: "moving",
          teammateId: "theo",
          teammateName: "Theo",
          role: "scout",
          threadRoom: 15,
          chatRoom: 11,
          decision: null,
          options: [],
        },
      ],
    };
    const onOpenChat = vi.fn();
    const html = renderToStaticMarkup(
      <IssueStoryModal
        session={movingSession}
        onPrev={() => undefined}
        onNext={() => undefined}
        onClose={() => undefined}
        onAnswer={async () => undefined}
        onOpenChat={onOpenChat}
        onAutoAdvance={() => undefined}
      />,
    );
    expect(env.modalAnim).toBe("none");
    expect(html).toContain("#E9E3FB");
    expect(html).toContain('data-testid="story-open-chat"');
    env.press.get("story-open-chat")!();
    expect(onOpenChat).toHaveBeenCalledWith(43, 15);
  });

  it("shows quiet Open the chat on needs-you stories when the question was cut or missing, and renders happy eyes for done", () => {
    const cutNeeds: StorySession = {
      ...needsSession,
      queue: [
        {
          ...needsSession.queue[0]!,
          body: "Shall I sign it today?",
          bodySource:
            "The studio sent the final contract with updated pricing, options for two extra days, and revised terms. Shall I sign it today?",
          bodyCut: true,
        },
      ],
    };
    const onOpenChat = vi.fn();
    const cutHtml = renderToStaticMarkup(
      <IssueStoryModal
        session={cutNeeds}
        onPrev={() => undefined}
        onNext={() => undefined}
        onClose={() => undefined}
        onAnswer={async () => undefined}
        onOpenChat={onOpenChat}
        onAutoAdvance={() => undefined}
      />,
    );
    expect(cutHtml).toContain('data-testid="story-open-chat"');
    env.press.get("story-open-chat")!();
    expect(onOpenChat).toHaveBeenCalledWith(42, 12);

    const noQuestionNeeds: StorySession = {
      ...needsSession,
      queue: [{ ...needsSession.queue[0]!, body: "", bodySource: "", bodyCut: false }],
    };
    const noQHtml = renderToStaticMarkup(
      <IssueStoryModal
        session={noQuestionNeeds}
        onPrev={() => undefined}
        onNext={() => undefined}
        onClose={() => undefined}
        onAnswer={async () => undefined}
        onOpenChat={() => undefined}
        onAutoAdvance={() => undefined}
      />,
    );
    expect(noQHtml).toContain('data-testid="story-open-chat"');
    expect(noQHtml).not.toContain('data-testid="story-body"');

    const doneSession: StorySession = {
      teammateId: "elena",
      index: 0,
      confirmation: null,
      queue: [
        {
          taskId: 44,
          key: "T-44",
          title: "Kraftfahrzeughaftpflichtversicherung und Datenschutzgrundverordnung",
          body: "All three refunds went out this morning.",
          state: "done",
          teammateId: "elena",
          teammateName: "Elena",
          role: "scout",
          threadRoom: null,
          chatRoom: 12,
          decision: null,
          options: [],
        },
      ],
    };
    const doneHtml = renderToStaticMarkup(
      <IssueStoryModal
        session={doneSession}
        onPrev={() => undefined}
        onNext={() => undefined}
        onClose={() => undefined}
        onAnswer={async () => undefined}
        onOpenChat={() => undefined}
        onAutoAdvance={() => undefined}
      />,
    );
    expect(doneHtml).toContain('data-happy="true"');
    expect(doneHtml).toContain('data-still="true"');
    expect(doneHtml).toContain("T-44, done");
    expect(doneHtml).toContain("Kraftfahrzeughaftpflichtversicherung");
  });
});
