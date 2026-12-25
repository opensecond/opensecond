import type {
  Agent,
  AgentInfoResponse,
  AgentRow,
  Approval,
  ChatFile,
  ChatQuote,
  GroupMemberView,
  RoomRow,
  SpaceView,
  ThreadSummary,
} from "@/api";
import {
  deserializeMessage,
  ENTITY_KINDS,
  isAgentInfoResponse,
  normalizeAgentMode,
  normalizePrincipalKind,
  parseJsonSafe,
  previewOfText,
  serializeAgent,
  serializeMessage,
  serializeRoom,
  serializeRoomMember,
  serializeSpace,
  serializeThread,
  type HydratedMirrorState,
  type MirrorAgentRecord,
  type MirrorChatMsg,
  type MirrorDraftRecord,
  type MirrorEntityCacheRecord,
  type MirrorMediaRecord,
  type MirrorOutboxRecord,
  type MirrorRoomMemberRecord,
  type MirrorRoomRecord,
  type MirrorSpaceRecord,
  type MirrorSyncMeta,
  type MirrorThreadRecord,
  type OutboxStatus,
} from "./mappers";
import { initializeMirrorSchema, MIRROR_SCHEMA_VERSION, MIRROR_TABLES, SERVER_SYNCED_TABLES, type MigrationResult } from "./schema";
import { assertServerId, safeMirrorJson, serverIdHash } from "./serverId";
import type { SqliteAdapter, SqlParam, SqlRow } from "./sqlite";

export interface SyncEnvelopeTombstone {
  entityKind: "space" | "room" | "agent" | "room_member" | "message" | "thread" | "approval" | "entity_cache";
  entityId: string;
  roomId?: number | null;
  seq?: number;
}

export interface SyncEnvelopeRoomMemberInput {
  roomId: number;
  member: GroupMemberView;
}

export interface SyncEnvelopeEntityInput {
  kind: string;
  entityKey: string;
  roomId?: number | null;
  payload: unknown;
  etag?: string | null;
  syncSeq?: number;
  expiresAt?: string | null;
}

export interface SyncEnvelopeInput {
  seq: number;
  reset?: boolean;
  hasMore?: boolean;
  serverTime?: string;
  serverSchemaEpoch?: string | null;
  spaces?: readonly SpaceView[];
  rooms?: readonly RoomRow[];
  agents?: readonly (Agent | AgentRow | AgentInfoResponse)[];
  roomMembers?: readonly SyncEnvelopeRoomMemberInput[];
  messagesByRoom?: Readonly<Record<string, readonly MirrorChatMsg[]>>;
  threads?: readonly ThreadSummary[];
  approvals?: readonly Approval[];
  entities?: readonly SyncEnvelopeEntityInput[];
  tombstones?: readonly SyncEnvelopeTombstone[];
}

export interface MirrorMessageSearchHit {
  roomId: number;
  messageId: number;
  text: string;
  mine: boolean;
  createdAt: string;
}

export interface MirrorDbOptions {
  targetVersion?: number;
  now?: () => string;
  onRemoveMediaDir?: (serverHash: string) => Promise<void> | void;
}

function rowToSyncMeta(row: SqlRow): MirrorSyncMeta {
  return {
    serverId: String(row.server_id),
    lastSeq: Number(row.last_seq ?? 0),
    bootstrapAt: (row.bootstrap_at as string | null) ?? null,
    schemaVersion: Number(row.schema_version ?? MIRROR_SCHEMA_VERSION),
    serverSchemaEpoch: (row.server_schema_epoch as string | null) ?? null,
    etag: (row.etag as string | null) ?? null,
    updatedAt: String(row.updated_at ?? ""),
  };
}

function rowToSpace(row: SqlRow): MirrorSpaceRecord {
  const data = parseJsonSafe<SpaceView>(row.data_json as string, {
    id: Number(row.id),
    name: String(row.name),
    kind: String(row.kind),
    personal: Number(row.is_personal ?? 0) === 1,
    createdAt: String(row.updated_at ?? ""),
  });
  return {
    serverId: String(row.server_id),
    id: Number(row.id),
    name: String(row.name),
    kind: String(row.kind),
    icon: (row.icon as string | null) ?? null,
    isPersonal: Number(row.is_personal ?? 0) === 1,
    sortOrder: Number(row.sort_order ?? 0),
    archived: Number(row.archived ?? 0) === 1,
    data,
    updatedAt: String(row.updated_at ?? ""),
    deletedAt: (row.deleted_at as string | null) ?? null,
  };
}

function rowToRoom(row: SqlRow): MirrorRoomRecord {
  const id = Number(row.id);
  const data = parseJsonSafe<RoomRow>(row.data_json as string, {
    id,
    name: String(row.name),
    active: Number(row.archived ?? 0) === 0,
    busy: false,
    needs: Number(row.needs_count ?? 0),
    project: null,
    unread: Number(row.unread_count ?? 0),
  });
  return {
    serverId: String(row.server_id),
    id,
    spaceId: Number(row.space_id ?? 1),
    parentId: row.parent_id == null ? null : Number(row.parent_id),
    taskId: row.task_id == null ? null : Number(row.task_id),
    name: String(row.name),
    kind: String(row.kind ?? "ongoing"),
    visibility: String(row.visibility ?? "private"),
    archived: Number(row.archived ?? 0) === 1,
    starred: Number(row.starred ?? 0) === 1,
    unreadCount: Number(row.unread_count ?? 0),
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
    updatedAt: String(row.updated_at ?? ""),
    deletedAt: (row.deleted_at as string | null) ?? null,
  };
}

function rowToAgent(row: SqlRow): MirrorAgentRecord {
  const id = String(row.id);
  const data = parseJsonSafe<Agent | AgentRow | AgentInfoResponse>(row.data_json as string, {
    id,
    name: String(row.name),
    enabled: Number(row.active ?? 1) === 1,
    homeSpace: Number(row.home_space_id ?? 1),
    principal: "owner",
  });
  return {
    serverId: String(row.server_id),
    id,
    name: String(row.name),
    role: (row.role as string | null) ?? null,
    personaSummary: (row.persona_summary as string | null) ?? null,
    instructions: (row.instructions as string | null) ?? null,
    avatar: (row.avatar as string | null) ?? null,
    homeSpaceId: Number(row.home_space_id ?? 1),
    principalKind: normalizePrincipalKind(row.principal_kind as string | null),
    active: Number(row.active ?? 1) === 1,
    availabilityStatus: String(row.availability_status ?? "available"),
    dmRoomId: row.dm_room_id == null ? null : Number(row.dm_room_id),
    brainModel: (row.brain_model as string | null) ?? null,
    brainProvider: (row.brain_provider as string | null) ?? null,
    brain: parseJsonSafe(row.brain_json as string | null, null),
    spaces: parseJsonSafe<number[]>(row.spaces_json as string | null, []),
    notificationMode: (row.notification_mode as string | null) ?? null,
    monthlyLimitCents: row.monthly_limit_cents == null ? null : Number(row.monthly_limit_cents),
    budgetSpentCents: Number(row.budget_spent_cents ?? 0),
    data,
    etag: (row.etag as string | null) ?? null,
    updatedAt: String(row.updated_at ?? ""),
    deletedAt: (row.deleted_at as string | null) ?? null,
  };
}

