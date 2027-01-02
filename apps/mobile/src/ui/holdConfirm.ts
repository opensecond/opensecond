/** Required press-and-hold duration (ms) for Tier 3 high-stakes / irreversible actions. */
export const HOLD_CONFIRM_MS = 1200;

/** Normalized 0..1 progress for a hold gesture elapsed time. */
export function holdProgress(elapsedMs: number, durationMs: number = HOLD_CONFIRM_MS): number {
  if (durationMs <= 0) return elapsedMs >= 0 ? 1 : 0;
  return Math.min(1, Math.max(0, elapsedMs / durationMs));
}

/** Whether the press-and-hold gesture met the required confirmation threshold. */
export function isHoldComplete(elapsedMs: number, durationMs: number = HOLD_CONFIRM_MS): boolean {
  return elapsedMs >= durationMs;
}

/** Feedback message shown when a user releases a Tier 3 button too early (including a single tap). */
export function shortHoldMessage(elapsedMs: number, durationMs: number = HOLD_CONFIRM_MS): string {
  const held = (Math.max(0, elapsedMs) / 1000).toFixed(1);
  const target = (durationMs / 1000).toFixed(1);
  return `Held ${held}s — hold for ${target}s to confirm. Single taps are blocked on high-stakes actions.`;
}

/** What is left of a hold, as the hold bar shows it at its right while you keep holding ("0.6s"). */
export function holdRemainingLabel(elapsedMs: number, durationMs: number = HOLD_CONFIRM_MS): string {
  const left = Math.max(0, durationMs - Math.max(0, elapsedMs));
  return `${(left / 1000).toFixed(1)}s`;
}
