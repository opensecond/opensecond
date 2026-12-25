import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import type { RootScreenProps } from "@/navigation/types";
import { MOBILE_CONNECTION_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const diaryManifest: ClientPluginManifest = {
  id: "diary",
  name: "Diary",
  version: "0.1.0",
  description: "Personal notes, quick capture, and offline diary outbox.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services", "storage"],
  dependsOn: ["settings"],
  uiSlots: [
    {
      slot: "sidebar_section",
      slotId: "diary-notes",
      title: "Diary",
      route: "Diary",
      priority: 70,
    },
  ],
  defaultEnabled: true,
};

function isDiaryScreenProps(
  context: Readonly<Record<string, unknown>> | undefined,
): context is { navigation: RootScreenProps<"Diary">["navigation"]; route: RootScreenProps<"Diary">["route"] } {
  return Boolean(context && "navigation" in context && "route" in context);
}

export const diaryPlugin: ClientPlugin = {
  manifest: diaryManifest,
  hooks: {
    onForeground(ctx) {
      ctx.getService(MOBILE_CONNECTION_TOKEN)?.getState();
    },
    onNetworkChange(ctx) {
      ctx.getService(MOBILE_CONNECTION_TOKEN)?.getState();
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("diary-notes", async () => {
      const { DiaryScreen } = await import("@/features/diary/DiaryScreen");
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        if (!isDiaryScreenProps(context)) return null;
        return createElement(DiaryScreen, { navigation: context.navigation, route: context.route });
      };
      return { default: SlotView };
    });
  },
};
