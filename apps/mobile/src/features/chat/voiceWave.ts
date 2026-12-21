/** How many bars the recording composer's waveform holds. */
export const WAVE_SLOTS = 24;

/** A bar's height (4–28 pt) for the microphone's level in dB (about −60 in a quiet room, 0 at its loudest). */
export function levelHeight(db: number | null | undefined): number {
  if (db === null || db === undefined || !Number.isFinite(db)) return 4;
  const share = Math.min(1, Math.max(0, (db + 60) / 60));
  return Math.round(4 + share * 24);
}

/** The newest levels heard, oldest first, kept to the waveform's width. */
export function pushLevel(levels: readonly number[], db: number | null | undefined, slots = WAVE_SLOTS): number[] {
  const next = [...levels, levelHeight(db)];
  return next.length > slots ? next.slice(next.length - slots) : next;
}

/** The waveform's bars: what was heard (ink), then the room still to fill as small faint ticks. */
export function waveBars(levels: readonly number[], slots = WAVE_SLOTS): { height: number; heard: boolean }[] {
  const heard = levels.slice(-slots).map((height) => ({ height, heard: true }));
  const rest = Array.from({ length: Math.max(0, slots - heard.length) }, (_, i) => ({ height: i % 2 === 0 ? 5 : 4, heard: false }));
  return [...heard, ...rest];
}

/** "0:14", "2:05": how long the recording has run. */
export function recordingClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}
