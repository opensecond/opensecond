import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createHealthExtension } from "@opensecond/ext-health";
import { createElement, lazy, type ComponentType } from "react";
import { foregroundEvery } from "@/health/sharing";
import { MOBILE_HEALTH_TOKEN, type MobilePluginSlotComponent } from "../tokens";

/** Canonical dynamic route ID for the declarative Health summary screen on mobile. */
export const HEALTH_DETAILS_ROUTE_ID = "HealthDetails";

const LazyHealthRow = lazy<ComponentType<{ leadingDivider?: boolean }>>(async () => {
  const { HealthRow } = await import("@/features/settings/HealthRow");
  return { default: HealthRow };
});

const HealthSettingsRowSlot: MobilePluginSlotComponent = ({ context }) => {
  if (context?.group !== "devices") return null;
  return createElement(LazyHealthRow, { leadingDivider: context.sectionRow === true });
};

const baseHealthPlugin = createHealthExtension<MobilePluginSlotComponent>({
  manifest: {
    description: "Opt-in daily Apple Health summaries synced to your assistant.",
    platforms: ["mobile"],
    capabilities: ["ui_slots", "lifecycle", "services", "events", "routes"],
    dependsOn: ["settings"],
    activationEvents: ["onBoot", "onSlot:settings_panel", "onRoute:HealthDetails"],
    uiSlots: [
      {
        slot: "settings_panel",
        slotId: "health-settings-row",
        title: "Share Health",
        route: "SettingsGroup",
        priority: 60,
      },
    ],
    routes: [
      {
        routeId: HEALTH_DETAILS_ROUTE_ID,
        title: "Health Summary",
        presentation: "screen",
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

export const healthPlugin: ClientPlugin = {
  ...baseHealthPlugin,
  setup(ctx) {
    baseHealthPlugin.setup?.(ctx);
    ctx.addDisposable(
      ctx.registerRoute(HEALTH_DETAILS_ROUTE_ID, async () => {
        const { HealthDetailsRoute } = await import("./HealthDetailsRoute");
        return { default: HealthDetailsRoute };
      }),
    );
  },
};

export const healthManifest: ClientPluginManifest = healthPlugin.manifest;
