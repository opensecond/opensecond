import Constants from "expo-constants";
import { Platform } from "react-native";
import type { OpsClientTelemetry } from "@/api";

export {
  buildOpsDetailChips,
  buildOpsMenuDescriptor,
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
  type OpsDetailChip,
  type OpsDetailRow,
  type OpsMenuDescriptor,
} from "./opsBlocks";

/** Captures sanitized mobile runtime telemetry at tap time. */
export function collectMobileOpsTelemetry(opts: {
  noInternet: boolean;
  serverUnreachable: boolean;
  onFallback: boolean;
}): OpsClientTelemetry {
  const appVersion = Constants.expoConfig?.version ?? undefined;
  const networkState = opts.noInternet ? "no_internet" : opts.serverUnreachable ? "offline" : "online";
  const transport = opts.onFallback ? "fallback" : "direct";
  return {
    ...(appVersion ? { appVersion } : {}),
    platform: Platform.OS,
    networkState,
    transport,
  };
}
