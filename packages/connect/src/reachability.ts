export type InternetReachability = "unknown" | "online" | "offline";

export type ConnectivityDiagnosis = "online" | "offline_no_internet" | "server_unreachable";

export interface ConnectivityDiagnosisInput {
  serverUnreachable: boolean;
  serverFailing?: boolean;
  isLoopback?: boolean;
  osOnline: boolean;
  internetProbe: InternetReachability;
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

const DEFAULT_PROBE_TIMEOUT_MS = 3_500;
const DEFAULT_MIN_INTERVAL_MS = 4_000;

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
 * Separates device internet loss from a Home server outage.
 * Fail-closed: `server_unreachable` requires positive internet reachability evidence.
 */
export function diagnoseConnectivity(input: ConnectivityDiagnosisInput): ConnectivityDiagnosis {
  if (input.isLoopback === true) {
    return input.serverUnreachable ? "server_unreachable" : "online";
  }
  if (!input.osOnline) {
    return "offline_no_internet";
  }
  const serverFailing = input.serverFailing ?? input.serverUnreachable;
  if (serverFailing && input.internetProbe === "offline") {
    return "offline_no_internet";
  }
  if (input.serverUnreachable) {
    return input.internetProbe === "online" ? "server_unreachable" : "offline_no_internet";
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
