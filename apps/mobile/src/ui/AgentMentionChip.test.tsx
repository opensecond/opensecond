import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { AgentMentionChip, MENTION_CHIP_PALETTE, mentionInitials } from "./AgentMentionChip";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

vi.mock("@/theme", () => ({
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
  SPRING_PRESS: { damping: 24, stiffness: 420, mass: 0.7 },
  useTheme: () => ({
    scheme: "light",
    colors: { text: "#1B1712", textSecondary: "#645B50", surface: "#FFFFFF", border: "#E7E1D7" },
    type: {
      largeTitle: { fontSize: 30, lineHeight: 36, fontWeight: "700" },
      title: { fontSize: 22, lineHeight: 28, fontWeight: "700" },
      headline: { fontSize: 17, lineHeight: 22, fontWeight: "600" },
      body: { fontSize: 17, lineHeight: 22, fontWeight: "400" },
      callout: { fontSize: 15, lineHeight: 20, fontWeight: "400" },
      footnote: { fontSize: 13, lineHeight: 18, fontWeight: "400" },
      caption: { fontSize: 12, lineHeight: 16, fontWeight: "400" },
    },
    warm: { cast: { lead: "#FFB84D", coder: "#7CC4F8", scout: "#B9A7F8", everyday: "#FF8D7A", guard: "#7FD9AE" } },
  }),
}));

vi.mock("react-native-reanimated", () => ({
  default: {
    View: ({ children, testID }: { children?: ReactNode; testID?: string }) => <div data-testid={testID}>{children}</div>,
  },
  Easing: { inOut: () => undefined, sin: undefined },
  cancelAnimation: () => undefined,
  useAnimatedStyle: () => ({}),
  useReducedMotion: () => true,
  useSharedValue: (v: number) => ({ value: v }),
  withRepeat: () => 0,
  withSequence: () => 0,
  withSpring: (v: number) => v,
  withTiming: (v: number) => v,
}));

vi.mock("react-native", () => ({
  StyleSheet: { create: <T extends Record<string, unknown>>(s: T) => s },
  View: ({ children, testID, accessibilityLabel }: { children?: ReactNode; testID?: string; accessibilityLabel?: string }) => (
    <div data-testid={testID} aria-label={accessibilityLabel}>
      {children}
    </div>
  ),
  Pressable: ({ children, testID, accessibilityLabel }: { children?: ReactNode; testID?: string; accessibilityLabel?: string }) => (
    <button type="button" data-testid={testID} aria-label={accessibilityLabel}>
      {children}
    </button>
  ),
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));

vi.mock("react-native-svg", () => {
  const passthrough = (tag: string) => {
    function MockSvgEl({ children, ...props }: { children?: ReactNode } & Record<string, unknown>) {
      return React.createElement(tag, props, children);
    }
    return MockSvgEl;
  };
  return {
    default: passthrough("svg"),
    Svg: passthrough("svg"),
    Circle: passthrough("circle"),
    Defs: passthrough("defs"),
    Ellipse: passthrough("ellipse"),
    G: passthrough("g"),
    LinearGradient: passthrough("linearGradient"),
    Path: passthrough("path"),
    RadialGradient: passthrough("radialGradient"),
    Stop: passthrough("stop"),
  };
});

describe("Mobile AgentMentionChip", () => {
  it("renders Eclipse-Cut cast avatars and human monograms with presence dot", () => {
    expect(mentionInitials("Alex Chen")).toBe("AC");
    expect(MENTION_CHIP_PALETTE.everyday.light.ink).toBe("#8F2F24");
    expect(MENTION_CHIP_PALETTE.everyday.dark.ink).toBe("#FFB5A8");

    const mayaHtml = renderToStaticMarkup(
      <AgentMentionChip name="Maya" role="everyday" size="composer" presence="busy" onRemove={vi.fn()} />,
    );
    expect(mayaHtml).toContain("@Maya");
    expect(mayaHtml).toContain('data-testid="mention-presence-dot"');
    expect(mayaHtml).toContain('aria-label="Remove @Maya"');

    const alexHtml = renderToStaticMarkup(<AgentMentionChip name="Alex Chen" role="human" size="inline" onUserBubble onPress={vi.fn()} />);
    expect(alexHtml).toContain("AC");
    expect(alexHtml).toContain("@Alex Chen");
    expect(alexHtml).toContain('aria-label="Open Alex Chen profile"');
  });
});
