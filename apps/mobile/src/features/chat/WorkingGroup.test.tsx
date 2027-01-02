import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { LiveStep } from "@/api";
import { CoreTurnBadge } from "./turnMarks";
import { LiveTurns, WorkingGroup } from "./WorkingGroup";
import { splitLiveTurns, type WorkingTurn } from "./workingTurns";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const state = vi.hoisted(() => ({
  reduced: false,
}));

vi.mock("expo-haptics", () => ({
  selectionAsync: vi.fn(async () => undefined),
}));

vi.mock("@/log", () => ({
  inBackground: vi.fn(),
}));

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 47, bottom: 34, left: 0, right: 0 }),
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  AppState: { currentState: "active", addEventListener: () => ({ remove: () => undefined }) },
  Modal: ({ children, visible }: { children?: ReactNode; visible: boolean }) => (visible ? <div data-modal="true">{children}</div> : null),
  PanResponder: { create: () => ({ panHandlers: {} }) },
  ScrollView: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  Pressable: ({
    children,
    accessibilityLabel,
    accessibilityState,
    testID,
  }: {
    children?: ReactNode | ((state: { pressed: boolean }) => ReactNode);
    accessibilityLabel?: string;
    accessibilityState?: { expanded?: boolean };
    testID?: string;
  }) => (
    <button type="button" data-testid={testID} aria-label={accessibilityLabel} aria-expanded={accessibilityState?.expanded}>
      {typeof children === "function" ? children({ pressed: false }) : children}
    </button>
  ),
  StyleSheet: {
    hairlineWidth: 1,
    absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 },
    create: <T extends Record<string, unknown>>(styles: T) => styles,
  },
  View: ({ children, testID, accessibilityLabel }: { children?: ReactNode; testID?: string; accessibilityLabel?: string }) => (
    <div data-testid={testID} aria-label={accessibilityLabel}>
      {children}
    </div>
  ),
  Text: ({ children, style }: { children?: ReactNode; style?: unknown }) => (
    <span data-style={style ? JSON.stringify(style) : undefined}>{children}</span>
  ),
}));

vi.mock("react-native-reanimated", () => {
  const AnimatedView = ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>;
  return {
    default: { View: AnimatedView },
    View: AnimatedView,
    FadeIn: { duration: () => undefined },
    LinearTransition: { duration: () => undefined },
    Easing: { linear: "linear", sin: "sin", ease: "ease", out: () => "out", inOut: () => "inOut" },
    cancelAnimation: () => undefined,
    runOnJS: <T extends (...args: unknown[]) => unknown>(fn: T) => fn,
    useAnimatedProps: <T extends object>(fn: () => Partial<T>) => fn(),
    useAnimatedStyle: (fn: () => Record<string, unknown>) => fn(),
    useFrameCallback: () => ({ setActive: () => undefined, isActive: false, callbackId: -1 }),
    useReducedMotion: () => state.reduced,
    useSharedValue: <T,>(v: T) => ({ value: v }),
    withDelay: (_d: number, v: unknown) => v,
    withRepeat: (v: unknown) => v,
    withSequence: (...args: unknown[]) => args[0],
    withTiming: (v: number) => v,
  };
});

vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
  EASE_OUT: undefined,
  SPRING_PRESS: { damping: 24, stiffness: 420, mass: 0.7 },
  useTheme: () => ({
    scheme: "dark" as const,
    chatStyle: "open" as const,
    colors: {
      background: "#121110",
      surface: "#1E1C19",
      surfaceRaised: "#282522",
      border: "#2A2A2A",
      text: "#F5F2EC",
      textSecondary: "#B2ABA1",
      textTertiary: "#8F887E",
      accent: "#F5F2EC",
      bubbleTheirs: "#1E1C19",
      bubbleTheirsEdge: "#2A2A2A",
      done: "#6DC698",
      surfaceL3: "#282522",
      controlFill: "#282522",
      danger: "#F47F6E",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
    type: {
      caption: { fontSize: 12, lineHeight: 16, fontWeight: "400" },
      footnote: { fontSize: 13, lineHeight: 18, fontWeight: "400" },
      callout: { fontSize: 15, lineHeight: 20, fontWeight: "400" },
      chat: { fontSize: 14.5, lineHeight: 22, fontWeight: "400" },
    },
  }),
}));

vi.mock("@/ui", async () => {
  const { ActivityGlyph, ActivityLoader } = await import("@/ui/ActivityLoader");
  const { castRoleFor } = await import("@/ui/coreCast");
  const { Text } = await import("@/ui/Text");
  return {
    ActivityGlyph,
    ActivityLoader,
    castRoleFor,
    Text,
    Icon: ({ name }: { name: string }) => <span data-icon={name} />,
    StreamingMarkdown: ({ text }: { text: string }) => <div data-testid="streaming-markdown">{text}</div>,
  };
});

beforeEach(() => {
  state.reduced = false;
});

const step = (id: string, label: string, status: LiveStep["status"] = "done"): LiveStep => ({ id, kind: "tool", label, status });

function turn(id: string, name: string, extra: Partial<WorkingTurn> = {}): WorkingTurn {
  return {
    key: `lane-${id}`,
    agent: { id, name },
    doing: null,
    steps: [],
    groups: [],
    subagents: [],
    thinkingSteps: [],
    thinking: null,
    thinkingHeading: null,
    startedAt: null,
    turnId: 1,
    text: "",
    ...extra,
  };
}

