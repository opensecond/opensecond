import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_SESSION_TOKEN, MOBILE_SYNC_ENGINE_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const threadsManifest: ClientPluginManifest = {
  id: "threads",
  name: "Threads",
  version: "0.1.0",
  description: "Room threads, pinned context, and active issue discussions.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services"],
  dependsOn: ["chat"],
  uiSlots: [
    {
      slot: "chat_header_action",
      slotId: "threads-header",
      title: "Threads",
      route: "Threads",
      priority: 90,
    },
  ],
  defaultEnabled: true,
};

function isThreadsScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Threads">["navigation"]; route: RootScreenProps<"Threads">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context);
}

export const threadsPlugin: ClientPlugin = {
  manifest: threadsManifest,
  hooks: {
    onServerChange(ctx) {
      ctx.getService(MOBILE_SYNC_ENGINE_TOKEN);
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("threads-header", async () => {
      const { ThreadsScreen } = await import("@/features/chat/ThreadsScreen");
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        if (!isThreadsScreenProps(context)) return null;
        return createElement(ThreadsScreen, { navigation: context.navigation, route: context.route });
      };
      return { default: SlotView };
    });
  },
};
