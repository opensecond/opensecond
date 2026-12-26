import type {
  Agent,
  AgentInfoResponse,
  AgentRow,
  AssignmentRole,
  GroupMemberView,
  RoomRow,
  SpaceView,
  ThreadSummary,
  WorkItemDetail,
} from "@opensecond/api-types";
import {
  ENTITY_KINDS,
  extractWorkItemSummaryFromDetail,
  isWorkItemDetail,
  type HydratedMirrorState,
  type MirrorChatMsg,
  type MirrorSyncMeta,
  type OutboxStatus,
} from "./mappers";
import { initializeMirrorSchema, MIRROR_SCHEMA_VERSION, MIRROR_TABLES, SERVER_SYNCED_TABLES, type MigrationResult } from "./schema";
import { assertServerId, serverIdHash } from "./serverId";
import type { SqliteAdapter, SqliteAsyncTransaction } from "./sqlite";
import { createAgentsStore } from "./stores/agents";
import { DEFAULT_BULK_WRITE_CHUNK_SIZE, defaultYieldTurn, type MirrorStoreContext } from "./stores/context";
import { createDraftsStore } from "./stores/drafts";
import { createEntitiesStore, type EntityCacheInput } from "./stores/entities";
import { createMediaStore } from "./stores/media";
import { createMessagesStore } from "./stores/messages";
import { createMetaStore, rowToSyncMeta } from "./stores/meta";
import { createRoomsStore } from "./stores/rooms";
import { createSearchStore, type MirrorMessageSearchHit } from "./stores/search";
import { createSpacesStore } from "./stores/spaces";
import { createTasksStore } from "./stores/tasks";
import { createWorkItemsStore, type WorkItemListFilter } from "./stores/workItems";
import { createOutboxStore } from "./stores/outbox";
import type { SyncEnvelopeEntityInput, SyncEnvelopeInput, SyncEnvelopeRoomMemberInput, SyncEnvelopeTombstone } from "./syncTypes";

export type {
  MirrorMessageSearchHit,
  SyncEnvelopeEntityInput,
  SyncEnvelopeInput,
  SyncEnvelopeRoomMemberInput,
  SyncEnvelopeTombstone,
  WorkItemListFilter,
};

export interface ApplySyncEnvelopeOptions {
  isBootstrap?: boolean;
  /** Per-room message limit used to infer `hasEarlier` during full bootstrap (defaults to 50). */
  messagesPerRoom?: number;
  /** Chunk size for async micro-batched message writes. */
  chunkSize?: number;
  /** Leave the entire `sync_meta` cursor (`lastSeq`, `bootstrapAt`, `etag`, `serverSchemaEpoch`) untouched for history-only writes (such as Stage-2 background room hydration). */
  preserveCursor?: boolean;
}

export interface MirrorDbOptions {
  targetVersion?: number;
  now?: () => string;
  onRemoveMediaDir?: (serverHash: string) => Promise<void> | void;
  /** Default chunk size for async micro-batched writes (defaults to 40). */
  bulkWriteChunkSize?: number;
  /** Optional yield hook invoked between async bulk-write chunks. */
  yieldTurn?: () => Promise<void>;
}

function roomHasEnvelopeActivity(room: RoomRow, threadsWithActivity: ReadonlySet<number>): boolean {
  return (
    room.lastId != null || Boolean(room.lastAt) || Boolean(room.last?.trim()) || (room.unread ?? 0) > 0 || threadsWithActivity.has(room.id)
  );
}

function collectThreadsWithActivity(threads: readonly ThreadSummary[] | undefined): Set<number> {
  const active = new Set<number>();
  for (const thread of threads ?? []) {
    if ((thread.replies ?? 0) > 0 || Boolean(thread.lastMessage?.trim()) || Boolean(thread.lastAt)) {
      active.add(thread.id);
    }
  }
  return active;
}

function collectSummaryEntities(envelope: SyncEnvelopeInput): EntityCacheInput[] {
  const items: EntityCacheInput[] = [];
  if (envelope.agentSummaries) {
    for (const summary of envelope.agentSummaries) {
      items.push({
        kind: ENTITY_KINDS.AGENT_SUMMARY,
        entityKey: summary.agentId,
        roomId: null,
        payload: summary,
        syncSeq: envelope.seq,
      });
    }
  }
  if (envelope.groupSummaries) {
    for (const summary of envelope.groupSummaries) {
      items.push({
        kind: ENTITY_KINDS.GROUP_SUMMARY,
        entityKey: String(summary.roomId),
        roomId: summary.roomId,
        payload: summary,
        syncSeq: envelope.seq,
      });
    }
  }
  if (envelope.roomContexts) {
    for (const [roomKey, context] of Object.entries(envelope.roomContexts)) {
      const roomId = Number(roomKey);
      if (!Number.isFinite(roomId)) continue;
      items.push({
        kind: ENTITY_KINDS.ROOM_CONTEXT,
        entityKey: String(roomId),
        roomId,
        payload: context,
        syncSeq: envelope.seq,
      });
    }
  }
  if (envelope.pinnedCounts) {
    for (const [roomKey, count] of Object.entries(envelope.pinnedCounts)) {
      const roomId = Number(roomKey);
      if (!Number.isFinite(roomId) || typeof count !== "number" || !Number.isFinite(count)) continue;
      items.push({
        kind: ENTITY_KINDS.PINNED_COUNT,
        entityKey: String(roomId),
        roomId,
        payload: count,
        syncSeq: envelope.seq,
      });
    }
  }
  if (envelope.roomNotifications) {
    for (const [roomKey, prefs] of Object.entries(envelope.roomNotifications)) {
      const roomId = Number(roomKey);
      if (!Number.isFinite(roomId)) continue;
      items.push({
        kind: ENTITY_KINDS.ROOM_NOTIFICATIONS,
        entityKey: String(roomId),
        roomId,
        payload: prefs,
        syncSeq: envelope.seq,
      });
    }
  }
  return items;
}

