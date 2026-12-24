import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { StreamingBubble } from "./StreamingBubble";
import { Working } from "./Working";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const state = vi.hoisted(() => ({
  tint: "ember",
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
    chatStyle: "open" as const,
    colors: {
      background: "#0B0C0E",
      surface: "#111215",
      surfaceRaised: "#181A1F",
      border: "#23262E",
      text: "#F2F3F5",
      textSecondary: "#9BA1AE",
      textTertiary: "#858C9B",
      accent: "#818CF8",
      bubbleTheirs: "#181A1F",
      bubbleTheirsEdge: "#23262E",
      done: "#4ADE80",
      surfaceL3: "#22242A",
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

vi.mock("@/features/ember/useEmberTint", () => ({
  useEmberTint: () => state.tint,
}));

vi.mock("./useTextPacer", () => ({
  useTextPacer: (_turnId: number | null | undefined, targetText: string) => ({
    visibleText: targetText,
    isCatchingUp: false,
  }),
}));

vi.mock("@/ui", async () => {
  const { ActivityGlyph, ActivityLoader } = await import("@/ui/ActivityLoader");
  const { Text } = await import("@/ui/Text");
  return {
    ActivityGlyph,
    ActivityLoader,
    Text,
    Icon: ({ name }: { name: string }) => <span data-icon={name} />,
    StreamingMarkdown: ({ text }: { text: string }) => <div data-testid="streaming-markdown">{text}</div>,
  };
});

beforeEach(() => {
  state.tint = "ember";
  state.reduced = false;
});

describe("Mobile Chat Working & StreamingBubble", () => {
  it("renders one phase word beside the live mark with no timer, and helper chips with a status word", () => {
    const html = renderToStaticMarkup(
      <Working
        doing="Thinking…"
        thinkingHeading="Auditing design tokens"
        startedAt={new Date(Date.now() - 22_000).toISOString()}
        steps={[{ id: "s1", kind: "tool", label: "Read ActivityLoader.tsx", status: "done" }]}
        subagents={[{ id: "sub-1", role: "Token Auditor", status: "running", currentStep: "Scanning themes" }]}
      />,
    );

    expect(html).toContain('data-testid="phase-word"');
    expect(html).toContain("Auditing design tokens");
    expect(html).not.toContain("tabular-nums");
    expect(html).not.toMatch(/\b22s\b/);
    expect(html).toContain("1 step");
    expect(html).toContain('data-testid="helper-chip"');
    expect(html).toContain("Token Auditor");
    expect(html).toContain("working");
    expect(html).not.toContain("working-activity-loader");
  });

  it("renders StreamingBubble markdown cleanly with zero stray pulsing dot underneath", () => {
    const html = renderToStaticMarkup(<StreamingBubble text="Partial streamed reply from the assistant." turnId={12} onLink={vi.fn()} />);

    expect(html).toContain('data-testid="streaming-bubble"');
    expect(html).toContain("Partial streamed reply from the assistant.");
    expect(html).not.toContain("borderRadius");
  });
});
