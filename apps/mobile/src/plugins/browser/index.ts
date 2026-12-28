import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { BROWSER_ROUTE_ID, createBrowserExtension } from "@opensecond/ext-browser";
import { createElement, lazy } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_API_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginRouteComponent, type MobilePluginSlotComponent } from "../tokens";

const LazyBrowserScreen = lazy(async () => {
  const { BrowserScreen } = await import("@/features/browser/BrowserScreen");
  return { default: BrowserScreen };
});

function isBrowserScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Browser">["navigation"]; route: RootScreenProps<"Browser">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context && context.navigation && context.route);
}

const BrowserLiveViewSlot: MobilePluginSlotComponent = ({ context }) => {
  if (!isBrowserScreenProps(context)) return null;
  return createElement(LazyBrowserScreen, { navigation: context.navigation, route: context.route });
};

const BrowserRouteView: MobilePluginRouteComponent = ({ navigation, route }) => {
  if (!navigation || !route) return null;
  return createElement(LazyBrowserScreen, {
    navigation: navigation as RootScreenProps<"Browser">["navigation"],
    route: route as RootScreenProps<"Browser">["route"],
  });
};

export const browserPlugin: ClientPlugin = createBrowserExtension<MobilePluginSlotComponent, MobilePluginRouteComponent>({
  manifest: {
    description: "Live remote browser viewing and interactive handoff controls.",
    platforms: ["mobile"],
    dependsOn: ["chat"],
    uiSlots: [
      {
        slot: "chat_header_action",
        slotId: "browser-live-view",
        title: "Live browser",
        route: BROWSER_ROUTE_ID,
        priority: 80,
      },
    ],
    routes: [
      {
        routeId: BROWSER_ROUTE_ID,
        title: "OpenSecond's browser",
        presentation: "screen",
      },
    ],
  },
  slots: [
    {
      slotId: "browser-live-view",
      loader: async () => ({ default: BrowserLiveViewSlot }),
    },
  ],
  routeLoader: async () => ({ default: BrowserRouteView }),
  onBackground(ctx) {
    ctx.getService(MOBILE_API_TOKEN);
  },
  onSignOut(ctx) {
    ctx.getService(MOBILE_SESSION_TOKEN);
  },
});

export const browserManifest: ClientPluginManifest = browserPlugin.manifest;