const analyst = turn("analyst", "Research Analyst", {
  doing: "reading fact_set.json",
  thinking: "Raw trace inspecting fact_set.json",
  steps: [step("a1", "reading fact_set.json"), step("a2", "Searching open issues", "running")],
  thinkingSteps: [
    { id: "ts1", label: "Reviewed launch brief", state: "done" },
    { id: "ts2", label: "Comparing venue windows", state: "doing" },
  ],
});
const ops = turn("ops", "Release Ops", {
  doing: "running: pnpm build",
  steps: [step("o1", "running: pnpm build", "running")],
  thinkingSteps: [{ id: "ts3", label: "Checking checklist", state: "todo" }],
});

describe("Mobile Core waiting row & Thinking sheet", () => {
  it("renders lightweight neutral Core thinking indicator when agents extension is disabled", () => {
    const html = renderToStaticMarkup(<WorkingGroup turns={[turn("main", "Your assistant")]} />);
    expect(html).toContain('data-testid="working-group"');
    expect(html).toContain('data-testid="waiting-char-trigger"');
    expect(html).toContain('data-testid="waiting-bot-main"');
    expect(html).toContain('data-testid="typing-dots"');
    expect(html).not.toContain('data-testid="waiting-pill-trigger"');
    expect(html).not.toContain('data-testid="waiting-shimmer-pill"');
    expect(html).not.toContain("is typing");
    expect(html).not.toContain("Working in background");
  });

  it("caps waiting indicators at three and shows +N overflow badge for additional turns", () => {
    const html = renderToStaticMarkup(<WorkingGroup turns={[analyst, ops, turn("scribe", "Scribe"), turn("critic", "Critic")]} />);
    expect((html.match(/data-testid="waiting-bot-/g) ?? []).length).toBe(3);
    expect(html).toContain('data-testid="waiting-overflow-badge"');
    expect(html).toContain("+1");
    expect(html).not.toContain("fact_set.json");
    expect(html).not.toContain("is typing");
  });

  it("opens the Liquid Glass Thinking sheet showing ONLY server thinkingSteps and ignoring raw tool/file leaks", () => {
    const html = renderToStaticMarkup(<WorkingGroup turns={[analyst, ops]} defaultPeekOpen />);
    expect(html).toContain('data-testid="thinking-sheet"');
    expect(html).toContain('data-testid="thinking-sheet-close"');
    expect(html).toContain("Thinking");
    expect(html).toContain("Research Analyst · Reviewed launch brief");
    expect(html).toContain("Research Analyst · Comparing venue windows");
    expect(html).toContain("Release Ops · Checking checklist");
    expect(html).toContain('data-testid="thinking-step-done"');
    expect(html).toContain('data-testid="thinking-step-doing"');
    expect(html).toContain('data-testid="thinking-step-todo"');
    expect(html).not.toContain("fact_set.json");
    expect(html).not.toContain("pnpm build");
    expect(html).not.toContain("Raw trace");
  });

  it("shows a calm generic fallback inside the Thinking sheet when no plan steps exist", () => {
    const single = renderToStaticMarkup(
      <WorkingGroup
        turns={[turn("main", "Maya", { doing: "reading fact_set.json", steps: [step("s1", "reading fact_set.json")] })]}
        defaultPeekOpen
      />,
    );
    expect(single).toContain("Thinking through your request");
    expect(single).not.toContain("fact_set.json");

    const multi = renderToStaticMarkup(<WorkingGroup turns={[turn("maya", "Maya"), turn("theo", "Theo")]} defaultPeekOpen />);
    expect(multi).toContain("Maya · Working on a reply");
    expect(multi).toContain("Theo · Working on a reply");
  });

  it("buffers text deltas quietly into typing indicators in multi-agent group channels", () => {
    const writer = turn("writer", "Launch Writer", { text: "Here is the draft announcement.", typingState: "composing" });
    const html = renderToStaticMarkup(<LiveTurns turns={splitLiveTurns([writer, analyst, ops])} onLink={vi.fn()} />);
    expect(html).not.toContain("Here is the draft announcement.");
    expect(html).not.toContain('data-testid="streaming-bubble"');
    expect(html).toContain('aria-label="Launch Writer, typing"');
  });

  it("streams reply text live via StreamingBubble in 1:1 direct chats while keeping waiting turns in WorkingGroup", () => {
    state.reduced = true;
    const waitingTurn = turn("main", "Your assistant", { text: "", typingState: "thinking" });
    const waitingHtml = renderToStaticMarkup(<LiveTurns turns={splitLiveTurns([waitingTurn], { streamLive: true })} onLink={vi.fn()} />);
    expect(waitingHtml).toContain('data-testid="working-group"');
    expect(waitingHtml).not.toContain('data-testid="streaming-bubble"');

    const streamingTurn = turn("main", "Your assistant", { text: "Streaming live in 1:1 DM.", typingState: "composing" });
    const streamHtml = renderToStaticMarkup(<LiveTurns turns={splitLiveTurns([streamingTurn], { streamLive: true })} onLink={vi.fn()} />);
    expect(streamHtml).toContain('data-testid="streaming-bubble"');
    expect(streamHtml).toContain("Streaming live in 1:1 DM.");
    expect(streamHtml).not.toContain('data-testid="working-group"');
  });

  it("renders nothing when no turns are active", () => {
    expect(renderToStaticMarkup(<WorkingGroup turns={[]} />)).toBe("");
  });

  it("keeps CoreTurnBadge active ring helper intact", () => {
    const lone = renderToStaticMarkup(<CoreTurnBadge id="analyst" name="Research Analyst" active />);
    expect(lone).toContain("agent-activity-ring");
    expect(lone).toContain("RA");
  });
});
