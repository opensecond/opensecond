import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import { MOBILE_API_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const focusManifest: ClientPluginManifest = {
  id: "focus",
  name: "Focus",
  version: "0.1.0",
  description: "Focus stack prioritization and reading model settings.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services"],
  dependsOn: ["settings"],
  uiSlots: [
    {
      slot: "settings_panel",
      slotId: "focus-settings",
      title: "Focus",
      route: "Focus",
      priority: 50,
    },
  ],
  defaultEnabled: true,
};

export const focusPlugin: ClientPlugin = {
  manifest: focusManifest,
  hooks: {
    onForeground(ctx) {
      ctx.getService(MOBILE_API_TOKEN);
    },
    onServerChange(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("focus-settings", async () => {
      const { FocusScreen } = await import("@/features/focus/FocusScreen");
      const SlotView: MobilePluginSlotComponent = () => createElement(FocusScreen);
      return { default: SlotView };
    });
  },
};
