import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_SESSION_TOKEN, MOBILE_SYNC_ENGINE_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const agentsManifest: ClientPluginManifest = {
  id: "agents",
  name: "Agents",
  version: "0.1.0",
  description: "Space teammates directory, agent profiles, and configuration.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services"],
  dependsOn: ["rooms"],
  uiSlots: [
    {
      slot: "sidebar_section",
      slotId: "agents-roster",
      title: "Teammates",
      route: "Agents",
      priority: 85,
    },
  ],
  defaultEnabled: true,
};

function isAgentsScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Agents">["navigation"]; route: RootScreenProps<"Agents">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context);
}

export const agentsPlugin: ClientPlugin = {
  manifest: agentsManifest,
  hooks: {
    onServerChange(ctx) {
      ctx.getService(MOBILE_SYNC_ENGINE_TOKEN);
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("agents-roster", async () => {
      const { AgentsScreen } = await import("@/features/agents/AgentsScreen");
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        if (!isAgentsScreenProps(context)) return null;
        return createElement(AgentsScreen, { navigation: context.navigation, route: context.route });
      };
      return { default: SlotView };
    });
  },
};
