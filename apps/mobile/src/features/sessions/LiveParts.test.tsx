import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { LiveBar, LiveTools, ThinkingLive } from "./LiveParts";
import type { ToolCall } from "./transcript";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const state = vi.hoisted(() => ({
  tint: "ember",
  reduced: false,
}));

vi.mock("react-native", () => ({
  ActivityIndicator: () => <span data-native-spinner="true" />,
  Pressable: ({ children, accessibilityLabel }: { children?: ReactNode; accessibilityLabel?: string }) => (
    <button type="button" aria-label={accessibilityLabel}>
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
  const Path = ({ d, fill }: { d?: string; fill?: string }) => <path d={d} fill={fill} />;
  const Circle = ({ cx, cy, r, fill, opacity }: { cx?: string; cy?: string; r?: string; fill?: string; opacity?: number }) => (
    <circle cx={cx} cy={cy} r={r} fill={fill} opacity={opacity} />
  );
  return { default: Svg, Svg, Path, Circle };
});

vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { ambientTyping: 1200 },
  useTheme: () => ({
    scheme: "dark" as const,
    colors: {
      background: "#0B0C0E",
      surface: "#111215",
      surfaceRaised: "#181A1F",
      border: "#23262E",
      text: "#F2F3F5",
      textSecondary: "#9BA1AE",
      textTertiary: "#858C9B",
      accent: "#818CF8",
      done: "#4ADE80",
      danger: "#F87171",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
    type: {
      caption: { fontSize: 12, lineHeight: 16, fontWeight: "400" },
      callout: { fontSize: 15, lineHeight: 20, fontWeight: "400" },
    },
  }),
}));

vi.mock("@/features/ember/useEmberTint", () => ({
  useEmberTint: () => state.tint,
}));

vi.mock("./Steps", () => ({
  FoldedTools: () => <div data-testid="folded-tools" />,
  ToolLine: ({ tool }: { tool: ToolCall }) => <div data-testid={`tool-${tool.call.seq}`}>{tool.call.name}</div>,
}));

vi.mock("@/ui", async () => {
  const { ActivityGlyph, ActivityLoader } = await import("@/ui/ActivityLoader");
  const { Text } = await import("@/ui/Text");
  return {
    ActivityGlyph,
    ActivityLoader,
    Text,
    Icon: ({ name }: { name: string }) => <span data-icon={name} />,
  };
});

beforeEach(() => {
  state.tint = "ember";
  state.reduced = false;
});

describe("Session LiveParts activity indicators", () => {
  it("renders kinetic ActivityLoader in LiveBar instead of raw ActivityIndicator", () => {
    const html = renderToStaticMarkup(
      <LiveBar
        word={() => "Reading files"}
        detail="src/ui/ActivityLoader.tsx"
        since={new Date(Date.now() - 12_000).toISOString()}
        tokens={1250}
      />,
    );

    expect(html).toContain('data-testid="live-bar-activity-loader"');
    expect(html).toContain("Reading files…");
    expect(html).toContain("src/ui/ActivityLoader.tsx");
    expect(html).not.toContain('data-native-spinner="true"');
  });

  it("renders ThinkingLive with ActivityLoader header, elapsed timer, and excerpt", () => {
    const html = renderToStaticMarkup(
      <ThinkingLive text="Comparing token contrast across Light and Dark themes." since={new Date(Date.now() - 15_000).toISOString()} />,
    );

    expect(html).toContain('data-testid="thinking-live-activity-loader"');
    expect(html).toContain("Thinking…");
    expect(html).toContain("tabular-nums");
    expect(html).toContain("Comparing token contrast across Light and Dark themes.");
  });

  it("renders kinetic ActivityGlyph for running subagents inside LiveTools", () => {
    const agentCall: ToolCall = {
      call: {
        seq: 1,
        turn: "turn-1",
        kind: "tool",
        name: "Agent",
        id: "agent-1",
        summary: "Contrast Auditor",
        at: new Date().toISOString(),
      },
      result: null,
      inside: [],
    };
    const html = renderToStaticMarkup(
      <LiveTools
        calls={[agentCall]}
        agents={[{ id: "agent-1", description: "Contrast Auditor", running: true, tools: 2 }]}
        onAgent={vi.fn()}
        onLink={vi.fn()}
      />,
    );

    expect(html).toContain("Contrast Auditor");
    expect(html).not.toContain('data-native-spinner="true"');
  });
});
