import { setLiveFocus, type LiveFocusHttp, type SetLiveFocusResult } from "@opensecond/client-api/liveFocus";
import { followHomeLive, type FollowHomeLiveOptions, type HomeLiveHttp } from "@opensecond/client-live/homeLive";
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
import type {
  ApprovalsEvent,
  GoalsEvent,
  LiveFocusRequest,
  OnboardingChangedEvent,
  PluginLiveEvent,
  ProvisionProgressEvent,
  RoomContextEvent,
  RoomNotificationsEvent,
  RoomsEvent,
  RoomStreamEvent,
  TaskLiveEvent,
} from "../types.ts";
import { SSE_EVENTS } from "../wire.ts";
import { ApiError } from "./errors.ts";
import type { ApiTransport } from "./transport.ts";

/** Options for Desktop's multiplexed Global Home SSE stream, including workspace side-channel events. */
export interface DesktopFollowHomeLiveOptions extends FollowHomeLiveOptions {
  onApprovals?: (event: ApprovalsEvent) => void;
  onRoomNotifications?: (event: RoomNotificationsEvent) => void;
  onRoomContext?: (event: RoomContextEvent) => void;
  onRooms?: (event: RoomsEvent) => void;
  onTaskLive?: (event: TaskLiveEvent) => void;
  onGoals?: (event: GoalsEvent) => void;
  onOnboardingChanged?: (event: OnboardingChangedEvent) => void;
  onPluginEvent?: (event: PluginLiveEvent) => void;
  onProvision?: (event: ProvisionProgressEvent) => void;
  onUnscopedChatMessage?: (event: Extract<RoomStreamEvent, { kind: "chat_message" }>) => void;
}

function hasSideChannelCallbacks(options: DesktopFollowHomeLiveOptions): boolean {
  return Boolean(
    options.onApprovals ||
    options.onRoomNotifications ||
    options.onRoomContext ||
    options.onRooms ||
    options.onTaskLive ||
    options.onGoals ||
    options.onOnboardingChanged ||
    options.onPluginEvent ||
    options.onProvision ||
    options.onUnscopedChatMessage,
  );
}

function isUnscopedChatPayload(data: string): boolean {
  try {
    const parsed: unknown = JSON.parse(data);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return false;
    const obj = parsed as { roomId?: unknown; room?: unknown; message?: unknown };
    if (typeof obj.roomId === "number" || typeof obj.room === "number") return false;
    if (obj.message && typeof obj.message === "object" && !Array.isArray(obj.message)) {
      if (typeof (obj.message as { room?: unknown }).room === "number") return false;
    }
    return true;
  } catch {
    return false;
  }
}

async function consumeSideChannel(
  body: ReadableStream<Uint8Array>,
  options: DesktopFollowHomeLiveOptions,
  signal?: AbortSignal,
): Promise<void> {
  try {
    for await (const msg of parseSse(body, { signal })) {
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
      if (msg.event === SSE_EVENTS.CHAT_MESSAGE && options.onUnscopedChatMessage && isUnscopedChatPayload(msg.data)) {
        const decoded = decodeRoomStreamEvent(msg.event, msg.data);
        if (decoded && decoded.kind === "chat_message") {
          options.onUnscopedChatMessage(decoded);
        }
      }
    }
  } catch {
    // Stream closed or aborted cleanly
  }
}

/** Updates the focused room on an active multiplexed Home SSE stream using `ApiTransport` with 401 renewal. */
export async function runSetLiveFocus(t: ApiTransport, request: LiveFocusRequest, signal?: AbortSignal): Promise<SetLiveFocusResult> {
  const http: LiveFocusHttp = {
    send(path, reqOpts) {
      const headers: Record<string, string> = { ...(reqOpts?.headers ?? {}) };
      let body: BodyInit | undefined = reqOpts?.body;
      if (reqOpts?.json !== undefined) {
        body = JSON.stringify(reqOpts.json);
        headers["Content-Type"] = "application/json";
      }
      const method = reqOpts?.method ?? (body === undefined ? "GET" : "POST");
      return t.request(path, {
        method,
        query: reqOpts?.query,
        headers,
        body,
        timeoutMs: reqOpts?.timeoutMs,
        signal: reqOpts?.signal,
      });
    },
    readBody(response) {
      return response.json().catch(() => undefined);
    },
  };
  return setLiveFocus(http, request, signal);
}

/** Connects to Desktop's multiplexed Global Home SSE stream over `ApiTransport` with 401 renewal and workspace event fan-out. */
export async function runFollowHomeLive(t: ApiTransport, options: DesktopFollowHomeLiveOptions): Promise<void> {
  const linked = new AbortController();
  const onParentAbort = () => linked.abort(options.signal.reason);
  if (options.signal.aborted) {
    return;
  }
  options.signal.addEventListener("abort", onParentAbort, { once: true });

  const sideChannel = hasSideChannelCallbacks(options);
  const http: HomeLiveHttp = {
    async send(path, reqOpts) {
      if (t.isSignedOut()) {
        linked.abort();
        throw new ApiError(401, "Signed out");
      }
      const headers: Record<string, string> = { ...(reqOpts?.headers ?? {}) };
      let body: BodyInit | undefined = reqOpts?.body;
      if (reqOpts?.json !== undefined) {
        body = JSON.stringify(reqOpts.json);
        headers["Content-Type"] = "application/json";
      }
      const method = reqOpts?.method ?? (body === undefined ? "GET" : "POST");
      const url = t.resolveUrl(path, reqOpts?.query);

      // Use fetchRaw so reqOpts.signal remains directly wired to the SSE stream after headers arrive.
      const sentToken = t.getAccessToken();
      let res = await t.fetchRaw(url, {
        method,
        headers: t.headers(headers, sentToken),
        body,
        signal: reqOpts?.signal,
      });
      if (res.status === 401 && !reqOpts?.signal?.aborted) {
        const renewed = await t.renewAfter(res, sentToken);
        if (renewed && !reqOpts?.signal?.aborted) {
          res = await t.fetchRaw(url, {
            method,
            headers: t.headers(headers, t.getAccessToken()),
            body,
            signal: reqOpts?.signal,
          });
        } else if (t.isSignedOut()) {
          linked.abort();
        }
      }

      if (res.ok) {
        const contentType = (res.headers.get("content-type") ?? "").toLowerCase();
        if (contentType && !contentType.includes("text/event-stream")) {
          throw new ApiError(res.status, "Expected text/event-stream response");
        }
      }

      if (sideChannel && res.ok && res.body && typeof res.body.tee === "function") {
        const [primaryBody, sideBody] = res.body.tee();
        consumeSideChannel(sideBody, options, reqOpts?.signal).catch(() => undefined);
        return new Response(primaryBody, {
          status: res.status,
          statusText: res.statusText,
          headers: res.headers,
        });
      }
      return res;
    },
  };

  try {
    await followHomeLive(http, { ...options, signal: linked.signal });
  } finally {
    options.signal.removeEventListener("abort", onParentAbort);
    linked.abort();
  }
}
