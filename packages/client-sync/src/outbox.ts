import type { ChatFile, ChatQuote, CreateOpsReportResponse, OpsClientTelemetry } from "@opensecond/api-types";
import { ApiError, errorCodeOf } from "@opensecond/client-api";
import { parseJsonSafe, type MirrorChatMsg, type MirrorOutboxRecord } from "./mappers";
import type { MirrorDb } from "./mirrorDb";
import { safeMirrorJson } from "./serverId";
import type { GroupBriefConflict } from "./syncTypes";

export type OutboxKind =
  | "send_message"
  | "seen"
  | "patch_room"
  | "update_agent_info"
  | "update_group_member"
  | "add_group_members"
  | "remove_group_member"
  | "patch_room_notifications"
  | "apply_settings"
  | "report_ops"
  | "create_note"
  | "create_task"
  | "diary_save"
  | "pin_message"
  | "decide_approval";

export type OpsReviewReason =
  "message_changed" | "note_redacted" | "message_redacted" | "details_changed" | "version_mismatch" | "message_deleted";

export interface OpsReportOutboxPayload {
  roomId: number;
  messageId: number;
  targetRoomName?: string;
  note?: string;
  includeContext: boolean;
  digestVersion: number;
  previewDigest: string;
  excerptDigest?: string;
  clientReportId: string;
  clientReportedAt: string;
  previousReportId?: number;
  telemetry?: OpsClientTelemetry;
  reviewReason?: OpsReviewReason | null;
  reviewMessage?: string | null;
  reviewPayload?: unknown;
}

export interface LocalOpsReportEntry {
  clientId: string;
  status: MirrorOutboxRecord["status"];
  lastError: string | null;
  payload: OpsReportOutboxPayload;
}

export interface SendMessageOutboxPayload {
  roomId: number;
  text: string;
  files: ChatFile[];
  reply?: ChatQuote | null;
  quotes: ChatQuote[];
  isThread?: boolean;
}

export interface PatchRoomOutboxPayload {
  roomId: number;
  patch: Record<string, unknown>;
  expectedGroupBriefVersion?: number;
}

export interface SeenOutboxPayload {
  roomId: number;
  latestMessageId?: number | null;
}

export interface CreateNoteMutationPayload {
  readonly text: string;
  readonly title?: string;
  readonly createdAt?: string;
}

export interface CreateTaskMutationPayload {
  readonly title: string;
  readonly roomId?: number | null;
  readonly createdAt?: string;
}

export interface DiarySaveMutationPayload {
  readonly uid: string;
  readonly text: string;
  readonly title?: string;
  readonly updatedAt?: string;
}

export interface PinMessageMutationPayload {
  readonly roomId: number;
  readonly messageId: number;
  readonly pinned: boolean;
}

export interface DecideApprovalMutationPayload {
  readonly approvalId: number | string;
  readonly decision: string;
  readonly note?: string;
}

export interface DurableMutationEntry {
  readonly clientId: string;
  readonly serverId: string;
  readonly kind: OutboxKind;
  readonly status: MirrorOutboxRecord["status"];
  readonly attempts: number;
  readonly nextRetryAt: number;
  readonly lastError: string | null;
  readonly createdAt: number;
  readonly payload: unknown;
}

export interface OutboxExecutionResult {
  serverMessage?: MirrorChatMsg | null;
  /** Server queued or did not immediately create a message bubble; remove both outbox row and temp `id < 0` row. */
  discardOptimistic?: boolean;
  /** Optional acknowledgement receipt returned by a report outbox handler. */
  opsReportResponse?: CreateOpsReportResponse | null;
}

