import { ApiError, apiErrorCode, type OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg } from "@/api/types.ts";
import type { WorkspaceGet, WorkspaceSet } from "@/state/workspaceStore/types.ts";
import {
  writeOpsOutboxChange,
  type DesktopOpsOutboxEntry,
  type DesktopOpsReportPayload,
  type DesktopOpsReviewReason,
} from "./opsOutbox.ts";

const heldOpsReportIds = new Set<number>();

/** Prevents background draining while the user is actively editing a queued report in the dialog. */
export function setOpsReportHeld(messageId: number, held: boolean): void {
  if (held) heldOpsReportIds.add(messageId);
  else heldOpsReportIds.delete(messageId);
}

/** Lazily loaded outbox drainer so review/mismatch handling stays out of the initial entry chunk. */
export async function drainOpsOutboxEntries({
  client,
  get,
  set,
}: {
  client: OpenSecondApiClient;
  get: WorkspaceGet;
  set: WorkspaceSet;
}): Promise<void> {
  const pendingEntries = Object.values(get().opsOutboxByMessage).filter(
    (e) => e.status === "pending" && !heldOpsReportIds.has(e.payload.messageId),
  );
  for (const entry of pendingEntries) {
    const msgId = entry.payload.messageId;
    const markSending: Record<number, DesktopOpsOutboxEntry> = {
      ...get().opsOutboxByMessage,
      [msgId]: { ...entry, status: "sending", lastError: null },
    };
    set({ opsOutboxByMessage: markSending });
    try {
      const p: DesktopOpsReportPayload = entry.payload;
      const res = await client.reportMessageToOps({
        messageId: p.messageId,
        ...(p.note ? { note: p.note } : {}),
        includeContext: p.includeContext,
        digestVersion: p.digestVersion,
        previewDigest: p.previewDigest,
        ...(p.excerptDigest ? { excerptDigest: p.excerptDigest } : {}),
        clientReportId: p.clientReportId,
        clientReportedAt: p.clientReportedAt,
        ...(p.previousReportId != null ? { previousReportId: p.previousReportId } : {}),
        ...(p.reporterName ? { reporterName: p.reporterName } : {}),
        ...(p.telemetry ? { telemetry: p.telemetry } : {}),
      });
      const rest = { ...get().opsOutboxByMessage };
      delete rest[msgId];
      writeOpsOutboxChange(get().primaryUrl, rest, { kind: "remove", messageId: msgId });
      set((cur) => {
        const patchReceipt = (msgs: ChatMsg[]) =>
          msgs.map((m) => {
            if (m.id !== msgId) return m;
            const otherBlocks = (m.blocks ?? []).filter((b) => b.kind !== "ops_report_receipt");
            return { ...m, blocks: [...otherBlocks, { kind: "ops_report_receipt" as const, payload: res.receipt }] };
          });
        const roomMsgs = cur.roomMessages[p.roomId];
        const nextState = cur.state && cur.state.room === p.roomId ? { ...cur.state, chat: patchReceipt(cur.state.chat) } : cur.state;
        if (!roomMsgs) return { opsOutboxByMessage: rest, state: nextState };
        return {
          opsOutboxByMessage: rest,
          roomMessages: { ...cur.roomMessages, [p.roomId]: patchReceipt(roomMsgs) },
          state: nextState,
        };
      });
    } catch (err) {
      const current = get().opsOutboxByMessage[msgId];
      if (!current) continue;
      if (err instanceof ApiError && err.status === 409) {
        const code = apiErrorCode(err);
        if (code === "preview_mismatch" || code === "version_mismatch") {
          const body = err.body && typeof err.body === "object" ? (err.body as { mismatch?: unknown; error?: unknown }) : null;
          const mismatch =
            body?.mismatch && typeof body.mismatch === "object" ? (body.mismatch as { reason?: string; note?: string | null }) : null;
          const rawReason = mismatch?.reason;
          const reviewReason: DesktopOpsReviewReason =
            rawReason === "note_redacted" ||
            rawReason === "message_redacted" ||
            rawReason === "details_changed" ||
            rawReason === "version_mismatch" ||
            rawReason === "message_changed"
              ? rawReason
              : code === "version_mismatch"
                ? "version_mismatch"
                : "message_changed";
          const reviewMessage =
            typeof body?.error === "string" && body.error ? body.error : "The details changed. Not sent yet. Check them, then send.";
          const updatedEntry: DesktopOpsOutboxEntry = {
            ...current,
            status: "review",
            lastError: reviewMessage,
            payload: {
              ...current.payload,
              ...(mismatch && "note" in mismatch ? { note: typeof mismatch.note === "string" ? mismatch.note : undefined } : {}),
              reviewReason,
              reviewMessage,
              reviewPayload: body?.mismatch ?? null,
            },
          };
          const nextMap = { ...get().opsOutboxByMessage, [msgId]: updatedEntry };
          writeOpsOutboxChange(get().primaryUrl, nextMap, { kind: "put", entry: updatedEntry });
          set({ opsOutboxByMessage: nextMap });
          continue;
        }
      }
      if (err instanceof ApiError && err.status === 404) {
        const reviewMessage = "The message was deleted.";
        const updatedEntry: DesktopOpsOutboxEntry = {
          ...current,
          status: "review",
          lastError: reviewMessage,
          payload: {
            ...current.payload,
            reviewReason: "message_deleted",
            reviewMessage,
            reviewPayload: null,
          },
        };
        const nextMap = { ...get().opsOutboxByMessage, [msgId]: updatedEntry };
        writeOpsOutboxChange(get().primaryUrl, nextMap, { kind: "put", entry: updatedEntry });
        set({ opsOutboxByMessage: nextMap });
        continue;
      }
      const curMode = get().connectionMode;
      const unreachable = !(err instanceof ApiError) || err.status === 0 || curMode === "no_internet" || curMode === "offline";
      const nextEntry: DesktopOpsOutboxEntry = {
        ...current,
        status: unreachable ? "pending" : "failed",
        lastError: err instanceof Error ? err.message : "Could not send report.",
      };
      const nextMap = { ...get().opsOutboxByMessage, [msgId]: nextEntry };
      writeOpsOutboxChange(get().primaryUrl, nextMap, { kind: "retry", entry: nextEntry });
      set({ opsOutboxByMessage: nextMap });
      if (unreachable) return;
    }
  }
}
