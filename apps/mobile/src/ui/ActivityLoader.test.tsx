import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ActivityGlyph, ActivityLoader, resolveActivityPalette } from "./ActivityLoader";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const motionState = vi.hoisted(() => ({
  reduced: false,
  scheme: "dark" as "light" | "dark",
}));

vi.mock("react-native", () => ({
  StyleSheet: {
    absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 },
    create: <T extends Record<string, unknown>>(styles: T) => styles,
  },
  View: ({
    children,
    testID,
    accessible,
    accessibilityLabel,
    accessibilityLiveRegion,
  }: {
    children?: ReactNode;
    testID?: string;
    accessible?: boolean;
    accessibilityLabel?: string;
    accessibilityLiveRegion?: string;
  }) => (
    <div
      data-testid={testID}
      data-accessible={accessible ? "true" : "false"}
      aria-live={accessibilityLiveRegion === "polite" ? "polite" : undefined}
      aria-label={accessibilityLabel}
    >
      {children}
    </div>
  ),
  Text: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
}));

vi.mock("react-native-reanimated", () => {
  const AnimatedView = ({ children, style, testID }: { children?: ReactNode; style?: unknown; testID?: string }) => (
    <div data-testid={testID} data-animated-dot="true" data-style={style ? JSON.stringify(style) : undefined}>
      {children}
    </div>
  );
  return {
    default: { View: AnimatedView },
    View: AnimatedView,
    Easing: { linear: "linear", sin: "sin", inOut: () => "inOut" },
    cancelAnimation: () => undefined,
    useAnimatedStyle: (fn: () => Record<string, unknown>) => fn(),
    useReducedMotion: () => motionState.reduced,
    useSharedValue: (v: number) => ({ value: v }),
    withDelay: (_d: number, v: unknown) => v,
    withRepeat: (anim: unknown) => anim,
    withSequence: (...args: unknown[]) => args[0],
    withTiming: (toValue: number) => toValue,
  };
});

vi.mock("@/theme", () => ({
  MOTION: { ambientTyping: 1200 },
  useTheme: () => ({
    scheme: motionState.scheme,
    colors: {
      text: motionState.scheme === "dark" ? "#F2F3F5" : "#111318",
      textSecondary: motionState.scheme === "dark" ? "#9BA1AE" : "#525866",
      textTertiary: motionState.scheme === "dark" ? "#858C9B" : "#616877",
      accent: motionState.scheme === "dark" ? "#818CF8" : "#4F46E5",
    },
    spacing: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
    type: {
      caption: { fontSize: 12, lineHeight: 16, fontWeight: "400" },
      callout: { fontSize: 15, lineHeight: 20, fontWeight: "400" },
    },
  }),
}));

beforeEach(() => {
  motionState.reduced = false;
  motionState.scheme = "dark";
});

describe("resolveActivityPalette", () => {
  it("resolves symbolic tints to concrete colors", () => {
    for (const scheme of ["light", "dark"] as const) {
      for (const tint of ["ember", "amber", "coral", "blue", "unknown-tint", undefined]) {
        const resolved = resolveActivityPalette(tint, scheme);
        expect(resolved.core).toMatch(/^#/);
      }
    }
    expect(resolveActivityPalette("#22C55E", "dark").core).toBe("#22C55E");
    expect(resolveActivityPalette(null, "light", "#4F46E5", "accent").core).toBe("#4F46E5");
  });
});

describe("Mobile ActivityLoader & ActivityGlyph (quiet 3-dot wave)", () => {
  it("renders 3 calm dots, static muted label, and tabular-nums elapsed duration without shimmer", () => {
    const html = renderToStaticMarkup(<ActivityLoader label="Reading files…" elapsed="0:18" tint="ember" />);
    expect(html).toContain('data-testid="activity-loader"');
    expect(html).toContain('aria-live="polite"');
    expect(html.match(/data-animated-dot="true"/g)).toHaveLength(3);
    expect(html).not.toContain("<svg");
    expect(html).not.toContain("shimmerClip");
    expect(html).toContain("Reading files…");
    expect(html).toContain("0:18");
  });

  it("uses static stepped opacities (0.4/0.7/1) under reducedMotion", () => {
    motionState.reduced = true;
    const html = renderToStaticMarkup(<ActivityGlyph size="sm" tint="blue" reducedMotion />);
    const normalized = html.replace(/&quot;/g, '"');
    expect(normalized).toContain('"opacity":0.4');
    expect(normalized).toContain('"opacity":0.7');
    expect(normalized).toContain('"opacity":1');
  });
});
