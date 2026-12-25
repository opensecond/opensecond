import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; accessibilityLabel?: string; onPress?: () => void } & Record<string, unknown>;

const world = vi.hoisted(() => ({
  scheme: "dark" as "light" | "dark",
  setLight: vi.fn(),
  navigate: vi.fn(),
  press: new Map<string, () => void>(),
}));

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s },
  View: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
  ScrollView: ({ children }: Props) => <div>{children}</div>,
  Pressable: ({ children, testID, accessibilityLabel, onPress }: Props) => {
    if (testID && onPress) world.press.set(testID, onPress);
    return (
      <button data-testid={testID} aria-label={accessibilityLabel}>
        {children}
      </button>
    );
  },
}));
vi.mock("react-native-safe-area-context", () => ({ useSafeAreaInsets: () => ({ top: 59, bottom: 34, left: 0, right: 0 }) }));
vi.mock("expo-haptics", () => ({ selectionAsync: vi.fn(async () => undefined) }));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));
vi.mock("@/services", () => ({ prefsStore: { getState: () => ({ setLight: world.setLight }) } }));
vi.mock("@/state/connection", () => ({ connectionDiagnosis: () => "online" }));
vi.mock("@/state/hooks", () => ({
  useConnection: (pick: () => unknown) => pick(),
  usePrefs: (pick: (s: unknown) => unknown) => pick({ homeDeviceName: "Studio" }),
  usePush: (pick: (s: unknown) => unknown) => pick({ permission: "granted", registered: true }),
}));
vi.mock("@/state/queries", () => ({ useOpenSecondState: () => ({ data: {} }) }));
vi.mock("@/state/spaces", () => ({
  useSpaces: () => ({
    data: {
      spaces: [
        { id: 1, name: "Product Studio" },
        { id: 2, name: "Home" },
      ],
    },
  }),
  useConnections: () => ({
    data: {
      connections: [
        { id: "gmail:1", connector: "gmail", kind: "app" },
        { id: "slack:1", connector: "slack", kind: "app" },
        { id: "github:1", connector: "github", kind: "app" },
        { id: "linear:1", connector: "linear", kind: "app" },
      ],
    },
  }),
}));
vi.mock("@/features/apps/logos/AppLogoTile", () => ({
  AppLogoTile: ({ connector }: { connector: string }) => <i data-logo={connector} />,
}));
vi.mock("@/features/more/OwnerAvatar", () => ({
  OwnerAvatar: ({ size }: { size: number }) => <b data-owner-avatar={size} />,
}));
vi.mock("@/navigation/BottomBar", () => ({ bottomBarSpace: () => 96 }));
vi.mock("@/theme", () => ({
  minTap: 44,
  useTheme: () => ({
    scheme: world.scheme,
    colors: { text: "#F5F2EC", textSecondary: "#B0ACA6", textTertiary: "#94908A", surfaceL3: "#212121" },
    warm: { paper: "#0D0D0D", userBubble: "#2E2E2E" },
  }),
}));
vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => <i data-icon={name} />,
  Text: ({ children }: Props) => <span>{children}</span>,
  WarmGlow: () => null,
}));

const { YouScreen } = await import("./YouScreen");

beforeEach(() => {
  world.scheme = "dark";
  world.setLight.mockClear();
  world.navigate.mockClear();
  world.press.clear();
});

describe("YouScreen", () => {
  it("renders profile, Apps (up to 3 logos), Notifications, Appearance toggle, and Settings", () => {
    const props = { navigation: { navigate: world.navigate }, route: { key: "You", name: "You" } };
    const html = renderToStaticMarkup(<YouScreen {...(props as unknown as Parameters<typeof YouScreen>[0])} />);
    expect(html).toContain('data-owner-avatar="92"');
    expect(html).toContain("Product Studio and Home");
    expect(html).toContain('data-logo="gmail"');
    expect(html).toContain('data-logo="slack"');
    expect(html).toContain('data-logo="github"');
    expect(html).not.toContain('data-logo="linear"');
    expect(html).toContain("Notifications");
    expect(html).toContain(">On<");
    expect(html).toContain("Morning");
    expect(html).toContain("Evening");
    expect(html).toContain("Settings");

    world.press.get("you-apps")!();
    expect(world.navigate).toHaveBeenLastCalledWith("Apps");
    world.press.get("you-notifications")!();
    expect(world.navigate).toHaveBeenLastCalledWith("Notifications");
    world.press.get("you-settings")!();
    expect(world.navigate).toHaveBeenLastCalledWith("Settings");
    world.press.get("you-appearance-morning")!();
    expect(world.setLight).toHaveBeenCalledWith("morning");
  });
});
