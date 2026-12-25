import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_API_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const browserManifest: ClientPluginManifest = {
  id: "browser",
  name: "Browser",
  version: "0.1.0",
  description: "Live remote browser viewing and interactive handoff controls.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services"],
  dependsOn: ["chat"],
  uiSlots: [
    {
      slot: "chat_header_action",
      slotId: "browser-live-view",
      title: "Live browser",
      route: "Browser",
      priority: 80,
    },
  ],
  defaultEnabled: true,
};

function isBrowserScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Browser">["navigation"]; route: RootScreenProps<"Browser">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context);
}

export const browserPlugin: ClientPlugin = {
  manifest: browserManifest,
  hooks: {
    onBackground(ctx) {
      ctx.getService(MOBILE_API_TOKEN);
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("browser-live-view", async () => {
      const { BrowserScreen } = await import("@/features/browser/BrowserScreen");
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        if (!isBrowserScreenProps(context)) return null;
        return createElement(BrowserScreen, { navigation: context.navigation, route: context.route });
      };
      return { default: SlotView };
    });
  },
};
