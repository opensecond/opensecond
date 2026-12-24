import type { IncidentReportBlock, MessageBlock, OpsReportReceiptBlock } from "@/api/types.ts";
import type { DesktopOpsOutboxEntry } from "./opsOutbox.ts";

export interface OpsMenuDescriptor {
  kind: "new" | "open" | "investigating" | "report_again" | "sending" | "pending" | "failed" | "review";
  label: string;
  subtitle: string;
  icon: "bug";
  disabled?: boolean;
}

/** Returns the first `incident_report` block attached to a message, if present. */
export function getIncidentReportBlock(blocks?: readonly MessageBlock[] | null): IncidentReportBlock | null {
  const hit = blocks?.find((b) => b.kind === "incident_report");
  return hit ? (hit.payload as IncidentReportBlock) : null;
}

/** Returns the first `ops_report_receipt` block attached to a message, if present. */
export function getOpsReportReceiptBlock(blocks?: readonly MessageBlock[] | null): OpsReportReceiptBlock | null {
  const hit = blocks?.find((b) => b.kind === "ops_report_receipt");
  return hit ? (hit.payload as OpsReportReceiptBlock) : null;
}

/** Returns true when a message carries an `incident_report` card (kept standalone and non-reportable). */
export function hasIncidentReportBlock(blocks?: readonly MessageBlock[] | null): boolean {
  return getIncidentReportBlock(blocks) !== null;
}

/** Formats an ISO timestamp using the device locale and clock style. */
export function formatOpsTime(iso?: string | null): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return "";
  return new Date(ms).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}

export function buildOpsMenuDescriptor(
  receipt?: OpsReportReceiptBlock | null,
  localEntry?: DesktopOpsOutboxEntry | null,
): OpsMenuDescriptor {
  const icon = "bug" as const;
  if (localEntry) {
    const s = localEntry.status;
    if (s === "review") {
      return { kind: s, label: "Review before sending", subtitle: localEntry.payload.reviewMessage ?? "Check before sending", icon };
    }
    return {
      kind: s,
      label: "Report to Ops",
      subtitle: s === "sending" ? "Sending now" : s === "pending" ? "Waiting to send. Open or discard" : "Didn't send. Your note is kept",
      icon,
      ...(s === "sending" ? { disabled: true } : {}),
    };
  }
  if (receipt) {
    const t = formatOpsTime(receipt.status === "resolved" ? (receipt.resolvedAt ?? receipt.reportedAt) : receipt.reportedAt);
    if (receipt.status === "resolved") {
      return { kind: "report_again", label: "Report again", subtitle: t ? `Resolved ${t}` : "Resolved", icon };
    }
    const inv = receipt.status === "investigating";
    return {
      kind: inv ? "investigating" : "open",
      label: "Open the report",
      subtitle: inv ? (t ? `Investigating · Reported ${t}` : "Investigating") : t ? `Reported ${t}` : "Reported",
      icon,
    };
  }
  return { kind: "new", label: "Report to Ops", subtitle: "Something in OpenSecond broke", icon };
}
