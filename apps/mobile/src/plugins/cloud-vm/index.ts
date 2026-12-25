import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_API_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const cloudVmManifest: ClientPluginManifest = {
  id: "cloud-vm",
  name: "Cloud VM",
  version: "0.1.0",
  description: "Cloud VM controls and interactive live screen viewing.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services"],
  dependsOn: ["settings"],
  uiSlots: [
    {
      slot: "right_rail",
      slotId: "cloud-vm-live-screen",
      title: "Live Screen",
      route: "LiveScreen",
      priority: 70,
    },
  ],
  defaultEnabled: true,
};

function isLiveScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"LiveScreen">["navigation"]; route: RootScreenProps<"LiveScreen">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context);
}

export const cloudVmPlugin: ClientPlugin = {
  manifest: cloudVmManifest,
  hooks: {
    onBackground(ctx) {
      ctx.getService(MOBILE_API_TOKEN);
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("cloud-vm-live-screen", async () => {
      const { LiveScreenScreen } = await import("@/features/cloudVm/LiveScreenScreen");
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        if (!isLiveScreenProps(context)) return null;
        return createElement(LiveScreenScreen, { navigation: context.navigation, route: context.route });
      };
      return { default: SlotView };
    });
  },
};
