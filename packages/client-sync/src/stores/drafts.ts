import type { ChatFile, ChatQuote } from "@opensecond/api-types";
import { asString, normalizeChatFile, parseJsonSafe, type MirrorDraftRecord } from "../mappers";
import { assertServerId, safeMirrorJson } from "../serverId";
import type { SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";

export function rowToDraft(row: SqlRow): MirrorDraftRecord {
  const rawAttachments = parseJsonSafe<ChatFile[]>(row.attachments_json as string, []);
  return {
    serverId: String(row.server_id),
    roomId: Number(row.room_id),
    text: asString(row.text),
    quotes: parseJsonSafe<ChatQuote[]>(row.quotes_json as string, []),
    attachments: Array.isArray(rawAttachments) ? rawAttachments.map(normalizeChatFile) : [],
    updatedAt: asString(row.updated_at),
  };
}

export function createDraftsStore(ctx: MirrorStoreContext) {
  function getDraft(serverId: string, roomId: number): MirrorDraftRecord | null {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync("SELECT * FROM drafts WHERE server_id = ? AND room_id = ?", [sid, roomId]);
    return row ? rowToDraft(row) : null;
  }

  function listDrafts(serverId: string): MirrorDraftRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter.getAllSync("SELECT * FROM drafts WHERE server_id = ? ORDER BY updated_at DESC", [sid]).map(rowToDraft);
  }

  function deleteDraft(serverId: string, roomId: number): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync("DELETE FROM drafts WHERE server_id = ? AND room_id = ?", [sid, roomId]);
  }

  function upsertDraft(
    serverId: string,
    roomId: number,
    draft: { text: string; quotes: readonly ChatQuote[]; attachments: readonly ChatFile[]; updatedAt?: string },
  ): void {
    const sid = assertServerId(serverId);
    if (draft.text === "" && draft.quotes.length === 0 && draft.attachments.length === 0) {
      deleteDraft(sid, roomId);
      return;
    }
    const ts = draft.updatedAt ?? ctx.now();
    const attachments = draft.attachments.map(normalizeChatFile);
    ctx.adapter.runSync(
      `INSERT INTO drafts (server_id, room_id, text, quotes_json, attachments_json, updated_at)
       VALUES (?, ?, ?, ?, ?, ?)
       ON CONFLICT(server_id, room_id) DO UPDATE SET
         text = excluded.text,
         quotes_json = excluded.quotes_json,
         attachments_json = excluded.attachments_json,
         updated_at = excluded.updated_at`,
      [sid, roomId, draft.text, safeMirrorJson(draft.quotes), safeMirrorJson(attachments), ts],
    );
  }

  return {
    getDraft,
    listDrafts,
    upsertDraft,
    deleteDraft,
  };
}
