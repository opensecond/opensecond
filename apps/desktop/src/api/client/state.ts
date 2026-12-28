import { createSettingsClient } from "@opensecond/client-api/endpoints/settings";
import type { SetLiveFocusResult } from "@opensecond/client-api/liveFocus";
import type { ThemeChange, ThemePage } from "@/design-system/theme/types.ts";
import {
  decodeGoalsEvent,
  decodeOnboardingChangedEvent,
  decodePluginLiveEvent,
  decodeProvisionProgressEvent,
  decodeRoomContextEvent,
  decodeRoomNotificationsEvent,
  decodeRoomStreamEvent,
  decodeRoomsEvent,
  decodeTaskLiveEvent,
  parseSse,
} from "../sse.ts";
import { LIVE_STREAM_V5, type ApprovalsEvent, type Live, type LiveFocusRequest, type OpenSecondState } from "../types.ts";
import { LIVE_DELIVERY_BUFFERED, LOOKING_HEADER, SSE_EVENTS } from "../wire.ts";
import { ApiError } from "./errors.ts";
import type { DesktopFollowHomeLiveOptions } from "./homeLiveLazy.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";
import { T30, type FollowRoomLiveOptions } from "./types.ts";

export function createStateEndpoints(t: ApiTransport) {
  const settings = createSettingsClient(toOpenSecondHttp(t));
  const stateCache = new Map<number, { etag: string; state: OpenSecondState }>();

  const getState = async (options?: {
    room?: number;
    etag?: string;
    looking?: boolean;
    signal?: AbortSignal;
  }): Promise<{ notModified: true; etag: string | null } | { notModified: false; etag: string | null; state: OpenSecondState }> => {
    const reqHeaders: Record<string, string> = { Accept: "application/json" };
    if (options?.etag) reqHeaders["If-None-Match"] = options.etag;
    if (options?.looking) reqHeaders[LOOKING_HEADER] = String(options.room ?? 1);

    const res = await t.request("/api/state", {
      method: "GET",
      query: { room: options?.room },
      headers: reqHeaders,
      signal: options?.signal,
      ...T30,
    });
    const etag = res.headers.get("ETag");
    if (res.status === 304) return { notModified: true, etag };
    if (!res.ok) throw await t.readError(res);
    const state = (await res.json()) as OpenSecondState;
    if (etag) {
      stateCache.set(state.room ?? options?.room ?? 1, { etag, state });
    }
    return { notModified: false, etag, state };
  };

  return {
    getState,

    async getStateCached(room: number, looking: boolean, signal?: AbortSignal): Promise<OpenSecondState> {
      const cached = stateCache.get(room);
      const res = await getState({ room, etag: cached?.etag, looking, signal });
      if (res.notModified && cached) {
        return cached.state;
      }
      if (!res.notModified) {
        return res.state;
      }
      throw new ApiError(304, "State not modified without cache entry");
    },

    resetStateCache(): void {
      stateCache.clear();
    },

    getTheme(signal?: AbortSignal): Promise<ThemePage> {
      return settings.getTheme(signal) as Promise<ThemePage>;
    },

    postTheme(change: ThemeChange, signal?: AbortSignal): Promise<ThemePage> {
      return settings.setTheme(change, signal) as Promise<ThemePage>;
    },

    async setLiveFocus(request: LiveFocusRequest, signal?: AbortSignal): Promise<SetLiveFocusResult> {
      const { runSetLiveFocus } = await import("./homeLiveLazy.ts");
      return runSetLiveFocus(t, request, signal);
    },

    async followHomeLive(options: DesktopFollowHomeLiveOptions): Promise<void> {
      const { runFollowHomeLive } = await import("./homeLiveLazy.ts");
      return runFollowHomeLive(t, options);
    },

    async followRoomLive(options: FollowRoomLiveOptions): Promise<void> {
      const { room, signal } = options;
      const retryMs = options.retryMs ?? 2_000;
      const maxRetryMs = options.maxRetryMs ?? 60_000;
      const idleMs = options.idleMs ?? 45_000;
      let failures = 0;
      let retriedRenewal = false;

      while (!signal.aborted) {
        let connected = false;
        let renewed = false;
        const idleController = new AbortController();
        const abortIdle = () => idleController.abort();
        signal.addEventListener("abort", abortIdle);
        let idleTimer: ReturnType<typeof setTimeout> | undefined;

        const resetIdle = () => {
          clearTimeout(idleTimer);
          idleTimer = setTimeout(abortIdle, idleMs);
        };

        try {
          resetIdle();
          const token = t.getAccessToken();
          const res = await t.fetchRaw(
            t.resolveUrl("/api/live", { room, v: LIVE_STREAM_V5, delivery: options.delivery ?? LIVE_DELIVERY_BUFFERED }),
            {
              headers: t.headers({ Accept: "text/event-stream" }, token),
              signal: idleController.signal,
            },
          );
          if (!res.ok || !res.body) {
            clearTimeout(idleTimer); // a renewal may take longer than the stream's idle limit
            renewed = await t.renewAfter(res, token);
            throw await t.readError(res);
          }

          for await (const msg of parseSse(res.body, { onChunk: resetIdle, signal: idleController.signal })) {
            if (!connected) {
              connected = true;
              failures = 0;
              retriedRenewal = false;
              options.onConnection?.(true);
            }
            if (msg.event === SSE_EVENTS.APPROVALS) {
              try {
                const evt = JSON.parse(msg.data) as ApprovalsEvent;
                if (typeof evt.id === "number") options.onApprovals?.(evt);
              } catch {
                // Ignore malformed approval event
              }
              continue;
            }
            if (msg.event === SSE_EVENTS.ROOM_NOTIFICATIONS) {
              const evt = decodeRoomNotificationsEvent(msg.data);
              if (evt) options.onRoomNotifications?.(evt);
              continue;
            }
            if (msg.event === SSE_EVENTS.ROOM_CONTEXT) {
              const evt = decodeRoomContextEvent(msg.data);
              if (evt) options.onRoomContext?.(evt);
              continue;
            }
            if (msg.event === SSE_EVENTS.ROOMS) {
              const evt = decodeRoomsEvent(msg.data);
              if (evt) options.onRooms?.(evt);
              continue;
            }
            if (msg.event === SSE_EVENTS.TASK_LIVE) {
              const evt = decodeTaskLiveEvent(msg.data);
              if (evt) options.onTaskLive?.(evt);
              continue;
            }
            if (msg.event === SSE_EVENTS.GOALS) {
              const evt = decodeGoalsEvent(msg.data);
              if (evt) options.onGoals?.(evt);
              continue;
            }
            if (msg.event === SSE_EVENTS.ONBOARDING_CHANGED) {
              const evt = decodeOnboardingChangedEvent(msg.data);
              if (evt) options.onOnboardingChanged?.(evt);
              continue;
            }
            if (msg.event === SSE_EVENTS.PLUGIN_EVENT) {
              const evt = decodePluginLiveEvent(msg.data);
              if (evt) options.onPluginEvent?.(evt);
              continue;
            }
            if (msg.event === SSE_EVENTS.PROVISION) {
              const evt = decodeProvisionProgressEvent(msg.data);
              if (evt) options.onProvision?.(evt);
              continue;
            }
            const decoded = decodeRoomStreamEvent(msg.event, msg.data);
            if (decoded) {
              options.onStreamEvent?.(decoded);
              continue;
            }
            if (msg.event === "message") {
              try {
                options.onLegacyLive?.(JSON.parse(msg.data) as Live | null);
              } catch {
                // Ignore malformed legacy frame
              }
            }
          }
        } catch {
          // Reconnect after retry delay unless aborted
        } finally {
          clearTimeout(idleTimer);
          signal.removeEventListener("abort", abortIdle);
          idleController.abort();
        }

        if (connected) options.onConnection?.(false);
        if (signal.aborted) return;
        // Signed out: nothing to follow until the device is paired again.
        if (t.isSignedOut()) return;
        // A renewed session goes again at once (once in a row); failures in a row wait longer each time.
        if (renewed && !retriedRenewal) {
          retriedRenewal = true;
          continue;
        }
        retriedRenewal = false;
        failures += 1;
        const waitMs = Math.min(retryMs * 2 ** Math.min(failures - 1, 16), maxRetryMs);

        await new Promise<void>((resolve) => {
          const timer = setTimeout(done, waitMs);
          signal.addEventListener("abort", done, { once: true });
          function done() {
            clearTimeout(timer);
            signal.removeEventListener("abort", done);
            resolve();
          }
        });
      }
    },
  };
}

export type StateEndpoints = ReturnType<typeof createStateEndpoints>;