function rowToRoomMember(row: SqlRow): MirrorRoomMemberRecord {
  const mode = normalizeAgentMode(row.mode as string | null);
  const data = parseJsonSafe<GroupMemberView>(row.data_json as string, {
    agentId: String(row.agent_id),
    availabilityStatus: "active",
    homeSpaceId: 1,
    homeSpaceName: "Personal",
    isGuest: Number(row.is_guest ?? 0) === 1,
    isLead: Number(row.is_lead ?? 0) === 1,
    joinedAt: String(row.joined_at ?? ""),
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
    joinedAt: String(row.joined_at ?? ""),
    availabilityStatus: String(row.availability_status ?? "available"),
    data,
    updatedAt: String(row.updated_at ?? ""),
  };
}

function rowToThread(row: SqlRow): MirrorThreadRecord {
  const id = Number(row.id);
  const summary = parseJsonSafe<ThreadSummary>(
    row.summary_json as string,
    {
      id,
      handle: `thread-${id}`,
      title: String(row.title),
      status: String(row.status),
      activity: "idle",
      channelId: row.parent_room_id == null ? id : Number(row.parent_room_id),
      spaceId: row.space_id == null ? 1 : Number(row.space_id),
      createdAt: String(row.updated_at ?? ""),
    } as ThreadSummary,
  );
  return {
    serverId: String(row.server_id),
    id,
    roomId: row.room_id == null ? null : Number(row.room_id),
    spaceId: row.space_id == null ? null : Number(row.space_id),
    parentRoomId: row.parent_room_id == null ? null : Number(row.parent_room_id),
    taskId: row.task_id == null ? null : Number(row.task_id),
    title: String(row.title),
    status: String(row.status),
    phase: (row.phase as string | null) ?? null,
    urgencyTier: (row.urgency_tier as string | null) ?? null,
    assigneeAgentId: (row.assignee_agent_id as string | null) ?? null,
    needsYou: Number(row.needs_you ?? 0) === 1,
    summary,
    detailJson: (row.detail_json as string | null) ?? null,
    etag: (row.etag as string | null) ?? null,
    detailFetchedAt: (row.detail_fetched_at as string | null) ?? null,
    updatedAt: String(row.updated_at ?? ""),
    deletedAt: (row.deleted_at as string | null) ?? null,
  };
}

function rowToEntity<T>(row: SqlRow): MirrorEntityCacheRecord<T> {
  return {
    serverId: String(row.server_id),
    kind: String(row.kind),
    entityKey: String(row.entity_key),
    roomId: row.room_id == null ? null : Number(row.room_id),
    payload: parseJsonSafe<T>(row.payload_json as string, null as T),
    etag: (row.etag as string | null) ?? null,
    syncSeq: Number(row.sync_seq ?? 0),
    updatedAt: String(row.updated_at ?? ""),
    expiresAt: (row.expires_at as string | null) ?? null,
  };
}

function rowToDraft(row: SqlRow): MirrorDraftRecord {
  return {
    serverId: String(row.server_id),
    roomId: Number(row.room_id),
    text: String(row.text ?? ""),
    quotes: parseJsonSafe<ChatQuote[]>(row.quotes_json as string, []),
    attachments: parseJsonSafe<ChatFile[]>(row.attachments_json as string, []),
    updatedAt: String(row.updated_at ?? ""),
  };
}

function rowToOutbox(row: SqlRow): MirrorOutboxRecord {
  return {
    serverId: String(row.server_id),
    clientId: String(row.client_id),
    kind: String(row.kind),
    roomId: row.room_id == null ? null : Number(row.room_id),
    targetId: (row.target_id as string | null) ?? null,
    payloadJson: String(row.payload_json ?? "{}"),
    status: row.status as OutboxStatus,
    attempts: Number(row.attempts ?? 0),
    nextRetryAt: (row.next_retry_at as string | null) ?? null,
    lastError: (row.last_error as string | null) ?? null,
    createdAt: String(row.created_at ?? ""),
    updatedAt: String(row.updated_at ?? ""),
  };
}

function rowToMedia(row: SqlRow): MirrorMediaRecord {
  return {
    serverId: String(row.server_id),
    mediaKey: String(row.media_key),
    localPath: String(row.local_path),
    mimeType: String(row.mime_type),
    width: row.width == null ? null : Number(row.width),
    height: row.height == null ? null : Number(row.height),
    byteSize: Number(row.byte_size ?? 0),
    etag: (row.etag as string | null) ?? null,
    lastAccessedAt: String(row.last_accessed_at ?? ""),
    createdAt: String(row.created_at ?? ""),
  };
}

/**
 * Normalized 11-table local-first SQLite mirror strictly partitioned by `server_id`.
 * Every public method enforces `assertServerId(serverId)` so cross-server queries are disallowed.
 */
export function createMirrorDb(adapter: SqliteAdapter, options: MirrorDbOptions = {}) {
  const targetVersion = options.targetVersion ?? MIRROR_SCHEMA_VERSION;
  const now = options.now ?? (() => new Date().toISOString());
  const migration: MigrationResult = initializeMirrorSchema(adapter, { targetVersion, now });
  const messageListeners = new Set<(serverId: string) => void>();
  let notifyDepth = 0;
  const pendingNotifyServers = new Set<string>();

  function notifyMessagesChanged(sid: string): void {
    pendingNotifyServers.add(sid);
    if (notifyDepth > 0) return;
    const servers = [...pendingNotifyServers];
    pendingNotifyServers.clear();
    for (const changedSid of servers) {
      for (const listener of messageListeners) {
        listener(changedSid);
      }
    }
  }

  function runBatch<T>(fn: () => T): T {
    notifyDepth += 1;
    let succeeded = false;
    try {
      const result = fn();
      succeeded = true;
      return result;
    } finally {
      notifyDepth -= 1;
      if (notifyDepth === 0) {
        if (succeeded && pendingNotifyServers.size > 0) {
          const servers = [...pendingNotifyServers];
          pendingNotifyServers.clear();
          for (const changedSid of servers) {
            for (const listener of messageListeners) {
              listener(changedSid);
            }
          }
        } else if (!succeeded) {
          pendingNotifyServers.clear();
        }
      }
    }
  }

  function subscribeMessages(listener: (serverId: string) => void): () => void {
    messageListeners.add(listener);
    return () => {
      messageListeners.delete(listener);
    };
  }

  function getSyncMeta(serverId: string): MirrorSyncMeta | null {
    const sid = assertServerId(serverId);
    const row = adapter.getFirstSync("SELECT * FROM sync_meta WHERE server_id = ?", [sid]);
    return row ? rowToSyncMeta(row) : null;
  }

  function upsertSyncMeta(
    serverId: string,
    patch: Partial<{
      lastSeq: number;
      bootstrapAt: string | null;
      schemaVersion: number;
      serverSchemaEpoch: string | null;
      etag: string | null;
      updatedAt: string;
    }>,
  ): MirrorSyncMeta {
    const sid = assertServerId(serverId);
    const current = getSyncMeta(sid);
    const next: MirrorSyncMeta = {
      serverId: sid,
      lastSeq: patch.lastSeq ?? current?.lastSeq ?? 0,
      bootstrapAt: patch.bootstrapAt !== undefined ? patch.bootstrapAt : (current?.bootstrapAt ?? null),
      schemaVersion: patch.schemaVersion ?? current?.schemaVersion ?? targetVersion,
      serverSchemaEpoch: patch.serverSchemaEpoch !== undefined ? patch.serverSchemaEpoch : (current?.serverSchemaEpoch ?? null),
      etag: patch.etag !== undefined ? patch.etag : (current?.etag ?? null),
      updatedAt: patch.updatedAt ?? now(),
    };
    adapter.runSync(
      `INSERT INTO sync_meta (server_id, last_seq, bootstrap_at, schema_version, server_schema_epoch, etag, updated_at)
       VALUES (?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT(server_id) DO UPDATE SET
         last_seq = excluded.last_seq,
         bootstrap_at = excluded.bootstrap_at,
         schema_version = excluded.schema_version,
         server_schema_epoch = excluded.server_schema_epoch,
         etag = excluded.etag,
         updated_at = excluded.updated_at`,
      [next.serverId, next.lastSeq, next.bootstrapAt, next.schemaVersion, next.serverSchemaEpoch, next.etag, next.updatedAt],
    );
    return next;
  }

  function listSpaces(serverId: string): MirrorSpaceRecord[] {
    const sid = assertServerId(serverId);
    return adapter
      .getAllSync("SELECT * FROM spaces WHERE server_id = ? AND deleted_at IS NULL ORDER BY sort_order ASC, id ASC", [sid])
      .map(rowToSpace);
  }

  function upsertSpaces(serverId: string, spaces: readonly SpaceView[]): void {
    const sid = assertServerId(serverId);
    const ts = now();
    adapter.withTransactionSync(() => {
      spaces.forEach((space, index) => {
        const row = serializeSpace(space, index, ts);
        adapter.runSync(
          `INSERT INTO spaces (server_id, id, name, kind, icon, is_personal, sort_order, archived, data_json, updated_at, deleted_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
           ON CONFLICT(server_id, id) DO UPDATE SET
             name = excluded.name,
             kind = excluded.kind,
             icon = excluded.icon,
             is_personal = excluded.is_personal,
             sort_order = excluded.sort_order,
             archived = excluded.archived,
             data_json = excluded.data_json,
             updated_at = excluded.updated_at,
             deleted_at = NULL`,
          [sid, row.id, row.name, row.kind, row.icon, row.is_personal, row.sort_order, row.archived, row.data_json, row.updated_at],
        );
      });
    });
  }

  function deleteSpace(serverId: string, id: number): void {
    const sid = assertServerId(serverId);
    adapter.runSync("DELETE FROM spaces WHERE server_id = ? AND id = ?", [sid, id]);
  }

  function listRooms(serverId: string): MirrorRoomRecord[] {
    const sid = assertServerId(serverId);
    return adapter
      .getAllSync(
        "SELECT * FROM rooms WHERE server_id = ? AND deleted_at IS NULL ORDER BY archived ASC, COALESCE(last_message_at, '') DESC, id ASC",
        [sid],
      )
      .map(rowToRoom);
  }

  function getRoom(serverId: string, roomId: number): MirrorRoomRecord | null {
    const sid = assertServerId(serverId);
    const row = adapter.getFirstSync("SELECT * FROM rooms WHERE server_id = ? AND id = ? AND deleted_at IS NULL", [sid, roomId]);
    return row ? rowToRoom(row) : null;
  }

  function upsertRooms(serverId: string, rooms: readonly RoomRow[]): void {
    const sid = assertServerId(serverId);
    const ts = now();
    adapter.withTransactionSync(() => {
      for (const room of rooms) {
        const serialized = serializeRoom(room, ts);
        adapter.runSync(
          `INSERT INTO rooms (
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
             deleted_at = NULL`,
          [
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
          ],
        );
      }
    });
  }

  function updateRoomPagination(
    serverId: string,
    roomId: number,
    bounds: { oldestLoadedMsgId?: number | null; newestLoadedMsgId?: number | null; hasEarlier?: boolean },
  ): void {
    const sid = assertServerId(serverId);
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
    if (sets.length === 0) return;
    sets.push("updated_at = ?");
    params.push(now(), sid, roomId);
    adapter.runSync(`UPDATE rooms SET ${sets.join(", ")} WHERE server_id = ? AND id = ?`, params);
  }

  function updateRoomUnread(serverId: string, roomId: number, unreadCount: number): void {
    const sid = assertServerId(serverId);
    adapter.runSync("UPDATE rooms SET unread_count = ?, updated_at = ? WHERE server_id = ? AND id = ?", [
      Math.max(0, unreadCount),
      now(),
      sid,
      roomId,
    ]);
  }

  function deleteRoom(serverId: string, roomId: number): void {
    const sid = assertServerId(serverId);
    runBatch(() =>
      adapter.withTransactionSync(() => {
        adapter.runSync("DELETE FROM messages WHERE server_id = ? AND room_id = ?", [sid, roomId]);
        adapter.runSync("DELETE FROM room_members WHERE server_id = ? AND room_id = ?", [sid, roomId]);
        adapter.runSync("DELETE FROM entities_cache WHERE server_id = ? AND room_id = ?", [sid, roomId]);
        adapter.runSync("DELETE FROM rooms WHERE server_id = ? AND id = ?", [sid, roomId]);
        notifyMessagesChanged(sid);
      }),
    );
  }

  function listAgents(serverId: string): MirrorAgentRecord[] {
    const sid = assertServerId(serverId);
    return adapter
      .getAllSync(
        "SELECT * FROM agents WHERE server_id = ? AND deleted_at IS NULL ORDER BY CASE WHEN id = 'main' THEN 0 ELSE 1 END, name ASC",
        [sid],
      )
      .map(rowToAgent);
  }

  function getAgent(serverId: string, agentId: string): MirrorAgentRecord | null {
    const sid = assertServerId(serverId);
    const row = adapter.getFirstSync("SELECT * FROM agents WHERE server_id = ? AND id = ? AND deleted_at IS NULL", [sid, agentId]);
    return row ? rowToAgent(row) : null;
  }

  function upsertAgents(serverId: string, agents: readonly (Agent | AgentRow | AgentInfoResponse)[], etag?: string | null): void {
    const sid = assertServerId(serverId);
    const ts = now();
    adapter.withTransactionSync(() => {
      for (const agent of agents) {
        const serialized = serializeAgent(agent, ts, etag);
        const isFullInfo = isAgentInfoResponse(agent);
        adapter.runSync(
          `INSERT INTO agents (
             server_id, id, name, role, persona_summary, instructions, avatar,
             home_space_id, principal_kind, active, availability_status, dm_room_id,
             brain_model, brain_provider, brain_json, spaces_json,
             notification_mode, monthly_limit_cents, budget_spent_cents,
             data_json, etag, updated_at, deleted_at
           )
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
           ON CONFLICT(server_id, id) DO UPDATE SET
             name = excluded.name,
             role = COALESCE(excluded.role, agents.role),
             persona_summary = COALESCE(excluded.persona_summary, agents.persona_summary),
             instructions = COALESCE(excluded.instructions, agents.instructions),
             avatar = COALESCE(excluded.avatar, agents.avatar),
             home_space_id = excluded.home_space_id,
             principal_kind = excluded.principal_kind,
             active = excluded.active,
             availability_status = excluded.availability_status,
             dm_room_id = COALESCE(excluded.dm_room_id, agents.dm_room_id),
             brain_model = COALESCE(excluded.brain_model, agents.brain_model),
             brain_provider = COALESCE(excluded.brain_provider, agents.brain_provider),
             brain_json = COALESCE(excluded.brain_json, agents.brain_json),
             spaces_json = CASE WHEN ? = 1 THEN excluded.spaces_json ELSE agents.spaces_json END,
             notification_mode = COALESCE(excluded.notification_mode, agents.notification_mode),
             monthly_limit_cents = COALESCE(excluded.monthly_limit_cents, agents.monthly_limit_cents),
             budget_spent_cents = excluded.budget_spent_cents,
             data_json = CASE WHEN ? = 1 THEN excluded.data_json ELSE agents.data_json END,
             etag = COALESCE(excluded.etag, agents.etag),
             updated_at = excluded.updated_at,
             deleted_at = NULL`,
          [
            sid,
            serialized.id,
            serialized.name,
            serialized.role,
            serialized.persona_summary,
            serialized.instructions,
            serialized.avatar,
            serialized.home_space_id,
            serialized.principal_kind,
            serialized.active,
            serialized.availability_status,
            serialized.dm_room_id,
            serialized.brain_model,
            serialized.brain_provider,
            serialized.brain_json,
            serialized.spaces_json,
            serialized.notification_mode,
            serialized.monthly_limit_cents,
            serialized.budget_spent_cents,
            serialized.data_json,
            serialized.etag,
            serialized.updated_at,
            isFullInfo ? 1 : 0,
            isFullInfo ? 1 : 0,
          ],
        );
      }
    });
  }

  function deleteAgent(serverId: string, agentId: string): void {
    const sid = assertServerId(serverId);
    adapter.withTransactionSync(() => {
      adapter.runSync("DELETE FROM room_members WHERE server_id = ? AND agent_id = ?", [sid, agentId]);
      adapter.runSync("DELETE FROM agents WHERE server_id = ? AND id = ?", [sid, agentId]);
    });
  }

  function listRoomMembers(serverId: string, roomId: number): MirrorRoomMemberRecord[] {
    const sid = assertServerId(serverId);
    return adapter
      .getAllSync("SELECT * FROM room_members WHERE server_id = ? AND room_id = ? ORDER BY is_lead DESC, joined_at ASC, agent_id ASC", [
        sid,
        roomId,
      ])
      .map(rowToRoomMember);
  }

  function listAllRoomMembers(serverId: string): Record<number, MirrorRoomMemberRecord[]> {
    const sid = assertServerId(serverId);
    const out: Record<number, MirrorRoomMemberRecord[]> = {};
    const rows = adapter.getAllSync(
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
    return adapter
      .getAllSync("SELECT * FROM room_members WHERE server_id = ? AND agent_id = ? ORDER BY room_id ASC", [sid, agentId])
      .map(rowToRoomMember);
  }

  function upsertRoomMember(serverId: string, roomId: number, member: GroupMemberView): void {
    const sid = assertServerId(serverId);
    const serialized = serializeRoomMember(roomId, member, now());
    adapter.runSync(
      `INSERT INTO room_members (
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
         updated_at = excluded.updated_at`,
      [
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
      ],
    );
  }

  function replaceRoomMembers(serverId: string, roomId: number, members: readonly GroupMemberView[]): void {
    const sid = assertServerId(serverId);
    adapter.withTransactionSync(() => {
      adapter.runSync("DELETE FROM room_members WHERE server_id = ? AND room_id = ?", [sid, roomId]);
      for (const member of members) {
        upsertRoomMember(sid, roomId, member);
      }
    });
  }

  function deleteRoomMember(serverId: string, roomId: number, agentId: string): void {
    const sid = assertServerId(serverId);
    adapter.runSync("DELETE FROM room_members WHERE server_id = ? AND room_id = ? AND agent_id = ?", [sid, roomId, agentId]);
  }

  function listMessages(serverId: string, roomId: number, limit = 50, beforeId?: number): MirrorChatMsg[] {
    const sid = assertServerId(serverId);
    const rows =
      beforeId !== undefined
        ? adapter.getAllSync(
            "SELECT * FROM messages WHERE server_id = ? AND room_id = ? AND id > 0 AND id < ? AND deleted_at IS NULL ORDER BY id DESC LIMIT ?",
            [sid, roomId, beforeId, limit],
          )
        : adapter.getAllSync(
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
    return adapter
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
    const row = adapter.getFirstSync("SELECT * FROM messages WHERE server_id = ? AND client_id = ? AND deleted_at IS NULL", [
      sid,
      clientId,
    ]);
    if (!row) return null;
    return { ...deserializeMessage(row), roomId: Number(row.room_id) };
  }

  function refreshRoomMessageBounds(sid: string, roomId: number, hasEarlier?: boolean): void {
    const bounds = adapter.getFirstSync<{ min_id: number | null; max_id: number | null }>(
      "SELECT MIN(id) AS min_id, MAX(id) AS max_id FROM messages WHERE server_id = ? AND room_id = ? AND id > 0 AND deleted_at IS NULL",
      [sid, roomId],
    );
    const latest = adapter.getFirstSync<{ id: number; body_text: string; created_at: string; sender_kind: string }>(
      `SELECT id, body_text, created_at, sender_kind FROM messages
       WHERE server_id = ? AND room_id = ? AND deleted_at IS NULL
       ORDER BY id DESC LIMIT 1`,
      [sid, roomId],
    );
    if (!latest && !bounds) return;
    const minId = bounds?.min_id == null ? null : Number(bounds.min_id);
    const maxId = bounds?.max_id == null ? null : Number(bounds.max_id);
    const preview = latest ? previewOfText(String(latest.body_text ?? "")) : null;
    const lastMine = latest && latest.sender_kind === "owner" ? 1 : 0;
    const sqlParts = ["oldest_loaded_msg_id = ?", "newest_loaded_msg_id = ?", "updated_at = ?"];
    const params: SqlParam[] = [minId, maxId, now()];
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
    adapter.runSync(`UPDATE rooms SET ${sqlParts.join(", ")} WHERE server_id = ? AND id = ?`, params);
  }

  function upsertMessages(
    serverId: string,
    roomId: number,
    messages: readonly MirrorChatMsg[],
    opts?: { hasEarlier?: boolean; replaceAllForRoom?: boolean },
  ): void {
    const sid = assertServerId(serverId);
    const ts = now();
    runBatch(() =>
      adapter.withTransactionSync(() => {
        if (opts?.replaceAllForRoom) {
          adapter.runSync("DELETE FROM messages WHERE server_id = ? AND room_id = ? AND id > 0", [sid, roomId]);
        }
        for (const msg of messages) {
          const serialized = serializeMessage(roomId, msg, ts);
          if (serialized.client_id) {
            // Swap out any temporary/optimistic row sharing this (server_id, client_id) atomically.
            adapter.runSync("DELETE FROM messages WHERE server_id = ? AND client_id = ? AND (room_id != ? OR id != ?)", [
              sid,
              serialized.client_id,
              roomId,
              serialized.id,
            ]);
            if (serialized.id > 0) {
              adapter.runSync("DELETE FROM outbox WHERE server_id = ? AND client_id = ?", [sid, serialized.client_id]);
            }
          } else if (serialized.id > 0 && serialized.sender_kind === "owner") {
            // Pre-delta servers omit client_id in echoes; match at most one pending optimistic row by body text,
            // and only when this server message id is genuinely new so stale polls never drop in-flight sends.
            const alreadyExists =
              adapter.getFirstSync("SELECT 1 AS ok FROM messages WHERE server_id = ? AND room_id = ? AND id = ? AND deleted_at IS NULL", [
                sid,
                roomId,
                serialized.id,
              ]) !== null;
            if (!alreadyExists) {
              adapter.runSync(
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
          adapter.runSync(
            `INSERT INTO messages (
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
               deleted_at = NULL`,
            [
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
            ],
          );
        }
        if (messages.length > 0 || opts?.hasEarlier !== undefined) {
          refreshRoomMessageBounds(sid, roomId, opts?.hasEarlier);
        }
        if (messages.length > 0 || opts?.replaceAllForRoom) {
          notifyMessagesChanged(sid);
        }
      }),
    );
  }

  function nextOptimisticMessageId(sid: string, roomId: number): number {
    const row = adapter.getFirstSync<{ min_id: number | null }>(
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
    runBatch(() =>
      adapter.withTransactionSync(() => {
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
    runBatch(() =>
      adapter.withTransactionSync(() => {
        adapter.runSync("DELETE FROM messages WHERE server_id = ? AND client_id = ? AND id != ?", [sid, clientId, serverMsg.id]);
        upsertMessages(sid, roomId, [{ ...serverMsg, clientId }]);
        adapter.runSync("DELETE FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
        notifyMessagesChanged(sid);
      }),
    );
  }

  function discardOptimisticSend(serverId: string, roomId: number, clientId: string): void {
    const sid = assertServerId(serverId);
    runBatch(() =>
      adapter.withTransactionSync(() => {
        adapter.runSync("DELETE FROM messages WHERE server_id = ? AND room_id = ? AND client_id = ? AND id < 0", [sid, roomId, clientId]);
        adapter.runSync("DELETE FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
        refreshRoomMessageBounds(sid, roomId);
        notifyMessagesChanged(sid);
      }),
    );
  }

  function deleteMessage(serverId: string, roomId: number, messageId: number): void {
    const sid = assertServerId(serverId);
    runBatch(() =>
      adapter.withTransactionSync(() => {
        adapter.runSync("DELETE FROM messages WHERE server_id = ? AND room_id = ? AND id = ?", [sid, roomId, messageId]);
        refreshRoomMessageBounds(sid, roomId);
        notifyMessagesChanged(sid);
      }),
    );
  }

  function searchMessages(serverId: string, query: string, roomIds?: readonly number[]): Map<number, MirrorMessageSearchHit> {
    const sid = assertServerId(serverId);
    const trimmed = query.trim().toLowerCase();
    const hits = new Map<number, MirrorMessageSearchHit>();
    if (trimmed === "") return hits;
    if (roomIds !== undefined && roomIds.length === 0) return hits;
    const escaped = trimmed.replaceAll("\\", "\\\\").replaceAll("%", "\\%").replaceAll("_", "\\_");
    const pattern = `%${escaped}%`;
    const params: SqlParam[] = [sid, pattern];
    let roomClause = "";
    if (roomIds !== undefined) {
      roomClause = ` AND room_id IN (${roomIds.map(() => "?").join(", ")})`;
      params.push(...roomIds);
    }
    const rows = adapter.getAllSync<{
      room_id: number;
      id: number;
      body_text: string;
      sender_kind: string;
      created_at: string;
    }>(
      `SELECT room_id, id, body_text, sender_kind, created_at FROM messages
       WHERE server_id = ? AND deleted_at IS NULL AND body_text != ''
         AND LOWER(body_text) LIKE ? ESCAPE '\\'${roomClause}
       ORDER BY id DESC LIMIT 200`,
      params,
    );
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

  function listThreads(serverId: string): MirrorThreadRecord[] {
    const sid = assertServerId(serverId);
    return adapter
      .getAllSync("SELECT * FROM threads WHERE server_id = ? AND deleted_at IS NULL ORDER BY needs_you DESC, updated_at DESC, id DESC", [
        sid,
      ])
      .map(rowToThread);
  }

  function getThread(serverId: string, id: number): MirrorThreadRecord | null {
    const sid = assertServerId(serverId);
    const row = adapter.getFirstSync("SELECT * FROM threads WHERE server_id = ? AND id = ? AND deleted_at IS NULL", [sid, id]);
    return row ? rowToThread(row) : null;
  }

  function upsertThreads(serverId: string, threads: readonly ThreadSummary[]): void {
    const sid = assertServerId(serverId);
    const ts = now();
    adapter.withTransactionSync(() => {
      for (const thread of threads) {
        const serialized = serializeThread(thread, ts);
        adapter.runSync(
          `INSERT INTO threads (
             server_id, id, room_id, space_id, parent_room_id, task_id,
             title, status, phase, urgency_tier, assignee_agent_id, needs_you,
             summary_json, updated_at, deleted_at
           )
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
           ON CONFLICT(server_id, id) DO UPDATE SET
             room_id = excluded.room_id,
             space_id = excluded.space_id,
             parent_room_id = excluded.parent_room_id,
             task_id = excluded.task_id,
             title = excluded.title,
             status = excluded.status,
             phase = excluded.phase,
             urgency_tier = excluded.urgency_tier,
             assignee_agent_id = excluded.assignee_agent_id,
             needs_you = excluded.needs_you,
             summary_json = excluded.summary_json,
             updated_at = excluded.updated_at,
             deleted_at = NULL`,
          [
            sid,
            serialized.id,
            serialized.room_id,
            serialized.space_id,
            serialized.parent_room_id,
            serialized.task_id,
            serialized.title,
            serialized.status,
            serialized.phase,
            serialized.urgency_tier,
            serialized.assignee_agent_id,
            serialized.needs_you,
            serialized.summary_json,
            serialized.updated_at,
          ],
        );
      }
    });
  }

  function saveThreadDetail(serverId: string, id: number, detail: unknown, etag?: string | null, fetchedAt?: string): void {
    const sid = assertServerId(serverId);
    const ts = fetchedAt ?? now();
    const detailJson = safeMirrorJson(detail);
    adapter.runSync(
      `UPDATE threads SET detail_json = ?, etag = ?, detail_fetched_at = ?, updated_at = ?
       WHERE server_id = ? AND id = ?`,
      [detailJson, etag ?? null, ts, ts, sid, id],
    );
  }

  function deleteThread(serverId: string, id: number): void {
    const sid = assertServerId(serverId);
    adapter.runSync("DELETE FROM threads WHERE server_id = ? AND id = ?", [sid, id]);
  }

  function getEntity<T = unknown>(serverId: string, kind: string, entityKey: string): MirrorEntityCacheRecord<T> | null {
    const sid = assertServerId(serverId);
    const row = adapter.getFirstSync("SELECT * FROM entities_cache WHERE server_id = ? AND kind = ? AND entity_key = ?", [
      sid,
      kind,
      entityKey,
    ]);
    return row ? rowToEntity<T>(row) : null;
  }

  function listEntitiesByKind<T = unknown>(serverId: string, kind?: string, roomId?: number): MirrorEntityCacheRecord<T>[] {
    const sid = assertServerId(serverId);
    if (kind !== undefined && roomId !== undefined) {
      return adapter
        .getAllSync("SELECT * FROM entities_cache WHERE server_id = ? AND kind = ? AND room_id = ? ORDER BY updated_at DESC", [
          sid,
          kind,
          roomId,
        ])
        .map((r) => rowToEntity<T>(r));
    }
    if (kind !== undefined) {
      return adapter
        .getAllSync("SELECT * FROM entities_cache WHERE server_id = ? AND kind = ? ORDER BY updated_at DESC", [sid, kind])
        .map((r) => rowToEntity<T>(r));
    }
    if (roomId !== undefined) {
      return adapter
        .getAllSync("SELECT * FROM entities_cache WHERE server_id = ? AND room_id = ? ORDER BY updated_at DESC", [sid, roomId])
        .map((r) => rowToEntity<T>(r));
    }
    return adapter
      .getAllSync("SELECT * FROM entities_cache WHERE server_id = ? ORDER BY updated_at DESC", [sid])
      .map((r) => rowToEntity<T>(r));
  }

  function upsertEntity(
    serverId: string,
    entry: {
      kind: string;
      entityKey: string;
      roomId?: number | null;
      payload: unknown;
      etag?: string | null;
      syncSeq?: number;
      expiresAt?: string | null;
    },
  ): void {
    const sid = assertServerId(serverId);
    const ts = now();
    adapter.runSync(
      `INSERT INTO entities_cache (server_id, kind, entity_key, room_id, payload_json, etag, sync_seq, updated_at, expires_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT(server_id, kind, entity_key) DO UPDATE SET
         room_id = excluded.room_id,
         payload_json = excluded.payload_json,
         etag = COALESCE(excluded.etag, entities_cache.etag),
         sync_seq = excluded.sync_seq,
         updated_at = excluded.updated_at,
         expires_at = excluded.expires_at`,
      [
        sid,
        entry.kind,
        entry.entityKey,
        entry.roomId ?? null,
        safeMirrorJson(entry.payload),
        entry.etag ?? null,
        entry.syncSeq ?? 0,
        ts,
        entry.expiresAt ?? null,
      ],
    );
  }

  function deleteEntity(serverId: string, kind: string, entityKey: string): void {
    const sid = assertServerId(serverId);
    adapter.runSync("DELETE FROM entities_cache WHERE server_id = ? AND kind = ? AND entity_key = ?", [sid, kind, entityKey]);
  }

  function getDraft(serverId: string, roomId: number): MirrorDraftRecord | null {
    const sid = assertServerId(serverId);
    const row = adapter.getFirstSync("SELECT * FROM drafts WHERE server_id = ? AND room_id = ?", [sid, roomId]);
    return row ? rowToDraft(row) : null;
  }

  function listDrafts(serverId: string): MirrorDraftRecord[] {
    const sid = assertServerId(serverId);
    return adapter.getAllSync("SELECT * FROM drafts WHERE server_id = ? ORDER BY updated_at DESC", [sid]).map(rowToDraft);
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
    const ts = draft.updatedAt ?? now();
    adapter.runSync(
      `INSERT INTO drafts (server_id, room_id, text, quotes_json, attachments_json, updated_at)
       VALUES (?, ?, ?, ?, ?, ?)
       ON CONFLICT(server_id, room_id) DO UPDATE SET
         text = excluded.text,
         quotes_json = excluded.quotes_json,
         attachments_json = excluded.attachments_json,
         updated_at = excluded.updated_at`,
      [sid, roomId, draft.text, safeMirrorJson(draft.quotes), safeMirrorJson(draft.attachments), ts],
    );
  }

  function deleteDraft(serverId: string, roomId: number): void {
    const sid = assertServerId(serverId);
    adapter.runSync("DELETE FROM drafts WHERE server_id = ? AND room_id = ?", [sid, roomId]);
  }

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
    const ts = now();
    const createdAt = item.createdAt ?? ts;
    const status: OutboxStatus = item.status ?? "pending";
    const payloadJson = typeof item.payload === "string" ? item.payload : safeMirrorJson(item.payload);
    adapter.runSync(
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
    return rowToOutbox(adapter.getFirstSync("SELECT * FROM outbox WHERE server_id = ? AND client_id = ?", [sid, item.clientId])!);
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
    const ts = input.nowIso ?? now();
    return runBatch(() =>
      adapter.withTransactionSync(() => {
        const optimisticMessage = insertOptimisticMessage(sid, input.roomId, input.clientId, input.optimisticMsg);
        const outboxItem = enqueueOutbox(sid, {
          clientId: input.clientId,
          kind: "send_message",
          roomId: input.roomId,
          payload: input.payload,
          createdAt: ts,
        });
        deleteDraft(sid, input.roomId);
        notifyMessagesChanged(sid);
        return { optimisticMessage, outboxItem };
      }),
    );
  }

  function listOutbox(serverId: string, statuses?: readonly OutboxStatus[]): MirrorOutboxRecord[] {
    const sid = assertServerId(serverId);
    if (statuses && statuses.length > 0) {
      const placeholders = statuses.map(() => "?").join(", ");
      return adapter
        .getAllSync(`SELECT * FROM outbox WHERE server_id = ? AND status IN (${placeholders}) ORDER BY created_at ASC, rowid ASC`, [
          sid,
          ...statuses,
        ])
        .map(rowToOutbox);
    }
    return adapter.getAllSync("SELECT * FROM outbox WHERE server_id = ? ORDER BY created_at ASC, rowid ASC", [sid]).map(rowToOutbox);
  }

  function getNextReadyOutbox(serverId: string, nowIso: string = now()): MirrorOutboxRecord | null {
    const sid = assertServerId(serverId);
    const row = adapter.getFirstSync(
      `SELECT * FROM outbox
       WHERE server_id = ? AND status = 'pending' AND (next_retry_at IS NULL OR next_retry_at <= ?)
       ORDER BY created_at ASC, rowid ASC LIMIT 1`,
      [sid, nowIso],
    );
    return row ? rowToOutbox(row) : null;
  }

  function resetSendingOutbox(serverId: string): number {
    const sid = assertServerId(serverId);
    return adapter.runSync("UPDATE outbox SET status = 'pending', updated_at = ? WHERE server_id = ? AND status = 'sending'", [now(), sid])
      .changes;
  }

  function markOutboxSending(serverId: string, clientId: string, nowIso: string = now()): void {
    const sid = assertServerId(serverId);
    adapter.runSync("UPDATE outbox SET status = 'sending', updated_at = ? WHERE server_id = ? AND client_id = ?", [nowIso, sid, clientId]);
  }

  function markOutboxRetry(
    serverId: string,
    clientId: string,
    update: { error: string; nextRetryAt: string | null; failed: boolean },
  ): MirrorOutboxRecord | null {
    const sid = assertServerId(serverId);
    const ts = now();
    adapter.runSync(
      `UPDATE outbox
       SET status = ?, attempts = attempts + 1, next_retry_at = ?, last_error = ?, updated_at = ?
       WHERE server_id = ? AND client_id = ?`,
      [update.failed ? "failed" : "pending", update.nextRetryAt, update.error, ts, sid, clientId],
    );
    const row = adapter.getFirstSync("SELECT * FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
    return row ? rowToOutbox(row) : null;
  }

  function markOutboxReview(serverId: string, clientId: string, update: { error: string; payload: unknown }): MirrorOutboxRecord | null {
    const sid = assertServerId(serverId);
    const ts = now();
    const payloadJson = typeof update.payload === "string" ? update.payload : safeMirrorJson(update.payload);
    adapter.runSync(
      `UPDATE outbox
       SET status = 'review', payload_json = ?, next_retry_at = NULL, last_error = ?, updated_at = ?
       WHERE server_id = ? AND client_id = ?`,
      [payloadJson, update.error, ts, sid, clientId],
    );
    const row = adapter.getFirstSync("SELECT * FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
    return row ? rowToOutbox(row) : null;
  }

  function updateOutboxPayload(
    serverId: string,
    clientId: string,
    update: { payload: unknown; status?: OutboxStatus; nextRetryAt?: string | null },
  ): MirrorOutboxRecord | null {
    const sid = assertServerId(serverId);
    const ts = now();
    const payloadJson = typeof update.payload === "string" ? update.payload : safeMirrorJson(update.payload);
    const nextStatus: OutboxStatus = update.status ?? "pending";
    adapter.runSync(
      `UPDATE outbox
       SET payload_json = ?, status = ?, attempts = 0, next_retry_at = ?, last_error = NULL, updated_at = ?
       WHERE server_id = ? AND client_id = ?`,
      [payloadJson, nextStatus, update.nextRetryAt ?? null, ts, sid, clientId],
    );
    const row = adapter.getFirstSync("SELECT * FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
    return row ? rowToOutbox(row) : null;
  }

  function removeOutbox(serverId: string, clientId: string): void {
    const sid = assertServerId(serverId);
    adapter.runSync("DELETE FROM outbox WHERE server_id = ? AND client_id = ?", [sid, clientId]);
  }

  function getMediaEntry(serverId: string, mediaKey: string): MirrorMediaRecord | null {
    const sid = assertServerId(serverId);
    const row = adapter.getFirstSync("SELECT * FROM media_cache WHERE server_id = ? AND media_key = ?", [sid, mediaKey]);
    return row ? rowToMedia(row) : null;
  }

  function touchMediaEntry(serverId: string, mediaKey: string, nowIso: string = now()): void {
    const sid = assertServerId(serverId);
    adapter.runSync("UPDATE media_cache SET last_accessed_at = ? WHERE server_id = ? AND media_key = ?", [nowIso, sid, mediaKey]);
  }

  function upsertMediaEntry(
    serverId: string,
    entry: {
      mediaKey: string;
      localPath: string;
      mimeType: string;
      width?: number | null;
      height?: number | null;
      byteSize: number;
      etag?: string | null;
      lastAccessedAt?: string;
      createdAt?: string;
    },
  ): MirrorMediaRecord {
    const sid = assertServerId(serverId);
    const ts = now();
    const lastAccessedAt = entry.lastAccessedAt ?? ts;
    const createdAt = entry.createdAt ?? ts;
    adapter.runSync(
      `INSERT INTO media_cache (server_id, media_key, local_path, mime_type, width, height, byte_size, etag, last_accessed_at, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT(server_id, media_key) DO UPDATE SET
         local_path = excluded.local_path,
         mime_type = excluded.mime_type,
         width = excluded.width,
         height = excluded.height,
         byte_size = excluded.byte_size,
         etag = excluded.etag,
         last_accessed_at = excluded.last_accessed_at`,
      [
        sid,
        entry.mediaKey,
        entry.localPath,
        entry.mimeType,
        entry.width ?? null,
        entry.height ?? null,
        entry.byteSize,
        entry.etag ?? null,
        lastAccessedAt,
        createdAt,
      ],
    );
    return getMediaEntry(sid, entry.mediaKey)!;
  }

  function deleteMediaEntry(serverId: string, mediaKey: string): void {
    const sid = assertServerId(serverId);
    adapter.runSync("DELETE FROM media_cache WHERE server_id = ? AND media_key = ?", [sid, mediaKey]);
  }

  function getMediaTotalBytes(serverId: string): number {
    const sid = assertServerId(serverId);
    const row = adapter.getFirstSync<{ total: number | null }>(
      "SELECT COALESCE(SUM(byte_size), 0) AS total FROM media_cache WHERE server_id = ?",
      [sid],
    );
    return Number(row?.total ?? 0);
  }

  function listMediaEntries(serverId: string): MirrorMediaRecord[] {
    const sid = assertServerId(serverId);
    return adapter
      .getAllSync("SELECT * FROM media_cache WHERE server_id = ? ORDER BY last_accessed_at ASC, created_at ASC, media_key ASC", [sid])
      .map(rowToMedia);
  }

  function evictMediaLru(serverId: string, budgetBytes: number, keepMediaKey?: string): MirrorMediaRecord[] {
    const sid = assertServerId(serverId);
    const evicted: MirrorMediaRecord[] = [];
    adapter.withTransactionSync(() => {
      let total = getMediaTotalBytes(sid);
      if (total <= budgetBytes) return;
      const candidates = adapter
        .getAllSync("SELECT * FROM media_cache WHERE server_id = ? ORDER BY last_accessed_at ASC, created_at ASC, media_key ASC", [sid])
        .map(rowToMedia);
      for (const candidate of candidates) {
        if (total <= budgetBytes) break;
        if (keepMediaKey && candidate.mediaKey === keepMediaKey) continue;
        adapter.runSync("DELETE FROM media_cache WHERE server_id = ? AND media_key = ?", [sid, candidate.mediaKey]);
        total -= candidate.byteSize;
        evicted.push(candidate);
      }
    });
    return evicted;
  }

  function applyTombstone(sid: string, tombstone: SyncEnvelopeTombstone): void {
    switch (tombstone.entityKind) {
      case "space": {
        const id = Number(tombstone.entityId);
        if (Number.isFinite(id)) deleteSpace(sid, id);
        break;
      }
      case "room": {
        const id = Number(tombstone.entityId);
        if (Number.isFinite(id)) deleteRoom(sid, id);
        break;
      }
      case "agent":
        deleteAgent(sid, tombstone.entityId);
        break;
      case "room_member": {
        const sep = tombstone.entityId.indexOf(":");
        if (sep > 0) {
          const roomId = tombstone.roomId ?? Number(tombstone.entityId.slice(0, sep));
          const agentId = tombstone.entityId.slice(sep + 1);
          if (Number.isFinite(roomId) && agentId) deleteRoomMember(sid, roomId, agentId);
        } else if (tombstone.roomId != null) {
          deleteRoomMember(sid, tombstone.roomId, tombstone.entityId);
        }
        break;
      }
      case "message": {
        const msgId = Number(tombstone.entityId);
        if (tombstone.roomId != null && Number.isFinite(msgId)) {
          deleteMessage(sid, tombstone.roomId, msgId);
        }
        break;
      }
      case "thread": {
        const id = Number(tombstone.entityId);
        if (Number.isFinite(id)) deleteThread(sid, id);
        break;
      }
      case "approval":
        deleteEntity(sid, ENTITY_KINDS.APPROVALS, tombstone.entityId);
        break;
      case "entity_cache": {
        const sep = tombstone.entityId.indexOf(":");
        if (sep > 0) {
          const kind = tombstone.entityId.slice(0, sep);
          const key = tombstone.entityId.slice(sep + 1);
          deleteEntity(sid, kind, key);
        }
        break;
      }
    }
  }

  function applySyncEnvelope(
    serverId: string,
    envelope: SyncEnvelopeInput,
    etag?: string | null,
    opts?: { isBootstrap?: boolean },
  ): MirrorSyncMeta {
    const sid = assertServerId(serverId);
    const ts = envelope.serverTime ?? now();
    return runBatch(() =>
      adapter.withTransactionSync(() => {
        const existing = getSyncMeta(sid);
        const isFullBootstrap =
          (opts?.isBootstrap ?? (envelope.reset === true || existing === null || existing.bootstrapAt === null)) &&
          envelope.hasMore !== true;
        if (envelope.reset === true) {
          // Transactional replacement of server-synced tables only: drafts, pending outbox, and media_cache survive!
          for (const table of SERVER_SYNCED_TABLES) {
            adapter.runSync(`DELETE FROM ${table} WHERE server_id = ?`, [sid]);
          }
          notifyMessagesChanged(sid);
        }

        if (envelope.spaces && envelope.spaces.length > 0) {
          upsertSpaces(sid, envelope.spaces);
        }
        if (envelope.rooms && envelope.rooms.length > 0) {
          upsertRooms(sid, envelope.rooms);
        }
        if (envelope.agents && envelope.agents.length > 0) {
          upsertAgents(sid, envelope.agents);
        }
        if (envelope.roomMembers && envelope.roomMembers.length > 0) {
          for (const item of envelope.roomMembers) {
            upsertRoomMember(sid, item.roomId, item.member);
          }
        }
        const messageRoomKeys = new Set<string>();
        if (envelope.messagesByRoom) {
          for (const [roomKey, msgs] of Object.entries(envelope.messagesByRoom)) {
            const roomId = Number(roomKey);
            if (!Number.isFinite(roomId)) continue;
            if (msgs.length > 0) {
              messageRoomKeys.add(String(roomId));
              upsertMessages(sid, roomId, msgs, {
                hasEarlier: isFullBootstrap ? msgs.length >= 50 : undefined,
              });
            }
          }
        }
        if (envelope.threads && envelope.threads.length > 0) {
          upsertThreads(sid, envelope.threads);
        }
        if (isFullBootstrap && envelope.rooms && envelope.rooms.length > 0) {
          const threadsWithActivity = new Set<number>();
          for (const thread of envelope.threads ?? []) {
            if ((thread.replies ?? 0) > 0 || Boolean(thread.lastMessage?.trim()) || Boolean(thread.lastAt)) {
              threadsWithActivity.add(thread.id);
            }
          }
          for (const room of envelope.rooms) {
            if (messageRoomKeys.has(String(room.id))) continue;
            const roomHasActivity =
              room.lastId != null ||
              Boolean(room.lastAt) ||
              Boolean(room.last?.trim()) ||
              (room.unread ?? 0) > 0 ||
              threadsWithActivity.has(room.id);
            if (!roomHasActivity && listMessages(sid, room.id, 1).length === 0) {
              updateRoomPagination(sid, room.id, { hasEarlier: false });
            }
          }
        }
        if (envelope.approvals && envelope.approvals.length > 0) {
          for (const approval of envelope.approvals) {
            upsertEntity(sid, {
              kind: ENTITY_KINDS.APPROVALS,
              entityKey: String(approval.id),
              roomId: null,
              payload: approval,
              syncSeq: envelope.seq,
            });
          }
        }
        if (envelope.entities && envelope.entities.length > 0) {
          for (const entity of envelope.entities) {
            upsertEntity(sid, { ...entity, syncSeq: entity.syncSeq ?? envelope.seq });
          }
        }
        if (envelope.tombstones && envelope.tombstones.length > 0) {
          for (const tombstone of envelope.tombstones) {
            applyTombstone(sid, tombstone);
          }
        }

        const bootstrapAt = envelope.reset === true || existing === null || existing.bootstrapAt === null ? ts : existing.bootstrapAt;
        const nextSeq = envelope.reset === true ? envelope.seq : Math.max(existing?.lastSeq ?? 0, envelope.seq);
        return upsertSyncMeta(sid, {
          lastSeq: nextSeq,
          bootstrapAt,
          schemaVersion: targetVersion,
          serverSchemaEpoch: envelope.serverSchemaEpoch !== undefined ? envelope.serverSchemaEpoch : (existing?.serverSchemaEpoch ?? null),
          etag: etag !== undefined ? etag : (existing?.etag ?? null),
          updatedAt: ts,
        });
      }),
    );
  }

  function hydrateColdState(serverId: string, activeRoomId: number, messageLimit = 50): HydratedMirrorState {
    const sid = assertServerId(serverId);
    return {
      syncMeta: getSyncMeta(sid),
      spaces: listSpaces(sid),
      rooms: listRooms(sid),
      agents: listAgents(sid),
      roomMembersByRoom: listAllRoomMembers(sid),
      activeMessages: listMessages(sid, activeRoomId, messageLimit),
      threads: listThreads(sid),
      drafts: listDrafts(sid),
      pendingOutbox: listOutbox(sid, ["pending", "sending", "failed"]),
      entities: listEntitiesByKind(sid),
    };
  }

  function wipeServer(serverId: string): Promise<void> {
    const sid = assertServerId(serverId);
    const hash = serverIdHash(sid);
    runBatch(() =>
      adapter.withTransactionSync(() => {
        for (const table of MIRROR_TABLES) {
          adapter.runSync(`DELETE FROM ${table} WHERE server_id = ?`, [sid]);
        }
        notifyMessagesChanged(sid);
      }),
    );
    const removed = options.onRemoveMediaDir?.(hash);
    return Promise.resolve(removed).then(
      () => undefined,
      () => undefined,
    );
  }

  function forServer(serverId: string) {
    const sid = assertServerId(serverId);
    return {
      serverId: sid,
      getSyncMeta: () => getSyncMeta(sid),
      upsertSyncMeta: (patch: Parameters<typeof upsertSyncMeta>[1]) => upsertSyncMeta(sid, patch),
      listSpaces: () => listSpaces(sid),
      upsertSpaces: (spaces: readonly SpaceView[]) => upsertSpaces(sid, spaces),
      deleteSpace: (id: number) => deleteSpace(sid, id),
      listRooms: () => listRooms(sid),
      getRoom: (roomId: number) => getRoom(sid, roomId),
      upsertRooms: (rooms: readonly RoomRow[]) => upsertRooms(sid, rooms),
      updateRoomPagination: (roomId: number, bounds: Parameters<typeof updateRoomPagination>[2]) =>
        updateRoomPagination(sid, roomId, bounds),
      updateRoomUnread: (roomId: number, unreadCount: number) => updateRoomUnread(sid, roomId, unreadCount),
      deleteRoom: (roomId: number) => deleteRoom(sid, roomId),
      listAgents: () => listAgents(sid),
      getAgent: (agentId: string) => getAgent(sid, agentId),
      upsertAgents: (agents: readonly (Agent | AgentRow | AgentInfoResponse)[], etag?: string | null) => upsertAgents(sid, agents, etag),
      deleteAgent: (agentId: string) => deleteAgent(sid, agentId),
      listRoomMembers: (roomId: number) => listRoomMembers(sid, roomId),
      listAllRoomMembers: () => listAllRoomMembers(sid),
      listMembershipsForAgent: (agentId: string) => listMembershipsForAgent(sid, agentId),
      upsertRoomMember: (roomId: number, member: GroupMemberView) => upsertRoomMember(sid, roomId, member),
      replaceRoomMembers: (roomId: number, members: readonly GroupMemberView[]) => replaceRoomMembers(sid, roomId, members),
      deleteRoomMember: (roomId: number, agentId: string) => deleteRoomMember(sid, roomId, agentId),
      listMessages: (roomId: number, limit?: number, beforeId?: number) => listMessages(sid, roomId, limit, beforeId),
      listOptimisticMessages: () => listOptimisticMessages(sid),
      getMessageByClientId: (clientId: string) => getMessageByClientId(sid, clientId),
      upsertMessages: (roomId: number, messages: readonly MirrorChatMsg[], opts?: { hasEarlier?: boolean; replaceAllForRoom?: boolean }) =>
        upsertMessages(sid, roomId, messages, opts),
      insertOptimisticMessage: (roomId: number, clientId: string, msg: Omit<MirrorChatMsg, "id" | "clientId">) =>
        insertOptimisticMessage(sid, roomId, clientId, msg),
      reconcileOptimisticMessage: (roomId: number, clientId: string, serverMsg: MirrorChatMsg) =>
        reconcileOptimisticMessage(sid, roomId, clientId, serverMsg),
      discardOptimisticSend: (roomId: number, clientId: string) => discardOptimisticSend(sid, roomId, clientId),
      deleteMessage: (roomId: number, messageId: number) => deleteMessage(sid, roomId, messageId),
      searchMessages: (query: string, roomIds?: readonly number[]) => searchMessages(sid, query, roomIds),
      listThreads: () => listThreads(sid),
      getThread: (id: number) => getThread(sid, id),
      upsertThreads: (threads: readonly ThreadSummary[]) => upsertThreads(sid, threads),
      saveThreadDetail: (id: number, detail: unknown, etag?: string | null, fetchedAt?: string) =>
        saveThreadDetail(sid, id, detail, etag, fetchedAt),
      deleteThread: (id: number) => deleteThread(sid, id),
      getEntity: <T = unknown>(kind: string, entityKey: string) => getEntity<T>(sid, kind, entityKey),
      listEntitiesByKind: <T = unknown>(kind?: string, roomId?: number) => listEntitiesByKind<T>(sid, kind, roomId),
      upsertEntity: (entry: Parameters<typeof upsertEntity>[1]) => upsertEntity(sid, entry),
      deleteEntity: (kind: string, entityKey: string) => deleteEntity(sid, kind, entityKey),
      getDraft: (roomId: number) => getDraft(sid, roomId),
      listDrafts: () => listDrafts(sid),
      upsertDraft: (roomId: number, draft: Parameters<typeof upsertDraft>[2]) => upsertDraft(sid, roomId, draft),
      deleteDraft: (roomId: number) => deleteDraft(sid, roomId),
      enqueueOutbox: (item: Parameters<typeof enqueueOutbox>[1]) => enqueueOutbox(sid, item),
      enqueueSendMessageAtomic: (input: Parameters<typeof enqueueSendMessageAtomic>[1]) => enqueueSendMessageAtomic(sid, input),
      listOutbox: (statuses?: readonly OutboxStatus[]) => listOutbox(sid, statuses),
      getNextReadyOutbox: (nowIso?: string) => getNextReadyOutbox(sid, nowIso),
      resetSendingOutbox: () => resetSendingOutbox(sid),
      markOutboxSending: (clientId: string, nowIso?: string) => markOutboxSending(sid, clientId, nowIso),
      markOutboxRetry: (clientId: string, update: Parameters<typeof markOutboxRetry>[2]) => markOutboxRetry(sid, clientId, update),
      markOutboxReview: (clientId: string, update: Parameters<typeof markOutboxReview>[2]) => markOutboxReview(sid, clientId, update),
      updateOutboxPayload: (clientId: string, update: Parameters<typeof updateOutboxPayload>[2]) =>
        updateOutboxPayload(sid, clientId, update),
      removeOutbox: (clientId: string) => removeOutbox(sid, clientId),
      getMediaEntry: (mediaKey: string) => getMediaEntry(sid, mediaKey),
      touchMediaEntry: (mediaKey: string, nowIso?: string) => touchMediaEntry(sid, mediaKey, nowIso),
      upsertMediaEntry: (entry: Parameters<typeof upsertMediaEntry>[1]) => upsertMediaEntry(sid, entry),
      deleteMediaEntry: (mediaKey: string) => deleteMediaEntry(sid, mediaKey),
      getMediaTotalBytes: () => getMediaTotalBytes(sid),
      listMediaEntries: () => listMediaEntries(sid),
      evictMediaLru: (budgetBytes: number, keepMediaKey?: string) => evictMediaLru(sid, budgetBytes, keepMediaKey),
      applySyncEnvelope: (envelope: SyncEnvelopeInput, etag?: string | null, opts?: { isBootstrap?: boolean }) =>
        applySyncEnvelope(sid, envelope, etag, opts),
      hydrateColdState: (activeRoomId: number, messageLimit?: number) => hydrateColdState(sid, activeRoomId, messageLimit),
      wipe: () => wipeServer(sid),
    };
  }

  return {
    adapter,
    migration,
    schemaVersion: targetVersion,
    getSyncMeta,
    upsertSyncMeta,
    listSpaces,
    upsertSpaces,
    deleteSpace,
    listRooms,
    getRoom,
    upsertRooms,
    updateRoomPagination,
    updateRoomUnread,
    deleteRoom,
    listAgents,
    getAgent,
    upsertAgents,
    deleteAgent,
    listRoomMembers,
    listAllRoomMembers,
    listMembershipsForAgent,
    upsertRoomMember,
    replaceRoomMembers,
    deleteRoomMember,
    listMessages,
    listOptimisticMessages,
    getMessageByClientId,
    upsertMessages,
    insertOptimisticMessage,
    reconcileOptimisticMessage,
    discardOptimisticSend,
    deleteMessage,
    searchMessages,
    subscribeMessages,
    listThreads,
    getThread,
    upsertThreads,
    saveThreadDetail,
    deleteThread,
    getEntity,
    listEntitiesByKind,
    upsertEntity,
    deleteEntity,
    getDraft,
    listDrafts,
    upsertDraft,
    deleteDraft,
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
    getMediaEntry,
    touchMediaEntry,
    upsertMediaEntry,
    deleteMediaEntry,
    getMediaTotalBytes,
    listMediaEntries,
    evictMediaLru,
    applySyncEnvelope,
    hydrateColdState,
    wipeServer,
    forServer,
  };
}

export type MirrorDb = ReturnType<typeof createMirrorDb>;
export type ScopedMirrorDb = ReturnType<MirrorDb["forServer"]>;
