import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

interface Options {
  title?: string;
  presentation?: string;
  headerShown?: boolean;
  gestureEnabled?: boolean;
  fullScreenGestureEnabled?: boolean;
  animation?: string;
  animationDuration?: number;
  scrollEdgeEffects?: { top?: string; bottom?: string };
}
interface ScreenProps {
  name: string;
  component: { screen: string };
  options?: Options | ((args: { route: { params: Record<string, unknown> } }) => Options);
}

const screens = new Map<string, ScreenProps>();
let navigatorScreenOptions: Options | undefined;
const source = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");

// Every screen RootStack imports is stood in for by its name: the stack's own options are what is tested here. Its source
// file is kept, to tell the screens that float their own chrome.
const files = new Map<string, string>();
for (const [, names, path] of source("./RootStack.tsx").matchAll(/import \{ ([^}]*Screen[^}]*) \} from "@\/(features\/[^"]+)";/g)) {
  const module: Record<string, { screen: string }> = {};
  for (const name of names!.split(",").map((n) => n.trim())) {
    module[name] = { screen: name };
    files.set(name, `../${path}.tsx`);
  }
  vi.doMock(`@/${path}`, () => module);
}

vi.doMock("react-native", () => ({ Platform: { OS: "ios" } }));
vi.doMock("@react-navigation/native-stack", () => ({
  createNativeStackNavigator: () => ({
    Navigator: ({ children, screenOptions }: { children: ReactNode; screenOptions?: Options }) => {
      navigatorScreenOptions = screenOptions;
      return children;
    },
    Screen: (props: ScreenProps) => {
      screens.set(props.name, props);
      return null;
    },
  }),
}));
vi.doMock("@/config", () => ({ linkSchemes: [] }));
vi.doMock("@/config/account", () => ({ accountConfig: null }));
vi.doMock("@/features/aboutYou/facts", () => ({ aboutYouTitle: "About you" }));
vi.doMock("@/features/settings/entries", () => ({ groupName: {} }));
vi.doMock("@/features/account/onboardingGate", () => ({ shouldShowSignIn: () => false }));
vi.doMock("@/plugins", () => ({
  PluginRouteScreen: () => null,
  mobileKernel: {
    resolveRoute: (routeId: string) => (routeId === "Focus" ? { declaration: { routeId: "Focus", title: "Focus" } } : undefined),
  },
}));
vi.doMock("@/push/native", () => ({ notificationLinking: {}, createNotificationLinking: () => ({}) }));
vi.doMock("@/services", () => ({ forceRefreshRoom: vi.fn() }));
vi.doMock("@/state/hooks", () => ({ useLite: () => true, useSession: () => undefined }));
vi.doMock("@/theme", () => ({ useTheme: () => ({ colors: {} }) }));
vi.doMock("./LegacyThreadRedirect", () => ({
  TaskRedirectScreen: { screen: "TaskRedirectScreen" },
  SessionRedirectScreen: { screen: "SessionRedirectScreen" },
}));
vi.doMock("./Tabs", () => ({ Tabs: { screen: "Tabs" } }));
vi.doMock("./TopBar", () => ({ TopBar: () => null }));

const app = createRequire(import.meta.url);
const corePath = createRequire(app.resolve("@react-navigation/native")).resolve("@react-navigation/core");
const { getStateFromPath } = (await import(pathToFileURL(corePath).href)) as Pick<
  typeof import("@react-navigation/native"),
  "getStateFromPath"
>;

const {
  BROWSER_SCREEN_OPTIONS,
  CHAT_SCREEN_OPTIONS,
  CHAT_TAB_SCREEN_OPTIONS,
  FILE_SCREEN_OPTIONS,
  LIVE_SCREEN_OPTIONS,
  MORE_SCREEN_OPTIONS,
  THREADS_SCREEN_OPTIONS,
  WAITING_SCREEN_OPTIONS,
  RootStack,
  chatScreenOptions,
  linking,
} = await import("./RootStack");
renderToStaticMarkup(<RootStack />);

const optionsOf = (screen: ScreenProps, params: Record<string, unknown> = { role: "server", name: "a.pdf" }): Options =>
  typeof screen.options === "function" ? screen.options({ route: { params } }) : (screen.options ?? {});
const modals = [...screens.values()].filter((s) => ["modal", "fullScreenModal"].includes(optionsOf(s).presentation ?? ""));
const floats = (s: ScreenProps) => source(files.get(s.component.screen)!).includes("<FloatingTopBar");

