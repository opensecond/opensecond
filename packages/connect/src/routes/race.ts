import { defaultRandomBytes, type RandomBytes } from "../bytes";
import { encodeBase64Url } from "../encoding";
import { verifyProbeAnswer } from "../probe";
import { ADAPTIVE_TIMEOUT_MAX_MS, ADAPTIVE_TIMEOUT_MIN_MS, computeAdaptiveTimeoutMs, RttEstimator, type RttSnapshot } from "../rtt";
import { type CandidateRoute, rankRouteKind } from "./known";

export const RACE_TIMINGS = {
  DIRECT_HEAD_START_MS: 0,
  DIRECT_RECENT_HEALTHY_HEAD_START_MS: 50,
  PROBE_TIMEOUT_MS: 5_000,
  MOVE_BACK_POLL_MS: 60_000,
  MAX_DIRECT_PROBES: 6,
} as const;

/** Computes a bounded direct-route probe timeout from observed RTT + jitter variance. */
export function adaptiveProbeTimeoutMs(
  rtt: RttEstimator | RttSnapshot | null | undefined,
  fallbackMs: number = RACE_TIMINGS.PROBE_TIMEOUT_MS,
): number {
  const snapshot = rtt instanceof RttEstimator ? rtt.snapshot() : rtt;
  return computeAdaptiveTimeoutMs(snapshot, {
    fallbackMs,
    minMs: ADAPTIVE_TIMEOUT_MIN_MS,
    maxMs: ADAPTIVE_TIMEOUT_MAX_MS,
  });
}

export type ProbeFetch = (
  url: string,
  init?: { signal?: AbortSignal },
) => Promise<{ ok: boolean; status: number; json(): Promise<unknown> }>;

export type DirectProbeOutcome =
  | { ok: true; route: CandidateRoute; publicKey: Uint8Array; id: string; rttMs?: number }
  | { ok: false; route: CandidateRoute; reason: string; error?: unknown };

/** Sends and cryptographically verifies one `/api/connect/probe` against `route`. */
export async function probeDirectRoute(
  route: CandidateRoute,
  options: {
    fetchFn: ProbeFetch;
    expectedId?: string;
    pinnedKey?: Uint8Array;
    random?: RandomBytes;
    timeoutMs?: number;
    now?: () => number;
    rttEstimator?: RttEstimator;
    onRttSample?: (rttMs: number) => void;
    signal?: AbortSignal;
  },
): Promise<DirectProbeOutcome> {
  const random = options.random ?? defaultRandomBytes;
  const now = options.now ?? (() => Date.now());
  const nonce = random(32);
  const nonceB64 = encodeBase64Url(nonce);
  const baseUrl = route.url.replace(/\/+$/, "");
  const probeUrl = `${baseUrl}/api/connect/probe?nonce=${nonceB64}&kind=${encodeURIComponent(route.kind)}`;

  const controller = new AbortController();
  const timeoutMs =
    options.timeoutMs ?? (options.rttEstimator ? adaptiveProbeTimeoutMs(options.rttEstimator) : RACE_TIMINGS.PROBE_TIMEOUT_MS);
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  const onParentAbort = () => controller.abort();
  options.signal?.addEventListener("abort", onParentAbort, { once: true });
  const startedAt = now();

  try {
    const res = await options.fetchFn(probeUrl, { signal: controller.signal });
    if (!res.ok) {
      return { ok: false, route, reason: `HTTP ${res.status}` };
    }
    const body = await res.json();
    const checked = verifyProbeAnswer(body, {
      nonce,
      kind: route.kind,
      expectedId: options.expectedId,
      expectedKey: options.pinnedKey,
      routeUrl: route.url,
    });
    if (!checked.ok) {
      return { ok: false, route, reason: checked.reason };
    }
    const rttMs = Math.max(0, now() - startedAt);
    options.rttEstimator?.observe(rttMs);
    options.onRttSample?.(rttMs);
    return { ok: true, route, publicKey: checked.publicKey, id: checked.id, rttMs };
  } catch (err) {
    return { ok: false, route, reason: err instanceof Error ? err.message : "probe failed", error: err };
  } finally {
    clearTimeout(timer);
    options.signal?.removeEventListener("abort", onParentAbort);
  }
}

