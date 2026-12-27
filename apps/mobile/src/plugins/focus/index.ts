import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { FOCUS_ROUTE_ID, createFocusExtension } from "@opensecond/ext-focus";
import { createElement, lazy } from "react";
import { MOBILE_API_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginRouteComponent, type MobilePluginSlotComponent } from "../tokens";

const LazyFocusSettingsRow = lazy(async () => {
  const { FocusSettingsRow } = await import("./FocusSettingsRow");
  return { default: FocusSettingsRow };
});

const FocusSettingsRowSlot: MobilePluginSlotComponent = (props) => {
  if (props.context?.group !== "connections") return null;
  return createElement(LazyFocusSettingsRow, props);
};

export const focusPlugin: ClientPlugin = createFocusExtension<MobilePluginSlotComponent, MobilePluginRouteComponent>({
  manifest: {
    description: "Focus stack prioritization and reading model settings.",
    platforms: ["mobile"],
    dependsOn: ["settings"],
    uiSlots: [
      {
        slot: "settings_panel",
        slotId: "focus-settings-row",
        title: "Focus",
        route: FOCUS_ROUTE_ID,
        priority: 50,
      },
    ],
    routes: [
      {
        routeId: FOCUS_ROUTE_ID,
        title: "Focus",
        presentation: "screen",
      },
    ],
  },
  slots: [
    {
      slotId: "focus-settings-row",
      loader: async () => ({ default: FocusSettingsRowSlot }),
    },
  ],
  routeLoader: async () => {
    const { FocusScreen } = await import("@/features/focus/FocusScreen");
    const RouteView: MobilePluginRouteComponent = () => createElement(FocusScreen);
    return { default: RouteView };
  },
  onForeground(ctx) {
    ctx.getService(MOBILE_API_TOKEN);
  },
  onServerChange(ctx) {
    ctx.getService(MOBILE_SESSION_TOKEN);
  },
});

export const focusManifest: ClientPluginManifest = focusPlugin.manifest;
