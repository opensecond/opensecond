import type {
  OpsConfigResponse,
  OpsPreviewMismatchReason,
  OpsReportListItem,
  OpsReportReceiptBlock,
  OpsReportStatus,
} from "@opensecond/api-types";

/** Semantic display tone for an Ops incident report status badge. */
export type OpsStatusTone = "info" | "warning" | "done" | "muted";

/** Formats an Ops report status into a short human-readable label. */
export function formatOpsReportStatusLabel(status: OpsReportStatus): string {
  if (status === "investigating") return "Investigating";
  if (status === "resolved") return "Resolved";
  if (status === "open") return "Open";
  const trimmed = status.trim();
  return trimmed.length > 0 ? trimmed : "Open";
}

/** Maps an Ops report status to a platform-neutral badge tone. */
export function opsReportStatusTone(status: OpsReportStatus): OpsStatusTone {
  if (status === "resolved") return "done";
  if (status === "investigating") return "warning";
  if (status === "open") return "info";
  return "muted";
}

/** Returns `true` when the incident report has not yet been resolved. */
export function isActiveOpsReportStatus(status: OpsReportStatus): boolean {
  return status !== "resolved";
}

/** Formats the resolved destination channel label with a single leading `#`. */
export function formatOpsTargetLabel(config: Pick<OpsConfigResponse, "targetRoomName"> | null | undefined, fallback = "ops"): string {
  const raw = config?.targetRoomName?.trim().replace(/^#+/, "") ?? "";
  const safeFallback = fallback.trim().replace(/^#+/, "") || "ops";
  return `#${raw.length > 0 ? raw : safeFallback}`;
}

/** Returns `true` when the Ops config resolves to a concrete destination room id. */
export function hasOpsTargetRoom(config: Pick<OpsConfigResponse, "targetRoomId"> | null | undefined): boolean {
  return config?.targetRoomId !== null && config?.targetRoomId !== undefined;
}

/** Returns the title and explanation shown when a report submission hits a 409 preview mismatch. */
export function describeOpsMismatchReason(reason: OpsPreviewMismatchReason): { readonly title: string; readonly body: string } {
  switch (reason) {
    case "message_changed":
      return { title: "The message changed.", body: "Not sent yet. Check it, then send." };
    case "note_redacted":
      return { title: "A key was hidden in your note.", body: "Not sent yet. Check the note, then send." };
    case "message_redacted":
      return { title: "A key was hidden in the message.", body: "Not sent yet. Check it, then send." };
    case "details_changed":
    case "version_mismatch":
      return { title: "The details changed.", body: "Not sent yet. Check them, then send." };
  }
}

/** Formats a compact one-line summary for an incident report receipt pill. */
export function summarizeOpsReportReceipt(receipt: Pick<OpsReportReceiptBlock, "status" | "targetRoomName" | "resolution">): string {
  const status = formatOpsReportStatusLabel(receipt.status);
  const target = formatOpsTargetLabel({ targetRoomName: receipt.targetRoomName });
  const resolution = receipt.resolution?.trim() ?? "";
  return resolution.length > 0 ? `${status} · ${target} — ${resolution}` : `${status} · ${target}`;
}

/** Counts Ops reports by lifecycle status. */
export function countOpsReportsByStatus(reports: readonly Pick<OpsReportListItem, "status">[]): {
  readonly total: number;
  readonly open: number;
  readonly investigating: number;
  readonly resolved: number;
} {
  let open = 0;
  let investigating = 0;
  let resolved = 0;
  for (const report of reports) {
    if (report.status === "open") {
      open += 1;
    } else if (report.status === "investigating") {
      investigating += 1;
    } else if (report.status === "resolved") {
      resolved += 1;
    }
  }
  return { total: reports.length, open, investigating, resolved };
}
