import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { LiveStep } from "@/api";
import { AgentEmblem, StackedFace } from "./AgentMarks";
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

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  Pressable: ({
    children,
    accessibilityLabel,
    accessibilityState,
    testID,
  }: {
    children?: ReactNode;
    accessibilityLabel?: string;
    accessibilityState?: { expanded?: boolean };
    testID?: string;
  }) => (
    <button type="button" data-testid={testID} aria-label={accessibilityLabel} aria-expanded={accessibilityState?.expanded}>
      {children}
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
    Easing: { linear: "linear", sin: "sin", inOut: () => "inOut" },
    cancelAnimation: () => undefined,
    useAnimatedStyle: (fn: () => Record<string, unknown>) => fn(),
    useReducedMotion: () => state.reduced,
    useSharedValue: (v: number) => ({ value: v }),
    withDelay: (_d: number, v: unknown) => v,
    withRepeat: (v: unknown) => v,
    withSequence: (...args: unknown[]) => args[0],
    withTiming: (v: number) => v,
  };
});

vi.mock("react-native-svg", () => {
  const Svg = ({ children, width, height, viewBox }: { children?: ReactNode; width?: number; height?: number; viewBox?: string }) => (
    <svg width={width} height={height} viewBox={viewBox}>
      {children}
    </svg>
  );
  const Defs = ({ children }: { children?: ReactNode }) => <defs>{children}</defs>;
  const G = ({ children, transform }: { children?: ReactNode; transform?: string }) => <g transform={transform}>{children}</g>;
  const Path = ({ d, fill }: { d?: string; fill?: string }) => <path d={d} fill={fill} />;
  const Circle = ({ cx, cy, r, fill, opacity }: { cx?: string; cy?: string; r?: string; fill?: string; opacity?: number }) => (
    <circle cx={cx} cy={cy} r={r} fill={fill} opacity={opacity} />
  );
  const Ellipse = ({
    cx,
    cy,
    rx,
    ry,
    fill,
    opacity,
  }: {
    cx?: number;
    cy?: number;
    rx?: number;
    ry?: number;
    fill?: string;
    opacity?: number;
  }) => <ellipse cx={cx} cy={cy} rx={rx} ry={ry} fill={fill} opacity={opacity} />;
  const LinearGradient = ({ children, id }: { children?: ReactNode; id?: string }) => <linearGradient id={id}>{children}</linearGradient>;
  const RadialGradient = ({ children, id }: { children?: ReactNode; id?: string }) => <radialGradient id={id}>{children}</radialGradient>;
  const Stop = ({ offset, stopColor }: { offset?: string; stopColor?: string }) => <stop offset={offset} stopColor={stopColor} />;
  return { default: Svg, Svg, Defs, G, Path, Circle, Ellipse, LinearGradient, RadialGradient, Stop };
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
      background: "#0B0C0E",
      surface: "#111215",
      surfaceRaised: "#181A1F",
      border: "#23262E",
      text: "#F2F3F5",
      textSecondary: "#9BA1AE",
      textTertiary: "#858C9B",
      accent: "#F2F3F5",
      bubbleTheirs: "#181A1F",
      bubbleTheirsEdge: "#23262E",
      done: "#4ADE80",
      surfaceL3: "#22242A",
      controlFill: "#1E2026",
      agentHue1: "#E07A5F",
      agentHue2: "#D4A24C",
      agentHue3: "#7FA36B",
      agentHue4: "#5E8FB8",
      agentHue5: "#9A7EC2",
      agentHue6: "#C46F9A",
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

vi.mock("./useTextPacer", () => ({
  useTextPacer: (_turnId: number | null | undefined, targetText: string) => ({
    visibleText: targetText,
    isCatchingUp: false,
  }),
}));

vi.mock("@/ui", async () => {
  const { ActivityGlyph, ActivityLoader } = await import("@/ui/ActivityLoader");
  const { CastFace } = await import("@/ui/TeammateAvatar");
  const { castRoleFor } = await import("@/ui/cast");
  const { Text } = await import("@/ui/Text");
  return {
    ActivityGlyph,
    ActivityLoader,
    CastFace,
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
    thinking: null,
    thinkingHeading: null,
    startedAt: null,
    turnId: 1,
    text: "",
    ...extra,
  };
}

const analyst = turn("analyst", "Research Analyst", {
  doing: "Reading files",
  thinking: "Comparing the launch notes with last week's plan.",
  steps: [step("a1", "Reading launch-notes.md"), step("a2", "Searching for open issues", "running")],
});
const ops = turn("ops", "Release Ops", {
  doing: "Verifying build",
  steps: [step("o1", "Running: pnpm build", "running")],
  subagents: [{ id: "sub-1", role: "Build Checker", status: "running", currentStep: "Bundling" }],
});

const faceCount = (html: string) => (html.match(/data-testid="stacked-face-(?!overflow)/g) ?? []).length;

describe("Mobile grouped working pill", () => {
  it("shows one Agent typing as a WhatsApp-style bubble beside its avatar", () => {
    const html = renderToStaticMarkup(<WorkingGroup turns={[turn("main", "Your assistant")]} />);
    expect(html).toContain('data-testid="working-group"');
    expect(faceCount(html)).toBe(1);
    expect(html).toContain('data-testid="typing-dots"');
    expect(html).toContain("Your assistant is typing…");
    expect(html).not.toMatch(/· \d/);
    expect(html).not.toContain('data-testid="working-group-drawer"');
  });

  it("merges two Agents into one typing bubble with overlapping faces, no rings, and their steps counted", () => {
    const html = renderToStaticMarkup(<WorkingGroup turns={[analyst, ops]} />);
    expect(faceCount(html)).toBe(2);
    expect(html).toContain("Research Analyst and Release Ops are typing…");
    expect(html).toContain("M-20 -35 C-7 -48");
    expect(html).toContain("M-34 -30a11 11");
    expect(html).toContain("· 3");
    expect(html).toContain('aria-label="Research Analyst and Release Ops typing, show steps"');
    expect(html).toContain('aria-expanded="false"');
    expect(html).not.toContain("agent-activity-ring");
  });

  it("folds a fourth Agent into a +N face with WhatsApp multi-agent typing copy", () => {
    const html = renderToStaticMarkup(<WorkingGroup turns={[analyst, ops, turn("scribe", "Scribe"), turn("critic", "Critic")]} />);
    expect(faceCount(html)).toBe(3);
    expect(html).toContain('data-testid="stacked-face-overflow"');
    expect(html).toContain("+1");
    expect(html).toContain("Research Analyst, Release Ops, and 2 others are typing…");
  });

  it("opens to each Agent's phase, notes, steps and helpers", () => {
    const html = renderToStaticMarkup(<WorkingGroup turns={[analyst, ops]} defaultExpanded />);
    expect(html).toContain('data-testid="working-group-drawer"');
    expect(html).toContain('aria-expanded="true"');
    expect(html).toContain('data-testid="working-group-agent-analyst"');
    expect(html).toContain('data-testid="working-group-agent-ops"');
    expect(html).toContain("Reading files");
    expect(html).toContain("Verifying build");
    expect(html).toContain("Comparing the launch notes");
    expect(html).toContain("Build Checker");
    expect(html).toContain('aria-label="Research Analyst and Release Ops typing, hide steps"');
  });

  it("buffers text deltas inside the shared typing bubble until complete (no mid-word streaming)", () => {
    const writer = turn("writer", "Launch Writer", { text: "Here is the draft announcement." });
    const html = renderToStaticMarkup(<LiveTurns turns={splitLiveTurns([writer, analyst, ops])} onLink={vi.fn()} />);
    expect(html).not.toContain("live-streaming-turn");
    expect(html).not.toContain("Here is the draft announcement.");
    expect(html).toContain("Launch Writer, Research Analyst, and 1 other are typing…");
    expect(faceCount(html)).toBe(3);
  });

  it("renders nothing when no Agents are active", () => {
    expect(renderToStaticMarkup(<WorkingGroup turns={[]} />)).toBe("");
  });

  it("stacks header faces in a cutout with no ring of their own, unlike a lone working emblem", () => {
    const face = renderToStaticMarkup(<StackedFace id="analyst" name="Research Analyst" size={18} />);
    expect(face).toContain('data-testid="stacked-face-analyst"');
    expect(face).toContain("<svg");
    expect(face).toContain("M-20 -35 C-7 -48");
    expect(face).not.toContain("agent-activity-ring");
    const lone = renderToStaticMarkup(<AgentEmblem id="analyst" name="Research Analyst" active />);
    expect(lone).toContain("agent-activity-ring");
  });
});
