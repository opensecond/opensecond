/**
 * Pure Ops report receipt, incident card, mismatch, and menu helpers shared via `@opensecond/ext-ops/model`.
 * Re-exported here so existing chat callers keep their local import path.
 */
import type { OpsReportReceiptBlock } from "@opensecond/api-types";
import {
  buildOpsMenuDescriptor as buildExtOpsMenuDescriptor,
  type OpsMenuDescriptor,
  type OpsOutboxEntry,
} from "@opensecond/ext-ops/model";
import type { LocalOpsReportEntry } from "@/sync/outbox";

export {
  buildOpsDetailChips,
  createClientReportId,
  formatOpsAppLabel,
  formatOpsNetworkState,
  formatOpsPlatform,
  formatOpsTime,
  formatOpsTransport,
  getIncidentReportBlock,
  getOpsReportReceiptBlock,
  hasIncidentReportBlock,
  opsMismatchBanner,
  opsMismatchParts,
  opsStatusLabel,
  truncateOpsTarget,
  type OpsDetailChip,
  type OpsDetailRow,
  type OpsMenuDescriptor,
} from "@opensecond/ext-ops/model";

/** Normalizes mobile's nullable `LocalOpsReportEntry.payload.reviewReason` to `OpsOutboxEntry`. */
export function toOpsOutboxEntry(entry?: LocalOpsReportEntry | null): OpsOutboxEntry | null {
  if (!entry) return null;
  const { reviewReason, reviewMessage, ...rest } = entry.payload;
  return {
    clientId: entry.clientId,
    status: entry.status,
    lastError: entry.lastError,
    payload: {
      ...rest,
      ...(reviewReason ? { reviewReason } : {}),
      ...(reviewMessage != null ? { reviewMessage } : {}),
    },
  };
}

/** Builds the message-menu action descriptor accepting mobile's `LocalOpsReportEntry`. */
export function buildOpsMenuDescriptor(receipt?: OpsReportReceiptBlock | null, localEntry?: LocalOpsReportEntry | null): OpsMenuDescriptor {
  return buildExtOpsMenuDescriptor(receipt, toOpsOutboxEntry(localEntry));
}
