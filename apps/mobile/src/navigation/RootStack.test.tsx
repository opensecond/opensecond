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
  scrollEdgeEffects?: { top?: string; bottom?: string };
}
interface ScreenProps {
  name: string;
  component: { screen: string };
  options?: Options | ((args: { route: { params: Record<string, unknown> } }) => Options);
}

const screens = new Map<string, ScreenProps>();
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
    Navigator: ({ children }: { children: ReactNode }) => children,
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

const { CHAT_SCREEN_OPTIONS, RootStack, linking } = await import("./RootStack");
renderToStaticMarkup(<RootStack />);

const optionsOf = (screen: ScreenProps): Options =>
  typeof screen.options === "function" ? screen.options({ route: { params: { role: "server", name: "a.pdf" } } }) : (screen.options ?? {});
const modals = [...screens.values()].filter((s) => ["modal", "fullScreenModal"].includes(optionsOf(s).presentation ?? ""));
const floats = (s: ScreenProps) => source(files.get(s.component.screen)!).includes("<FloatingTopBar");

describe("the stack's modals", () => {
  it.each(["Waiting", "AddServer", "Browser"])("%s floats its own bar and hides the stack's header from the start", (name) => {
    expect(optionsOf(screens.get(name)!).headerShown).toBe(false);
  });

  it("shows one bar on every modal: its own floating one, or else the stack's", () => {
    expect(modals.length).toBeGreaterThan(10);
    const bars = modals.map((s) => [s.name, floats(s) ? "floating" : "none", optionsOf(s).headerShown === false ? "none" : "stack"]);
    for (const [name, own, stack] of bars)
      expect([own, stack], name).toEqual(own === "floating" ? ["floating", "none"] : ["none", "stack"]);
  });

  it("never leaves hiding it to setOptions, which iOS ignores on a modal", () => {
    for (const s of modals) expect(source(files.get(s.component.screen)!), s.name).not.toMatch(/useFloatingChrome\(|headerShown/);
  });
});

describe("the Chat stack route", () => {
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

  it("places Tabs beneath Chat when cold-launching from a chat deep link or notification", () => {
    expect(linking.config?.initialRouteName).toBe("Tabs");

    const withRoom = getStateFromPath("chat?room=4", linking.config);
    expect(withRoom?.index).toBe(1);
    expect(withRoom?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
    expect(withRoom?.routes[1]?.params).toEqual({ room: 4 });

    const bare = getStateFromPath("chat", linking.config);
    expect(bare?.index).toBe(1);
    expect(bare?.routes.map((r) => r.name)).toEqual(["Tabs", "Chat"]);
  });
});
