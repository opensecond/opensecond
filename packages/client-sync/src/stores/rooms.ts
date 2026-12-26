import type { GroupMemberView, RoomRow } from "@opensecond/api-types";
import {
  asString,
  normalizeAgentMode,
  parseJsonSafe,
  serializeRoom,
  serializeRoomMember,
  type MirrorRoomMemberRecord,
  type MirrorRoomRecord,
} from "../mappers";
import { assertServerId, safeMirrorJson } from "../serverId";
import type { SqliteAsyncTransaction, SqlParam, SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";

export interface RoomPaginationBounds {
  oldestLoadedMsgId?: number | null;
  newestLoadedMsgId?: number | null;
  hasEarlier?: boolean;
}

const UPSERT_ROOM_SQL = `INSERT INTO rooms (
  server_id, id, space_id, parent_id, task_id, name, kind, visibility,
  archived, starred, unread_count, needs_count,
  last_message_id, last_message_preview, last_message_at, last_mine,
  lead_agent_id, group_brief, group_brief_version, group_brief_updated_by,
  notification_mode, data_json, updated_at, deleted_at
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
ON CONFLICT(server_id, id) DO UPDATE SET
  space_id = excluded.space_id,
  parent_id = excluded.parent_id,
  task_id = excluded.task_id,
  name = excluded.name,
  kind = excluded.kind,
  visibility = excluded.visibility,
  archived = excluded.archived,
  starred = excluded.starred,
  unread_count = excluded.unread_count,
  needs_count = excluded.needs_count,
  last_message_id = COALESCE(excluded.last_message_id, rooms.last_message_id),
  last_message_preview = COALESCE(excluded.last_message_preview, rooms.last_message_preview),
  last_message_at = COALESCE(excluded.last_message_at, rooms.last_message_at),
  last_mine = excluded.last_mine,
  lead_agent_id = excluded.lead_agent_id,
  group_brief = excluded.group_brief,
  group_brief_version = CASE
    WHEN excluded.group_brief_version >= rooms.group_brief_version THEN excluded.group_brief_version
    ELSE rooms.group_brief_version
  END,
  group_brief_updated_by = excluded.group_brief_updated_by,
  notification_mode = COALESCE(excluded.notification_mode, rooms.notification_mode),
  data_json = excluded.data_json,
  updated_at = excluded.updated_at,
  deleted_at = NULL`;

const UPSERT_ROOM_MEMBER_SQL = `INSERT INTO room_members (
  server_id, room_id, agent_id, mode, is_lead, is_guest,
  share_past_messages, history_cutoff_message_id, joined_at,
  availability_status, data_json, updated_at
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT(server_id, room_id, agent_id) DO UPDATE SET
  mode = excluded.mode,
  is_lead = excluded.is_lead,
  is_guest = excluded.is_guest,
  share_past_messages = excluded.share_past_messages,
  history_cutoff_message_id = excluded.history_cutoff_message_id,
  joined_at = excluded.joined_at,
  availability_status = excluded.availability_status,
  data_json = excluded.data_json,
  updated_at = excluded.updated_at`;

export function rowToRoom(row: SqlRow): MirrorRoomRecord {
  const id = Number(row.id);
  const unreadCount = Number(row.unread_count ?? 0);
  const parsed = parseJsonSafe<RoomRow>(row.data_json as string, {
    id,
    name: String(row.name),
    active: Number(row.archived ?? 0) === 0,
    busy: false,
    needs: Number(row.needs_count ?? 0),
    project: null,
    unread: unreadCount,
  });
  const data: RoomRow = parsed.unread === unreadCount ? parsed : { ...parsed, unread: unreadCount };
  return {
    serverId: String(row.server_id),
    id,
    spaceId: Number(row.space_id ?? 1),
    parentId: row.parent_id == null ? null : Number(row.parent_id),
    taskId: row.task_id == null ? null : Number(row.task_id),
    name: String(row.name),
    kind: asString(row.kind, "ongoing"),
    visibility: asString(row.visibility, "private"),
    archived: Number(row.archived ?? 0) === 1,
    starred: Number(row.starred ?? 0) === 1,
    unreadCount,
    needsCount: Number(row.needs_count ?? 0),
    lastMessageId: row.last_message_id == null ? null : Number(row.last_message_id),
    lastMessagePreview: (row.last_message_preview as string | null) ?? null,
    lastMessageAt: (row.last_message_at as string | null) ?? null,
    lastMine: Number(row.last_mine ?? 0) === 1,
    leadAgentId: (row.lead_agent_id as string | null) ?? null,
    groupBrief: (row.group_brief as string | null) ?? null,
    groupBriefVersion: Number(row.group_brief_version ?? 0),
    groupBriefUpdatedBy: (row.group_brief_updated_by as string | null) ?? null,
    notificationMode: (row.notification_mode as string | null) ?? null,
    oldestLoadedMsgId: row.oldest_loaded_msg_id == null ? null : Number(row.oldest_loaded_msg_id),
    newestLoadedMsgId: row.newest_loaded_msg_id == null ? null : Number(row.newest_loaded_msg_id),
    hasEarlier: Number(row.has_earlier ?? 1) === 1,
    data,
    updatedAt: asString(row.updated_at),
    deletedAt: (row.deleted_at as string | null) ?? null,
  };
}

export function rowToRoomMember(row: SqlRow): MirrorRoomMemberRecord {
  const mode = normalizeAgentMode(row.mode as string | null);
  const data = parseJsonSafe<GroupMemberView>(row.data_json as string, {
    agentId: String(row.agent_id),
    availabilityStatus: "active",
    homeSpaceId: 1,
    homeSpaceName: "Personal",
    isGuest: Number(row.is_guest ?? 0) === 1,
    isLead: Number(row.is_lead ?? 0) === 1,
    joinedAt: asString(row.joined_at),
    mode,
    name: String(row.agent_id),
    principalKind: "internal_specialist",
    scopeRole: Number(row.is_guest ?? 0) === 1 ? "channel_guest" : "member",
    sharePastMessages: Number(row.share_past_messages ?? 1) === 1,
  });
  return {
    serverId: String(row.server_id),
    roomId: Number(row.room_id),
    agentId: String(row.agent_id),
    mode,
    isLead: Number(row.is_lead ?? 0) === 1,
    isGuest: Number(row.is_guest ?? 0) === 1,
    sharePastMessages: Number(row.share_past_messages ?? 1) === 1,
    historyCutoffMessageId: row.history_cutoff_message_id == null ? null : Number(row.history_cutoff_message_id),
    joinedAt: asString(row.joined_at),
    availabilityStatus: asString(row.availability_status, "available"),
    data,
    updatedAt: asString(row.updated_at),
  };
}

function buildPaginationUpdate(
  sid: string,
  roomId: number,
  bounds: RoomPaginationBounds,
  ts: string,
): { sql: string; params: SqlParam[] } | null {
  const sets: string[] = [];
  const params: SqlParam[] = [];
  if (bounds.oldestLoadedMsgId !== undefined) {
    sets.push("oldest_loaded_msg_id = ?");
    params.push(bounds.oldestLoadedMsgId);
  }
  if (bounds.newestLoadedMsgId !== undefined) {
    sets.push("newest_loaded_msg_id = ?");
    params.push(bounds.newestLoadedMsgId);
  }
  if (bounds.hasEarlier !== undefined) {
    sets.push("has_earlier = ?");
    params.push(bounds.hasEarlier ? 1 : 0);
  }
  if (sets.length === 0) return null;
  sets.push("updated_at = ?");
  params.push(ts, sid, roomId);
  return { sql: `UPDATE rooms SET ${sets.join(", ")} WHERE server_id = ? AND id = ?`, params };
}

function roomParams(sid: string, room: RoomRow, ts: string): SqlParam[] {
  const serialized = serializeRoom(room, ts);
  return [
    sid,
    serialized.id,
    serialized.space_id,
    serialized.parent_id,
    serialized.task_id,
    serialized.name,
    serialized.kind,
    serialized.visibility,
    serialized.archived,
    serialized.starred,
    serialized.unread_count,
    serialized.needs_count,
    serialized.last_message_id,
    serialized.last_message_preview,
    serialized.last_message_at,
    serialized.last_mine,
    serialized.lead_agent_id,
    serialized.group_brief,
    serialized.group_brief_version,
    serialized.group_brief_updated_by,
    serialized.notification_mode,
    serialized.data_json,
    serialized.updated_at,
  ];
}

function roomMemberParams(sid: string, roomId: number, member: GroupMemberView, ts: string): SqlParam[] {
  const serialized = serializeRoomMember(roomId, member, ts);
  return [
    sid,
    serialized.room_id,
    serialized.agent_id,
    serialized.mode,
    serialized.is_lead,
    serialized.is_guest,
    serialized.share_past_messages,
    serialized.history_cutoff_message_id,
    serialized.joined_at,
    serialized.availability_status,
    serialized.data_json,
    serialized.updated_at,
  ];
}

export function createRoomsStore(ctx: MirrorStoreContext) {
  function listRooms(serverId: string): MirrorRoomRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync(
        "SELECT * FROM rooms WHERE server_id = ? AND deleted_at IS NULL ORDER BY archived ASC, COALESCE(last_message_at, '') DESC, id ASC",
        [sid],
      )
      .map(rowToRoom);
  }

  function getRoom(serverId: string, roomId: number): MirrorRoomRecord | null {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync("SELECT * FROM rooms WHERE server_id = ? AND id = ? AND deleted_at IS NULL", [sid, roomId]);
    return row ? rowToRoom(row) : null;
  }

  function upsertRooms(serverId: string, rooms: readonly RoomRow[]): void {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    ctx.adapter.withTransactionSync(() => {
      for (const room of rooms) {
        ctx.adapter.runSync(UPSERT_ROOM_SQL, roomParams(sid, room, ts));
      }
    });
  }

  async function upsertRoomsAsync(tx: SqliteAsyncTransaction, serverId: string, rooms: readonly RoomRow[]): Promise<void> {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    for (const room of rooms) {
      await tx.runAsync(UPSERT_ROOM_SQL, roomParams(sid, room, ts));
    }
  }

  function updateRoomPagination(serverId: string, roomId: number, bounds: RoomPaginationBounds): void {
    const sid = assertServerId(serverId);
    const stmt = buildPaginationUpdate(sid, roomId, bounds, ctx.now());
    if (!stmt) return;
    ctx.adapter.runSync(stmt.sql, stmt.params);
  }

  async function updateRoomPaginationAsync(
    tx: SqliteAsyncTransaction,
    serverId: string,
    roomId: number,
    bounds: RoomPaginationBounds,
  ): Promise<void> {
    const sid = assertServerId(serverId);
    const stmt = buildPaginationUpdate(sid, roomId, bounds, ctx.now());
    if (!stmt) return;
    await tx.runAsync(stmt.sql, stmt.params);
  }

  function updateRoomUnread(serverId: string, roomId: number, unreadCount: number): void {
    const sid = assertServerId(serverId);
    const nextUnread = Math.max(0, unreadCount);
    const ts = ctx.now();
    const existing = ctx.adapter.getFirstSync<{ data_json: string }>("SELECT data_json FROM rooms WHERE server_id = ? AND id = ?", [
      sid,
      roomId,
    ]);
    if (existing) {
      const parsed = parseJsonSafe<RoomRow | null>(existing.data_json, null);
      if (parsed && typeof parsed === "object") {
        const nextJson = safeMirrorJson({ ...parsed, unread: nextUnread });
        ctx.adapter.runSync("UPDATE rooms SET unread_count = ?, data_json = ?, updated_at = ? WHERE server_id = ? AND id = ?", [
          nextUnread,
          nextJson,
          ts,
          sid,
          roomId,
        ]);
        return;
      }
    }
    ctx.adapter.runSync("UPDATE rooms SET unread_count = ?, updated_at = ? WHERE server_id = ? AND id = ?", [nextUnread, ts, sid, roomId]);
  }

  function deleteRoom(serverId: string, roomId: number): void {
    const sid = assertServerId(serverId);
    ctx.runBatch(() =>
      ctx.adapter.withTransactionSync(() => {
        ctx.adapter.runSync("DELETE FROM messages WHERE server_id = ? AND room_id = ?", [sid, roomId]);
        ctx.adapter.runSync("DELETE FROM room_members WHERE server_id = ? AND room_id = ?", [sid, roomId]);
        ctx.adapter.runSync("DELETE FROM entities_cache WHERE server_id = ? AND room_id = ?", [sid, roomId]);
        ctx.adapter.runSync("DELETE FROM rooms WHERE server_id = ? AND id = ?", [sid, roomId]);
        ctx.notifyMessagesChanged(sid);
      }),
    );
  }

  function listRoomMembers(serverId: string, roomId: number): MirrorRoomMemberRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM room_members WHERE server_id = ? AND room_id = ? ORDER BY is_lead DESC, joined_at ASC, agent_id ASC", [
        sid,
        roomId,
      ])
      .map(rowToRoomMember);
  }

  function listAllRoomMembers(serverId: string): Record<number, MirrorRoomMemberRecord[]> {
    const sid = assertServerId(serverId);
    const out: Record<number, MirrorRoomMemberRecord[]> = {};
    const rows = ctx.adapter.getAllSync(
      "SELECT * FROM room_members WHERE server_id = ? ORDER BY room_id ASC, is_lead DESC, joined_at ASC, agent_id ASC",
      [sid],
    );
    for (const row of rows) {
      const record = rowToRoomMember(row);
      const bucket = out[record.roomId] ?? [];
      bucket.push(record);
      out[record.roomId] = bucket;
    }
    return out;
  }

  function listMembershipsForAgent(serverId: string, agentId: string): MirrorRoomMemberRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM room_members WHERE server_id = ? AND agent_id = ? ORDER BY room_id ASC", [sid, agentId])
      .map(rowToRoomMember);
  }

  function upsertRoomMember(serverId: string, roomId: number, member: GroupMemberView): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync(UPSERT_ROOM_MEMBER_SQL, roomMemberParams(sid, roomId, member, ctx.now()));
  }

  async function upsertRoomMemberAsync(
    tx: SqliteAsyncTransaction,
    serverId: string,
    roomId: number,
    member: GroupMemberView,
  ): Promise<void> {
    const sid = assertServerId(serverId);
    await tx.runAsync(UPSERT_ROOM_MEMBER_SQL, roomMemberParams(sid, roomId, member, ctx.now()));
  }

  function replaceRoomMembers(serverId: string, roomId: number, members: readonly GroupMemberView[]): void {
    const sid = assertServerId(serverId);
    ctx.adapter.withTransactionSync(() => {
      ctx.adapter.runSync("DELETE FROM room_members WHERE server_id = ? AND room_id = ?", [sid, roomId]);
      for (const member of members) {
        upsertRoomMember(sid, roomId, member);
      }
    });
  }

  function deleteRoomMember(serverId: string, roomId: number, agentId: string): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync("DELETE FROM room_members WHERE server_id = ? AND room_id = ? AND agent_id = ?", [sid, roomId, agentId]);
  }

  return {
    listRooms,
    getRoom,
    upsertRooms,
    upsertRoomsAsync,
    updateRoomPagination,
    updateRoomPaginationAsync,
    updateRoomUnread,
    deleteRoom,
    listRoomMembers,
    listAllRoomMembers,
    listMembershipsForAgent,
    upsertRoomMember,
    upsertRoomMemberAsync,
    replaceRoomMembers,
    deleteRoomMember,
  };
}
