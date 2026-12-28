import type { WakeConfigView, WakeFitResponse, WakeMode, WakeScoreView } from "@opensecond/api-types";

/** Visual tone hints for Wake status and outcome badges. */
export type WakeBadgeTone = "success" | "neutral";

/** Formats a ratio in `[0, 1]` as a rounded percentage, matching Desktop's Wake panel. */
export function formatWakePercent(value: number | null | undefined): string {
  return typeof value === "number" && Number.isFinite(value) ? `${Math.round(value * 100)}%` : "—";
}

/** Maps a Wake gate mode to its badge tone. */
export function getWakeModeTone(mode: WakeMode): WakeBadgeTone {
  return mode === "active" ? "success" : "neutral";
}

/** Formats precision and recall percentages for the Wake scoreboard KPI. */
export function formatWakePrecisionRecallLabel(score: Pick<WakeScoreView, "precision" | "recall">): string {
  return `${formatWakePercent(score.precision)} / ${formatWakePercent(score.recall)}`;
}

/** Formats verdict counters (`W / A / D / X`) for the Wake scoreboard KPI. */
export function formatWakeVerdictsLabel(score: Pick<WakeScoreView, "wouldWake" | "wouldAsk" | "wouldDefer" | "wouldDrop">): string {
  return `${score.wouldWake} / ${score.wouldAsk} / ${score.wouldDefer} / ${score.wouldDrop}`;
}

/** Formats base and quiet-hours cost constants for the Wake scoreboard KPI. */
export function formatWakeCostPairLabel(config: Pick<WakeConfigView, "baseCost" | "quietHoursPenalty">): string {
  return `${config.baseCost} / ${config.quietHoursPenalty}`;
}

/** Formats the Ask-outcome toggle label with active act/ask thresholds. */
export function formatWakeAskLabel(config: Pick<WakeConfigView, "actThreshold" | "askThreshold">): string {
  return `Ask outcome (act ${formatWakePercent(config.actThreshold)}, ask ${formatWakePercent(config.askThreshold)})`;
}

/** Formats the forgetting & CUSUM toggle label. */
export function formatWakeForgettingLabel(
  config: Pick<WakeConfigView, "forgetting" | "forgettingHalfLifeSecs" | "cusumThreshold">,
): string {
  return `Forgetting & CUSUM (${config.forgetting ? `${Math.round(config.forgettingHalfLifeSecs / 86_400)}d · ${config.cusumThreshold.toFixed(1)} nats` : "off"})`;
}

/** Formats always-wake event kinds as a comma-separated input string. */
export function formatWakeAlwaysKinds(kinds: readonly string[]): string {
  return kinds.join(", ");
}

/** Parses a comma-separated list of always-wake event kinds, trimming whitespace and dropping empties. */
export function parseWakeAlwaysKinds(raw: string): string[] {
  return raw
    .split(",")
    .map((kind) => kind.trim())
    .filter((kind) => kind.length > 0);
}

/** Formats fitted sample progress against the minimum required sample floor. */
export function formatWakeFitSamplesLabel(fit: Pick<WakeFitResponse, "samples" | "minSamples">): string {
  return `${fit.samples} / ${fit.minSamples} samples`;
}

/** Formats current versus candidate fitted loss comparison. */
export function formatWakeFitLossLabel(fit: Pick<WakeFitResponse, "currentLoss" | "fittedLoss">): string {
  return `loss ${fit.currentLoss.toFixed(2)} → ${fit.fittedLoss.toFixed(2)}`;
}

/** Maps a receipt outcome string to its badge tone. */
export function getWakeReceiptOutcomeTone(outcome: string | null | undefined): WakeBadgeTone {
  return outcome === "no_reply" || !outcome ? "neutral" : "success";
}
