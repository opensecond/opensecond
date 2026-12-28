import type { DarkConfigView, DarkIsolationGuaranteesView, DarkSummaryResponse, DarkTelemetryView } from "@opensecond/api-types";

/** Visual tone hints for Dark Room status badges. */
export type DarkBadgeTone = "accent" | "success" | "warn" | "neutral";

/** Serializable status badge descriptor derived from a Dark Room summary. */
export interface DarkStatusBadge {
  readonly key: string;
  readonly label: string;
  readonly tone: DarkBadgeTone;
}

/** Returns `true` when all core Dark Room isolation invariants hold. */
export function areDarkIsolationGuaranteesIntact(
  isolation: Pick<DarkIsolationGuaranteesView, "excludedFromBackups" | "zeroAssistantTools" | "zeroTurnHooks">,
): boolean {
  return isolation.excludedFromBackups && isolation.zeroAssistantTools && isolation.zeroTurnHooks;
}

/** Formats the active routing policy and resolved model target label. */
export function formatDarkRoutingLabel(summary: Pick<DarkSummaryResponse, "config" | "routing">): string {
  const { preferLocal, allowCloudFallback } = summary.config;
  const { localConfigured, localLabel, cloudLabel } = summary.routing;
  if (preferLocal && localConfigured) {
    const trimmedLocal = localLabel?.trim();
    const resolvedLocal = trimmedLocal && trimmedLocal.length > 0 ? trimmedLocal : "Local model";
    return `${resolvedLocal} (${allowCloudFallback ? "cloud fallback" : "local only"})`;
  }
  if (preferLocal && !localConfigured) {
    return allowCloudFallback ? `${cloudLabel} (local unconfigured)` : "Local required (unconfigured)";
  }
  return cloudLabel;
}

/** Formats local replies versus cloud fallback counts. */
export function formatDarkRepliesRatioLabel(telemetry: Pick<DarkTelemetryView, "localReplies" | "cloudFallbacks">): string {
  return `${telemetry.localReplies} local / ${telemetry.cloudFallbacks} cloud`;
}

/** Formats local model sampling parameters into a compact summary string. */
export function formatDarkSamplingLabel(
  config: Pick<DarkConfigView, "localTemperature" | "localTopK" | "localRepeatPenalty" | "localMaxTokens">,
): string {
  return `temp ${config.localTemperature.toFixed(2)} · top-k ${config.localTopK} · rep ${config.localRepeatPenalty.toFixed(2)} · max ${config.localMaxTokens}`;
}

/** Derives ordered status badges summarizing Dark Room isolation, routing, fallback, and store state. */
export function getDarkStatusBadges(summary: Pick<DarkSummaryResponse, "config" | "isolation" | "routing">): readonly DarkStatusBadge[] {
  return [
    {
      key: "isolation",
      label: summary.isolation.isolatedFileName,
      tone: areDarkIsolationGuaranteesIntact(summary.isolation) ? "success" : "warn",
    },
    {
      key: "routing",
      label: summary.config.preferLocal ? (summary.routing.localConfigured ? "Local-first" : "Local unconfigured") : "Cloud-first",
      tone: summary.config.preferLocal && summary.routing.localConfigured ? "accent" : "neutral",
    },
    {
      key: "fallback",
      label: summary.config.allowCloudFallback ? "Cloud fallback on" : "Local only",
      tone: summary.config.allowCloudFallback ? "neutral" : "success",
    },
    {
      key: "store",
      label: summary.isolation.storeInitialized ? "Store active" : "Store uninitialized",
      tone: "neutral",
    },
  ];
}
