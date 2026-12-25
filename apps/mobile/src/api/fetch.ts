/** The one fetch the API layer uses: expo/fetch in the app (it streams response bodies), a stand-in in tests. */
export type Fetch = (url: string, init: RequestInit) => Promise<Response>;

/**
 * Sends a file on the device as a POST's whole body, read from disk as it goes (expo/fetch reads a Blob body into memory
 * first): expo-file-system's native upload in the app, a stand-in in tests.
 */
export type UploadFile = (
  fileUri: string,
  url: string,
  init: {
    headers: Record<string, string>;
    signal?: AbortSignal;
    /** How much of the file has gone up, 0 to 1, as the uploader reports it. */
    onProgress?: (fraction: number) => void;
    /** Skip chunked upload negotiation when the caller already fell back to legacy single-shot upload. */
    skipChunked?: boolean;
  },
) => Promise<Response>;

/**
 * A path on OpenSecond's own server ("/api/…", "/uploads/…"): never "//host/…" or "/\\host/…", which a URL reads as another
 * server, and no tab or line break anywhere, which a URL drops ("/\t/host" is "//host"). buildUrl refuses the same.
 */
export const isServerPath = (path: string): boolean => /^\/(?![/\\])/.test(path) && !/[\t\n\r]/.test(path);

/**
 * Joins a server path and query onto the base URL. Undefined and null values are left out. Anything that would leave
 * the server (another origin, "//host", "/\\host") is refused: the session rides with every request built here.
 */
export function buildUrl(baseUrl: string, path: string, query?: Query): string {
  const base = new URL(baseUrl.endsWith("/") ? baseUrl : `${baseUrl}/`);
  const url = new URL(path, base);
  if (!isServerPath(path) || url.origin !== base.origin) throw new Error(`Not a path on OpenSecond's server: ${path}`);
  for (const [key, value] of Object.entries(query ?? {})) {
    if (value !== undefined && value !== null) url.searchParams.set(key, String(value));
  }
  return url.toString();
}

export type Query = Record<string, string | number | boolean | null | undefined>;

const timedOutSignals = new WeakSet<AbortSignal>();

/** Error reason used when a request or stream aborts because its own timeout elapsed. */
export class TimeoutAbortError extends Error {
  constructor(message = "Request timed out") {
    super(message);
    this.name = "TimeoutAbortError";
  }
}

/** Aborts `controller` and marks its signal as a timeout abort (distinct from explicit caller cancellation). */
export function markTimeoutAbort(controller: AbortController, message = "Request timed out"): void {
  timedOutSignals.add(controller.signal);
  controller.abort(new TimeoutAbortError(message));
}

/** Returns true when `signal` was aborted due to a timeout rather than explicit caller cancellation. */
export function isTimeoutAbort(signal: AbortSignal | null | undefined): boolean {
  if (!signal?.aborted) return false;
  return timedOutSignals.has(signal) || signal.reason instanceof TimeoutAbortError;
}

/** A signal that aborts after `ms`, or when `outer` does. `done` clears the timer. */
export function timeoutSignal(ms: number, outer?: AbortSignal): { signal: AbortSignal; done: () => void } {
  const controller = new AbortController();
  const onOuterAbort = () => controller.abort(outer?.reason);
  const timer = setTimeout(() => markTimeoutAbort(controller), ms);
  if (outer?.aborted) controller.abort(outer.reason);
  outer?.addEventListener("abort", onOuterAbort);
  return {
    signal: controller.signal,
    done: () => {
      clearTimeout(timer);
      outer?.removeEventListener("abort", onOuterAbort);
    },
  };
}

export async function readJson(response: Response): Promise<unknown> {
  const text = await response.text();
  if (text === "") return undefined;
  try {
    return JSON.parse(text);
  } catch {
    return undefined;
  }
}
