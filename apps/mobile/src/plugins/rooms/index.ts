import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_SESSION_TOKEN, MOBILE_SYNC_ENGINE_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const roomsManifest: ClientPluginManifest = {
  id: "rooms",
  name: "Rooms",
  version: "0.1.0",
  description: "Channel directory, agent rooms, and room navigation.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services", "sync"],
  dependsOn: ["settings"],
  uiSlots: [
    {
      slot: "sidebar_section",
      slotId: "rooms-list",
      title: "Channels",
      route: "Rooms",
      priority: 100,
    },
  ],
  defaultEnabled: true,
};

function isRoomsScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Rooms">["navigation"]; route: RootScreenProps<"Rooms">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context);
}

export const roomsPlugin: ClientPlugin = {
  manifest: roomsManifest,
  hooks: {
    onServerChange(ctx) {
      ctx.getService(MOBILE_SYNC_ENGINE_TOKEN);
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("rooms-list", async () => {
      const { RoomsScreen } = await import("@/features/chat/RoomsScreen");
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        if (!isRoomsScreenProps(context)) return null;
        return createElement(RoomsScreen, { navigation: context.navigation, route: context.route });
      };
      return { default: SlotView };
    });
  },
};
