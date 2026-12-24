/**
 * The account's sign-in token, handed to Home so Focus can read messages with Ember Lite. Home keeps it in memory only,
 * and so does this: it is never written anywhere on the phone. It goes when the phone connects, again every few minutes
 * while connected and signed in, and as null on signing out. Each message sends a fresh one too (src/api/endpoints/chat.ts).
 */

/** How often a fresh token goes while connected and signed in. */
export const LITE_TOKEN_EVERY_MS = 4 * 60_000;
/** How long a cached token is reused before `peekToken()` schedules a non-blocking background refresh. */
export const LITE_TOKEN_STALE_MS = 50_000;

export interface LiteTokenForwarderOptions {
  /** The account's current token; null when signed out. */
  getToken: () => Promise<string | null>;
  /** Hands Home a token, or null. */
  put: (token: string | null) => Promise<unknown>;
  log: (where: string, cause: unknown) => void;
  every?: number;
  staleMs?: number;
  now?: () => number;
  setInterval?: (run: () => void, ms: number) => unknown;
  clearInterval?: (timer: unknown) => void;
}

/** How things stand for the forwarder. */
export interface LiteTokenConditions {
  /** Paired with Home, and Home answers. */
  connected: boolean;
  /** Signed in to the account. */
  signedIn: boolean;
}

export interface LiteTokenForwarder {
  /** Says how things stand now; sends or withdraws the token as that needs. */
  update(conditions: LiteTokenConditions): void;
  /** Sends a fresh token now, if connected and signed in (the account's token changed). */
  refresh(): void;
  /** A fresh token for a message, or null. */
  token(): Promise<string | null>;
  /** Synchronous read of the last cached token; kicks off a non-blocking refresh when missing or stale. */
  peekToken(): string | null;
  /** Stops the timer. */
  dispose(): void;
}

export function createLiteTokenForwarder(options: LiteTokenForwarderOptions): LiteTokenForwarder {
  const every = options.every ?? LITE_TOKEN_EVERY_MS;
  const staleMs = options.staleMs ?? LITE_TOKEN_STALE_MS;
  const now = options.now ?? Date.now;
  const startTimer = options.setInterval ?? ((run, ms) => setInterval(run, ms));
  const stopTimer = options.clearInterval ?? ((timer) => clearInterval(timer as ReturnType<typeof setInterval>));
  let conditions: LiteTokenConditions = { connected: false, signedIn: false };
  let timer: unknown = null;
  /** Home holds a token from this phone (as far as the phone knows). */
  let held = false;
  let cached: string | null = null;
  let cachedAt = 0;
  let refreshing: Promise<string | null> | null = null;

  const freshToken = async (): Promise<string | null> => {
    if (!conditions.signedIn) {
      cached = null;
      cachedAt = 0;
      return null;
    }
    try {
      const token = await options.getToken();
      const normalized = token && token.trim() !== "" ? token : null;
      cached = normalized;
      cachedAt = now();
      return normalized;
    } catch {
      return cached;
    }
  };

  const refreshInBackground = () => {
    if (refreshing !== null || !conditions.signedIn) return;
    refreshing = freshToken().finally(() => {
      refreshing = null;
    });
  };

  const send = () => {
    const work = (async () => {
      const token = await freshToken();
      if (token === null && !held) return;
      await options.put(token);
      held = token !== null;
    })();
    work.catch((cause: unknown) => options.log("liteToken: put", cause));
  };

  const withdraw = () => {
    held = false;
    options.put(null).catch((cause: unknown) => options.log("liteToken: withdraw", cause));
  };

  const stop = () => {
    if (timer !== null) stopTimer(timer);
    timer = null;
  };

  return {
    update(next) {
      conditions = next;
      if (!next.signedIn) {
        cached = null;
        cachedAt = 0;
      }
      if (next.connected && next.signedIn) {
        if (timer === null) {
          timer = startTimer(send, every);
          send();
        }
        return;
      }
      stop();
      // Signed out, and Home can hear it: Home forgets the token at once.
      if (!next.signedIn && next.connected && held) withdraw();
    },
    refresh() {
      if (conditions.connected && conditions.signedIn) send();
    },
    token: freshToken,
    peekToken() {
      if (!conditions.signedIn) return null;
      if (cached === null || now() - cachedAt >= staleMs) {
        refreshInBackground();
      }
      return cached;
    },
    dispose: stop,
  };
}
