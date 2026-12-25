import { assertServerId } from "../serverId";
import type { SqlParam } from "../sqlite";
import type { MirrorStoreContext } from "./context";

export interface MirrorMessageSearchHit {
  roomId: number;
  messageId: number;
  text: string;
  mine: boolean;
  createdAt: string;
}

interface RawSearchRow {
  room_id: number;
  id: number;
  body_text: string;
  sender_kind: string;
  created_at: string;
  [key: string]: unknown;
}

const WORD_TOKEN_RE = /[\p{L}\p{N}]+/gu;
const NON_WORD_OR_SPACE_RE = /[^\p{L}\p{N}\s]/u;

/** Extracts Unicode word/number tokens for FTS5 prefix matching. */
export function extractSearchTokens(query: string): string[] {
  return query.match(WORD_TOKEN_RE) ?? [];
}

/** Builds a safe FTS5 prefix-match query string from pre-extracted word tokens. */
export function buildFts5Query(tokens: readonly string[]): string {
  return tokens.map((token) => `"${token.replaceAll('"', '""')}"*`).join(" ");
}

/** Returns true when a trimmed query includes punctuation that requires an exact `LIKE` filter. */
export function hasSearchPunctuation(trimmedQuery: string): boolean {
  return NON_WORD_OR_SPACE_RE.test(trimmedQuery);
}

function escapeLikePattern(trimmedLower: string): string {
  const escaped = trimmedLower.replaceAll("\\", "\\\\").replaceAll("%", "\\%").replaceAll("_", "\\_");
  return `%${escaped}%`;
}

function collectNewestHitPerRoom(rows: readonly RawSearchRow[]): Map<number, MirrorMessageSearchHit> {
  const hits = new Map<number, MirrorMessageSearchHit>();
  for (const row of rows) {
    const roomId = Number(row.room_id);
    if (hits.has(roomId)) continue;
    hits.set(roomId, {
      roomId,
      messageId: Number(row.id),
      text: String(row.body_text ?? ""),
      mine: row.sender_kind === "owner",
      createdAt: String(row.created_at ?? ""),
    });
  }
  return hits;
}

export function createSearchStore(ctx: MirrorStoreContext) {
  function searchWithLike(sid: string, trimmedLower: string, roomIds?: readonly number[]): Map<number, MirrorMessageSearchHit> {
    const params: SqlParam[] = [sid, escapeLikePattern(trimmedLower)];
    let roomClause = "";
    if (roomIds !== undefined) {
      roomClause = ` AND room_id IN (${roomIds.map(() => "?").join(", ")})`;
      params.push(...roomIds);
    }
    const rows = ctx.adapter.getAllSync<RawSearchRow>(
      `SELECT room_id, id, body_text, sender_kind, created_at FROM messages
       WHERE server_id = ? AND deleted_at IS NULL AND body_text != ''
         AND LOWER(body_text) LIKE ? ESCAPE '\\'${roomClause}
       ORDER BY id DESC LIMIT 200`,
      params,
    );
    return collectNewestHitPerRoom(rows);
  }

  function searchMessages(serverId: string, query: string, roomIds?: readonly number[]): Map<number, MirrorMessageSearchHit> {
    const sid = assertServerId(serverId);
    const trimmed = query.trim().toLowerCase();
    if (trimmed === "") return new Map();
    if (roomIds !== undefined && roomIds.length === 0) return new Map();

    if (ctx.fts5Enabled) {
      const tokens = extractSearchTokens(trimmed);
      if (tokens.length > 0) {
        const matchQuery = buildFts5Query(tokens);
        const params: SqlParam[] = [matchQuery, sid];
        let extraWhere = "";
        if (hasSearchPunctuation(trimmed)) {
          extraWhere += " AND LOWER(m.body_text) LIKE ? ESCAPE '\\'";
          params.push(escapeLikePattern(trimmed));
        }
        if (roomIds !== undefined) {
          extraWhere += ` AND m.room_id IN (${roomIds.map(() => "?").join(", ")})`;
          params.push(...roomIds);
        }
        try {
          const rows = ctx.adapter.getAllSync<RawSearchRow>(
            `SELECT m.room_id, m.id, m.body_text, m.sender_kind, m.created_at
             FROM messages_fts
             JOIN messages m ON m.rowid = messages_fts.rowid
             WHERE messages_fts MATCH ?
               AND m.server_id = ?
               AND m.deleted_at IS NULL
               AND m.body_text != ''${extraWhere}
             ORDER BY m.id DESC LIMIT 200`,
            params,
          );
          return collectNewestHitPerRoom(rows);
        } catch {
          // Gracefully fall back to LIKE scan if an FTS5 driver rejects the query expression.
        }
      }
    }

    return searchWithLike(sid, trimmed, roomIds);
  }

  return {
    searchMessages,
  };
}
