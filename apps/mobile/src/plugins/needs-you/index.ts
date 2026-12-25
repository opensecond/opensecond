import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import { MOBILE_API_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const needsYouManifest: ClientPluginManifest = {
  id: "needs-you",
  name: "Needs You",
  version: "0.1.0",
  description: "Decision triage deck and pending approvals queue.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services"],
  dependsOn: ["rooms"],
  uiSlots: [
    {
      slot: "task_badge",
      slotId: "needs-you-triage",
      title: "Waiting",
      route: "Waiting",
      priority: 95,
    },
  ],
  defaultEnabled: true,
};

export const needsYouPlugin: ClientPlugin = {
  manifest: needsYouManifest,
  hooks: {
    onForeground(ctx) {
      ctx.getService(MOBILE_API_TOKEN);
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("needs-you-triage", async () => {
      const { NeedsYouScreen } = await import("@/features/needsYou/NeedsYouScreen");
      const SlotView: MobilePluginSlotComponent = () => createElement(NeedsYouScreen);
      return { default: SlotView };
    });
  },
};
