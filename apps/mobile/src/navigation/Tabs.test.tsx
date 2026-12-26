import { createRequire } from "node:module";
import type { ComponentType, ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; style?: unknown } & Record<string, unknown>;

const world = vi.hoisted(() => ({
  press: new Map<string, () => void>(),
  navigate: vi.fn(),
  bumpRevealNewest: vi.fn(),
  mainRoomId: 1,
  mainUnread: 0,
}));

vi.mock("react-native", () => ({
  Keyboard: { addListener: () => ({ remove: vi.fn() }) },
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
  useReducedMotion: () => false,
  useSharedValue: (v: number) => ({ value: v }),
  withTiming: (v: number) => v,
}));
vi.mock("react-native-svg", () => ({
  default: ({ children }: Props) => <svg>{children}</svg>,
  Circle: () => <circle />,
  Path: () => <path />,
}));
vi.mock("expo-blur", () => ({
  BlurTargetView: ({ children }: Props) => <div>{children}</div>,
  BlurView: ({ children }: Props) => <div data-blur="true">{children}</div>,
}));
vi.mock("expo-glass-effect", () => ({
  isLiquidGlassAvailable: () => true,
  GlassView: ({ children }: Props) => <div data-glass="true">{children}</div>,
}));
vi.mock("@react-navigation/native", () => ({
  CommonActions: { navigate: (name: string, params?: unknown) => ({ type: "NAVIGATE", payload: { name, params } }) },
  TabRouter: {},
  createNavigatorFactory: (Navigator: ComponentType<{ initialRouteName?: string; children?: ReactNode }>) => () => ({
    Navigator,
    Screen: () => null,
  }),
  useIsFocused: () => true,
  useNavigation: () => ({ navigate: world.navigate }),
  useNavigationBuilder: () => ({
    state: {
      index: 0,
      key: "tabs",
      routes: [
        { key: "home-1", name: "Home" },
        { key: "you-1", name: "You" },
      ],
    },
    descriptors: {
      "home-1": { render: () => null },
      "you-1": { render: () => null },
    },
    navigation: { dispatch: vi.fn() },
    NavigationContent: ({ children }: { children?: ReactNode }) => <>{children}</>,
  }),
}));
vi.mock("@/config", () => ({ mainRoom: 1 }));
vi.mock("@/features/chat/channels", () => ({ assistantName: () => "Juniper" }));
vi.mock("@/features/chat/rooms", () => ({ mainRoomOf: () => world.mainRoomId }));
vi.mock("@/features/more/OwnerAvatar", () => ({
  OwnerAvatar: ({ size, active }: { size: number; active?: boolean }) => <b data-owner={size} data-active={String(active)} />,
}));
vi.mock("@/features/more/YouScreen", () => ({ YouScreen: () => null }));
vi.mock("@/features/notifications/model", () => ({ isRoomMuted: () => false }));
vi.mock("@/features/team/HomeScreen", () => ({ HomeScreen: () => null }));
vi.mock("@/features/team/model", () => ({
  chatCountsSummary: () => ({ chatsBadge: 0, mainWaiting: 0, mainUnread: world.mainUnread }),
  homeRows: () => [],
}));
vi.mock("@/features/team/rings", () => ({
  buildTeammateRings: () => new Map(),
  ringArcSegments: () => [],
}));
vi.mock("@/services", () => ({
  roomSyncStore: { getState: () => ({ bumpRevealNewest: world.bumpRevealNewest }) },
}));
vi.mock("@/state/actions", () => ({ selectActionGone: () => new Set<number>() }));
vi.mock("@/state/hooks", () => ({
  useActions: () => new Set<number>(),
  useRoomNotificationsStore: (select: (s: Record<string, never>) => unknown) => select({}),
}));
vi.mock("@/state/queries", () => ({
  useOpenSecondState: () => ({ data: { rooms: [], agents: [] } }),
}));
vi.mock("@/state/roomNotifications", () => ({ selectRoomNotificationPrefs: () => ({}) }));
vi.mock("@/state/spaces", () => ({ useSpaces: () => ({ data: { spaces: [] } }) }));
vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: "dark",
    colors: { background: "#0C0C0C", text: "#F5F2EC" },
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
vi.mock("@/ui", () => ({
  TeammateAvatar: ({ name, size }: { name: string; size: number }) => <b data-avatar={name} data-size={size} />,
  Text: ({ children }: Props) => <span>{children}</span>,
  TranslucentBars: { Provider: ({ children }: { children?: ReactNode }) => <>{children}</> },
  useReduceTransparency: () => false,
}));

const { Tabs } = await import("./Tabs");

beforeEach(() => {
  world.press.clear();
  world.navigate.mockReset();
  world.bumpRevealNewest.mockReset();
  world.mainRoomId = 1;
  world.mainUnread = 0;
});

describe("Tabs bottom bar main-agent navigation", () => {
  it("opens the main chat without autoFocus when tapping the middle button with no unread messages", () => {
    renderToStaticMarkup(<Tabs />);
    const openMain = world.press.get("bottom-bar-main");
    expect(openMain).toBeTypeOf("function");
    openMain!();

    expect(world.bumpRevealNewest).not.toHaveBeenCalled();
    expect(world.navigate).toHaveBeenCalledOnce();
    expect(world.navigate).toHaveBeenCalledWith("Chat", { room: 1, fromTab: true });
    expect(world.navigate.mock.calls[0]?.[1]).not.toHaveProperty("autoFocus");
  });

  it("reveals newest messages when mainUnread > 0 and still opens the main chat without autoFocus", () => {
    world.mainRoomId = 42;
    world.mainUnread = 3;
    renderToStaticMarkup(<Tabs />);
    world.press.get("bottom-bar-main")!();

    expect(world.bumpRevealNewest).toHaveBeenCalledOnce();
    expect(world.bumpRevealNewest).toHaveBeenCalledWith(42);
    expect(world.navigate).toHaveBeenCalledOnce();
    expect(world.navigate).toHaveBeenCalledWith("Chat", { room: 42, fromTab: true });
    expect(world.navigate.mock.calls[0]?.[1]).not.toHaveProperty("autoFocus");
  });
});
