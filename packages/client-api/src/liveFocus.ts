import type { LiveFocusReply, LiveFocusRequest } from "@opensecond/api-types";
import { reasonOf } from "./errors";
import type { OpenSecondHttp } from "./http";

/** Route for updating the focused room on an active multiplexed Home SSE `v=5` stream. */
export const LIVE_FOCUS_PATH = "/api/live/focus";

export type LiveFocusHttp = Pick<OpenSecondHttp, "send" | "readBody">;

export type SetLiveFocusResult =
  { ok: true; room: number | null; fullEphemeral: boolean } | { ok: false; unsupported: boolean; streamNotFound: boolean; status: number };

/**
 * Updates the focused room subscribed for ephemeral typing/step/snapshot events on an active
 * multiplexed Home SSE stream (`PUT /api/live/focus`).
 * Distinguishes transient stream-not-found `404`s from older servers that lack `/api/live/focus`.
 */
export async function setLiveFocus(http: LiveFocusHttp, request: LiveFocusRequest, signal?: AbortSignal): Promise<SetLiveFocusResult> {
  const response = await http.send(LIVE_FOCUS_PATH, {
    method: "PUT",
    json: request,
    timeoutMs: 10_000,
    signal,
  });
  const body = await http.readBody(response);
  if (response.ok) {
    const reply = (body && typeof body === "object" ? body : {}) as Partial<LiveFocusReply>;
    return {
      ok: true,
      room: reply.room ?? request.room ?? null,
      fullEphemeral: Boolean((reply as { fullEphemeral?: unknown }).fullEphemeral === true),
    };
  }
  const message = reasonOf(body) ?? "";
  if (response.status === 404 && /active live stream not found/i.test(message)) {
    return { ok: false, unsupported: false, streamNotFound: true, status: response.status };
  }
  if (response.status === 404 || response.status === 405) {
    return { ok: false, unsupported: true, streamNotFound: false, status: response.status };
  }
  return { ok: false, unsupported: false, streamNotFound: false, status: response.status };
}
