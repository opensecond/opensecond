import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import { foregroundEvery } from "@/health/sharing";
import { MOBILE_HEALTH_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const healthManifest: ClientPluginManifest = {
  id: "health",
  name: "Health",
  version: "0.1.0",
  description: "Opt-in daily Apple Health summaries synced to your assistant.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services"],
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
  defaultEnabled: true,
};

export const healthPlugin: ClientPlugin = {
  manifest: healthManifest,
  hooks: {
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
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("health-settings-row", async () => {
      const { HealthRow } = await import("@/features/settings/HealthRow");
      const SlotView: MobilePluginSlotComponent = () => createElement(HealthRow);
      return { default: SlotView };
    });
  },
};
