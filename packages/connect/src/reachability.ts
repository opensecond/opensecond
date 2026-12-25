export type InternetReachability = "unknown" | "online" | "offline";

export type ConnectivityDiagnosis = "online" | "offline_no_internet" | "slow_connecting" | "server_unreachable";

export type ServerFailureKind = "home_offline" | "timeout" | "transport";

export interface ConnectivityDiagnosisInput {
  serverUnreachable: boolean;
  serverFailing?: boolean;
  isLoopback?: boolean;
  osOnline: boolean;
  internetProbe: InternetReachability;
  /** Positive server/relay/directory confirmation that Home itself is offline (never set on client timeout). */
  homeOfflineConfirmed?: boolean;
  failureKind?: ServerFailureKind | null;
}

export interface ReachabilityProbeTarget {
  url: string;
  mode: "relay_ping" | "http_origin";
}

export interface InternetProbeResult {
  reachable: boolean;
  respondedUrl: string | null;
  status: number | null;
}

export interface ReachabilityRequestInit extends RequestInit {
  cache?: "no-store";
}

export type ReachabilityFetch = (url: string, init?: ReachabilityRequestInit) => Promise<Response>;

export interface ProbeTargetsInput {
  relayUrls?: readonly (string | null | undefined)[];
  directoryUrl?: string | null;
  liteUrl?: string | null;
  fallbackRelayOrigin?: string | null;
}

export interface ProbeInternetOptions {
  targets: readonly ReachabilityProbeTarget[];
  fetchImpl: ReachabilityFetch;
  timeoutMs?: number;
  signal?: AbortSignal;
}

export interface InternetProbeControllerOptions {
  getTargets: () => readonly ReachabilityProbeTarget[];
  fetchImpl: ReachabilityFetch;
  minIntervalMs?: number;
  timeoutMs?: number;
  now?: () => number;
  onStart?: () => void;
  onResult?: (reachable: boolean, result: InternetProbeResult) => void;
}

const DEFAULT_PROBE_TIMEOUT_MS = 8_000;
const DEFAULT_MIN_INTERVAL_MS = 4_000;

const HOME_OFFLINE_RE = /^(home|machine|server|uplink)_offline$/;
const TIMEOUT_NAME_RE = /^(TimeoutAbort|Abort|Timeout)Error$/;
const TIMEOUT_CODE_RE = /^(etimedout|timeout|abort_err|und_err_(connect|headers|body)_timeout)$/i;
const TRANSPORT_CODE_RE = /^(transport_error|network_error|unavailable|busy|rate_limited)$/;
const TIMEOUT_MESSAGE_RE = /\b(timed?\s*out|timeout|etimedout)\b|took longer/i;

function classifySingleError(err: unknown): ServerFailureKind | null {
  if (typeof err !== "object" || err === null) {
    return typeof err === "string" && TIMEOUT_MESSAGE_RE.test(err) ? "timeout" : null;
  }
  const rec = err as {
    name?: unknown;
    message?: unknown;
    code?: unknown;
    status?: unknown;
    timedOut?: unknown;
    body?: unknown;
  };
  if (rec.code === 4503) return "home_offline";

  const rawCode =
    typeof rec.code === "string"
      ? rec.code
      : typeof rec.body === "object" && rec.body !== null && "code" in rec.body && typeof (rec.body as { code?: unknown }).code === "string"
        ? (rec.body as { code: string }).code
        : null;
  const code = rawCode?.trim().toLowerCase() ?? "";
  if (HOME_OFFLINE_RE.test(code)) return "home_offline";

  const name = typeof rec.name === "string" ? rec.name : "";
  if (
    TIMEOUT_NAME_RE.test(name) ||
    (name === "DOMException" && (rec.code === 23 || rec.code === 20)) ||
    rec.code === 4410 ||
    rec.code === 4411 ||
    TIMEOUT_CODE_RE.test(code) ||
    rec.status === 504 ||
    rec.status === 408 ||
    rec.timedOut === true ||
    (typeof rec.message === "string" && TIMEOUT_MESSAGE_RE.test(rec.message))
  ) {
    return "timeout";
  }
  if (TRANSPORT_CODE_RE.test(code)) return "transport";
  return rec.status === 502 || rec.status === 503 ? "home_offline" : null;
}

