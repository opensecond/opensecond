import { deserializeMessage, previewOfText, serializeMessage, type MirrorChatMsg } from "../mappers";
import { assertServerId } from "../serverId";
import type { SqliteAsyncTransaction, SqlParam } from "../sqlite";
import type { MirrorStoreContext } from "./context";

export interface UpsertMessagesOptions {
  hasEarlier?: boolean;
  replaceAllForRoom?: boolean;
  chunkSize?: number;
}

const UPSERT_MESSAGE_SQL = `INSERT INTO messages (
  server_id, room_id, id, client_id, sender_kind, sender_id, agent_id,
  author_name, body_text, blocks_json, reply_to_id, is_guest_authored,
  created_at, updated_at, deleted_at
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
ON CONFLICT(server_id, room_id, id) DO UPDATE SET
  client_id = COALESCE(excluded.client_id, messages.client_id),
  sender_kind = excluded.sender_kind,
  sender_id = excluded.sender_id,
  agent_id = excluded.agent_id,
  author_name = excluded.author_name,
  body_text = excluded.body_text,
  blocks_json = excluded.blocks_json,
  reply_to_id = excluded.reply_to_id,
  is_guest_authored = excluded.is_guest_authored,
  created_at = excluded.created_at,
  updated_at = excluded.updated_at,
  deleted_at = NULL`;

function buildRoomBoundsUpdate(
  sid: string,
  roomId: number,
  bounds: { min_id: number | null; max_id: number | null } | null,
  latest: { id: number; body_text: string; created_at: string; sender_kind: string } | null,
  ts: string,
  hasEarlier?: boolean,
): { sql: string; params: SqlParam[] } | null {
  if (!latest && !bounds) return null;
  const minId = bounds?.min_id == null ? null : Number(bounds.min_id);
  const maxId = bounds?.max_id == null ? null : Number(bounds.max_id);
  const preview = latest ? previewOfText(String(latest.body_text ?? "")) : null;
  const lastMine = latest && latest.sender_kind === "owner" ? 1 : 0;
  const sqlParts = ["oldest_loaded_msg_id = ?", "newest_loaded_msg_id = ?", "updated_at = ?"];
  const params: SqlParam[] = [minId, maxId, ts];
  if (hasEarlier !== undefined) {
    sqlParts.push("has_earlier = ?");
    params.push(hasEarlier ? 1 : 0);
  }
  if (latest && Number(latest.id) > 0) {
    sqlParts.push("last_message_id = CASE WHEN COALESCE(last_message_id, 0) <= ? THEN ? ELSE last_message_id END");
    params.push(Number(latest.id), Number(latest.id));
    sqlParts.push("last_message_preview = COALESCE(?, last_message_preview)");
    params.push(preview);
    sqlParts.push("last_message_at = COALESCE(?, last_message_at)");
    params.push(String(latest.created_at ?? ""));
    sqlParts.push("last_mine = ?");
    params.push(lastMine);
  }
  params.push(sid, roomId);
  return { sql: `UPDATE rooms SET ${sqlParts.join(", ")} WHERE server_id = ? AND id = ?`, params };
}

function upsertMessageParams(sid: string, serialized: ReturnType<typeof serializeMessage>): SqlParam[] {
  return [
    sid,
    serialized.room_id,
    serialized.id,
    serialized.client_id,
    serialized.sender_kind,
    serialized.sender_id,
    serialized.agent_id,
    serialized.author_name,
    serialized.body_text,
    serialized.blocks_json,
    serialized.reply_to_id,
    serialized.is_guest_authored,
    serialized.created_at,
    serialized.updated_at,
  ];
}