export type RaceWinner<TRelay> =
  | { type: "direct"; route: CandidateRoute; publicKey: Uint8Array; id: string }
  | { type: "relay"; route: CandidateRoute; connection: TRelay }
  | { type: "none"; failures: string[]; errors?: unknown[] };

export interface RaceRoutesOptions<TRelay> {
  directRoutes: readonly CandidateRoute[];
  relayRoutes: readonly CandidateRoute[];
  probeDirect: (route: CandidateRoute, signal: AbortSignal) => Promise<DirectProbeOutcome>;
  connectRelay: (route: CandidateRoute, signal: AbortSignal) => Promise<TRelay>;
  directHeadStartMs?: number;
  maxDirectProbes?: number;
  signal?: AbortSignal;
}

/**
 * Races eligible direct routes against fallback encrypted relay routes.
 * Relays dial in parallel at t = 0 unless a caller supplies a positive `directHeadStartMs`.
 */
export async function raceRoutes<TRelay>(options: RaceRoutesOptions<TRelay>): Promise<RaceWinner<TRelay>> {
  const maxDirect = options.maxDirectProbes ?? RACE_TIMINGS.MAX_DIRECT_PROBES;
  const headStartMs = options.directHeadStartMs ?? RACE_TIMINGS.DIRECT_HEAD_START_MS;
  const directs = options.directRoutes
    .slice()
    .sort((a, b) => rankRouteKind(a.kind) - rankRouteKind(b.kind))
    .slice(0, maxDirect);
  const relays = options.relayRoutes;

  if (directs.length === 0 && relays.length === 0) {
    return { type: "none", failures: ["No candidate routes available"] };
  }

  const controller = new AbortController();
  const onParentAbort = () => controller.abort();
  options.signal?.addEventListener("abort", onParentAbort, { once: true });

  const failures: string[] = [];
  const errors: unknown[] = [];
  let settled = false;
  let relayStarted = false;
  let headStartTimer: ReturnType<typeof setTimeout> | null = null;
  let pendingCount = directs.length;

  return await new Promise<RaceWinner<TRelay>>((resolve) => {
    const finish = (winner: RaceWinner<TRelay>) => {
      if (settled) return;
      settled = true;
      if (headStartTimer !== null) clearTimeout(headStartTimer);
      controller.abort();
      options.signal?.removeEventListener("abort", onParentAbort);
      resolve(winner);
    };

    const startRelays = () => {
      if (settled || relayStarted) return;
      relayStarted = true;
      if (relays.length === 0) {
        if (pendingCount === 0) {
          finish({ type: "none", failures, errors });
        }
        return;
      }
      pendingCount += relays.length;
      for (const relay of relays) {
        options
          .connectRelay(relay, controller.signal)
          .then((connection) => {
            finish({ type: "relay", route: relay, connection });
          })
          .catch((err) => {
            errors.push(err);
            failures.push(`${relay.url}: ${err instanceof Error ? err.message : "relay connect failed"}`);
          })
          .finally(() => {
            pendingCount -= 1;
            if (pendingCount === 0) {
              finish({ type: "none", failures, errors });
            }
          });
      }
    };

    if (directs.length === 0) {
      startRelays();
      return;
    }

    if (relays.length > 0) {
      if (headStartMs <= 0) {
        startRelays();
      } else {
        headStartTimer = setTimeout(startRelays, headStartMs);
      }
    }

    for (const direct of directs) {
      options
        .probeDirect(direct, controller.signal)
        .then((outcome) => {
          if (outcome.ok) {
            finish({
              type: "direct",
              route: outcome.route,
              publicKey: outcome.publicKey,
              id: outcome.id,
            });
          } else {
            if (outcome.error !== undefined) errors.push(outcome.error);
            failures.push(`${direct.url}: ${outcome.reason}`);
          }
        })
        .catch((err) => {
          errors.push(err);
          failures.push(`${direct.url}: ${err instanceof Error ? err.message : "probe error"}`);
        })
        .finally(() => {
          pendingCount -= 1;
          if (!relayStarted && pendingCount === 0 && !settled) {
            if (headStartTimer !== null) {
              clearTimeout(headStartTimer);
              headStartTimer = null;
            }
            if (relays.length > 0) {
              startRelays();
            } else {
              finish({ type: "none", failures, errors });
            }
          } else if (pendingCount === 0) {
            finish({ type: "none", failures, errors });
          }
        });
    }
  });
}
