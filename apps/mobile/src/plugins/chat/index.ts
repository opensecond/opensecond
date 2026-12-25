import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_CONNECTION_TOKEN, MOBILE_SYNC_ENGINE_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const chatManifest: ClientPluginManifest = {
  id: "chat",
  name: "Chat",
  version: "0.1.0",
  description: "Conversation timeline, streaming replies, and composer.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services", "sync"],
  dependsOn: ["rooms"],
  uiSlots: [
    {
      slot: "tab_bar",
      slotId: "chat-home",
      title: "Chat",
      route: "Chat",
      priority: 100,
    },
  ],
  defaultEnabled: true,
};

function isChatScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Chat">["navigation"]; route: RootScreenProps<"Chat">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context);
}

export const chatPlugin: ClientPlugin = {
  manifest: chatManifest,
  hooks: {
    onForeground(ctx) {
      ctx.getService(MOBILE_SYNC_ENGINE_TOKEN);
    },
    onBackground(ctx) {
      ctx.getService(MOBILE_SYNC_ENGINE_TOKEN);
    },
    onNetworkChange(ctx) {
      ctx.getService(MOBILE_CONNECTION_TOKEN)?.getState();
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("chat-home", async () => {
      const { ChatScreen } = await import("@/features/chat/ChatScreen");
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        if (!isChatScreenProps(context)) return null;
        return createElement(ChatScreen, { navigation: context.navigation, route: context.route });
      };
      return { default: SlotView };
    });
  },
};
