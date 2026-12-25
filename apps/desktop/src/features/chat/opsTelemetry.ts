import type { OpsClientTelemetry } from "@/api/types.ts";
import type { ConnectionMode } from "@/state/workspaceStore.ts";

export {
  buildOpsMenuDescriptor,
  formatOpsTime,
  getIncidentReportBlock,
  getOpsReportReceiptBlock,
  hasIncidentReportBlock,
  type OpsMenuDescriptor,
} from "./opsBlocks.ts";
export {
  buildOpsDetailChips,
  formatOpsAppLabel,
  formatOpsNetworkState,
  formatOpsPlatform,
  formatOpsTransport,
  opsMismatchBanner,
  opsMismatchParts,
  opsStatusLabel,
  type OpsDetailChip,
  type OpsDetailRow,
} from "./opsFormatting.ts";

/** Generates a client idempotency key for safe offline retries. */
export function createClientReportId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `ops-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

/** Captures sanitized desktop runtime telemetry at the moment the user opens Report to Ops. */
export function collectDesktopOpsTelemetry(connectionMode: ConnectionMode, appVersion?: string | null): OpsClientTelemetry {
  const platform =
    typeof navigator !== "undefined" && navigator.platform
      ? /mac/i.test(navigator.platform)
        ? "darwin"
        : /win/i.test(navigator.platform)
          ? "win32"
          : "linux"
      : "desktop";
  const networkState =
    connectionMode === "no_internet"
      ? "no_internet"
      : connectionMode === "offline"
        ? "offline"
        : connectionMode === "reconnecting"
          ? "degraded"
          : "online";
  const transport = connectionMode === "fallback" ? "fallback" : connectionMode === "preview" ? "preview" : "direct";
  return {
    ...(appVersion ? { appVersion } : {}),
    platform,
    networkState,
    transport,
  };
}
