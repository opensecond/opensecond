import type { ClientPlugin, ClientPluginManifest } from "@opensecond/client-kernel";
import { createOpsExtension } from "@opensecond/ext-ops";
import { createElement, lazy } from "react";
import type { ReportToOpsSheetProps } from "@/features/chat/ReportToOpsSheet";
import { MOBILE_CONNECTION_TOKEN, MOBILE_SESSION_TOKEN, type MobilePluginSlotComponent } from "../tokens";

const LazyReportToOpsSheet = lazy(async () => {
  const { ReportToOpsSheet } = await import("@/features/chat/ReportToOpsSheet");
  return { default: ReportToOpsSheet };
});

function readReportToOpsProps(context: Readonly<Record<string, unknown>> | undefined): ReportToOpsSheetProps | null {
  if (!context || !("reportToOps" in context)) return null;
  const candidate = context.reportToOps;
  if (!candidate || typeof candidate !== "object") return null;
  return candidate as ReportToOpsSheetProps;
}

const OpsReportActionSlot: MobilePluginSlotComponent = ({ context }) => {
  const props = readReportToOpsProps(context);
  if (!props) return null;
  return createElement(LazyReportToOpsSheet, props);
};

export const opsPlugin: ClientPlugin = createOpsExtension<MobilePluginSlotComponent>({
  manifest: {
    description: "Incident reporting receipts and offline ops outbox actions.",
    platforms: ["mobile"],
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
  },
  slots: [
    {
      slotId: "ops-report-action",
      loader: async () => ({ default: OpsReportActionSlot }),
    },
  ],
  onNetworkChange(ctx) {
    ctx.getService(MOBILE_CONNECTION_TOKEN)?.getState();
  },
  onSignOut(ctx) {
    ctx.getService(MOBILE_SESSION_TOKEN);
  },
});

export const opsManifest: ClientPluginManifest = opsPlugin.manifest;
