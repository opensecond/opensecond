import { createRequire } from "node:module";
import React, { type ReactElement, type ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ThemeChange, ThemeChoice, ThemePage } from "@/api";
import { builtInTheme } from "@/theme/builtIn";
import { themeFor } from "@/theme/ThemeProvider";
import { Appearance } from "./Appearance";
import { groupPresets } from "./appearanceModel";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const state = vi.hoisted(() => ({
  scheme: "light" as "light" | "dark",
  page: null as ThemePage | null,
  themePending: null as ThemeChange | null,
  look: "classic" as "warm" | "classic",
  saving: false,
  error: null as string | null,
  choose: vi.fn((_change: ThemeChange) => Promise.resolve()),
  refresh: vi.fn(() => Promise.resolve()),
  preview: vi.fn((_accent: string) => Promise.resolve(null as unknown as ThemePage)),
  pressByTestId: new Map<string, () => void>(),
  pressByLabel: new Map<string, () => void>(),
}));

vi.mock("react-native", () => ({
  Platform: {
    OS: "ios",
    select: <T,>(spec: { ios?: T; android?: T; default?: T }) => spec.ios ?? spec.default,
  },
  StyleSheet: {
    hairlineWidth: 0.5,
    create: <T extends Record<string, unknown>>(styles: T) => styles,
  },
  Appearance: {
    setColorScheme: vi.fn(),
  },
  useColorScheme: () => state.scheme,
  View: ({
    children,
    testID,
    accessibilityLabel,
    accessibilityRole,
    style,
  }: {
    children?: ReactNode;
    testID?: string;
    accessibilityLabel?: string;
    accessibilityRole?: string;
    style?: unknown;
  }) => (
    <div
      data-testid={testID}
      data-style={style ? JSON.stringify(style) : undefined}
      role={accessibilityRole}
      aria-label={accessibilityLabel}
    >
      {children}
    </div>
  ),
  Pressable: ({
    children,
    testID,
    accessibilityLabel,
    accessibilityRole,
    accessibilityState,
    onPress,
    disabled,
  }: {
    children?: ReactNode | ((arg: { pressed: boolean }) => ReactNode);
    testID?: string;
    accessibilityLabel?: string;
    accessibilityRole?: string;
    accessibilityState?: { selected?: boolean; disabled?: boolean };
    onPress?: () => void;
    disabled?: boolean;
  }) => {
    if (onPress && !disabled) {
      if (testID) state.pressByTestId.set(testID, onPress);
      if (accessibilityLabel) state.pressByLabel.set(accessibilityLabel, onPress);
    }
    const content = typeof children === "function" ? children({ pressed: false }) : children;
    return (
      <button
        type="button"
        data-testid={testID}
        role={accessibilityRole}
        aria-label={accessibilityLabel}
        aria-checked={accessibilityState?.selected}
        disabled={disabled}
      >
        {content}
      </button>
    );
  },
  Text: ({ children, style }: { children?: ReactNode; style?: unknown }) => (
    <span data-style={style ? JSON.stringify(style) : undefined}>{children}</span>
  ),
  TextInput: ({ value, placeholder, accessibilityLabel }: { value?: string; placeholder?: string; accessibilityLabel?: string }) => (
    <input readOnly value={value ?? ""} placeholder={placeholder} aria-label={accessibilityLabel} />
  ),
  Image: ({ accessibilityLabel }: { accessibilityLabel?: string }) => <img alt={accessibilityLabel ?? ""} />,
  ActivityIndicator: () => <span>loading</span>,
}));

vi.mock("react-native-svg", () => {
  const Svg = ({
    children,
    testID,
    className,
    width,
    height,
    viewBox,
    color,
    fill,
  }: {
    children?: ReactNode;
    testID?: string;
    className?: string;
    width?: string | number;
    height?: string | number;
    viewBox?: string;
    color?: string;
    fill?: string;
  }) => (
    <svg data-testid={testID} className={className} width={width} height={height} viewBox={viewBox} color={color} fill={fill}>
      {children}
    </svg>
  );
  const G = ({ children, fill }: { children?: ReactNode; fill?: string }) => <g fill={fill}>{children}</g>;
  const Path = ({ d, fill, opacity }: { d?: string; fill?: string; opacity?: number }) => <path d={d} fill={fill} opacity={opacity} />;
  const makeShape = (tag: "circle" | "rect" | "line" | "polygon" | "polyline" | "ellipse") => {
    function Shape(props: Record<string, string | number | undefined>) {
      return React.createElement(tag, props);
    }
    Shape.displayName = tag;
    return Shape;
  };
  return {
    default: Svg,
    Svg,
    G,
    Path,
    Circle: makeShape("circle"),
    Rect: makeShape("rect"),
    Line: makeShape("line"),
    Polygon: makeShape("polygon"),
    Polyline: makeShape("polyline"),
    Ellipse: makeShape("ellipse"),
  };
});

