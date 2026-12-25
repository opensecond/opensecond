import { asString, type MirrorChatMsg, type MirrorOutboxRecord, type OutboxStatus } from "../mappers";
import { assertServerId, safeMirrorJson } from "../serverId";
import type { SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";

export function rowToOutbox(row: SqlRow): MirrorOutboxRecord {
  return {
    serverId: String(row.server_id),
    clientId: String(row.client_id),
    kind: String(row.kind),
    roomId: row.room_id == null ? null : Number(row.room_id),
    targetId: (row.target_id as string | null) ?? null,
    payloadJson: asString(row.payload_json, "{}"),
    status: row.status as OutboxStatus,
    attempts: Number(row.attempts ?? 0),
    nextRetryAt: (row.next_retry_at as string | null) ?? null,
    lastError: (row.last_error as string | null) ?? null,
    createdAt: asString(row.created_at),
    updatedAt: asString(row.updated_at),
  };
}

export interface OutboxStoreDeps {
  insertOptimisticMessage: (
    serverId: string,
    roomId: number,
    clientId: string,
    msg: Omit<MirrorChatMsg, "id" | "clientId">,
  ) => MirrorChatMsg;
  deleteDraft: (serverId: string, roomId: number) => void;
}

export function createOutboxStore(ctx: MirrorStoreContext, deps: OutboxStoreDeps) {
  function enqueueOutbox(
    serverId: string,
    item: {
      clientId: string;
      kind: string;
      roomId?: number | null;
      targetId?: string | null;
      payload: unknown;
      status?: OutboxStatus;
      nextRetryAt?: string | null;
      createdAt?: string;
    },
  ): MirrorOutboxRecord {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    const createdAt = item.createdAt ?? ts;
    const status: OutboxStatus = item.status ?? "pending";
    const payloadJson = typeof item.payload === "string" ? item.payload : safeMirrorJson(item.payload);
    ctx.adapter.runSync(
      `INSERT INTO outbox (server_id, client_id, kind, room_id, target_id, payload_json, status, attempts, next_retry_at, last_error, created_at, updated_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, 0, ?, NULL, ?, ?)
       ON CONFLICT(server_id, client_id) DO UPDATE SET
         kind = excluded.kind,
         room_id = excluded.room_id,
         target_id = excluded.target_id,
         payload_json = excluded.payload_json,
         status = 'pending',
         attempts = 0,
         next_retry_at = excluded.next_retry_at,
         last_error = NULL,
         updated_at = excluded.updated_at`,
      [
        sid,
        item.clientId,
        item.kind,
        item.roomId ?? null,
        item.targetId ?? null,
        payloadJson,
        status,
        item.nextRetryAt ?? null,
        createdAt,
        ts,
      ],
    );
    return rowToOutbox(ctx.adapter.getFirstSync("SELECT * FROM outbox WHERE server_id = ? AND client_id = ?", [sid, item.clientId])!);
  }

  function enqueueSendMessageAtomic(
    serverId: string,
    input: {
      roomId: number;
      clientId: string;
      optimisticMsg: Omit<MirrorChatMsg, "id" | "clientId">;
      payload: unknown;
      nowIso?: string;
    },
  ): { optimisticMessage: MirrorChatMsg; outboxItem: MirrorOutboxRecord } {
    const sid = assertServerId(serverId);
    const ts = input.nowIso ?? ctx.now();
    return ctx.runBatch(() =>
      ctx.adapter.withTransactionSync(() => {
        const optimisticMessage = deps.insertOptimisticMessage(sid, input.roomId, input.clientId, input.optimisticMsg);
        const outboxItem = enqueueOutbox(sid, {
          clientId: input.clientId,
          kind: "send_message",
          roomId: input.roomId,
          payload: input.payload,
          createdAt: ts,
        });
        deps.deleteDraft(sid, input.roomId);
        ctx.notifyMessagesChanged(sid);
        return { optimisticMessage, outboxItem };
      }),
    );
  }

  function listOutbox(serverId: string, statuses?: readonly OutboxStatus[]): MirrorOutboxRecord[] {
    const sid = assertServerId(serverId);
    if (statuses && statuses.length > 0) {
      const placeholders = statuses.map(() => "?").join(", ");
      return ctx.adapter
        .getAllSync(`SELECT * FROM outbox WHERE server_id = ? AND status IN (${placeholders}) ORDER BY created_at ASC, rowid ASC`, [
          sid,
          ...statuses,
        ])
        .map(rowToOutbox);
    }
    return ctx.adapter.getAllSync("SELECT * FROM outbox WHERE server_id = ? ORDER BY created_at ASC, rowid ASC", [sid]).map(rowToOutbox);
  }

  function getNextReadyOutbox(serverId: string, nowIso: string = ctx.now()): MirrorOutboxRecord | null {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync(
      `SELECT * FROM outbox
       WHERE server_id = ? AND status = 'pending' AND (next_retry_at IS NULL OR next_retry_at <= ?)
       ORDER BY created_at ASC, rowid ASC LIMIT 1`,
      [sid, nowIso],
    );
    return row ? rowToOutbox(row) : null;
  }

  function resetSendingOutbox(serverId: string): number {
    const sid = assertServerId(serverId);
    return ctx.adapter.runSync("UPDATE outbox SET status = 'pending', updated_at = ? WHERE server_id = ? AND status = 'sending'", [
      ctx.now(),
      sid,
    ]).changes;
  }

  function markOutboxSending(serverId: string, clientId: string, nowIso: string = ctx.now()): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync("UPDATE outbox SET status = 'sending', updated_at = ? WHERE server_id = ? AND client_id = ?", [
      nowIso,
      sid,
      clientId,
    ]);
  }

  function markOutboxRetry(
    serverId: string,
    clientId: string,
    update: { error: string; nextRetryAt: string | null; failed: boolean },
  ): MirrorOutboxRecord | null {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    ctx.adapter.runSync(
      `UPDATE outbox
       SET status = ?, attempts = attempts + 1, next_retry_at = ?, last_error = ?, updated_at = ?
       WHERE server_id = ? AND client_id = ?`,
      [update.failed ? "failed" : "pending", update.nextRetryAt, update.error, ts, sid, clientId],
    );
    const row = ctx.adapter.getFirstSync("SELECT * FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
    return row ? rowToOutbox(row) : null;
  }

  function markOutboxReview(serverId: string, clientId: string, update: { error: string; payload: unknown }): MirrorOutboxRecord | null {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    const payloadJson = typeof update.payload === "string" ? update.payload : safeMirrorJson(update.payload);
    ctx.adapter.runSync(
      `UPDATE outbox
       SET status = 'review', payload_json = ?, next_retry_at = NULL, last_error = ?, updated_at = ?
       WHERE server_id = ? AND client_id = ?`,
      [payloadJson, update.error, ts, sid, clientId],
    );
    const row = ctx.adapter.getFirstSync("SELECT * FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
    return row ? rowToOutbox(row) : null;
  }

  function updateOutboxPayload(
    serverId: string,
    clientId: string,
    update: { payload: unknown; status?: OutboxStatus; nextRetryAt?: string | null },
  ): MirrorOutboxRecord | null {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    const payloadJson = typeof update.payload === "string" ? update.payload : safeMirrorJson(update.payload);
    const nextStatus: OutboxStatus = update.status ?? "pending";
    ctx.adapter.runSync(
      `UPDATE outbox
       SET payload_json = ?, status = ?, attempts = 0, next_retry_at = ?, last_error = NULL, updated_at = ?
       WHERE server_id = ? AND client_id = ?`,
      [payloadJson, nextStatus, update.nextRetryAt ?? null, ts, sid, clientId],
    );
    const row = ctx.adapter.getFirstSync("SELECT * FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
    return row ? rowToOutbox(row) : null;
  }

  function removeOutbox(serverId: string, clientId: string): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync("DELETE FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
  }

  return {
    enqueueOutbox,
    enqueueSendMessageAtomic,
    listOutbox,
    getNextReadyOutbox,
    resetSendingOutbox,
    markOutboxSending,
    markOutboxRetry,
    markOutboxReview,
    updateOutboxPayload,
    removeOutbox,
  };
}
