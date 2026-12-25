import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createElement } from "react";
import type { ReportToOpsSheetProps } from "@/features/chat/ReportToOpsSheet";
import { MOBILE_CONNECTION_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginSlotComponent } from "../tokens";

export const opsManifest: ClientPluginManifest = {
  id: "ops",
  name: "Ops Reports",
  version: "0.1.0",
  description: "Incident reporting receipts and offline ops outbox actions.",
  platforms: ["mobile"],
  capabilities: ["ui_slots", "lifecycle", "services"],
  dependsOn: ["chat"],
  uiSlots: [
    {
      slot: "chat_message_action",
      slotId: "ops-report-action",
      title: "Report to Ops",
      route: "Chat",
      priority: 80,
    },
  ],
  defaultEnabled: true,
};

function readReportToOpsProps(context: Readonly<Record<string, unknown>> | undefined): ReportToOpsSheetProps | null {
  if (!context || !("reportToOps" in context)) return null;
  const candidate = context.reportToOps;
  if (!candidate || typeof candidate !== "object") return null;
  return candidate as ReportToOpsSheetProps;
}

export const opsPlugin: ClientPlugin = {
  manifest: opsManifest,
  hooks: {
    onNetworkChange(ctx) {
      ctx.getService(MOBILE_CONNECTION_TOKEN)?.getState();
    },
    onSignOut(ctx) {
      ctx.getService(MOBILE_SESSION_TOKEN);
    },
  },
  setup(ctx) {
    ctx.registerSlot<MobilePluginSlotComponent>("ops-report-action", async () => {
      const { ReportToOpsSheet } = await import("@/features/chat/ReportToOpsSheet");
      const SlotView: MobilePluginSlotComponent = ({ context }) => {
        const props = readReportToOpsProps(context);
        if (!props) return null;
        return createElement(ReportToOpsSheet, props);
      };
      return { default: SlotView };
    });
  },
};
