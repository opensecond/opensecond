import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement, lazy } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_PREFS_TOKEN, MOBILE_THEME_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const settingsManifest: ClientPluginManifest = {
  id: "settings",
  name: "Settings",
  version: "0.1.0",
  description: "App preferences, appearance, notifications, and system settings.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services"],
  uiSlots: [
    {
      slot: "settings_panel",
      slotId: "settings-main",
      title: "Settings",
      route: "Settings",
      priority: 100,
    },
  ],
  defaultEnabled: true,
};

function isSettingsScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Settings">["navigation"]; route: RootScreenProps<"Settings">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context);
}

const LazySettingsScreen = lazy(async () => {
  const { SettingsScreen } = await import("@/features/settings/SettingsScreen");
  return { default: SettingsScreen };
});

const SettingsMainSlot: MobilePluginSlotComponent = ({ context }) => {
  if (!isSettingsScreenProps(context)) return null;
  return createElement(LazySettingsScreen, { navigation: context.navigation, route: context.route });
};

export const settingsPlugin: ClientPlugin = {
  manifest: settingsManifest,
  hooks: {
    onBoot(ctx) {
      ctx.getService(MOBILE_PREFS_TOKEN)?.getState();
      ctx.getService(MOBILE_THEME_TOKEN)?.getState();
    },
    onForeground(ctx) {
      ctx.getService(MOBILE_PREFS_TOKEN)?.getState();
      ctx.getService(MOBILE_THEME_TOKEN)?.getState();
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("settings-main", async () => ({ default: SettingsMainSlot }));
  },
};
