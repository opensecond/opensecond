import type { BrowserInfo, BrowserInput, BrowserSession } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";

/** Builds the cache-busted relative path for the latest browser frame JPEG. */
export function browserFramePath(t: number): string {
  return `/api/browser/frame.jpg?t=${encodeURIComponent(String(t))}`;
}

/** Creates a typed, zero-I/O Browser API client backed by the host-injected HTTP port. */
export function createBrowserClient(http: HostHttpClient) {
  return {
    session(device: string, signal?: AbortSignal): Promise<BrowserSession> {
      return http.get<BrowserSession>("/api/browser/session", signal ? { query: { device }, signal } : { query: { device } });
    },
    input(input: BrowserInput): Promise<BrowserInfo> {
      return http.post<BrowserInfo>("/api/browser/input", input);
    },
    framePath(t: number): string {
      return browserFramePath(t);
    },
  };
}

/** Typed Browser API client returned by [`createBrowserClient`]. */
export type BrowserClient = ReturnType<typeof createBrowserClient>;
