import type { IncidentReportBlock, MessageBlock, OpsReportReceiptBlock, OpsReportStatus } from "@/api/types.ts";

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

export function opsStatusLabel(status: OpsReportStatus): string {
  if (status === "investigating") return "Investigating";
  if (status === "resolved") return "Resolved";
  return "Open";
}

export function formatOpsTime(iso?: string | null): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return "";
  return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}