export function createMessagesStore(ctx: MirrorStoreContext) {
  function listMessages(serverId: string, roomId: number, limit = 50, beforeId?: number): MirrorChatMsg[] {
    const sid = assertServerId(serverId);
    const rows =
      beforeId !== undefined
        ? ctx.adapter.getAllSync(
            "SELECT * FROM messages WHERE server_id = ? AND room_id = ? AND id > 0 AND id < ? AND deleted_at IS NULL ORDER BY id DESC LIMIT ?",
            [sid, roomId, beforeId, limit],
          )
        : ctx.adapter.getAllSync(
            `SELECT * FROM messages
             WHERE server_id = ? AND room_id = ? AND deleted_at IS NULL
             ORDER BY CASE WHEN id < 0 THEN 1 ELSE 0 END DESC,
                      CASE WHEN id < 0 THEN -id ELSE id END DESC
             LIMIT ?`,
            [sid, roomId, limit],
          );
    return rows.reverse().map(deserializeMessage);
  }

  function listOptimisticMessages(serverId: string): (MirrorChatMsg & { roomId: number })[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync(
        `SELECT * FROM messages
         WHERE server_id = ? AND id < 0 AND deleted_at IS NULL
         ORDER BY room_id ASC, id DESC`,
        [sid],
      )
      .map((row) => ({ ...deserializeMessage(row), roomId: Number(row.room_id) }));
  }

  function getMessageByClientId(serverId: string, clientId: string): (MirrorChatMsg & { roomId: number }) | null {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync("SELECT * FROM messages WHERE server_id = ? AND client_id = ? AND deleted_at IS NULL", [
      sid,
      clientId,
    ]);
    if (!row) return null;
    return { ...deserializeMessage(row), roomId: Number(row.room_id) };
  }

  function refreshRoomMessageBounds(sid: string, roomId: number, hasEarlier?: boolean): void {
    const bounds = ctx.adapter.getFirstSync<{ min_id: number | null; max_id: number | null }>(
      "SELECT MIN(id) AS min_id, MAX(id) AS max_id FROM messages WHERE server_id = ? AND room_id = ? AND id > 0 AND deleted_at IS NULL",
      [sid, roomId],
    );
    const latest = ctx.adapter.getFirstSync<{ id: number; body_text: string; created_at: string; sender_kind: string }>(
      `SELECT id, body_text, created_at, sender_kind FROM messages
       WHERE server_id = ? AND room_id = ? AND deleted_at IS NULL
       ORDER BY id DESC LIMIT 1`,
      [sid, roomId],
    );
    const stmt = buildRoomBoundsUpdate(sid, roomId, bounds, latest, ctx.now(), hasEarlier);
    if (stmt) ctx.adapter.runSync(stmt.sql, stmt.params);
  }

  async function refreshRoomMessageBoundsAsync(
    tx: SqliteAsyncTransaction,
    sid: string,
    roomId: number,
    hasEarlier?: boolean,
  ): Promise<void> {
    const bounds = await tx.getFirstAsync<{ min_id: number | null; max_id: number | null }>(
      "SELECT MIN(id) AS min_id, MAX(id) AS max_id FROM messages WHERE server_id = ? AND room_id = ? AND id > 0 AND deleted_at IS NULL",
      [sid, roomId],
    );
    const latest = await tx.getFirstAsync<{ id: number; body_text: string; created_at: string; sender_kind: string }>(
      `SELECT id, body_text, created_at, sender_kind FROM messages
       WHERE server_id = ? AND room_id = ? AND deleted_at IS NULL
       ORDER BY id DESC LIMIT 1`,
      [sid, roomId],
    );
    const stmt = buildRoomBoundsUpdate(sid, roomId, bounds, latest, ctx.now(), hasEarlier);
    if (stmt) await tx.runAsync(stmt.sql, stmt.params);
  }

  function writeMessageRowSync(sid: string, roomId: number, msg: MirrorChatMsg, ts: string): void {
    const serialized = serializeMessage(roomId, msg, ts);
    if (serialized.client_id) {
      // Swap out any temporary/optimistic row sharing this (server_id, client_id) atomically.
      ctx.adapter.runSync("DELETE FROM messages WHERE server_id = ? AND client_id = ? AND (room_id != ? OR id != ?)", [
        sid,
        serialized.client_id,
        roomId,
        serialized.id,
      ]);
      if (serialized.id > 0) {
        ctx.adapter.runSync("DELETE FROM outbox WHERE server_id = ? AND client_id = ?", [sid, serialized.client_id]);
      }
    } else if (serialized.id > 0 && serialized.sender_kind === "owner") {
      // Pre-delta servers omit client_id in echoes; match at most one pending optimistic row by body text,
      // and only when this server message id is genuinely new so stale polls never drop in-flight sends.
      const alreadyExists =
        ctx.adapter.getFirstSync("SELECT 1 AS ok FROM messages WHERE server_id = ? AND room_id = ? AND id = ? AND deleted_at IS NULL", [
          sid,
          roomId,
          serialized.id,
        ]) !== null;
      if (!alreadyExists) {
        ctx.adapter.runSync(
          `DELETE FROM messages
           WHERE server_id = ? AND room_id = ? AND id = (
             SELECT id FROM messages
             WHERE server_id = ? AND room_id = ? AND id < 0 AND sender_kind = 'owner' AND body_text = ?
             ORDER BY id DESC LIMIT 1
           )`,
          [sid, roomId, sid, roomId, serialized.body_text],
        );
      }
    }
    ctx.adapter.runSync(UPSERT_MESSAGE_SQL, upsertMessageParams(sid, serialized));
  }

  async function writeMessageRowAsync(
    tx: SqliteAsyncTransaction,
    sid: string,
    roomId: number,
    msg: MirrorChatMsg,
    ts: string,
  ): Promise<void> {
    const serialized = serializeMessage(roomId, msg, ts);
    if (serialized.client_id) {
      await tx.runAsync("DELETE FROM messages WHERE server_id = ? AND client_id = ? AND (room_id != ? OR id != ?)", [
        sid,
        serialized.client_id,
        roomId,
        serialized.id,
      ]);
      if (serialized.id > 0) {
        await tx.runAsync("DELETE FROM outbox WHERE server_id = ? AND client_id = ?", [sid, serialized.client_id]);
      }
    } else if (serialized.id > 0 && serialized.sender_kind === "owner") {
      const alreadyExists =
        (await tx.getFirstAsync("SELECT 1 AS ok FROM messages WHERE server_id = ? AND room_id = ? AND id = ? AND deleted_at IS NULL", [
          sid,
          roomId,
          serialized.id,
        ])) !== null;
      if (!alreadyExists) {
        await tx.runAsync(
          `DELETE FROM messages
           WHERE server_id = ? AND room_id = ? AND id = (
             SELECT id FROM messages
             WHERE server_id = ? AND room_id = ? AND id < 0 AND sender_kind = 'owner' AND body_text = ?
             ORDER BY id DESC LIMIT 1
           )`,
          [sid, roomId, sid, roomId, serialized.body_text],
        );
      }
    }
    await tx.runAsync(UPSERT_MESSAGE_SQL, upsertMessageParams(sid, serialized));
  }

  function upsertMessages(serverId: string, roomId: number, messages: readonly MirrorChatMsg[], opts?: UpsertMessagesOptions): void {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    ctx.runBatch(() =>
      ctx.adapter.withTransactionSync(() => {
        if (opts?.replaceAllForRoom) {
          ctx.adapter.runSync("DELETE FROM messages WHERE server_id = ? AND room_id = ? AND id > 0", [sid, roomId]);
        }
        for (const msg of messages) {
          writeMessageRowSync(sid, roomId, msg, ts);
        }
        if (messages.length > 0 || opts?.hasEarlier !== undefined) {
          refreshRoomMessageBounds(sid, roomId, opts?.hasEarlier);
        }
        if (messages.length > 0 || opts?.replaceAllForRoom) {
          ctx.notifyMessagesChanged(sid);
        }
      }),
    );
  }

  /**
   * Writes messages in micro-batched chunks via `withTransactionAsync` (when supported by the driver)
   * and yields to the event loop between chunks so background catch-ups do not drop scroll frames.
   */
  async function upsertMessagesAsync(
    serverId: string,
    roomId: number,
    messages: readonly MirrorChatMsg[],
    opts?: UpsertMessagesOptions & { skipNotify?: boolean },
  ): Promise<void> {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    const chunkSize = Math.max(1, opts?.chunkSize ?? ctx.defaultChunkSize);
    const totalChunks = Math.max(1, Math.ceil(messages.length / chunkSize));

    for (let chunkIdx = 0; chunkIdx < totalChunks; chunkIdx += 1) {
      if (chunkIdx > 0) {
        await ctx.yieldTurn();
      }
      const start = chunkIdx * chunkSize;
      const slice = messages.slice(start, start + chunkSize);
      const isFirst = chunkIdx === 0;
      const isLast = chunkIdx === totalChunks - 1;

      if (ctx.adapter.withTransactionAsync) {
        await ctx.adapter.withTransactionAsync(async (tx) => {
          if (isFirst && opts?.replaceAllForRoom) {
            await tx.runAsync("DELETE FROM messages WHERE server_id = ? AND room_id = ? AND id > 0", [sid, roomId]);
          }
          for (const msg of slice) {
            await writeMessageRowAsync(tx, sid, roomId, msg, ts);
          }
          if (isLast && (messages.length > 0 || opts?.hasEarlier !== undefined)) {
            await refreshRoomMessageBoundsAsync(tx, sid, roomId, opts?.hasEarlier);
          }
        });
      } else {
        ctx.adapter.withTransactionSync(() => {
          if (isFirst && opts?.replaceAllForRoom) {
            ctx.adapter.runSync("DELETE FROM messages WHERE server_id = ? AND room_id = ? AND id > 0", [sid, roomId]);
          }
          for (const msg of slice) {
            writeMessageRowSync(sid, roomId, msg, ts);
          }
          if (isLast && (messages.length > 0 || opts?.hasEarlier !== undefined)) {
            refreshRoomMessageBounds(sid, roomId, opts?.hasEarlier);
          }
        });
      }
    }

    if (!opts?.skipNotify && (messages.length > 0 || opts?.replaceAllForRoom)) {
      ctx.notifyMessagesChanged(sid);
    }
  }

  function nextOptimisticMessageId(sid: string, roomId: number): number {
    const row = ctx.adapter.getFirstSync<{ min_id: number | null }>(
      "SELECT MIN(id) AS min_id FROM messages WHERE server_id = ? AND room_id = ? AND id < 0",
      [sid, roomId],
    );
    const currentMin = row?.min_id == null ? 0 : Number(row.min_id);
    return currentMin < 0 ? currentMin - 1 : -1;
  }

  function insertOptimisticMessage(
    serverId: string,
    roomId: number,
    clientId: string,
    msg: Omit<MirrorChatMsg, "id" | "clientId">,
  ): MirrorChatMsg {
    const sid = assertServerId(serverId);
    let inserted!: MirrorChatMsg;
    ctx.runBatch(() =>
      ctx.adapter.withTransactionSync(() => {
        const existing = getMessageByClientId(sid, clientId);
        if (existing) {
          inserted = existing;
          return;
        }
        const tempId = nextOptimisticMessageId(sid, roomId);
        inserted = { ...msg, id: tempId, clientId };
        upsertMessages(sid, roomId, [inserted]);
      }),
    );
    return inserted;
  }

  function reconcileOptimisticMessage(serverId: string, roomId: number, clientId: string, serverMsg: MirrorChatMsg): void {
    const sid = assertServerId(serverId);
    ctx.runBatch(() =>
      ctx.adapter.withTransactionSync(() => {
        ctx.adapter.runSync("DELETE FROM messages WHERE server_id = ? AND client_id = ? AND id != ?", [sid, clientId, serverMsg.id]);
        upsertMessages(sid, roomId, [{ ...serverMsg, clientId }]);
        ctx.adapter.runSync("DELETE FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
        ctx.notifyMessagesChanged(sid);
      }),
    );
  }

  function discardOptimisticSend(serverId: string, roomId: number, clientId: string): void {
    const sid = assertServerId(serverId);
    ctx.runBatch(() =>
      ctx.adapter.withTransactionSync(() => {
        ctx.adapter.runSync("DELETE FROM messages WHERE server_id = ? AND room_id = ? AND client_id = ? AND id < 0", [
          sid,
          roomId,
          clientId,
        ]);
        ctx.adapter.runSync("DELETE FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
        refreshRoomMessageBounds(sid, roomId);
        ctx.notifyMessagesChanged(sid);
      }),
    );
  }

  function deleteMessage(serverId: string, roomId: number, messageId: number): void {
    const sid = assertServerId(serverId);
    ctx.runBatch(() =>
      ctx.adapter.withTransactionSync(() => {
        ctx.adapter.runSync("DELETE FROM messages WHERE server_id = ? AND room_id = ? AND id = ?", [sid, roomId, messageId]);
        refreshRoomMessageBounds(sid, roomId);
        ctx.notifyMessagesChanged(sid);
      }),
    );
  }

  return {
    listMessages,
    listOptimisticMessages,
    getMessageByClientId,
    refreshRoomMessageBounds,
    refreshRoomMessageBoundsAsync,
    upsertMessages,
    upsertMessagesAsync,
    insertOptimisticMessage,
    reconcileOptimisticMessage,
    discardOptimisticSend,
    deleteMessage,
  };
}
