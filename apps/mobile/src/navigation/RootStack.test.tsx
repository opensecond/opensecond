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
  component: { screen: string } | ((props: { navigation: unknown; route: unknown }) => ReactElement | null);
  options?: Options | ((args: { route: { params: Record<string, unknown> } }) => Options);
}

interface CapturedPluginRouteProps {
  routeId: string;
  fallbackTitle?: string;
  params?: Readonly<Record<string, unknown>>;
  navigation?: unknown;
  route?: unknown;
}

const screens = new Map<string, ScreenProps>();
const registeredRoutes = new Map<string, { routeId: string; title: string }>([
  ["Focus", { routeId: "Focus", title: "Focus" }],
  ["Browser", { routeId: "Browser", title: "OpenSecond's browser" }],
  ["LiveScreen", { routeId: "LiveScreen", title: "Live screen" }],
  ["Diary", { routeId: "Diary", title: "Diary" }],
  ["QuickNote", { routeId: "QuickNote", title: "Quick note" }],
]);
const renderedPluginRoutes: CapturedPluginRouteProps[] = [];
let navigatorScreenOptions: Options | undefined;
const source = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");

// Every screen RootStack imports is stood in for by its name: the stack's own options are what is tested here. Its source
// file is kept, to tell the screens that float their own chrome. Dynamically hosted extension screens keep their source
// file paths below so modal chrome checks still cover them.
const files = new Map<string, string>();
const dynamicScreenFiles = new Map<string, string>([
  ["Browser", "../../node_modules/@opensecond/ext-browser/dist/mobile/BrowserScreen.js"],
  ["LiveScreen", "../../node_modules/@opensecond/ext-cloud-vm/dist/mobile/LiveScreenScreen.js"],
  ["Diary", "../../node_modules/@opensecond/ext-diary/dist/mobile/DiaryScreen.js"],
  ["QuickNote", "../../node_modules/@opensecond/ext-diary/dist/mobile/QuickNoteScreen.js"],
  ["Agents", "../../node_modules/@opensecond/ext-agents/dist/mobile/AgentsScreen.js"],
  ["AgentDetail", "../../node_modules/@opensecond/ext-agents/dist/mobile/AgentDetailScreen.js"],
  ["AgentInfo", "../../node_modules/@opensecond/ext-agents/dist/mobile/AgentInfoScreen.js"],
  ["AgentThinking", "../../node_modules/@opensecond/ext-agents/dist/mobile/AgentThinkingScreen.js"],
  ["ImportTeammate", "../../node_modules/@opensecond/ext-agents/dist/mobile/ImportTeammateScreen.js"],
]);
for (const [, names, path] of source("./RootStack.tsx").matchAll(
  /import \{ ([^}]*Screen[^}]*) \} from "@\/((?:features|plugins)\/[^"]+)";/g,
)) {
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
vi.doMock("@/features/settings/entries", () => ({ groupName: {} }));
vi.doMock("@/features/account/onboardingGate", () => ({ shouldShowSignIn: () => false }));
vi.doMock("@/plugins", () => ({
  PluginRouteScreen: (props: CapturedPluginRouteProps) => {
    renderedPluginRoutes.push(props);
    if (!registeredRoutes.has(props.routeId)) {
      return (
        <div data-testid={`plugin-route-unavailable-${props.routeId}`} role="summary">
          {props.fallbackTitle ?? `${props.routeId} is unavailable`}
        </div>
      );
    }
    return <div data-testid={`plugin-route-${props.routeId}`}>{props.routeId}</div>;
  },
  mobileKernel: {
    resolveRoute: (routeId: string) => {
      const declaration = registeredRoutes.get(routeId);
      return declaration ? { declaration } : undefined;
    },
  },
}));
vi.doMock("@/push/native", () => ({ notificationLinking: {}, createNotificationLinking: () => ({}) }));
vi.doMock("@/services", () => ({ forceRefreshRoom: vi.fn() }));
vi.doMock("@/state/hooks", () => ({ useLite: () => true, useSession: () => undefined }));
vi.doMock("@/theme", () => ({ useTheme: () => ({ colors: {} }) }));
vi.doMock("./LegacyThreadRedirect", () => ({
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
  RootStack,
  chatScreenOptions,
  linking,
  resolveLinkingStateFromPath,
} = await import("./RootStack");
renderToStaticMarkup(<RootStack />);

const optionsOf = (screen: ScreenProps, params: Record<string, unknown> = { role: "server", name: "a.pdf" }): Options =>
  typeof screen.options === "function" ? screen.options({ route: { params } }) : (screen.options ?? {});
const modals = [...screens.values()].filter((s) => ["modal", "fullScreenModal"].includes(optionsOf(s).presentation ?? ""));
const screenFile = (s: ScreenProps): string =>
  typeof s.component === "function" ? dynamicScreenFiles.get(s.name)! : files.get(s.component.screen)!;
const floats = (s: ScreenProps) => /<FloatingTopBar|_jsx\(FloatingTopBar/.test(source(screenFile(s)));

describe("the stack's modals", () => {
  it("never presents full-screen pages as fullScreenModal", () => {
    expect(modals.some((s) => optionsOf(s).presentation === "fullScreenModal")).toBe(false);
  });

  it("AddServer floats its own bar and hides the stack's header from the start", () => {
    expect(optionsOf(screens.get("AddServer")!).headerShown).toBe(false);
  });

  it("shows one bar on every modal: its own floating one, or else the stack's", () => {
    expect(modals.length).toBeGreaterThanOrEqual(7);
    const bars = modals.map((s) => [s.name, floats(s) ? "floating" : "none", optionsOf(s).headerShown === false ? "none" : "stack"]);
    for (const [name, own, stack] of bars)
      expect([own, stack], name).toEqual(own === "floating" ? ["floating", "none"] : ["none", "stack"]);
  });

  it("never leaves hiding it to setOptions, which iOS ignores on a modal", () => {
    for (const s of modals) expect(source(screenFile(s)), s.name).not.toMatch(/useFloatingChrome\(|headerShown/);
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
    "Browser",
    "LiveScreen",
    "File",
    "GroupInfo",
    "AgentInfo",
    "Apps",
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
    ["Browser", BROWSER_SCREEN_OPTIONS],
    ["LiveScreen", LIVE_SCREEN_OPTIONS],
    ["File", FILE_SCREEN_OPTIONS],
  ] as const)("restricts %s interactive pop to the left edge so mid-screen gestures remain unobstructed", (name, expected) => {
    const opts = optionsOf(screens.get(name)!);
    expect(opts).toMatchObject(expected);
    expect(opts.gestureEnabled).toBe(true);
    expect(opts.fullScreenGestureEnabled).toBe(false);
  });

  it.each(["Chat", "More", "Threads", "Browser", "GroupInfo", "AgentInfo", "Apps", "Settings", "Agents", "Notifications"])(
    "hides the native stack header statically on floating-chrome screen %s",
    (name) => {
      expect(optionsOf(screens.get(name)!).headerShown, name).toBe(false);
    },
  );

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
      ["browser", "Browser"],
      ["apps", "Apps"],
      ["diary", "Diary"],
      ["note", "QuickNote"],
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

  it("delegates unmatched cold-launch deep-link paths to ExtensionRoute with Tabs beneath via resolveLinkingStateFromPath", async () => {
    const { createClientKernel } = await import("@opensecond/client-kernel");
    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerPlugin({
      manifest: {
        id: "tracker",
        name: "Tracker",
        version: "0.1.0",
        description: "Test route alias plugin",
        platforms: ["mobile"],
        capabilities: ["routes"],
        routes: [{ routeId: "TrackerDetail", title: "Tracker Detail", aliases: ["tracker/:slug"] }],
      },
    });

    const extState = resolveLinkingStateFromPath("tracker/sprint-4", linking.config, kernel, getStateFromPath);
    expect(extState?.routes).toEqual([
      { name: "Tabs" },
      {
        name: "ExtensionRoute",
        params: {
          routeId: "TrackerDetail",
          title: "Tracker Detail",
          params: { slug: "sprint-4" },
        },
      },
    ]);

    // Built-in routes retain precedence and unmatched non-alias paths remain undefined.
    const chatState = resolveLinkingStateFromPath("chat?room=9", linking.config, kernel, getStateFromPath);
    expect(chatState?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(resolveLinkingStateFromPath("unmatched/path", linking.config, kernel, getStateFromPath)).toBeUndefined();
    expect(resolveLinkingStateFromPath("sso-callback?code=1", linking.config, kernel, getStateFromPath)).toBeUndefined();
  });

  it("removes all static imports of optional extension screens from RootStack.tsx", () => {
    expect(source("./RootStack.tsx")).not.toMatch(/@\/features\/(?:focus|diary|cloudVm|browser|tasks|issues|needsYou|liveWork|aboutYou)\b/);
    for (const removed of [
      "IssueDetail",
      "OlderIssues",
      "Waiting",
      "TaskList",
      "Task",
      "Project",
      "Area",
      "Today",
      "RunOnDevice",
      "RenameTask",
    ]) {
      expect(screens.has(removed), removed).toBe(false);
    }
  });

  it("routes Browser, LiveScreen, Diary, and QuickNote through PluginRouteScreen forwarding navigation, route, and params", () => {
    const cases = [
      {
        name: "Browser",
        fallbackTitle: "Browser is unavailable",
        expectedOptions: BROWSER_SCREEN_OPTIONS,
        params: undefined,
      },
      {
        name: "LiveScreen",
        fallbackTitle: "Live screen is unavailable",
        expectedOptions: LIVE_SCREEN_OPTIONS,
        params: { vmId: "vm-42", hostname: "hut-1" },
      },
      {
        name: "Diary",
        fallbackTitle: "Diary is unavailable",
        expectedOptions: { title: "Diary" },
        params: undefined,
      },
      {
        name: "QuickNote",
        fallbackTitle: "Quick note is unavailable",
        expectedOptions: { title: "Quick note", presentation: "modal" },
        params: { uid: "note-7" },
      },
    ] as const;

    const renderRoute = (name: string, navigation: unknown, route: unknown): string => {
      const Screen = screens.get(name)!.component;
      if (typeof Screen !== "function") {
        throw new Error(`Expected ${name} to be rendered via a PluginRouteScreen wrapper`);
      }
      return renderToStaticMarkup(<Screen navigation={navigation} route={route} />);
    };

    for (const item of cases) {
      const screen = screens.get(item.name);
      expect(screen, item.name).toBeDefined();
      expect(optionsOf(screen!), item.name).toEqual(item.expectedOptions);

      renderedPluginRoutes.length = 0;
      const navigation = { navigate: vi.fn(), goBack: vi.fn() };
      const route = { key: `${item.name}-1`, name: item.name, params: item.params };
      const html = renderRoute(item.name, navigation, route);

      expect(html, item.name).toContain(`data-testid="plugin-route-${item.name}"`);
      expect(renderedPluginRoutes).toHaveLength(1);
      expect(renderedPluginRoutes[0]).toEqual({
        routeId: item.name,
        fallbackTitle: item.fallbackTitle,
        navigation,
        route,
        params: item.params,
      });
    }
  });

  it("renders calm fallbacks without crashing when diary, cloud-vm, or browser routes are removed from mobileKernel", () => {
    const renderRoute = (name: string, params?: Record<string, unknown>): string => {
      const Screen = screens.get(name)!.component;
      if (typeof Screen !== "function") {
        throw new Error(`Expected ${name} to be rendered via a PluginRouteScreen wrapper`);
      }
      return renderToStaticMarkup(<Screen navigation={{ goBack: vi.fn() }} route={{ key: `${name}-1`, name, params }} />);
    };

    const removals = [
      { routeId: "Diary", fallbackTitle: "Diary is unavailable" },
      { routeId: "QuickNote", fallbackTitle: "Quick note is unavailable" },
      { routeId: "LiveScreen", fallbackTitle: "Live screen is unavailable" },
      { routeId: "Browser", fallbackTitle: "Browser is unavailable" },
    ] as const;

    const saved = new Map(registeredRoutes);
    try {
      for (const { routeId, fallbackTitle } of removals) {
        registeredRoutes.delete(routeId);
        const directHtml = renderRoute(routeId, routeId === "LiveScreen" ? { vmId: "vm-1" } : undefined);
        expect(directHtml, routeId).toContain(`data-testid="plugin-route-unavailable-${routeId}"`);
        expect(directHtml, routeId).toContain('role="summary"');
        expect(directHtml, routeId).toContain(fallbackTitle);

        const extHtml = renderRoute("ExtensionRoute", { routeId });
        expect(extHtml, `ExtensionRoute:${routeId}`).toContain(`data-testid="plugin-route-unavailable-${routeId}"`);
        expect(optionsOf(screens.get("ExtensionRoute")!, { routeId })).toEqual({ title: routeId });
      }
    } finally {
      registeredRoutes.clear();
      for (const [k, v] of saved) registeredRoutes.set(k, v);
    }
  });
});