vi.mock("expo-haptics", () => ({
  selectionAsync: vi.fn(() => Promise.resolve()),
}));

vi.mock("@react-navigation/native", () => ({
  useNavigation: () => ({ navigate: vi.fn() }),
}));

vi.mock("@tanstack/react-query", () => ({
  QueryClient: class QueryClient {},
  useQuery: () => ({ data: undefined, error: null }),
}));

vi.mock("@/ui/emberFaces", () => ({
  emberFace: (tint?: string) => ({ uri: `ember-${tint ?? "ember"}` }),
}));

vi.mock("@/ui", async () => {
  const [{ Button }, { Face }, { Icon }, { Section }, { Segmented }, { Text }, { TextField }] = await Promise.all([
    import("@/ui/Button"),
    import("@/ui/Face"),
    import("@/ui/Icon"),
    import("@/ui/Section"),
    import("@/ui/Segmented"),
    import("@/ui/Text"),
    import("@/ui/TextField"),
  ]);
  return {
    Button,
    Face,
    Icon,
    Section,
    Segmented,
    Text,
    TextField,
    ListRow: () => null,
    Toggle: () => null,
  };
});

vi.mock("@/theme", async () => {
  const [builtIn, colors, fonts, tokens, warm] = await Promise.all([
    import("@/theme/builtIn"),
    import("@/theme/colors"),
    import("@/theme/fonts"),
    import("@/theme/tokens"),
    import("@/theme/warm"),
  ]);
  return {
    ...warm,
    ...builtIn,
    ...colors,
    ...fonts,
    ...tokens,
    useTheme: () => {
      const active = state.page ?? builtIn.builtInTheme;
      return themeFor(state.scheme, active.tokens, active.choice, "ios", 0.5);
    },
  };
});

vi.mock("@/services", () => ({
  prefsStore: { getState: () => ({}) },
  themeStore: {
    getState: () => ({
      choose: (change: ThemeChange) => state.choose(change),
      refresh: () => state.refresh(),
      preview: (accent: string) => state.preview(accent),
    }),
  },
}));

vi.mock("@/state/hooks", () => ({
  usePrefs: (
    selector: (s: {
      themeCache: ThemePage | null;
      theme: ThemeChoice["appearance"];
      themePending: ThemeChange | null;
      look: "warm" | "classic";
    }) => unknown,
  ) =>
    selector({
      themeCache: state.page,
      theme: "system",
      themePending: state.themePending,
      look: state.look,
    }),
  useThemeStore: (selector: (s: { saving: boolean; error: string | null }) => unknown) =>
    selector({
      saving: state.saving,
      error: state.error,
    }),
  useConnection: () => null,
}));

vi.mock("@/state/queries", () => ({
  useOpenSecondState: () => ({ data: undefined }),
}));

vi.mock("@/features/approvals/model", () => ({
  agentLine: () => "",
}));

vi.mock("@/features/chat/rooms", () => ({
  splitAgentRooms: () => ({ agents: [] }),
}));

vi.mock("@/navigation/openChat", () => ({
  openChat: vi.fn(),
}));

