import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { Markdown } from "./Markdown";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

vi.mock("expo-clipboard", () => ({
  setStringAsync: async () => undefined,
}));

vi.mock("@/log", () => ({
  inBackground: () => undefined,
}));

vi.mock("@/theme", () => ({
  monoFont: "monospace",
  MOTION: { instant: 90, fast: 140, base: 180, settle: 210, sheet: 260, ambientTyping: 1200, ambientBreathe: 2400 },
  SPRING_PRESS: { damping: 24, stiffness: 420, mass: 0.7 },
  useTheme: () => ({
    scheme: "light",
    colors: {
      text: "#111111",
      textSecondary: "#666666",
      accent: "#E0501E",
      surfaceRaised: "#F5F5F5",
      border: "#DDDDDD",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    radius: { sm: 8, md: 12, lg: 16, pill: 999 },
    type: {
      largeTitle: { fontSize: 30, lineHeight: 36, fontWeight: "700" },
      title: { fontSize: 22, lineHeight: 28, fontWeight: "700" },
      headline: { fontSize: 17, lineHeight: 22, fontWeight: "600" },
      body: { fontSize: 17, lineHeight: 22, fontWeight: "400" },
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
  Easing: { bezier: () => undefined, inOut: () => undefined, sin: undefined },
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
  Linking: { openURL: async () => undefined },
  Platform: { OS: "ios" },
  StyleSheet: {
    hairlineWidth: 1,
    create: <T extends Record<string, unknown>>(styles: T) => styles,
  },
  View: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  ScrollView: ({ children }: { children?: ReactNode }) => <div data-scroll="horizontal">{children}</div>,
  Pressable: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  Text: ({ children, accessibilityRole }: { children?: ReactNode; accessibilityRole?: string }) => (
    <span data-role={accessibilityRole}>{children}</span>
  ),
}));

vi.mock("react-native-svg", () => {
  const Svg = ({
    children,
    width,
    height,
    viewBox,
    accessibilityLabel,
  }: {
    children?: ReactNode;
    width?: number;
    height?: number;
    viewBox?: string;
    accessibilityLabel?: string;
  }) => (
    <svg width={width} height={height} viewBox={viewBox} aria-label={accessibilityLabel}>
      {children}
    </svg>
  );
  const Line = (props: Record<string, string | number | undefined>) => <line {...props} />;
  const Path = (props: Record<string, string | number | undefined>) => <path {...props} />;
  const Text = ({ children, ...props }: { children?: ReactNode } & Record<string, string | number | undefined>) => (
    <text {...props}>{children}</text>
  );
  const passthrough = (tag: string) => {
    function MockSvgEl({ children, ...props }: { children?: ReactNode } & Record<string, unknown>) {
      return React.createElement(tag, props, children);
    }
    return MockSvgEl;
  };
  return {
    default: Svg,
    Svg,
    Line,
    Path,
    Text,
    Circle: passthrough("circle"),
    Defs: passthrough("defs"),
    Ellipse: passthrough("ellipse"),
    G: passthrough("g"),
    LinearGradient: passthrough("linearGradient"),
    RadialGradient: passthrough("radialGradient"),
    Stop: passthrough("stop"),
  };
});

describe("Mobile Markdown LaTeX component rendering", () => {
  it("renders inline and display LaTeX offline with SVG vectors and zero WebViews", () => {
    const md = String.raw`The factor is $\frac{19}{81}$.

$$R(t, S) = \left(1 + \frac{19}{81} \cdot \frac{t}{S}\right)^{-0.5}$$`;

    const html = renderToStaticMarkup(<Markdown text={md} />);
    expect(html).toContain("¹⁹⁄₈₁");
    expect(html).toContain("<svg");
    expect(html).toContain("<line");
    expect(html).toContain("<path");
    expect(html).toContain("<text");
    expect(html).not.toContain("WebView");
  });

  it("keeps currency and fenced code blocks free of math SVG rendering", () => {
    const md = "Save $200 and $50 off.\n\n```tex\n$$\\frac{19}{81}$$\n```";
    const html = renderToStaticMarkup(<Markdown text={md} />);
    expect(html).toContain("Save $200 and $50 off.");
    expect(html).toContain("$$\\frac{19}{81}$$");
    expect(html).not.toContain("<svg");
  });
});
