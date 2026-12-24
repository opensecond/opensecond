/** Without the room's live stream (still connecting, dropped, an older server): the poll is how changes arrive. */
export const pollMs = 3_000;
/** With it: turns, messages and approvals come as they happen, and the poll only catches what the stream doesn't carry. */
export const followedPollMs = 15_000;
/** While failing: quiet retries a second apart. */
export const retryMs = 1_000;
/** Changes that arrive together (an answer, then its turn's end) are one refresh, this long after the first. */
export const refreshAfterMs = 250;

/**
 * How long until a room's state is asked for again, `answeredAgo` after the server last answered (undefined: never). It
 * counts from the answer because the query's timers start over at every change of what it holds, and the live stream
 * changes that all through a turn: a fixed pace would then never come round.
 */
export function statePollMs(now: { failing: boolean; following: boolean; answeredAgo?: number }): number {
  if (now.failing) return retryMs;
  const pace = now.following ? followedPollMs : pollMs;
  return Math.max(retryMs, pace - Math.max(0, now.answeredAgo ?? 0));
}

/**
 * Suspends the 3 s `HomeScreen` polling interval while Global Home SSE (`scope=home`) is connected
 * and healthy; gracefully falls back to `statePollMs` when offline or unsupported.
 */
export function effectiveStatePollMs(now: {
  failing: boolean;
  following: boolean;
  homeFollowing?: boolean;
  answeredAgo?: number;
  osOffline?: boolean;
}): number | false {
  if (now.osOffline === true) return false;
  if (!now.failing && now.homeFollowing === true) return false;
  return statePollMs(now);
}

/** Runs `refresh` once for the calls of the next `afterMs`: each one alone would cut off the download the last began. */
export function coalesced(
  refresh: () => void,
  afterMs = refreshAfterMs,
  timers: Pick<typeof globalThis, "setTimeout"> = globalThis,
): () => void {
  let waiting = false;
  return () => {
    if (waiting) return;
    waiting = true;
    timers.setTimeout(() => {
      waiting = false;
      refresh();
    }, afterMs);
  };
}
