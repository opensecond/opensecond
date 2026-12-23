const MIN_DT_SEC = 0.001;
const MAX_DT_SEC = 0.05;
const INITIAL_DT_SEC = 0.016;
const BASE_RATE_PER_SEC = 110;
const CATCH_UP_GAIN = 7.5;

/**
 * @deprecated Retired from room chats in favor of Phase 1 client-buffered single-bubble delivery (`WorkingGroupRow`).
 * Retained solely for opt-in raw terminal/code-inspection streaming views.
 */
export class TextPacer {
  private turnId: number | null = null;
  private target = "";
  private shownChars = 0;
  private lastTickMs: number | null = null;

  reset(): void {
    this.turnId = null;
    this.target = "";
    this.shownChars = 0;
    this.lastTickMs = null;
  }

  sync(turnId: number | null | undefined, nextTarget: string, reducedMotion: boolean): void {
    const normalizedTurn = turnId ?? null;
    const sameTurn = this.turnId === normalizedTurn;
    const prefixIntact =
      this.shownChars <= nextTarget.length &&
      this.shownChars <= this.target.length &&
      nextTarget.slice(0, this.shownChars) === this.target.slice(0, this.shownChars);

    if (!sameTurn || !prefixIntact) {
      this.turnId = normalizedTurn;
      this.shownChars = 0;
      this.lastTickMs = null;
    }
    this.target = nextTarget;
    if (reducedMotion) {
      this.shownChars = this.target.length;
      this.lastTickMs = null;
    }
  }

  tick(nowMs: number, reducedMotion: boolean): boolean {
    if (this.shownChars >= this.target.length) {
      this.lastTickMs = null;
      return false;
    }
    if (reducedMotion) {
      this.shownChars = this.target.length;
      this.lastTickMs = null;
      return true;
    }

    const dtSec = this.lastTickMs === null ? INITIAL_DT_SEC : Math.min(MAX_DT_SEC, Math.max(MIN_DT_SEC, (nowMs - this.lastTickMs) / 1000));
    this.lastTickMs = nowMs;

    const remaining = this.target.length - this.shownChars;
    const rate = BASE_RATE_PER_SEC + remaining * CATCH_UP_GAIN;
    const step = Math.max(1, Math.ceil(rate * dtSec));
    const next = Math.min(this.target.length, this.shownChars + step);
    const changed = next !== this.shownChars;
    this.shownChars = next;
    if (this.shownChars >= this.target.length) {
      this.lastTickMs = null;
    }
    return changed;
  }

  visible(): string {
    return this.target.slice(0, this.shownChars);
  }

  isCatchingUp(): boolean {
    return this.shownChars < this.target.length;
  }
}

const GENERIC_STATUS_SET = new Set(["Thinking", "Thinking…", "Thinking...", "Working", "Working…", "Working..."]);

/** Chooses one calm Chronicle Spine header label without duplicating generic status placeholders. */
export function chronicleHeaderLabel(
  doing: string | null | undefined,
  thinkingHeading: string | null | undefined,
  fallback = "Working…",
): string {
  const cleanDoing = doing?.trim() || null;
  const cleanHeading = thinkingHeading?.trim() || null;
  if (cleanDoing && cleanHeading && GENERIC_STATUS_SET.has(cleanDoing)) return cleanHeading;
  if (cleanDoing) return cleanDoing;
  if (cleanHeading) return cleanHeading;
  return fallback;
}

export function formatElapsedSince(startedAt: string | null | undefined, nowMs: number): string | null {
  if (!startedAt) return null;
  const parsed = Date.parse(startedAt);
  if (Number.isNaN(parsed)) return null;
  const secs = Math.max(0, Math.floor((nowMs - parsed) / 1000));
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  const rem = secs % 60;
  return `${mins}m ${String(rem).padStart(2, "0")}s`;
}
