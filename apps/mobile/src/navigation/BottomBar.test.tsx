import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;

const world = vi.hoisted(() => ({
  reduceTransparency: false,
  reducedMotion: false,
  press: new Map<string, () => void>(),
}));

vi.mock("react-native", () => ({
  Platform: { OS: "ios" },
  StyleSheet: { create: <T,>(s: T) => s, absoluteFill: {} },
  useWindowDimensions: () => ({ width: 393, height: 852 }),
  View: ({ children, testID, accessibilityLabel, style }: Props) => (
    <div data-testid={testID} aria-label={accessibilityLabel} data-style={style ? JSON.stringify(style) : undefined}>
      {children}
    </div>
  ),
  Pressable: ({ children, testID, accessibilityLabel, accessibilityState, onPress }: Props) => {
    if (testID && onPress) world.press.set(testID, onPress as () => void);
    const selected = (accessibilityState as { selected?: boolean } | undefined)?.selected;
    return (
      <button data-testid={testID} aria-label={accessibilityLabel} aria-selected={selected}>
        {children}
      </button>
    );
  },
}));
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 59, bottom: 34, left: 0, right: 0 }) }));
vi.mock("react-native-reanimated", () => ({
  default: {
    View: ({ children, testID, style, accessibilityElementsHidden }: Props) => (
      <div
        data-testid={testID}
        aria-hidden={accessibilityElementsHidden ? "true" : undefined}
        data-style={style ? JSON.stringify(style) : undefined}
      >
        {children}
      </div>
    ),
  },
  Easing: { bezier: () => () => 0 },
  useAnimatedStyle: (fn: () => unknown) => fn(),
  useReducedMotion: () => world.reducedMotion,
  useSharedValue: (v: number) => ({ value: v }),
  withTiming: (v: number) => v,
}));
vi.mock("react-native-svg", () => ({
  default: ({ children }: Props) => <svg>{children}</svg>,
  Circle: () => <circle />,
  Path: () => <path />,
}));
vi.mock("expo-blur", () => ({
  BlurView: ({ children }: Props) => <div data-blur="true">{children}</div>,
}));
vi.mock("expo-glass-effect", () => ({
  isLiquidGlassAvailable: () => true,
  GlassView: ({ children }: Props) => <div data-glass="true">{children}</div>,
}));
vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    colors: { text: "#F5F2EC" },
    warm: {
      glassShadow: "#000000",
      barRimEdge: "rgba(255, 255, 255, 0.14)",
      barRimTop: "rgba(255, 255, 255, 0.38)",
      barGlassTint: "rgba(46, 46, 46, 0.34)",
      barGlassAndroidTint: "rgba(34, 34, 38, 0.58)",
      barGlassSolid: "#262626",
      barPillSelected: "rgba(0, 0, 0, 0.32)",
      ringNeeds: "#FFB84D",
      ringMoving: "#5FC48D",
      ringUpNext: "rgba(255, 255, 255, 0.24)",
      ringTrack: "#2A2A2A",
    },
  }),
}));
vi.mock("@/features/more/OwnerAvatar", () => ({
  OwnerAvatar: ({ size, active }: { size: number; active?: boolean }) => <b data-owner={size} data-active={String(active)} />,
}));
vi.mock("@/ui", () => ({
  TeammateAvatar: ({ name, size }: { name: string; size: number }) => <b data-avatar={name} data-size={size} />,
  Text: ({ children }: Props) => <span>{children}</span>,
  useReduceTransparency: () => world.reduceTransparency,
}));

const { BottomBar, bottomBarSpace } = await import("./BottomBar");

beforeEach(() => {
  world.reduceTransparency = false;
  world.reducedMotion = false;
  world.press.clear();
});

describe("BottomBar", () => {
  it("renders Chats, the real main agent name, and You with badges and glass surface", () => {
    const onSelectTab = vi.fn();
    const onOpenMain = vi.fn();
    const html = renderToStaticMarkup(
      <BottomBar
        activeTab="Home"
        mainName="Juniper"
        chatsBadge={4}
        mainWaiting={2}
        mainUnread={1}
        onSelectTab={onSelectTab}
        onOpenMain={onOpenMain}
      />,
    );
    expect(html).toContain('data-testid="bottom-bar-surface-glass"');
    expect(html).toContain('data-glass="true"');
    expect(html).toContain("Juniper");
    expect(html).toContain('data-testid="bottom-bar-chats-badge"');
    expect(html).toContain(">4<");
    expect(html).toContain('data-testid="bottom-bar-main-badge"');
    expect(html).toContain(">2<");
    expect(html).not.toContain('data-testid="bottom-bar-main-dot"');
    expect(html).toContain('aria-label="Chats, 4 chats with something new"');
    expect(html).toContain('aria-label="Juniper, 2 questions waiting for you. Opens chat"');
    expect(html).toContain('aria-selected="true"');

    // Pill rests on slot 0 when Home is active.
    expect(html.replaceAll("&quot;", '"')).toContain('"translateX":0');

    world.press.get("bottom-bar-main")!();
    expect(onOpenMain).toHaveBeenCalledOnce();
    expect(onOpenMain).toHaveBeenCalledWith();
    world.press.get("bottom-bar-you")!();
    expect(onSelectTab).toHaveBeenCalledWith("You");
  });

  it("slides the selected pill directly to You (slot 2) and never rests on the main agent shortcut", () => {
    const html = renderToStaticMarkup(
      <BottomBar
        activeTab="You"
        mainName="Atlas"
        chatsBadge={0}
        mainWaiting={0}
        mainUnread={3}
        onSelectTab={() => undefined}
        onOpenMain={() => undefined}
      />,
    );
    expect(html).not.toContain('data-testid="bottom-bar-chats-badge"');
    expect(html).not.toContain('data-testid="bottom-bar-main-badge"');
    expect(html).toContain('data-testid="bottom-bar-main-dot"');
    expect(html).toContain('aria-label="Atlas, new message. Opens chat"');
    // Capsule width 344 - 8 padding - 2 border = 334, slot width = 334 / 3, slot 2 translateX = 668 / 3.
    const pillMatch = /"translateX":([0-9.]+)/.exec(html.replaceAll("&quot;", '"'));
    expect(Number(pillMatch?.[1])).toBeCloseTo((334 / 3) * 2, 2);
  });

  it("uses solid fallback when Reduce Transparency is on and hides cleanly when keyboard is open", () => {
    world.reduceTransparency = true;
    world.reducedMotion = true;
    const html = renderToStaticMarkup(
      <BottomBar
        activeTab="Home"
        mainName="Ember"
        chatsBadge={0}
        mainWaiting={0}
        mainUnread={0}
        hidden
        onSelectTab={() => undefined}
        onOpenMain={() => undefined}
      />,
    );
    expect(html).toContain('data-testid="bottom-bar-surface-solid"');
    expect(html).not.toContain('data-glass="true"');
    expect(html).toContain('aria-hidden="true"');
    expect(html.replaceAll("&quot;", '"')).toContain('"opacity":0');
    expect(bottomBarSpace(34)).toBe(64 + 22 + 18);
  });
});