/** Classifies a failed request or relay close into confirmed home offline, client/gateway timeout, or transport failure. */
export function classifyServerFailure(err: unknown): ServerFailureKind {
  let cur: unknown = err;
  for (let depth = 0; depth <= 2 && cur !== undefined && cur !== null; depth += 1) {
    const kind = classifySingleError(cur);
    if (kind !== null) return kind;
    cur = typeof cur === "object" && "cause" in cur ? (cur as { cause?: unknown }).cause : undefined;
  }
  return "transport";
}

export function isTimeoutError(err: unknown): boolean {
  return classifyServerFailure(err) === "timeout";
}

export function isConfirmedHomeOfflineError(err: unknown): boolean {
  return classifyServerFailure(err) === "home_offline";
}

/** Returns true only for loopback hosts (`localhost`, `127.x.x.x`, `[::1]`). */
export function isLoopbackUrl(url: string | null | undefined): boolean {
  if (!url) return false;
  let parsed: URL;
  try {
    parsed = new URL(url.trim());
  } catch {
    return false;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:" && parsed.protocol !== "ws:" && parsed.protocol !== "wss:") {
    return false;
  }
  const host = parsed.hostname.toLowerCase();
  if (host === "localhost" || host === "::1" || host === "[::1]") return true;
  if (/^127(?:\.\d{1,3}){3}$/.test(host)) {
    const octets = host.split(".").map(Number);
    return octets.every((n) => n >= 0 && n <= 255);
  }
  return false;
}

/** Converts a sealed relay URL (`wss://.../v1/sealed/...`) or `https://` origin into its `/ping` URL. */
export function relayPingUrlFromUrl(url: string | null | undefined): string | null {
  if (!url) return null;
  const trimmed = url.trim();
  if (!trimmed) return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (!parsed.host) return null;
  if (parsed.protocol === "wss:") {
    return parsed.pathname.startsWith("/v1/sealed/") ? `https://${parsed.host}/ping` : null;
  }
  if (parsed.protocol === "https:") {
    return `${parsed.origin}/ping`;
  }
  return null;
}

/** Builds deduplicated internet reachability probe targets in priority order. */
export function buildReachabilityProbeTargets(input: ProbeTargetsInput): ReachabilityProbeTarget[] {
  const seen = new Set<string>();
  const targets: ReachabilityProbeTarget[] = [];

  const push = (url: string | null, mode: ReachabilityProbeTarget["mode"]): void => {
    if (!url || seen.has(url)) return;
    seen.add(url);
    targets.push({ url, mode });
  };

  for (const relayUrl of input.relayUrls ?? []) {
    push(relayPingUrlFromUrl(relayUrl), "relay_ping");
  }
  push(relayPingUrlFromUrl(input.directoryUrl), "relay_ping");
  push(relayPingUrlFromUrl(input.fallbackRelayOrigin), "relay_ping");

  if (input.liteUrl) {
    try {
      const parsed = new URL(input.liteUrl.trim());
      if (parsed.protocol === "https:") {
        push(parsed.toString(), "http_origin");
      }
    } catch {
      // Ignore invalid optional URL.
    }
  }

  return targets;
}

/**
 * Separates device internet loss, slow/reconnecting links, and positively confirmed Home outages.
 * Fail-closed: `server_unreachable` requires positive confirmation that Home itself is offline;
 * client timeouts and unconfirmed stalls with internet reachability classify as `slow_connecting`.
 */
export function diagnoseConnectivity(input: ConnectivityDiagnosisInput): ConnectivityDiagnosis {
  const confirmedOffline = input.homeOfflineConfirmed === true || input.failureKind === "home_offline";
  if (input.isLoopback === true) {
    if (!input.serverUnreachable) return "online";
    if (input.failureKind === "timeout" && !confirmedOffline) return "slow_connecting";
    return "server_unreachable";
  }
  if (!input.osOnline) {
    return "offline_no_internet";
  }
  const serverFailing = input.serverFailing ?? input.serverUnreachable;
  if (serverFailing && input.internetProbe === "offline") {
    return "offline_no_internet";
  }
  if (input.serverUnreachable) {
    if (confirmedOffline && input.internetProbe !== "offline") {
      return "server_unreachable";
    }
    if (input.internetProbe === "online" || input.failureKind === "timeout") {
      return "slow_connecting";
    }
    return "offline_no_internet";
  }
  return "online";
}