describe("the stack's modals", () => {
  it("never presents full-screen pages as fullScreenModal", () => {
    expect(modals.some((s) => optionsOf(s).presentation === "fullScreenModal")).toBe(false);
  });

  it("AddServer floats its own bar and hides the stack's header from the start", () => {
    expect(optionsOf(screens.get("AddServer")!).headerShown).toBe(false);
  });

  it("shows one bar on every modal: its own floating one, or else the stack's", () => {
    expect(modals.length).toBeGreaterThanOrEqual(9);
    const bars = modals.map((s) => [s.name, floats(s) ? "floating" : "none", optionsOf(s).headerShown === false ? "none" : "stack"]);
    for (const [name, own, stack] of bars)
      expect([own, stack], name).toEqual(own === "floating" ? ["floating", "none"] : ["none", "stack"]);
  });

  it("never leaves hiding it to setOptions, which iOS ignores on a modal", () => {
    for (const s of modals) expect(source(files.get(s.component.screen)!), s.name).not.toMatch(/useFloatingChrome\(|headerShown/);
  });
});

describe("consistent iOS left-edge swipe-back on pushed stack routes", () => {
  it("enables native swipe-back by default on RootStack", () => {
    expect(navigatorScreenOptions?.gestureEnabled).toBe(true);
  });

  it("mounts Chat directly on the root stack with left-edge swipe-back enabled and full-screen swipe off", () => {
    const chat = screens.get("Chat");
    expect(chat).toBeDefined();
    const opts = optionsOf(chat!);
    expect(opts.presentation).toBeUndefined();
    expect(opts).toEqual(CHAT_SCREEN_OPTIONS);
    expect(opts).toEqual({
      headerShown: false,
      gestureEnabled: true,
      fullScreenGestureEnabled: false,
      scrollEdgeEffects: { top: "hidden", bottom: "hidden" },
    });
  });

  it("uses a crisp tab-style cross-fade when opening main chat from the bottom bar", () => {
    const chat = screens.get("Chat");
    expect(chat).toBeDefined();
    const opts = optionsOf(chat!, { room: 1, fromTab: true });
    expect(opts).toEqual(CHAT_TAB_SCREEN_OPTIONS);
    expect(opts).toEqual({
      headerShown: false,
      gestureEnabled: true,
      fullScreenGestureEnabled: false,
      animation: "fade",
      animationDuration: 150,
      scrollEdgeEffects: { top: "hidden", bottom: "hidden" },
    });
  });

  it("preserves the default stack push transition for regular chats opened outside the bottom bar", () => {
    const chat = screens.get("Chat");
    expect(chat).toBeDefined();
    for (const opts of [
      optionsOf(chat!, { room: 7 }),
      optionsOf(chat!, { room: 7, fromTab: false }),
      chatScreenOptions({ route: { params: undefined } }),
    ]) {
      expect(opts).toEqual(CHAT_SCREEN_OPTIONS);
      expect(opts.animation).toBeUndefined();
      expect(opts.animationDuration).toBeUndefined();
    }
  });

  it.each([
    "Chat",
    "More",
    "Threads",
    "Waiting",
    "Browser",
    "LiveScreen",
    "File",
    "GroupInfo",
    "AgentInfo",
    "Apps",
    "TeamDrawer",
    "Settings",
    "Agents",
    "Notifications",
  ])("pushes %s on RootStack with swipe-back enabled", (name) => {
    const screen = screens.get(name);
    expect(screen, name).toBeDefined();
    const opts = optionsOf(screen!);
    expect(opts.presentation, name).toBeUndefined();
    expect(opts.gestureEnabled, name).not.toBe(false);
  });

  it.each([
    ["Chat", CHAT_SCREEN_OPTIONS],
    ["Waiting", WAITING_SCREEN_OPTIONS],
    ["Browser", BROWSER_SCREEN_OPTIONS],
    ["LiveScreen", LIVE_SCREEN_OPTIONS],
    ["File", FILE_SCREEN_OPTIONS],
  ] as const)("restricts %s interactive pop to the left edge so mid-screen gestures remain unobstructed", (name, expected) => {
    const opts = optionsOf(screens.get(name)!);
    expect(opts).toMatchObject(expected);
    expect(opts.gestureEnabled).toBe(true);
    expect(opts.fullScreenGestureEnabled).toBe(false);
  });

  it.each([
    "Chat",
    "More",
    "Threads",
    "Waiting",
    "Browser",
    "GroupInfo",
    "AgentInfo",
    "Apps",
    "TeamDrawer",
    "Settings",
    "Agents",
    "Notifications",
  ])("hides the native stack header statically on floating-chrome screen %s", (name) => {
    expect(optionsOf(screens.get(name)!).headerShown, name).toBe(false);
  });

  it("exports pushed options for More and Threads", () => {
    expect(optionsOf(screens.get("More")!)).toEqual(MORE_SCREEN_OPTIONS);
    expect(optionsOf(screens.get("Threads")!)).toEqual(THREADS_SCREEN_OPTIONS);
  });

  it("places Tabs beneath cold-launched deep links so swipe-back returns Home", () => {
    expect(linking.config?.initialRouteName).toBe("Tabs");

    const withRoom = getStateFromPath("chat?room=4", linking.config);
    expect(withRoom?.index).toBe(1);
    expect(withRoom?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(withRoom?.routes[1]?.params).toEqual({ room: 4 });

    for (const [path, routeName] of [
      ["chat", "Chat"],
      ["waiting", "Waiting"],
      ["browser", "Browser"],
      ["apps", "Apps"],
      ["diary", "Diary"],
      ["approvals", "Approvals"],
      ["more", "More"],
    ] as const) {
      const state = getStateFromPath(path, linking.config);
      expect(state?.index, path).toBe(1);
      expect(
        state?.routes.map((r) => r.name),
        path,
      ).toEqual(["Tabs", routeName]);
    }
  });

  it("mounts Focus and ExtensionRoute through the extension route host with fallback titles", () => {
    const focus = screens.get("Focus");
    expect(focus).toBeDefined();
    expect(optionsOf(focus!)).toEqual({ title: "Focus" });

    const extensionRoute = screens.get("ExtensionRoute");
    expect(extensionRoute).toBeDefined();
    expect(optionsOf(extensionRoute!, { routeId: "Custom", title: "Custom Title" })).toEqual({ title: "Custom Title" });
    expect(optionsOf(extensionRoute!, { routeId: "Focus" })).toEqual({ title: "Focus" });
    expect(optionsOf(extensionRoute!, { routeId: "Unregistered" })).toEqual({ title: "Unregistered" });
    expect(optionsOf(extensionRoute!, {})).toEqual({ title: "Extension" });
  });
});
