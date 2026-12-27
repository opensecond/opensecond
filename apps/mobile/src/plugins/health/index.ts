import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createHealthExtension } from "@opensecond/ext-health";
import { createElement, lazy, type ComponentType } from "react";
import { foregroundEvery } from "@/health/sharing";
import { MOBILE_HEALTH_TOKEN, type MobilePluginSlotComponent } from "../tokens";

const LazyHealthRow = lazy<ComponentType<{ leadingDivider?: boolean }>>(async () => {
  const { HealthRow } = await import("@/features/settings/HealthRow");
  return { default: HealthRow };
});

const HealthSettingsRowSlot: MobilePluginSlotComponent = ({ context }) => {
  if (context?.group !== "devices") return null;
  return createElement(LazyHealthRow, { leadingDivider: context.sectionRow === true });
};

export const healthPlugin: ClientPlugin = createHealthExtension<MobilePluginSlotComponent>({
  manifest: {
    description: "Opt-in daily Apple Health summaries synced to your assistant.",
    platforms: ["mobile"],
    dependsOn: ["settings"],
    uiSlots: [
      {
        slot: "settings_panel",
        slotId: "health-settings-row",
        title: "Share Health",
        route: "SettingsGroup",
        priority: 60,
      },
    ],
  },
  slots: [
    {
      slotId: "health-settings-row",
      loader: async () => ({ default: HealthSettingsRowSlot }),
    },
  ],
  async onBoot(ctx) {
    await ctx.getService(MOBILE_HEALTH_TOKEN)?.getState().start();
  },
  async onForeground(ctx) {
    await ctx.getService(MOBILE_HEALTH_TOKEN)?.getState().sync(foregroundEvery);
  },
  onSignOut(ctx) {
    // Clear departed-server error and throttle window while preserving the device's opt-in preference.
    ctx.getService(MOBILE_HEALTH_TOKEN)?.setState({ error: null, sentAt: null });
  },
});

export const healthManifest: ClientPluginManifest = healthPlugin.manifest;