function isHtmlContentType(res: Response): boolean {
  const ct = res.headers?.get?.("content-type") ?? "";
  return ct.toLowerCase().includes("text/html");
}

function isAcceptableResponse(mode: ReachabilityProbeTarget["mode"], res: Response): boolean {
  if (res.type === "opaqueredirect") return false;
  if (isHtmlContentType(res)) return false;
  if (mode === "relay_ping") return res.status === 200;
  return (res.status >= 200 && res.status < 300) || res.status === 401 || res.status === 403 || res.status === 405;
}

/** Probes candidate internet endpoints in parallel and resolves positive on the first valid response. */
export async function probeInternetReachability(options: ProbeInternetOptions): Promise<InternetProbeResult> {
  const { targets, fetchImpl, timeoutMs = DEFAULT_PROBE_TIMEOUT_MS, signal: outerSignal } = options;
  if (targets.length === 0 || outerSignal?.aborted) {
    return { reachable: false, respondedUrl: null, status: null };
  }

  const controller = new AbortController();
  const onOuterAbort = () => controller.abort();
  outerSignal?.addEventListener("abort", onOuterAbort, { once: true });
  const timer = setTimeout(() => controller.abort(), timeoutMs);

  let settled = false;
  try {
    return await new Promise<InternetProbeResult>((resolve) => {
      let remaining = targets.length;
      const done = (result: InternetProbeResult): void => {
        if (settled) return;
        settled = true;
        controller.abort();
        resolve(result);
      };

      for (const target of targets) {
        const method = target.mode === "relay_ping" ? "GET" : "HEAD";
        let pending: Promise<Response>;
        try {
          pending = Promise.resolve(
            fetchImpl(target.url, {
              method,
              cache: "no-store",
              credentials: "omit",
              redirect: "manual",
              signal: controller.signal,
            }),
          );
        } catch (err) {
          pending = Promise.reject(err instanceof Error ? err : new Error("Probe request failed"));
        }
        pending
          .then((res) => {
            if (!settled && isAcceptableResponse(target.mode, res)) {
              done({ reachable: true, respondedUrl: target.url, status: res.status });
              return;
            }
            remaining -= 1;
            if (remaining === 0) done({ reachable: false, respondedUrl: null, status: null });
          })
          .catch(() => {
            remaining -= 1;
            if (remaining === 0) done({ reachable: false, respondedUrl: null, status: null });
          });
      }
    });
  } finally {
    clearTimeout(timer);
    outerSignal?.removeEventListener("abort", onOuterAbort);
  }
}

/** Single-flight, cooldown-throttled controller for probing internet reachability. */
export function createInternetProbeController(options: InternetProbeControllerOptions) {
  const minIntervalMs = options.minIntervalMs ?? DEFAULT_MIN_INTERVAL_MS;
  const now = options.now ?? (() => Date.now());
  let inFlight: Promise<boolean> | null = null;
  let lastProbedAt: number | null = null;
  let lastResult = false;
  let generation = 0;

  function probe(opts?: { force?: boolean }): Promise<boolean> {
    if (inFlight) return inFlight;
    const ts = now();
    if (!opts?.force && lastProbedAt !== null && ts - lastProbedAt < minIntervalMs) {
      return Promise.resolve(lastResult);
    }

    const myGen = generation;
    options.onStart?.();
    const task = probeInternetReachability({
      targets: options.getTargets(),
      fetchImpl: options.fetchImpl,
      timeoutMs: options.timeoutMs,
    })
      .then((result) => {
        if (myGen === generation) {
          lastProbedAt = now();
          lastResult = result.reachable;
          options.onResult?.(result.reachable, result);
        }
        return result.reachable;
      })
      .finally(() => {
        if (myGen === generation) {
          inFlight = null;
        }
      });
    inFlight = task;
    return task;
  }

  function reset(): void {
    generation += 1;
    inFlight = null;
    lastProbedAt = null;
    lastResult = false;
  }

  return { probe, reset };
}

export type InternetProbeController = ReturnType<typeof createInternetProbeController>;
