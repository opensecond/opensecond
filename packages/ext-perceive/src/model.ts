import type {
  PerceiveCalibrationReloadRequest,
  PerceiveCalibrationView,
  PerceiveGroundingStatusView,
  PerceiveSummaryResponse,
  PerceiveTelemetryView,
} from "@opensecond/api-types";

/** Visual tone hints for Perceive status badges. */
export type PerceiveBadgeTone = "accent" | "success" | "warn" | "neutral";

/** Serializable status badge descriptor matching Desktop's Perceive settings card. */
export interface PerceiveStatusBadge {
  readonly key: string;
  readonly label: string;
  readonly tone: PerceiveBadgeTone;
}

/** Raw form fields used to assemble a calibration reload request. */
export interface PerceiveReloadFormInput {
  readonly manifestPath?: string;
  readonly calibrationPath?: string;
  readonly modelPath?: string;
  readonly expectedSha256?: string;
  readonly resetOnlinePlatt?: boolean;
}

/** Formats conformal cutoff thresholds (`tauLow / tauHigh`), matching Desktop's Perceive KPI card. */
export function formatPerceiveCutoffsLabel(calibration: Pick<PerceiveCalibrationView, "tauLow" | "tauHigh">): string {
  return `${calibration.tauLow.toFixed(2)} / ${calibration.tauHigh.toFixed(2)}`;
}

/** Formats accepted-local versus escalated decision counts. */
export function formatPerceiveDecisionsRatioLabel(telemetry: Pick<PerceiveTelemetryView, "acceptedLocal" | "escalated">): string {
  return `${telemetry.acceptedLocal} / ${telemetry.escalated}`;
}

/** Formats mutated versus quarantined claim counts. */
export function formatPerceiveClaimsRatioLabel(telemetry: Pick<PerceiveTelemetryView, "mutatedClaims" | "quarantinedClaims">): string {
  return `${telemetry.mutatedClaims} / ${telemetry.quarantinedClaims}`;
}

/** Formats the live chat-grounding status badge label. */
export function formatPerceiveGroundingLabel(grounding: Pick<PerceiveGroundingStatusView, "active">): string {
  return grounding.active ? "Chat grounding: Active" : "Chat grounding: Inactive";
}

/** Formats emitted versus delivered grounding packet counts. */
export function formatPerceiveGroundingPacketsLabel(
  grounding: Pick<PerceiveGroundingStatusView, "packetsEmitted" | "packetsDelivered">,
): string {
  return `${grounding.packetsEmitted} emitted / ${grounding.packetsDelivered} delivered`;
}

/** Trims and shortens a SHA-256 hex digest for compact display, returning `null` when empty. */
export function formatPerceiveShortSha(sha256: string | null | undefined, length = 12): string | null {
  if (!sha256) return null;
  const trimmed = sha256.trim();
  return trimmed.length > 0 ? trimmed.slice(0, length) : null;
}

/** Formats backend probe latency in milliseconds, returning `null` for missing or non-finite values. */
export function formatPerceiveProbeLatency(latencyMs: number | null | undefined): string | null {
  return typeof latencyMs === "number" && Number.isFinite(latencyMs) ? `${latencyMs.toFixed(1)} ms` : null;
}

/** Derives the ordered status badges shown on Desktop's Perceive settings card. */
export function getPerceiveStatusBadges(
  summary: Pick<PerceiveSummaryResponse, "backend" | "calibration" | "artifact">,
): readonly PerceiveStatusBadge[] {
  return [
    { key: "mode", label: summary.backend.kind, tone: summary.backend.configured ? "accent" : "neutral" },
    {
      key: "cal",
      label: summary.calibration.loaded ? "calibration.json" : "Default cutoffs",
      tone: summary.calibration.loaded ? "success" : "neutral",
    },
    {
      key: "sha",
      label: summary.artifact.verified ? "SHA-256 verified" : "Weights unverified",
      tone: summary.artifact.verified ? "success" : "neutral",
    },
    { key: "w", label: "No bundled weights", tone: "neutral" },
  ];
}

/** Returns `true` when grounding is active with a configured backend and loaded calibration artifact. */
export function isPerceiveGroundingReady(summary: Pick<PerceiveSummaryResponse, "backend" | "calibration" | "grounding">): boolean {
  return summary.grounding.active && summary.backend.configured && summary.calibration.loaded;
}

/** Builds a calibration reload payload omitting blank path/digest fields. */
export function buildPerceiveReloadRequest(input: PerceiveReloadFormInput): PerceiveCalibrationReloadRequest {
  const manifestPath = input.manifestPath?.trim();
  const calibrationPath = input.calibrationPath?.trim();
  const modelPath = input.modelPath?.trim();
  const expectedSha256 = input.expectedSha256?.trim();
  return {
    ...(manifestPath ? { manifestPath } : {}),
    ...(calibrationPath ? { calibrationPath } : {}),
    ...(modelPath ? { modelPath } : {}),
    ...(expectedSha256 ? { expectedSha256 } : {}),
    resetOnlinePlatt: Boolean(input.resetOnlinePlatt),
  };
}
