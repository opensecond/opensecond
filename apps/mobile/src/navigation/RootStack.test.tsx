import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

interface Options {
  title?: string;
  presentation?: string;
  headerShown?: boolean;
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
vi.doMock("./Tabs", () => ({ Tabs: { screen: "Tabs" } }));
vi.doMock("./TopBar", () => ({ TopBar: () => null }));

const { RootStack } = await import("./RootStack");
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