/** Generates a sortable UUIDv7 identifier suitable for idempotent optimistic message `client_id`s. */
export function generateClientId(nowMs: number = Date.now(), randomBytes?: (size: number) => Uint8Array): string {
  const bytes = randomBytes ? randomBytes(16) : Uint8Array.from({ length: 16 }, () => Math.floor(Math.random() * 256));
  const ts = BigInt(Math.max(0, Math.floor(nowMs)));
  bytes[0] = Number((ts >> 40n) & 0xffn);
  bytes[1] = Number((ts >> 32n) & 0xffn);
  bytes[2] = Number((ts >> 24n) & 0xffn);
  bytes[3] = Number((ts >> 16n) & 0xffn);
  bytes[4] = Number((ts >> 8n) & 0xffn);
  bytes[5] = Number(ts & 0xffn);
  bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x70;
  bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}`;
}

/**
 * Classifies whether a failed outbox attempt is transient and retryable.
 * Matches Mobile `syncQueue.ts` retryability (`0 | 401 | 404 | 408 | 429 | >= 500`):
 * - `401` is intercepted earlier in `runDrain` to pause the queue without burning attempts.
 * - `report_ops` `404` is intercepted earlier in `runDrain` to transition into `"review"` (`message_deleted`).
 * - Other `4xx` codes (`400`, `403`, `409` outside conflict/ops handlers, `422`, etc.) are permanent refusals.
 */
function isRetryableError(error: unknown): boolean {
  if (error instanceof ApiError) {
    return (
      error.status === 0 ||
      error.status === 401 ||
      error.status === 404 ||
      error.status === 408 ||
      error.status === 429 ||
      error.status >= 500
    );
  }
  return true;
}

function parseTimestampMs(iso: string | null | undefined): number {
  if (!iso) return 0;
  const ms = Date.parse(iso);
  return Number.isFinite(ms) ? ms : 0;
}

function toDurableMutationEntry(record: MirrorOutboxRecord): DurableMutationEntry {
  return {
    clientId: record.clientId,
    serverId: record.serverId,
    kind: record.kind as OutboxKind,
    status: record.status,
    attempts: record.attempts,
    nextRetryAt: parseTimestampMs(record.nextRetryAt),
    lastError: record.lastError,
    createdAt: parseTimestampMs(record.createdAt),
    payload: parseJsonSafe<unknown>(record.payloadJson, null),
  };
}

export interface OutboxProcessorOptions {
  mirror: MirrorDb;
  execute: (serverId: string, item: MirrorOutboxRecord) => Promise<OutboxExecutionResult | void>;
  refreshRoomOnConflict?: (
    serverId: string,
    roomId: number,
  ) => Promise<{ groupBrief: string | null; groupBriefVersion: number; updatedBy: string | null } | null>;
  canSend?: () => boolean;
  isDeviceOffline?: () => boolean;
  onNetworkFailure?: (error: unknown) => void;
  onConflict?: (conflict: GroupBriefConflict) => void;
  onReconciled?: (serverId: string, roomId: number, clientId: string, serverMessage: MirrorChatMsg) => void;
  onSendEnqueued?: (serverId: string, roomId: number, clientId: string) => void;
  onSendSettled?: (serverId: string, roomId: number, clientId: string, outcome: "reconciled" | "discarded" | "awaiting_echo") => void;
  onOpsReportSent?: (serverId: string, roomId: number, messageId: number, response: CreateOpsReportResponse) => void;
  onOpsReportReview?: (serverId: string, messageId: number, reason: OpsReviewReason, message: string) => void;
  onChanged?: (serverId: string) => void;
  baseBackoffMs?: number;
  maxBackoffMs?: number;
  maxAttempts?: number;
  now?: () => number;
  randomBytes?: (size: number) => Uint8Array;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
}

/**
 * Durable FIFO SQLite outbox processor with exponential backoff, atomic optimistic send handoff,
 * coalesced `seen` markers, `(server_id, client_id)` reconciliation, and `group_brief_version` 409 handling.
 */
export function createOutboxProcessor(options: OutboxProcessorOptions) {
  const {
    mirror,
    execute,
    refreshRoomOnConflict,
    canSend = () => true,
    isDeviceOffline = () => false,
    onNetworkFailure,
    onConflict,
    onReconciled,
    onSendEnqueued,
    onSendSettled,
    onOpsReportSent,
    onOpsReportReview,
    onChanged,
    baseBackoffMs = 1_000,
    maxBackoffMs = 60_000,
    maxAttempts = 8,
    now = () => Date.now(),
    randomBytes,
    timers = globalThis,
  } = options;

  const draining = new Map<string, Promise<void>>();
  const retryTimers = new Map<string, ReturnType<typeof setTimeout>>();
  const resetDone = new Set<string>();
  let stopped = false;

  function clearRetryTimer(serverId: string): void {
    const existing = retryTimers.get(serverId);
    if (existing !== undefined) {
      timers.clearTimeout(existing);
      retryTimers.delete(serverId);
    }
  }

  function scheduleRetry(serverId: string, delayMs: number): void {
    if (stopped) return;
    clearRetryTimer(serverId);
    const handle = timers.setTimeout(() => {
      retryTimers.delete(serverId);
      if (!stopped && canSend()) {
        drain(serverId).catch(() => undefined);
      }
    }, delayMs);
    retryTimers.set(serverId, handle);
  }

  function enqueueSendMessage(
    serverId: string,
    input: SendMessageOutboxPayload & { clientId?: string },
  ): { clientId: string; optimisticMessage: MirrorChatMsg } {
    const nowMs = now();
    const nowIso = new Date(nowMs).toISOString();
    const clientId = input.clientId ?? generateClientId(nowMs, randomBytes);
    const optimistic = mirror.enqueueSendMessageAtomic(serverId, {
      roomId: input.roomId,
      clientId,
      nowIso,
      optimisticMsg: {
        text: input.text,
        mine: true,
        at: nowIso,
        time: "now",
        files: input.files,
        quotes: input.quotes.length > 0 ? input.quotes : undefined,
        reply: input.reply ?? input.quotes[0] ?? null,
        senderKind: "owner",
        senderId: "owner",
      },
      payload: {
        ...input,
        clientId,
      },
    });
    mirror.updateRoomUnread(serverId, input.roomId, 0);
    onSendEnqueued?.(serverId, input.roomId, clientId);
    onChanged?.(serverId);
    if (!stopped && canSend()) {
      drain(serverId).catch(() => undefined);
    }
    return { clientId, optimisticMessage: optimistic.optimisticMessage };
  }

  function enqueueSeen(serverId: string, roomId: number, latestMessageId?: number | null): MirrorOutboxRecord {
    const nowIso = new Date(now()).toISOString();
    const clientId = `seen:${roomId}`;
    let existingLatest: number | null = null;
    const existing = mirror.listOutbox(serverId, ["pending", "sending"]).find((item) => item.clientId === clientId && item.kind === "seen");
    if (existing) {
      try {
        const parsed = JSON.parse(existing.payloadJson) as Partial<SeenOutboxPayload>;
        if (typeof parsed.latestMessageId === "number" && Number.isFinite(parsed.latestMessageId) && parsed.latestMessageId > 0) {
          existingLatest = parsed.latestMessageId;
        }
      } catch {
        existingLatest = null;
      }
    }
    const incomingLatest =
      typeof latestMessageId === "number" && Number.isFinite(latestMessageId) && latestMessageId > 0 ? latestMessageId : null;
    let resolvedLatest: number | null =
      existingLatest !== null && incomingLatest !== null ? Math.max(existingLatest, incomingLatest) : (incomingLatest ?? existingLatest);
    if (resolvedLatest === null) {
      const room = mirror.getRoom(serverId, roomId);
      const fallback = room?.lastMessageId ?? room?.newestLoadedMsgId ?? null;
      if (fallback !== null && Number.isFinite(fallback) && fallback > 0) {
        resolvedLatest = fallback;
      }
    }
    mirror.updateRoomUnread(serverId, roomId, 0);
    const record = mirror.enqueueOutbox(serverId, {
      clientId,
      kind: "seen",
      roomId,
      payload: { roomId, latestMessageId: resolvedLatest } satisfies SeenOutboxPayload,
      createdAt: nowIso,
    });
    onChanged?.(serverId);
    if (!stopped && canSend()) {
      drain(serverId).catch(() => undefined);
    }
    return record;
  }

  function enqueueOpsReport(serverId: string, payload: OpsReportOutboxPayload): MirrorOutboxRecord {
    const nowMs = now();
    const record = mirror.enqueueOutbox(serverId, {
      clientId: payload.clientReportId,
      kind: "report_ops",
      roomId: payload.roomId,
      targetId: String(payload.messageId),
      payload,
      createdAt: new Date(nowMs).toISOString(),
    });
    onChanged?.(serverId);
    if (!stopped && canSend()) {
      drain(serverId).catch(() => undefined);
    }
    return record;
  }

  function updateOpsReport(serverId: string, clientId: string, payload: OpsReportOutboxPayload): MirrorOutboxRecord | null {
    const updated = mirror.updateOutboxPayload(serverId, clientId, {
      payload,
      status: "pending",
      nextRetryAt: null,
    });
    onChanged?.(serverId);
    if (!stopped && canSend()) {
      drain(serverId).catch(() => undefined);
    }
    return updated;
  }

  function enqueueMutation(
    serverId: string,
    kind: OutboxKind,
    payload: unknown,
    opts?: { clientId?: string; roomId?: number | null; targetId?: string | null },
  ): string;
  function enqueueMutation(
    serverId: string,
    input: { kind: OutboxKind; roomId?: number | null; targetId?: string | null; payload: unknown; clientId?: string },
  ): MirrorOutboxRecord;
  function enqueueMutation(
    serverId: string,
    kindOrInput: OutboxKind | { kind: OutboxKind; roomId?: number | null; targetId?: string | null; payload: unknown; clientId?: string },
    payload?: unknown,
    opts?: { clientId?: string; roomId?: number | null; targetId?: string | null },
  ): string | MirrorOutboxRecord {
    const nowMs = now();
    if (typeof kindOrInput === "string") {
      const clientId = opts?.clientId ?? generateClientId(nowMs, randomBytes);
      const serializedPayload = payload === undefined ? "null" : safeMirrorJson(payload);
      mirror.enqueueOutbox(serverId, {
        clientId,
        kind: kindOrInput,
        roomId: opts?.roomId ?? null,
        targetId: opts?.targetId ?? null,
        payload: serializedPayload,
        createdAt: new Date(nowMs).toISOString(),
      });
      onChanged?.(serverId);
      if (!stopped && canSend() && !isDeviceOffline()) {
        drain(serverId).catch(() => undefined);
      }
      return clientId;
    }
    const record = mirror.enqueueOutbox(serverId, {
      clientId: kindOrInput.clientId ?? generateClientId(nowMs, randomBytes),
      kind: kindOrInput.kind,
      roomId: kindOrInput.roomId ?? null,
      targetId: kindOrInput.targetId ?? null,
      payload: kindOrInput.payload,
      createdAt: new Date(nowMs).toISOString(),
    });
    onChanged?.(serverId);
    if (!stopped && canSend() && !isDeviceOffline()) {
      drain(serverId).catch(() => undefined);
    }
    return record;
  }

  function listPendingMutations(serverId: string, kinds?: readonly OutboxKind[]): DurableMutationEntry[] {
    const rows = mirror.listOutbox(serverId);
    if (kinds === undefined) {
      return rows.map(toDurableMutationEntry);
    }
    const kindSet = new Set<string>(kinds);
    return rows.filter((row) => kindSet.has(row.kind)).map(toDurableMutationEntry);
  }

  /**
   * Counts active `"pending"` and `"sending"` mutations for `serverId`.
   * Excludes `"failed"` (and `"review"`) rows to match Mobile `syncQueue.ts` `pendingSyncCount` semantics,
   * while `listPendingMutations` still returns them for inspection, retry, or removal.
   */
  function countPendingMutations(serverId: string, kinds?: readonly OutboxKind[]): number {
    const rows = mirror.listOutbox(serverId, ["pending", "sending"]);
    if (kinds === undefined) {
      return rows.length;
    }
    const kindSet = new Set<string>(kinds);
    return rows.filter((row) => kindSet.has(row.kind)).length;
  }

  function removeMutation(serverId: string, clientId: string): boolean {
    const existing = mirror.listOutbox(serverId).find((item) => item.clientId === clientId);
    if (!existing) return false;
    pausedClientIds.delete(clientId);
    if (existing.kind === "send_message" && existing.roomId !== null) {
      mirror.discardOptimisticSend(serverId, existing.roomId, clientId);
    } else {
      mirror.removeOutbox(serverId, clientId);
    }
    onChanged?.(serverId);
    return true;
  }

  function retryFailedMutations(serverId: string, kinds?: readonly OutboxKind[]): Promise<void> {
    const failedRows = mirror.listOutbox(serverId, ["failed"]);
    const targets =
      kinds === undefined
        ? failedRows
        : (() => {
            const kindSet = new Set<string>(kinds);
            return failedRows.filter((item) => kindSet.has(item.kind));
          })();
    if (targets.length === 0) {
      return Promise.resolve();
    }
    mirror.adapter.withTransactionSync(() => {
      for (const item of targets) {
        mirror.enqueueOutbox(serverId, {
          clientId: item.clientId,
          kind: item.kind,
          roomId: item.roomId,
          targetId: item.targetId,
          payload: item.payloadJson,
          createdAt: item.createdAt,
          nextRetryAt: null,
        });
      }
    });
    onChanged?.(serverId);
    return drain(serverId);
  }

  const pausedClientIds = new Set<string>();

  function setOutboxItemPaused(clientId: string, paused: boolean): void {
    if (paused) pausedClientIds.add(clientId);
    else pausedClientIds.delete(clientId);
  }

  async function runDrain(serverId: string): Promise<void> {
    if (!resetDone.has(serverId)) {
      mirror.resetSendingOutbox(serverId);
      resetDone.add(serverId);
    }

    while (!stopped && canSend() && !isDeviceOffline()) {
      const nowMs = now();
      const nowIso = new Date(nowMs).toISOString();
      const item = mirror.getNextReadyOutbox(serverId, nowIso);
      if (!item || pausedClientIds.has(item.clientId)) {
        const pending = mirror.listOutbox(serverId, ["pending"]);
        const nextDue = pending
          .filter((p) => !pausedClientIds.has(p.clientId))
          .map((p) => (p.nextRetryAt ? Date.parse(p.nextRetryAt) : Number.NaN))
          .filter((t) => Number.isFinite(t))
          .sort((a, b) => a - b)[0];
        if (nextDue !== undefined) {
          scheduleRetry(serverId, Math.max(50, nextDue - nowMs));
        }
        return;
      }

      mirror.markOutboxSending(serverId, item.clientId, nowIso);
      onChanged?.(serverId);

      try {
        const result = await execute(serverId, item);
        if (item.kind === "send_message" && item.roomId !== null) {
          if (result?.serverMessage) {
            mirror.reconcileOptimisticMessage(serverId, item.roomId, item.clientId, result.serverMessage);
            onReconciled?.(serverId, item.roomId, item.clientId, result.serverMessage);
            onChanged?.(serverId);
            onSendSettled?.(serverId, item.roomId, item.clientId, "reconciled");
          } else if (result?.discardOptimistic) {
            mirror.discardOptimisticSend(serverId, item.roomId, item.clientId);
            onChanged?.(serverId);
            onSendSettled?.(serverId, item.roomId, item.clientId, "discarded");
          } else {
            mirror.removeOutbox(serverId, item.clientId);
            onChanged?.(serverId);
            onSendSettled?.(serverId, item.roomId, item.clientId, "awaiting_echo");
          }
        } else if (item.kind === "report_ops") {
          mirror.removeOutbox(serverId, item.clientId);
          if (result?.opsReportResponse) {
            const payload = JSON.parse(item.payloadJson) as OpsReportOutboxPayload;
            onOpsReportSent?.(serverId, payload.roomId, payload.messageId, result.opsReportResponse);
          }
          onChanged?.(serverId);
        } else {
          mirror.removeOutbox(serverId, item.clientId);
          onChanged?.(serverId);
        }
      } catch (error) {
        if (error instanceof ApiError && error.status === 401) {
          // Pause queue until auth recovers without discarding or failing the item.
          mirror.enqueueOutbox(serverId, {
            clientId: item.clientId,
            kind: item.kind,
            roomId: item.roomId,
            targetId: item.targetId,
            payload: item.payloadJson,
            createdAt: item.createdAt,
          });
          onChanged?.(serverId);
          return;
        }

        if (error instanceof ApiError && error.status === 409 && item.kind === "patch_room" && item.roomId !== null) {
          mirror.removeOutbox(serverId, item.clientId);
          const payload = JSON.parse(item.payloadJson) as Partial<PatchRoomOutboxPayload>;
          const refreshed = await refreshRoomOnConflict?.(serverId, item.roomId).catch(() => null);
          const conflict: GroupBriefConflict = {
            serverId,
            roomId: item.roomId,
            localBrief: typeof payload.patch?.groupBrief === "string" ? payload.patch.groupBrief : null,
            serverBrief: refreshed?.groupBrief ?? null,
            serverVersion: refreshed?.groupBriefVersion ?? 0,
            updatedBy: refreshed?.updatedBy ?? null,
            message: "Group brief was updated elsewhere. Showing the latest version.",
            at: new Date(now()).toISOString(),
          };
          onConflict?.(conflict);
          onChanged?.(serverId);
          continue;
        }

        if (item.kind === "report_ops" && error instanceof ApiError) {
          const code = errorCodeOf(error);
          if (error.status === 409 && (code === "preview_mismatch" || code === "version_mismatch")) {
            const payload = JSON.parse(item.payloadJson) as OpsReportOutboxPayload;
            const body = error.body && typeof error.body === "object" ? (error.body as { mismatch?: unknown; error?: unknown }) : null;
            const mismatch =
              body?.mismatch && typeof body.mismatch === "object"
                ? (body.mismatch as { reason?: string; note?: string | null; digest?: string; digestVersion?: number })
                : null;
            const rawReason = mismatch?.reason;
            const reviewReason: OpsReviewReason =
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
            const nextPayload: OpsReportOutboxPayload = {
              ...payload,
              ...(mismatch && "note" in mismatch ? { note: typeof mismatch.note === "string" ? mismatch.note : undefined } : {}),
              reviewReason,
              reviewMessage,
              reviewPayload: body?.mismatch ?? null,
            };
            mirror.markOutboxReview(serverId, item.clientId, { error: reviewMessage, payload: nextPayload });
            onOpsReportReview?.(serverId, payload.messageId, reviewReason, reviewMessage);
            onChanged?.(serverId);
            continue;
          }
          if (error.status === 404) {
            const payload = JSON.parse(item.payloadJson) as OpsReportOutboxPayload;
            const reviewMessage = "The message was deleted.";
            const nextPayload: OpsReportOutboxPayload = {
              ...payload,
              reviewReason: "message_deleted",
              reviewMessage,
              reviewPayload: null,
            };
            mirror.markOutboxReview(serverId, item.clientId, { error: reviewMessage, payload: nextPayload });
            onOpsReportReview?.(serverId, payload.messageId, "message_deleted", reviewMessage);
            onChanged?.(serverId);
            continue;
          }
        }

        const unreachable = !(error instanceof ApiError) || error.unreachable;
        if (unreachable) {
          onNetworkFailure?.(error);
        }

        if (isRetryableError(error) && (isDeviceOffline() || !canSend())) {
          // Pause without burning retry attempts while the device has no internet.
          mirror.enqueueOutbox(serverId, {
            clientId: item.clientId,
            kind: item.kind,
            roomId: item.roomId,
            targetId: item.targetId,
            payload: item.payloadJson,
            createdAt: item.createdAt,
            nextRetryAt: null,
          });
          onChanged?.(serverId);
          return;
        }

        const nextAttempts = item.attempts + 1;
        const message = error instanceof Error ? error.message : "Request failed";
        if (isRetryableError(error) && nextAttempts < maxAttempts) {
          const delayMs = Math.min(baseBackoffMs * 2 ** (nextAttempts - 1), maxBackoffMs);
          const nextRetryAt = new Date(now() + delayMs).toISOString();
          mirror.markOutboxRetry(serverId, item.clientId, {
            error: message,
            nextRetryAt,
            failed: false,
          });
          onChanged?.(serverId);
          scheduleRetry(serverId, delayMs);
          // Preserve strict FIFO ordering by pausing behind a failing head-of-line item.
          return;
        }

        mirror.markOutboxRetry(serverId, item.clientId, {
          error: message,
          nextRetryAt: null,
          failed: true,
        });
        onChanged?.(serverId);
      }
    }
  }

  function drain(serverId: string, opts?: { resetBackoff?: boolean }): Promise<void> {
    if (stopped || !canSend() || isDeviceOffline()) return Promise.resolve();
    if (opts?.resetBackoff) {
      clearRetryTimer(serverId);
      for (const item of mirror.listOutbox(serverId, ["pending"])) {
        if (item.nextRetryAt !== null) {
          mirror.enqueueOutbox(serverId, {
            clientId: item.clientId,
            kind: item.kind,
            roomId: item.roomId,
            targetId: item.targetId,
            payload: item.payloadJson,
            createdAt: item.createdAt,
            nextRetryAt: null,
          });
        }
      }
      onChanged?.(serverId);
    }
    const existing = draining.get(serverId);
    if (existing) return existing;
    const task = runDrain(serverId).finally(() => {
      draining.delete(serverId);
    });
    draining.set(serverId, task);
    return task;
  }

  function retryItem(serverId: string, clientId: string): void {
    const existing = mirror.listOutbox(serverId).find((item) => item.clientId === clientId);
    if (!existing) return;
    mirror.enqueueOutbox(serverId, {
      clientId: existing.clientId,
      kind: existing.kind,
      roomId: existing.roomId,
      targetId: existing.targetId,
      payload: existing.payloadJson,
      createdAt: existing.createdAt,
      nextRetryAt: null,
    });
    onChanged?.(serverId);
    if (!stopped && canSend()) {
      drain(serverId).catch(() => undefined);
    }
  }

  function discardItem(serverId: string, clientId: string): void {
    const existing = mirror.listOutbox(serverId).find((item) => item.clientId === clientId);
    if (existing?.kind === "send_message" && existing.roomId !== null) {
      mirror.discardOptimisticSend(serverId, existing.roomId, clientId);
      onChanged?.(serverId);
      return;
    }
    mirror.removeOutbox(serverId, clientId);
    onChanged?.(serverId);
  }

  function stop(serverId?: string): void {
    if (serverId !== undefined) {
      clearRetryTimer(serverId);
      resetDone.delete(serverId);
      return;
    }
    stopped = true;
    for (const timer of retryTimers.values()) {
      timers.clearTimeout(timer);
    }
    retryTimers.clear();
  }

  return {
    enqueueSendMessage,
    enqueueSeen,
    enqueueOpsReport,
    updateOpsReport,
    setOutboxItemPaused,
    enqueueMutation,
    listPendingMutations,
    countPendingMutations,
    removeMutation,
    retryFailedMutations,
    drain,
    retryItem,
    discardItem,
    stop,
  };
}

export type OutboxProcessor = ReturnType<typeof createOutboxProcessor>;