describe("appearanceModel", () => {
  it("groups all 17 presets into 3 quiet, 6 modern and 8 classic cards and handles fallback grouping", () => {
    const grouped = groupPresets(builtInTheme);
    expect(grouped.quiet.map((p) => p.id)).toEqual(["monochrome", "pure-black", "liquid-glass"]);
    expect(grouped.modern.map((p) => p.id)).toEqual(["linear", "raycast", "arc", "obsidian", "nord", "emerald"]);
    expect(grouped.classic.map((p) => p.id)).toEqual(["paper", "graphite", "blue", "teal", "green", "orange", "rose", "purple"]);
    expect(grouped.quiet[0]?.selected).toBe(true);
    expect(grouped.quiet[0]?.isDefault).toBe(true);

    // Server presets missing `group` or `tagline` still categorize cleanly.
    const stripped: ThemePage = {
      ...builtInTheme,
      presets: builtInTheme.presets.map(({ id, name, light, dark }) => ({ id, name, light, dark })),
      choice: { ...builtInTheme.choice, accent: "#2563EB" },
    };
    const fallback = groupPresets(stripped);
    expect(fallback.quiet).toHaveLength(3);
    expect(fallback.modern).toHaveLength(6);
    expect(fallback.classic).toHaveLength(8);
    expect(fallback.modern[0]?.tagline).toBe("Crisp obsidian & indigo");
    expect([...fallback.quiet, ...fallback.modern, ...fallback.classic].some((p) => p.selected)).toBe(false);
  });
});

describe("Appearance Studio screen", () => {
  beforeEach(() => {
    state.scheme = "light";
    state.page = builtInTheme;
    state.themePending = null;
    state.look = "classic";
    state.saving = false;
    state.error = null;
    state.choose.mockClear();
    state.refresh.mockClear();
    state.pressByTestId.clear();
    state.pressByLabel.clear();
  });

  it("leaves out the chat layout choice in the warm look, where every reply is a card bubble", () => {
    state.look = "warm";
    const html = renderToStaticMarkup(<Appearance />);
    expect(html).not.toContain("Chat layout");
    expect(html).toContain("Contrast");
  });

  it("renders all 14 miniature preset previews in active light and dark scheme and all studio controls", () => {
    const lightHtml = renderToStaticMarkup(<Appearance />);
    for (const preset of builtInTheme.presets) {
      expect(lightHtml).toContain(`data-testid="preset-card-${preset.id}"`);
      expect(lightHtml).toContain(`data-testid="preset-preview-${preset.id}"`);
      expect(lightHtml).toContain(preset.name);
      expect(lightHtml).toContain(preset.light.accent);
    }

    for (const label of [
      "System",
      "Light",
      "Dark",
      "Modern",
      "Classic",
      "Density",
      "Compact",
      "Comfortable",
      "Spacious",
      "Corner style",
      "Sharp",
      "Balanced",
      "Rounded",
      "Typography",
      "Sans",
      "Geometric",
      "Editorial",
      "Mono",
      "Contrast",
      "Standard",
      "High",
      "Chat layout",
      "Open",
      "Bubbles",
      "Custom colour",
      "Ember",
      "Amber",
      "Coral",
      "Blue flame",
    ]) {
      expect(lightHtml, `missing "${label}"`).toContain(label);
    }

    state.scheme = "dark";
    const darkHtml = renderToStaticMarkup(<Appearance />);
    expect(darkHtml).toContain("#818CF8");
    expect(darkHtml).toContain("#FF6B6B");
  });

  it("dispatches live synced updates for presets, appearance, density, radius, font, contrast, chatStyle, and emberTint", () => {
    renderToStaticMarkup(<Appearance />);

    state.pressByTestId.get("preset-card-raycast")?.();
    expect(state.choose).toHaveBeenCalledWith({ preset: "raycast", accent: null });

    state.pressByTestId.get("appearance-mode-dark")?.();
    expect(state.choose).toHaveBeenCalledWith({ appearance: "dark" });

    state.pressByLabel.get("Compact")?.();
    expect(state.choose).toHaveBeenCalledWith({ density: "compact" });

    state.pressByLabel.get("Sharp")?.();
    expect(state.choose).toHaveBeenCalledWith({ radius: "sharp" });

    state.pressByTestId.get("font-option-editorial")?.();
    expect(state.choose).toHaveBeenCalledWith({ font: "editorial" });

    state.pressByLabel.get("High")?.();
    expect(state.choose).toHaveBeenCalledWith({ contrast: "high" });

    state.pressByTestId.get("chat-style-bubbles")?.();
    expect(state.choose).toHaveBeenCalledWith({ chatStyle: "bubbles" });

    state.pressByTestId.get("ember-tint-coral")?.();
    expect(state.choose).toHaveBeenCalledWith({ emberTint: "coral" });
  });
});