/**
 * Normalized 16-table local-first SQLite mirror (plus optional `messages_fts` FTS5 index)
 * strictly partitioned by `server_id`. Every public method enforces `assertServerId(serverId)`
 * so cross-server queries are disallowed.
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

  const ctx: MirrorStoreContext = {
    adapter,
    targetVersion,
    now,
    fts5Enabled: migration.fts5Enabled,
    defaultChunkSize: Math.max(1, options.bulkWriteChunkSize ?? DEFAULT_BULK_WRITE_CHUNK_SIZE),
    yieldTurn: options.yieldTurn ?? defaultYieldTurn,
    notifyMessagesChanged,
    runBatch,
  };

  const metaStore = createMetaStore(ctx);
  const spacesStore = createSpacesStore(ctx);
  const roomsStore = createRoomsStore(ctx);
  const agentsStore = createAgentsStore(ctx);
  const messagesStore = createMessagesStore(ctx);
  const workItemsStore = createWorkItemsStore(ctx);
  const tasksStore = createTasksStore(ctx, workItemsStore);
  const entitiesStore = createEntitiesStore(ctx);
  const draftsStore = createDraftsStore(ctx);
  const outboxStore = createOutboxStore(ctx, {
    insertOptimisticMessage: messagesStore.insertOptimisticMessage,
    deleteDraft: draftsStore.deleteDraft,
  });
  const mediaStore = createMediaStore(ctx);
  const searchStore = createSearchStore(ctx);

  function applyTombstone(sid: string, tombstone: SyncEnvelopeTombstone): void {
    switch (tombstone.entityKind) {
      case "space": {
        const id = Number(tombstone.entityId);
        if (Number.isFinite(id)) spacesStore.deleteSpace(sid, id);
        break;
      }
      case "room": {
        const id = Number(tombstone.entityId);
        if (Number.isFinite(id)) roomsStore.deleteRoom(sid, id);
        break;
      }
      case "agent":
        agentsStore.deleteAgent(sid, tombstone.entityId);
        break;
      case "room_member": {
        const sep = tombstone.entityId.indexOf(":");
        if (sep > 0) {
          const roomId = tombstone.roomId ?? Number(tombstone.entityId.slice(0, sep));
          const agentId = tombstone.entityId.slice(sep + 1);
          if (Number.isFinite(roomId) && agentId) roomsStore.deleteRoomMember(sid, roomId, agentId);
        } else if (tombstone.roomId != null) {
          roomsStore.deleteRoomMember(sid, tombstone.roomId, tombstone.entityId);
        }
        break;
      }
      case "message": {
        const msgId = Number(tombstone.entityId);
        if (tombstone.roomId != null && Number.isFinite(msgId)) {
          messagesStore.deleteMessage(sid, tombstone.roomId, msgId);
        }
        break;
      }
      case "thread":
      case "work_item": {
        const id = Number(tombstone.entityId);
        if (Number.isFinite(id)) tasksStore.deleteThreadInTx(sid, id);
        break;
      }
      case "approval":
        entitiesStore.deleteEntity(sid, ENTITY_KINDS.APPROVALS, tombstone.entityId);
        break;
      case "entity_cache": {
        const sep = tombstone.entityId.indexOf(":");
        if (sep > 0) {
          const kind = tombstone.entityId.slice(0, sep);
          const key = tombstone.entityId.slice(sep + 1);
          entitiesStore.deleteEntity(sid, kind, key);
        }
        break;
      }
    }
  }

  async function applyTombstoneAsync(tx: SqliteAsyncTransaction, sid: string, tombstone: SyncEnvelopeTombstone): Promise<boolean> {
    switch (tombstone.entityKind) {
      case "space": {
        const id = Number(tombstone.entityId);
        if (Number.isFinite(id)) await tx.runAsync("DELETE FROM spaces WHERE server_id = ? AND id = ?", [sid, id]);
        return false;
      }
      case "room": {
        const id = Number(tombstone.entityId);
        if (Number.isFinite(id)) {
          await tx.runAsync("DELETE FROM messages WHERE server_id = ? AND room_id = ?", [sid, id]);
          await tx.runAsync("DELETE FROM room_members WHERE server_id = ? AND room_id = ?", [sid, id]);
          await tx.runAsync("DELETE FROM entities_cache WHERE server_id = ? AND room_id = ?", [sid, id]);
          await tx.runAsync("DELETE FROM rooms WHERE server_id = ? AND id = ?", [sid, id]);
          return true;
        }
        return false;
      }
      case "agent":
        await tx.runAsync("DELETE FROM room_members WHERE server_id = ? AND agent_id = ?", [sid, tombstone.entityId]);
        await tx.runAsync("DELETE FROM agents WHERE server_id = ? AND id = ?", [sid, tombstone.entityId]);
        return false;
      case "room_member": {
        const sep = tombstone.entityId.indexOf(":");
        if (sep > 0) {
          const roomId = tombstone.roomId ?? Number(tombstone.entityId.slice(0, sep));
          const agentId = tombstone.entityId.slice(sep + 1);
          if (Number.isFinite(roomId) && agentId) {
            await tx.runAsync("DELETE FROM room_members WHERE server_id = ? AND room_id = ? AND agent_id = ?", [sid, roomId, agentId]);
          }
        } else if (tombstone.roomId != null) {
          await tx.runAsync("DELETE FROM room_members WHERE server_id = ? AND room_id = ? AND agent_id = ?", [
            sid,
            tombstone.roomId,
            tombstone.entityId,
          ]);
        }
        return false;
      }
      case "message": {
        const msgId = Number(tombstone.entityId);
        if (tombstone.roomId != null && Number.isFinite(msgId)) {
          await tx.runAsync("DELETE FROM messages WHERE server_id = ? AND room_id = ? AND id = ?", [sid, tombstone.roomId, msgId]);
          await messagesStore.refreshRoomMessageBoundsAsync(tx, sid, tombstone.roomId);
          return true;
        }
        return false;
      }
      case "thread":
      case "work_item": {
        const id = Number(tombstone.entityId);
        if (Number.isFinite(id)) await tasksStore.deleteThreadAsync(tx, sid, id);
        return false;
      }
      case "approval":
        await tx.runAsync("DELETE FROM entities_cache WHERE server_id = ? AND kind = ? AND entity_key = ?", [
          sid,
          ENTITY_KINDS.APPROVALS,
          tombstone.entityId,
        ]);
        return false;
      case "entity_cache": {
        const sep = tombstone.entityId.indexOf(":");
        if (sep > 0) {
          const kind = tombstone.entityId.slice(0, sep);
          const key = tombstone.entityId.slice(sep + 1);
          await tx.runAsync("DELETE FROM entities_cache WHERE server_id = ? AND kind = ? AND entity_key = ?", [sid, kind, key]);
        }
        return false;
      }
    }
  }

  function applySyncEnvelope(
    serverId: string,
    envelope: SyncEnvelopeInput,
    etag?: string | null,
    opts?: ApplySyncEnvelopeOptions,
  ): MirrorSyncMeta {
    const sid = assertServerId(serverId);
    const ts = envelope.serverTime ?? now();
    const earlierThreshold = opts?.messagesPerRoom ?? 50;
    return runBatch(() =>
      adapter.withTransactionSync(() => {
        const existing = metaStore.getSyncMeta(sid);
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
          spacesStore.upsertSpaces(sid, envelope.spaces);
        }
        if (envelope.rooms && envelope.rooms.length > 0) {
          roomsStore.upsertRooms(sid, envelope.rooms);
        }
        if (envelope.agents && envelope.agents.length > 0) {
          agentsStore.upsertAgents(sid, envelope.agents);
        }
        if (envelope.roomMembers && envelope.roomMembers.length > 0) {
          for (const item of envelope.roomMembers) {
            roomsStore.upsertRoomMember(sid, item.roomId, item.member);
          }
        }
        const messageRoomKeys = new Set<string>();
        if (envelope.messagesByRoom) {
          for (const [roomKey, msgs] of Object.entries(envelope.messagesByRoom)) {
            const roomId = Number(roomKey);
            if (!Number.isFinite(roomId)) continue;
            if (msgs.length > 0) {
              messageRoomKeys.add(String(roomId));
              messagesStore.upsertMessages(sid, roomId, msgs, {
                hasEarlier: isFullBootstrap ? msgs.length >= earlierThreshold : undefined,
              });
            }
          }
        }
        if (envelope.threads && envelope.threads.length > 0) {
          tasksStore.upsertThreadsInTx(sid, envelope.threads, ts);
        }
        if (isFullBootstrap && !opts?.preserveCursor && envelope.rooms && envelope.rooms.length > 0) {
          const threadsWithActivity = collectThreadsWithActivity(envelope.threads);
          for (const room of envelope.rooms) {
            if (messageRoomKeys.has(String(room.id))) continue;
            if (!roomHasEnvelopeActivity(room, threadsWithActivity) && messagesStore.listMessages(sid, room.id, 1).length === 0) {
              roomsStore.updateRoomPagination(sid, room.id, { hasEarlier: false });
            }
          }
        }
        if (envelope.approvals && envelope.approvals.length > 0) {
          for (const approval of envelope.approvals) {
            entitiesStore.upsertEntity(sid, {
              kind: ENTITY_KINDS.APPROVALS,
              entityKey: String(approval.id),
              roomId: null,
              payload: approval,
              syncSeq: envelope.seq,
            });
          }
        }
        const summaryEntities = collectSummaryEntities(envelope);
        for (const entity of summaryEntities) {
          entitiesStore.upsertEntity(sid, entity);
        }
        if (envelope.entities && envelope.entities.length > 0) {
          for (const entity of envelope.entities) {
            entitiesStore.upsertEntity(sid, { ...entity, syncSeq: entity.syncSeq ?? envelope.seq });
            if (entity.kind === ENTITY_KINDS.WORK_ITEM_DETAIL && isWorkItemDetail(entity.payload)) {
              workItemsStore.syncFromDetailInTx(sid, entity.payload, ts);
              workItemsStore.updateThreadProjectionFromSummaryInTx(sid, extractWorkItemSummaryFromDetail(entity.payload), ts);
            }
          }
        }
        if (envelope.tombstones && envelope.tombstones.length > 0) {
          for (const tombstone of envelope.tombstones) {
            applyTombstone(sid, tombstone);
          }
        }

        if (opts?.preserveCursor && envelope.reset !== true) {
          return (
            existing ?? {
              serverId: sid,
              lastSeq: 0,
              bootstrapAt: null,
              schemaVersion: targetVersion,
              serverSchemaEpoch: null,
              etag: null,
              updatedAt: ts,
            }
          );
        }

        const bootstrapAt = envelope.reset === true || existing === null || existing.bootstrapAt === null ? ts : existing.bootstrapAt;
        const nextSeq = envelope.reset === true ? envelope.seq : Math.max(existing?.lastSeq ?? 0, envelope.seq);
        const nextEtag = etag !== undefined ? etag : (existing?.etag ?? null);
        return metaStore.upsertSyncMeta(sid, {
          lastSeq: nextSeq,
          bootstrapAt,
          schemaVersion: targetVersion,
          serverSchemaEpoch: envelope.serverSchemaEpoch !== undefined ? envelope.serverSchemaEpoch : (existing?.serverSchemaEpoch ?? null),
          etag: nextEtag,
          updatedAt: ts,
        });
      }),
    );
  }

  /**
   * Micro-batched async bulk-write variant of `applySyncEnvelope`.
   * Splits large message payloads into chunked transactions and yields between chunks so delta
   * catch-ups and background hydration do not drop UI frames during scroll.
   */
  async function applySyncEnvelopeAsync(
    serverId: string,
    envelope: SyncEnvelopeInput,
    etag?: string | null,
    opts?: ApplySyncEnvelopeOptions,
  ): Promise<MirrorSyncMeta> {
    if (!adapter.withTransactionAsync) {
      return applySyncEnvelope(serverId, envelope, etag, opts);
    }

    const sid = assertServerId(serverId);
    const ts = envelope.serverTime ?? now();
    const earlierThreshold = opts?.messagesPerRoom ?? 50;
    const existing = metaStore.getSyncMeta(sid);
    const isFullBootstrap =
      (opts?.isBootstrap ?? (envelope.reset === true || existing === null || existing.bootstrapAt === null)) && envelope.hasMore !== true;

    let messagesChanged = envelope.reset === true;
    const messageRoomKeys = new Set<string>();

    // Phase A: non-message entities and tombstones in one async exclusive transaction.
    await adapter.withTransactionAsync(async (tx) => {
      if (envelope.reset === true) {
        for (const table of SERVER_SYNCED_TABLES) {
          await tx.runAsync(`DELETE FROM ${table} WHERE server_id = ?`, [sid]);
        }
      }
      if (envelope.spaces && envelope.spaces.length > 0) {
        await spacesStore.upsertSpacesAsync(tx, sid, envelope.spaces);
      }
      if (envelope.rooms && envelope.rooms.length > 0) {
        await roomsStore.upsertRoomsAsync(tx, sid, envelope.rooms);
      }
      if (envelope.agents && envelope.agents.length > 0) {
        await agentsStore.upsertAgentsAsync(tx, sid, envelope.agents);
      }
      if (envelope.roomMembers && envelope.roomMembers.length > 0) {
        for (const item of envelope.roomMembers) {
          await roomsStore.upsertRoomMemberAsync(tx, sid, item.roomId, item.member);
        }
      }
      if (envelope.threads && envelope.threads.length > 0) {
        await tasksStore.upsertThreadsAsync(tx, sid, envelope.threads);
      }
      if (envelope.approvals && envelope.approvals.length > 0) {
        for (const approval of envelope.approvals) {
          await entitiesStore.upsertEntityAsync(tx, sid, {
            kind: ENTITY_KINDS.APPROVALS,
            entityKey: String(approval.id),
            roomId: null,
            payload: approval,
            syncSeq: envelope.seq,
          });
        }
      }
      const summaryEntities = collectSummaryEntities(envelope);
      for (const entity of summaryEntities) {
        await entitiesStore.upsertEntityAsync(tx, sid, entity);
      }
      if (envelope.entities && envelope.entities.length > 0) {
        for (const entity of envelope.entities) {
          await entitiesStore.upsertEntityAsync(tx, sid, { ...entity, syncSeq: entity.syncSeq ?? envelope.seq });
          if (entity.kind === ENTITY_KINDS.WORK_ITEM_DETAIL && isWorkItemDetail(entity.payload)) {
            await workItemsStore.syncFromDetailAsync(tx, sid, entity.payload, ts);
            await workItemsStore.updateThreadProjectionFromSummaryAsync(tx, sid, extractWorkItemSummaryFromDetail(entity.payload), ts);
          }
        }
      }
      if (envelope.tombstones && envelope.tombstones.length > 0) {
        for (const tombstone of envelope.tombstones) {
          if (await applyTombstoneAsync(tx, sid, tombstone)) {
            messagesChanged = true;
          }
        }
      }
    });

    // Phase B: chunked message upserts yielding between rooms and chunks.
    if (envelope.messagesByRoom) {
      let wroteAnyRoom = false;
      for (const [roomKey, msgs] of Object.entries(envelope.messagesByRoom)) {
        const roomId = Number(roomKey);
        if (!Number.isFinite(roomId) || msgs.length === 0) continue;
        if (wroteAnyRoom) {
          await ctx.yieldTurn();
        }
        wroteAnyRoom = true;
        messageRoomKeys.add(String(roomId));
        messagesChanged = true;
        await messagesStore.upsertMessagesAsync(sid, roomId, msgs, {
          hasEarlier: isFullBootstrap ? msgs.length >= earlierThreshold : undefined,
          chunkSize: opts?.chunkSize,
          skipNotify: true,
        });
      }
    }

    // Phase C: mark confirmed-empty rooms on full bootstrap and advance sync_meta only after all chunks commit.
    const nextMeta = await adapter.withTransactionAsync(async (tx) => {
      if (isFullBootstrap && !opts?.preserveCursor && envelope.rooms && envelope.rooms.length > 0) {
        const threadsWithActivity = collectThreadsWithActivity(envelope.threads);
        for (const room of envelope.rooms) {
          if (messageRoomKeys.has(String(room.id))) continue;
          if (!roomHasEnvelopeActivity(room, threadsWithActivity)) {
            const existingMsg = await tx.getFirstAsync(
              "SELECT 1 AS ok FROM messages WHERE server_id = ? AND room_id = ? AND deleted_at IS NULL LIMIT 1",
              [sid, room.id],
            );
            if (!existingMsg) {
              await roomsStore.updateRoomPaginationAsync(tx, sid, room.id, { hasEarlier: false });
            }
          }
        }
      }

      if (opts?.preserveCursor && envelope.reset !== true) {
        const currentRow = await tx.getFirstAsync("SELECT * FROM sync_meta WHERE server_id = ?", [sid]);
        return currentRow
          ? rowToSyncMeta(currentRow)
          : {
              serverId: sid,
              lastSeq: 0,
              bootstrapAt: null,
              schemaVersion: targetVersion,
              serverSchemaEpoch: null,
              etag: null,
              updatedAt: ts,
            };
      }

      const currentRow = await tx.getFirstAsync<{
        last_seq: number;
        bootstrap_at: string | null;
        etag: string | null;
        server_schema_epoch: string | null;
      }>("SELECT last_seq, bootstrap_at, etag, server_schema_epoch FROM sync_meta WHERE server_id = ?", [sid]);
      const currentLastSeq = Number(currentRow?.last_seq ?? 0);
      const currentBootstrapAt = currentRow?.bootstrap_at ?? null;
      const currentEtag = currentRow?.etag ?? null;
      const currentEpoch = currentRow?.server_schema_epoch ?? null;

      const bootstrapAt = envelope.reset === true || currentRow === null || currentBootstrapAt === null ? ts : currentBootstrapAt;
      const nextSeq = envelope.reset === true ? envelope.seq : Math.max(currentLastSeq, envelope.seq);
      const nextEtag = etag !== undefined ? etag : currentEtag;
      return metaStore.upsertSyncMetaAsync(tx, sid, {
        lastSeq: nextSeq,
        bootstrapAt,
        schemaVersion: targetVersion,
        serverSchemaEpoch: envelope.serverSchemaEpoch !== undefined ? envelope.serverSchemaEpoch : currentEpoch,
        etag: nextEtag,
        updatedAt: ts,
      });
    });

    if (messagesChanged) {
      notifyMessagesChanged(sid);
    }

    return nextMeta;
  }

  function hydrateColdState(serverId: string, activeRoomId: number, messageLimit = 50): HydratedMirrorState {
    const sid = assertServerId(serverId);
    return {
      syncMeta: metaStore.getSyncMeta(sid),
      spaces: spacesStore.listSpaces(sid),
      rooms: roomsStore.listRooms(sid),
      agents: agentsStore.listAgents(sid),
      roomMembersByRoom: roomsStore.listAllRoomMembers(sid),
      activeMessages: messagesStore.listMessages(sid, activeRoomId, messageLimit),
      threads: tasksStore.listThreads(sid),
      drafts: draftsStore.listDrafts(sid),
      pendingOutbox: outboxStore.listOutbox(sid, ["pending", "sending", "failed"]),
      entities: entitiesStore.listEntitiesByKind(sid),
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
      getSyncMeta: () => metaStore.getSyncMeta(sid),
      upsertSyncMeta: (patch: Parameters<typeof metaStore.upsertSyncMeta>[1]) => metaStore.upsertSyncMeta(sid, patch),
      listSpaces: () => spacesStore.listSpaces(sid),
      upsertSpaces: (spaces: readonly SpaceView[]) => spacesStore.upsertSpaces(sid, spaces),
      deleteSpace: (id: number) => spacesStore.deleteSpace(sid, id),
      listRooms: () => roomsStore.listRooms(sid),
      getRoom: (roomId: number) => roomsStore.getRoom(sid, roomId),
      upsertRooms: (rooms: readonly RoomRow[]) => roomsStore.upsertRooms(sid, rooms),
      updateRoomPagination: (roomId: number, bounds: Parameters<typeof roomsStore.updateRoomPagination>[2]) =>
        roomsStore.updateRoomPagination(sid, roomId, bounds),
      updateRoomUnread: (roomId: number, unreadCount: number) => roomsStore.updateRoomUnread(sid, roomId, unreadCount),
      deleteRoom: (roomId: number) => roomsStore.deleteRoom(sid, roomId),
      listAgents: () => agentsStore.listAgents(sid),
      getAgent: (agentId: string) => agentsStore.getAgent(sid, agentId),
      upsertAgents: (agents: readonly (Agent | AgentRow | AgentInfoResponse)[], etag?: string | null) =>
        agentsStore.upsertAgents(sid, agents, etag),
      deleteAgent: (agentId: string) => agentsStore.deleteAgent(sid, agentId),
      listRoomMembers: (roomId: number) => roomsStore.listRoomMembers(sid, roomId),
      listAllRoomMembers: () => roomsStore.listAllRoomMembers(sid),
      listMembershipsForAgent: (agentId: string) => roomsStore.listMembershipsForAgent(sid, agentId),
      upsertRoomMember: (roomId: number, member: GroupMemberView) => roomsStore.upsertRoomMember(sid, roomId, member),
      replaceRoomMembers: (roomId: number, members: readonly GroupMemberView[]) => roomsStore.replaceRoomMembers(sid, roomId, members),
      deleteRoomMember: (roomId: number, agentId: string) => roomsStore.deleteRoomMember(sid, roomId, agentId),
      listMessages: (roomId: number, limit?: number, beforeId?: number) => messagesStore.listMessages(sid, roomId, limit, beforeId),
      listOptimisticMessages: () => messagesStore.listOptimisticMessages(sid),
      getMessageByClientId: (clientId: string) => messagesStore.getMessageByClientId(sid, clientId),
      upsertMessages: (roomId: number, messages: readonly MirrorChatMsg[], opts?: { hasEarlier?: boolean; replaceAllForRoom?: boolean }) =>
        messagesStore.upsertMessages(sid, roomId, messages, opts),
      upsertMessagesAsync: (
        roomId: number,
        messages: readonly MirrorChatMsg[],
        opts?: { hasEarlier?: boolean; replaceAllForRoom?: boolean; chunkSize?: number },
      ) => messagesStore.upsertMessagesAsync(sid, roomId, messages, opts),
      insertOptimisticMessage: (roomId: number, clientId: string, msg: Omit<MirrorChatMsg, "id" | "clientId">) =>
        messagesStore.insertOptimisticMessage(sid, roomId, clientId, msg),
      reconcileOptimisticMessage: (roomId: number, clientId: string, serverMsg: MirrorChatMsg) =>
        messagesStore.reconcileOptimisticMessage(sid, roomId, clientId, serverMsg),
      discardOptimisticSend: (roomId: number, clientId: string) => messagesStore.discardOptimisticSend(sid, roomId, clientId),
      deleteMessage: (roomId: number, messageId: number) => messagesStore.deleteMessage(sid, roomId, messageId),
      searchMessages: (query: string, roomIds?: readonly number[]) => searchStore.searchMessages(sid, query, roomIds),
      listThreads: () => tasksStore.listThreads(sid),
      getThread: (id: number) => tasksStore.getThread(sid, id),
      upsertThreads: (threads: readonly ThreadSummary[]) => tasksStore.upsertThreads(sid, threads),
      saveThreadDetail: (id: number, detail: unknown, etag?: string | null, fetchedAt?: string) =>
        tasksStore.saveThreadDetail(sid, id, detail, etag, fetchedAt),
      deleteThread: (id: number) => tasksStore.deleteThread(sid, id),
      saveWorkItemDetail: (detail: WorkItemDetail, etag?: string | null, fetchedAt?: string) =>
        workItemsStore.saveWorkItemDetail(sid, detail, etag, fetchedAt),
      getWorkItemDetail: (threadId: number) => workItemsStore.getWorkItemDetail(sid, threadId),
      deleteWorkItem: (threadId: number) => workItemsStore.deleteWorkItem(sid, threadId),
      listWorkItems: (filter?: WorkItemListFilter) => workItemsStore.listWorkItems(sid, filter),
      listWorkItemAssignments: (threadId: number) => workItemsStore.listWorkItemAssignments(sid, threadId),
      listWorkItemsForAgent: (agentId: string, role?: AssignmentRole) => workItemsStore.listWorkItemsForAgent(sid, agentId, role),
      listWorkItemChecks: (threadId: number) => workItemsStore.listWorkItemChecks(sid, threadId),
      listWorkItemEvidence: (threadId: number) => workItemsStore.listWorkItemEvidence(sid, threadId),
      listWorkItemRelations: (threadId: number) => workItemsStore.listWorkItemRelations(sid, threadId),
      listWorkItemEvents: (threadId: number) => workItemsStore.listWorkItemEvents(sid, threadId),
      getEntity: <T = unknown>(kind: string, entityKey: string) => entitiesStore.getEntity<T>(sid, kind, entityKey),
      listEntitiesByKind: <T = unknown>(kind?: string, roomId?: number) => entitiesStore.listEntitiesByKind<T>(sid, kind, roomId),
      upsertEntity: (entry: Parameters<typeof entitiesStore.upsertEntity>[1]) => entitiesStore.upsertEntity(sid, entry),
      deleteEntity: (kind: string, entityKey: string) => entitiesStore.deleteEntity(sid, kind, entityKey),
      getDraft: (roomId: number) => draftsStore.getDraft(sid, roomId),
      listDrafts: () => draftsStore.listDrafts(sid),
      upsertDraft: (roomId: number, draft: Parameters<typeof draftsStore.upsertDraft>[2]) => draftsStore.upsertDraft(sid, roomId, draft),
      deleteDraft: (roomId: number) => draftsStore.deleteDraft(sid, roomId),
      enqueueOutbox: (item: Parameters<typeof outboxStore.enqueueOutbox>[1]) => outboxStore.enqueueOutbox(sid, item),
      enqueueSendMessageAtomic: (input: Parameters<typeof outboxStore.enqueueSendMessageAtomic>[1]) =>
        outboxStore.enqueueSendMessageAtomic(sid, input),
      listOutbox: (statuses?: readonly OutboxStatus[]) => outboxStore.listOutbox(sid, statuses),
      getNextReadyOutbox: (nowIso?: string) => outboxStore.getNextReadyOutbox(sid, nowIso),
      resetSendingOutbox: () => outboxStore.resetSendingOutbox(sid),
      markOutboxSending: (clientId: string, nowIso?: string) => outboxStore.markOutboxSending(sid, clientId, nowIso),
      markOutboxRetry: (clientId: string, update: Parameters<typeof outboxStore.markOutboxRetry>[2]) =>
        outboxStore.markOutboxRetry(sid, clientId, update),
      markOutboxReview: (clientId: string, update: Parameters<typeof outboxStore.markOutboxReview>[2]) =>
        outboxStore.markOutboxReview(sid, clientId, update),
      updateOutboxPayload: (clientId: string, update: Parameters<typeof outboxStore.updateOutboxPayload>[2]) =>
        outboxStore.updateOutboxPayload(sid, clientId, update),
      removeOutbox: (clientId: string) => outboxStore.removeOutbox(sid, clientId),
      getMediaEntry: (mediaKey: string) => mediaStore.getMediaEntry(sid, mediaKey),
      touchMediaEntry: (mediaKey: string, nowIso?: string) => mediaStore.touchMediaEntry(sid, mediaKey, nowIso),
      upsertMediaEntry: (entry: Parameters<typeof mediaStore.upsertMediaEntry>[1]) => mediaStore.upsertMediaEntry(sid, entry),
      deleteMediaEntry: (mediaKey: string) => mediaStore.deleteMediaEntry(sid, mediaKey),
      clearMediaEntries: () => mediaStore.clearMediaEntries(sid),
      getMediaTotalBytes: () => mediaStore.getMediaTotalBytes(sid),
      listMediaEntries: () => mediaStore.listMediaEntries(sid),
      evictMediaLru: (budgetBytes: number, keepMediaKey?: string) => mediaStore.evictMediaLru(sid, budgetBytes, keepMediaKey),
      applySyncEnvelope: (envelope: SyncEnvelopeInput, etag?: string | null, opts?: ApplySyncEnvelopeOptions) =>
        applySyncEnvelope(sid, envelope, etag, opts),
      applySyncEnvelopeAsync: (envelope: SyncEnvelopeInput, etag?: string | null, opts?: ApplySyncEnvelopeOptions) =>
        applySyncEnvelopeAsync(sid, envelope, etag, opts),
      hydrateColdState: (activeRoomId: number, messageLimit?: number) => hydrateColdState(sid, activeRoomId, messageLimit),
      wipe: () => wipeServer(sid),
    };
  }

  return {
    adapter,
    migration,
    schemaVersion: targetVersion,
    fts5Enabled: migration.fts5Enabled,
    getSyncMeta: metaStore.getSyncMeta,
    upsertSyncMeta: metaStore.upsertSyncMeta,
    listSpaces: spacesStore.listSpaces,
    upsertSpaces: spacesStore.upsertSpaces,
    deleteSpace: spacesStore.deleteSpace,
    listRooms: roomsStore.listRooms,
    getRoom: roomsStore.getRoom,
    upsertRooms: roomsStore.upsertRooms,
    updateRoomPagination: roomsStore.updateRoomPagination,
    updateRoomUnread: roomsStore.updateRoomUnread,
    deleteRoom: roomsStore.deleteRoom,
    listAgents: agentsStore.listAgents,
    getAgent: agentsStore.getAgent,
    upsertAgents: agentsStore.upsertAgents,
    deleteAgent: agentsStore.deleteAgent,
    listRoomMembers: roomsStore.listRoomMembers,
    listAllRoomMembers: roomsStore.listAllRoomMembers,
    listMembershipsForAgent: roomsStore.listMembershipsForAgent,
    upsertRoomMember: roomsStore.upsertRoomMember,
    replaceRoomMembers: roomsStore.replaceRoomMembers,
    deleteRoomMember: roomsStore.deleteRoomMember,
    listMessages: messagesStore.listMessages,
    listOptimisticMessages: messagesStore.listOptimisticMessages,
    getMessageByClientId: messagesStore.getMessageByClientId,
    upsertMessages: messagesStore.upsertMessages,
    upsertMessagesAsync: messagesStore.upsertMessagesAsync,
    insertOptimisticMessage: messagesStore.insertOptimisticMessage,
    reconcileOptimisticMessage: messagesStore.reconcileOptimisticMessage,
    discardOptimisticSend: messagesStore.discardOptimisticSend,
    deleteMessage: messagesStore.deleteMessage,
    searchMessages: searchStore.searchMessages,
    subscribeMessages,
    listThreads: tasksStore.listThreads,
    getThread: tasksStore.getThread,
    upsertThreads: tasksStore.upsertThreads,
    saveThreadDetail: tasksStore.saveThreadDetail,
    deleteThread: tasksStore.deleteThread,
    saveWorkItemDetail: workItemsStore.saveWorkItemDetail,
    getWorkItemDetail: workItemsStore.getWorkItemDetail,
    deleteWorkItem: workItemsStore.deleteWorkItem,
    listWorkItems: workItemsStore.listWorkItems,
    listWorkItemAssignments: workItemsStore.listWorkItemAssignments,
    listWorkItemsForAgent: workItemsStore.listWorkItemsForAgent,
    listWorkItemChecks: workItemsStore.listWorkItemChecks,
    listWorkItemEvidence: workItemsStore.listWorkItemEvidence,
    listWorkItemRelations: workItemsStore.listWorkItemRelations,
    listWorkItemEvents: workItemsStore.listWorkItemEvents,
    getEntity: entitiesStore.getEntity,
    listEntitiesByKind: entitiesStore.listEntitiesByKind,
    upsertEntity: entitiesStore.upsertEntity,
    deleteEntity: entitiesStore.deleteEntity,
    getDraft: draftsStore.getDraft,
    listDrafts: draftsStore.listDrafts,
    upsertDraft: draftsStore.upsertDraft,
    deleteDraft: draftsStore.deleteDraft,
    enqueueOutbox: outboxStore.enqueueOutbox,
    enqueueSendMessageAtomic: outboxStore.enqueueSendMessageAtomic,
    listOutbox: outboxStore.listOutbox,
    getNextReadyOutbox: outboxStore.getNextReadyOutbox,
    resetSendingOutbox: outboxStore.resetSendingOutbox,
    markOutboxSending: outboxStore.markOutboxSending,
    markOutboxRetry: outboxStore.markOutboxRetry,
    markOutboxReview: outboxStore.markOutboxReview,
    updateOutboxPayload: outboxStore.updateOutboxPayload,
    removeOutbox: outboxStore.removeOutbox,
    getMediaEntry: mediaStore.getMediaEntry,
    touchMediaEntry: mediaStore.touchMediaEntry,
    upsertMediaEntry: mediaStore.upsertMediaEntry,
    deleteMediaEntry: mediaStore.deleteMediaEntry,
    clearMediaEntries: mediaStore.clearMediaEntries,
    getMediaTotalBytes: mediaStore.getMediaTotalBytes,
    listMediaEntries: mediaStore.listMediaEntries,
    evictMediaLru: mediaStore.evictMediaLru,
    applySyncEnvelope,
    applySyncEnvelopeAsync,
    hydrateColdState,
    wipeServer,
    forServer,
  };
}

export type MirrorDb = ReturnType<typeof createMirrorDb>;
export type ScopedMirrorDb = ReturnType<MirrorDb["forServer"]>;
