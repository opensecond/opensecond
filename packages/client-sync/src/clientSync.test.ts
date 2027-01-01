import { describe, expect, it, vi } from "vitest";
import { createNodeSqliteAdapter } from "../test/nodeSqliteAdapter";
import {
  createMirrorDb,
  DEFAULT_METADATA_FRESH_TTL_MS,
  deriveServerId,
  ENTITY_KINDS,
  isMetadataFresh,
  MESSAGES_FTS_TABLE,
  MIRROR_SCHEMA_VERSION,
  MIRROR_TABLES,
  planStage2RoomBatches,
  resolveNetworkPrefetchBudget,
  SERVER_SYNCED_TABLES,
  STAGE1_ROOMS_LIMIT,
  STAGE1_ROOMS_LIMIT_CELLULAR,
  STAGE1_ROOMS_LIMIT_SLOW,
  type MirrorRoomRecord,
  type MirrorThreadRecord,
  type SqliteAdapter,
} from "./index";

function makeRoomRecord(overrides: Partial<MirrorRoomRecord> & { id: number }): MirrorRoomRecord {
  return {
    serverId: "machine:test",
    spaceId: 1,
    parentId: null,
    taskId: null,
    name: `Room ${overrides.id}`,
    kind: "ongoing",
    visibility: "public",
    archived: false,
    starred: false,
    unreadCount: 0,
    needsCount: 0,
    lastMessageId: null,
    lastMessagePreview: null,
    lastMessageAt: null,
    lastMine: false,
    leadAgentId: null,
    groupBrief: null,
    groupBriefVersion: 0,
    groupBriefUpdatedBy: null,
    notificationMode: null,
    oldestLoadedMsgId: null,
    newestLoadedMsgId: null,
    hasEarlier: true,
    data: {
      id: overrides.id,
      name: `Room ${overrides.id}`,
      active: !overrides.archived,
      busy: false,
      needs: overrides.needsCount ?? 0,
      project: null,
      unread: overrides.unreadCount ?? 0,
    },
    updatedAt: "2026-12-25T10:00:00Z",
    deletedAt: null,
    ...overrides,
  };
}

describe("@opensecond/client-sync", () => {
  it("applies tuning pragmas and builds FTS5 index with backfill, triggers, and integrity check", () => {
    const adapter = createNodeSqliteAdapter(":memory:");

    // Simulate a pre-FTS5 database containing messages before upgrading schema in place.
    adapter.execSync(`
      CREATE TABLE messages (
        server_id         TEXT NOT NULL,
        room_id           INTEGER NOT NULL,
        id                INTEGER NOT NULL,
        client_id         TEXT,
        sender_kind       TEXT NOT NULL,
        sender_id         TEXT,
        agent_id          TEXT,
        author_name       TEXT,
        body_text         TEXT NOT NULL DEFAULT '',
        blocks_json       TEXT NOT NULL DEFAULT '[]',
        reply_to_id       INTEGER,
        is_guest_authored INTEGER NOT NULL DEFAULT 0,
        created_at        TEXT NOT NULL,
        updated_at        TEXT NOT NULL,
        deleted_at        TEXT,
        PRIMARY KEY (server_id, room_id, id)
      );
      INSERT INTO messages (server_id, room_id, id, sender_kind, body_text, blocks_json, created_at, updated_at)
      VALUES ('s1', 1, 1, 'owner', 'Legacy vendor agreement alpha', '{}', '2026-12-25T08:00:00Z', '2026-12-25T08:00:00Z');
    `);

    const db = createMirrorDb(adapter, { targetVersion: MIRROR_SCHEMA_VERSION });
    expect(db.fts5Enabled).toBe(true);
    expect(db.migration.fts5Enabled).toBe(true);

    expect(Number(adapter.getFirstSync<{ temp_store: number }>("PRAGMA temp_store")?.temp_store)).toBe(2); // MEMORY
    expect(Number(adapter.getFirstSync<{ cache_size: number }>("PRAGMA cache_size")?.cache_size)).toBe(-16000);
    expect(Number(adapter.getFirstSync<{ foreign_keys: number }>("PRAGMA foreign_keys")?.foreign_keys)).toBe(1);
    expect(Number(adapter.getFirstSync<{ synchronous: number }>("PRAGMA synchronous")?.synchronous)).toBe(1);

    const baseTables = adapter
      .getAllSync<{ name: string }>(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'messages_fts%'",
      )
      .map((r) => r.name)
      .sort();
    expect(MIRROR_SCHEMA_VERSION).toBe(3);
    expect(MIRROR_TABLES).toHaveLength(11);
    expect(SERVER_SYNCED_TABLES).toHaveLength(7);
    expect(baseTables).toEqual([...MIRROR_TABLES].sort());
    expect(baseTables.some((name) => name.startsWith("work_item_"))).toBe(false);
    expect(
      adapter.getFirstSync<{ name: string }>("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?", [MESSAGES_FTS_TABLE]),
    ).not.toBeNull();

    // Backfilled legacy row is searchable via FTS5 immediately.
    expect(db.searchMessages("s1", "legacy vendor").get(1)?.messageId).toBe(1);

    // Insert trigger + update trigger + delete trigger + prefix match + punctuation filter.
    db.upsertMessages("s1", 1, [
      { id: 2, text: "Quarterly budget projection 100%_final", mine: false, at: "2026-12-25T09:00:00Z", time: "9:00" },
      { id: 3, text: "Soft deleted budget note", mine: false, at: "2026-12-25T09:01:00Z", time: "9:01" },
    ]);
    db.upsertMessages("s1", 2, [
      { id: 20, text: "Quarterly budget projection 1000Xfinal", mine: false, at: "2026-12-25T09:02:00Z", time: "9:02" },
    ]);
    adapter.runSync("UPDATE messages SET deleted_at = '2026-12-25T09:05:00Z' WHERE server_id = 's1' AND room_id = 1 AND id = 3");

    expect(db.searchMessages("s1", "proj").get(1)?.messageId).toBe(2);
    expect([...db.searchMessages("s1", "100%_final").keys()]).toEqual([1]);

    // Update body_text removes old term and indexes new term.
    db.upsertMessages("s1", 1, [{ id: 2, text: "Revised timeline memo", mine: false, at: "2026-12-25T09:00:00Z", time: "9:00" }]);
    expect(db.searchMessages("s1", "quarterly").get(1)).toBeUndefined();
    expect(db.searchMessages("s1", "timeline").get(1)?.messageId).toBe(2);

    // Delete removes row from FTS5 index cleanly.
    db.deleteMessage("s1", 1, 2);
    expect(db.searchMessages("s1", "timeline").size).toBe(0);

    // FTS5 integrity check passes.
    expect(() => adapter.execSync("INSERT INTO messages_fts(messages_fts) VALUES('integrity-check');")).not.toThrow();
    adapter.closeSync();
  });

  it("falls back cleanly to LIKE search when FTS5 is unavailable", () => {
    const raw = createNodeSqliteAdapter(":memory:");
    const noFtsAdapter: SqliteAdapter = {
      ...raw,
      execSync(sql: string) {
        if (sql.includes("USING fts5")) {
          throw new Error("no such module: fts5");
        }
        raw.execSync(sql);
      },
    };
    const db = createMirrorDb(noFtsAdapter);
    expect(db.fts5Enabled).toBe(false);
    expect(db.migration.fts5Enabled).toBe(false);
    db.upsertMessages("s1", 4, [{ id: 1, text: "Offline fallback match 100%_ok", mine: true, at: "2026-12-25T10:00:00Z", time: "now" }]);
    expect(db.searchMessages("s1", "fallback match").get(4)?.messageId).toBe(1);
    expect(db.searchMessages("s1", "100%_ok").get(4)?.messageId).toBe(1);
    raw.closeSync();
  });

  it("preserves ChatFile width, height, and thumbhash metadata across messages, sync envelopes, drafts, and cold hydration", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter, { yieldTurn: () => Promise.resolve() });
    const sid = "machine:media";

    const imageFile = {
      name: "diagram.png",
      url: "/uploads/diagram.png",
      kind: "image" as const,
      path: "diagram.png",
      width: 1280,
      height: 720,
      thumbhash: "1QcSHQRnh493V4dIh4eXh1h4kJUI",
    };

    await db.applySyncEnvelopeAsync(
      sid,
      {
        seq: 12,
        rooms: [{ id: 1, name: "Design", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }],
        messagesByRoom: {
          "1": [
            {
              id: 50,
              text: "Latest mockup",
              mine: false,
              at: "2026-12-25T10:00:00Z",
              time: "10:00",
              files: [imageFile],
            },
          ],
        },
      },
      'W/"sync-12"',
      { isBootstrap: true, messagesPerRoom: 25 },
    );

    db.upsertDraft(sid, 1, { text: "Draft with image", quotes: [], attachments: [imageFile] });
    const hydrated = db.hydrateColdState(sid, 1, 25);
    expect(hydrated.activeMessages[0]?.files?.[0]).toEqual(imageFile);
    expect(hydrated.drafts[0]?.attachments[0]).toEqual(imageFile);
    adapter.closeSync();
  });

  it("chunks async bulk writes, yields between chunks, honors messagesPerRoom for hasEarlier, and commits sync_meta last", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const yieldSpy = vi.fn(() => Promise.resolve());
    const db = createMirrorDb(adapter, { bulkWriteChunkSize: 10, yieldTurn: yieldSpy });
    const sid = "machine:chunked";

    const messages = Array.from({ length: 25 }, (_, idx) => ({
      id: idx + 1,
      text: `Message ${idx + 1}`,
      mine: idx % 2 === 0,
      at: `2026-12-25T10:00:${String(idx).padStart(2, "0")}Z`,
      time: "10:00",
    }));

    const meta = await db.applySyncEnvelopeAsync(
      sid,
      {
        seq: 30,
        rooms: [{ id: 7, name: "Busy Room", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }],
        messagesByRoom: { "7": messages },
      },
      'W/"sync-30"',
      { isBootstrap: true, messagesPerRoom: 25 },
    );

    expect(yieldSpy).toHaveBeenCalledTimes(2); // 25 rows / 10 per chunk = 3 chunks -> 2 yields
    expect(meta.lastSeq).toBe(30);
    expect(db.listMessages(sid, 7, 50)).toHaveLength(25);
    expect(db.getRoom(sid, 7)?.hasEarlier).toBe(true);

    // Fewer than messagesPerRoom marks hasEarlier = false.
    await db.applySyncEnvelopeAsync(
      sid,
      {
        seq: 31,
        rooms: [{ id: 8, name: "Short Room", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }],
        messagesByRoom: { "8": messages.slice(0, 5) },
      },
      'W/"sync-31"',
      { isBootstrap: true, messagesPerRoom: 25 },
    );
    expect(db.getRoom(sid, 8)?.hasEarlier).toBe(false);
    adapter.closeSync();
  });

  it("plans Stage-2 batches, resolves network prefetch budgets, checks metadata freshness, and derives server IDs", () => {
    const rooms: MirrorRoomRecord[] = [
      makeRoomRecord({ id: 1, lastMessageId: 10, lastMessageAt: "2026-12-25T12:00:00Z" }),
      makeRoomRecord({ id: 2, lastMessageId: 20, lastMessageAt: "2026-12-25T11:50:00Z" }),
      makeRoomRecord({ id: 3, lastMessageId: 30, lastMessageAt: "2026-12-25T11:40:00Z" }),
      makeRoomRecord({ id: 4, archived: true, lastMessageId: 40, lastMessageAt: "2026-12-25T12:10:00Z" }),
      makeRoomRecord({ id: 5 }), // empty room with no activity
      makeRoomRecord({ id: 6, lastMessageId: 60, lastMessageAt: "2026-12-25T11:30:00Z" }),
    ];
    const threads: MirrorThreadRecord[] = [
      {
        serverId: "machine:test",
        id: 7,
        roomId: 7,
        spaceId: 1,
        parentRoomId: 1,
        title: "Active thread",
        status: "working",
        phase: null,
        urgencyTier: null,
        assigneeAgentId: null,
        needsYou: true,
        summary: {
          id: 7,
          handle: "thread-7",
          title: "Active thread",
          status: "working",
          statusLabel: "Working",
          statusSummary: "",
          surface: "default",
          threadGroup: "working",
          threadState: "running",
          activity: "idle",
          channelId: 1,
          spaceId: 1,
          replies: 2,
          lastAt: "2026-12-25T11:45:00Z",
          createdAt: "2026-12-25T10:00:00Z",
          updatedAt: "2026-12-25T11:45:00Z",
        },
        detailJson: null,
        etag: null,
        detailFetchedAt: null,
        updatedAt: "2026-12-25T11:45:00Z",
        deletedAt: null,
      },
    ];
    expect(
      planStage2RoomBatches({
        rooms,
        threads,
        hydratedRoomIds: new Set([1]),
        maxRooms: 10,
        batchSize: 2,
      }),
    ).toEqual([
      [2, 7],
      [3, 6],
    ]);

    expect(STAGE1_ROOMS_LIMIT).toBe(8);
    expect(STAGE1_ROOMS_LIMIT_CELLULAR).toBe(3);
    expect(STAGE1_ROOMS_LIMIT_SLOW).toBe(2);

    expect(resolveNetworkPrefetchBudget({ isCellular: true, rttMs: 450 })).toMatchObject({
      tier: "slow",
      prefetchThumbnails: false,
      maxThumbnailCount: 0,
      stage1RoomsLimit: 2,
      prefetchMetadataNPlusOne: false,
    });
    expect(resolveNetworkPrefetchBudget({ isCellular: true, rttMs: 120 })).toMatchObject({
      tier: "cellular",
      prefetchThumbnails: true,
      maxThumbnailCount: 6,
      maxPrefetchRooms: 12,
      stage1RoomsLimit: 3,
      prefetchMetadataNPlusOne: false,
    });
    expect(resolveNetworkPrefetchBudget({ isCellular: false, rttMs: 40 })).toMatchObject({
      tier: "fast",
      prefetchThumbnails: true,
      stage1RoomsLimit: 8,
      prefetchMetadataNPlusOne: true,
    });

    const nowMs = Date.parse("2026-12-25T12:00:00Z");
    expect(isMetadataFresh("2026-12-25T11:57:00Z", nowMs, DEFAULT_METADATA_FRESH_TTL_MS)).toBe(true);
    expect(isMetadataFresh("2026-12-25T11:50:00Z", nowMs, DEFAULT_METADATA_FRESH_TTL_MS)).toBe(false);

    expect(deriveServerId({ machineId: "abc" })).toBe("machine:abc");
    expect(deriveServerId({ serverUrl: "https://Home.Example.com/", slot: "fallback" })).toBe(
      "opensecond.fallback.https://home.example.com",
    );
  });

  it("leaves sync_meta untouched when preserveCursor is true in both sync and async writers", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter, { yieldTurn: () => Promise.resolve() });
    const historyEnvelope = {
      seq: 103,
      messagesByRoom: {
        "2": [{ id: 200, text: "Stage 2 history", mine: false, at: "2026-12-25T10:05:00Z", time: "10:05" }],
      },
    };
    const bootstrapEnvelope = {
      seq: 100,
      serverSchemaEpoch: "epoch-1",
      serverTime: "2026-12-25T10:00:00Z",
      rooms: [
        { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 },
        { id: 2, name: "Second", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 },
      ],
    };

    // Sync writer with existing sync_meta.
    const syncSid = "machine:preserve-sync";
    const syncInitial = db.applySyncEnvelope(syncSid, bootstrapEnvelope, 'W/"sync-100"', { isBootstrap: true });
    const syncAfter = db.applySyncEnvelope(syncSid, historyEnvelope, 'W/"sync-103"', {
      isBootstrap: true,
      messagesPerRoom: 30,
      preserveCursor: true,
    });
    expect(db.listMessages(syncSid, 2).map((m) => m.id)).toEqual([200]);
    expect(syncAfter).toEqual(syncInitial);
    expect(db.getSyncMeta(syncSid)).toEqual({
      ...syncInitial,
      lastSeq: 100,
      etag: 'W/"sync-100"',
      serverSchemaEpoch: "epoch-1",
    });

    // Async writer with existing sync_meta.
    const asyncSid = "machine:preserve-async";
    const asyncInitial = await db.applySyncEnvelopeAsync(asyncSid, bootstrapEnvelope, 'W/"sync-100"', { isBootstrap: true });
    const asyncAfter = await db.applySyncEnvelopeAsync(asyncSid, historyEnvelope, 'W/"sync-103"', {
      isBootstrap: true,
      messagesPerRoom: 30,
      preserveCursor: true,
    });
    expect(db.listMessages(asyncSid, 2).map((m) => m.id)).toEqual([200]);
    expect(asyncAfter).toEqual(asyncInitial);
    expect(db.getSyncMeta(asyncSid)).toEqual({
      ...asyncInitial,
      lastSeq: 100,
      etag: 'W/"sync-100"',
      serverSchemaEpoch: "epoch-1",
    });

    // Sync and async writers on empty DB leave sync_meta null.
    const emptySyncSid = "machine:preserve-empty-sync";
    const emptySyncMeta = db.applySyncEnvelope(emptySyncSid, historyEnvelope, 'W/"sync-103"', {
      isBootstrap: true,
      messagesPerRoom: 30,
      preserveCursor: true,
    });
    expect(db.listMessages(emptySyncSid, 2).map((m) => m.id)).toEqual([200]);
    expect(emptySyncMeta).toMatchObject({ lastSeq: 0, bootstrapAt: null, etag: null, serverSchemaEpoch: null });
    expect(db.getSyncMeta(emptySyncSid)).toBeNull();

    const emptyAsyncSid = "machine:preserve-empty-async";
    const emptyAsyncMeta = await db.applySyncEnvelopeAsync(emptyAsyncSid, historyEnvelope, 'W/"sync-103"', {
      isBootstrap: true,
      messagesPerRoom: 30,
      preserveCursor: true,
    });
    expect(db.listMessages(emptyAsyncSid, 2).map((m) => m.id)).toEqual([200]);
    expect(emptyAsyncMeta).toMatchObject({ lastSeq: 0, bootstrapAt: null, etag: null, serverSchemaEpoch: null });
    expect(db.getSyncMeta(emptyAsyncSid)).toBeNull();

    adapter.closeSync();
  });

  it("ingests folded Wave 2 summaries without overwriting full AGENT_INFO/GROUP_INFO/PINNED_MESSAGES and preserves cursor", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter, { now: () => "2026-12-25T12:00:00.000Z" });
    const fullAgentInfo = { id: "helper-1", name: "Helper", instructions: "Full instructions" };
    const fullGroupInfo = { room: 14, name: "Ops", brief: "Full brief", members: [] };
    const fullPins = [{ id: 901, text: "Pinned note" }];

    for (const sid of ["machine:wave2-sync", "machine:wave2-async"] as const) {
      db.applySyncEnvelope(sid, { seq: 50, reset: true }, 'W/"base-50"', { isBootstrap: true });
      db.upsertEntity(sid, { kind: ENTITY_KINDS.AGENT_INFO, entityKey: "helper-1", payload: fullAgentInfo });
      db.upsertEntity(sid, { kind: ENTITY_KINDS.GROUP_INFO, entityKey: "14", roomId: 14, payload: fullGroupInfo });
      db.upsertEntity(sid, { kind: ENTITY_KINDS.PINNED_MESSAGES, entityKey: "14", roomId: 14, payload: fullPins });

      const summaryEnvelope = {
        seq: 55,
        agentSummaries: [
          {
            agentId: "helper-1",
            name: "Helper",
            enabled: true,
            availabilityStatus: "active" as const,
            principalKind: "internal_specialist" as const,
            homeSpaceId: 1,
            role: "Analyst",
            modelLabel: "Auto",
            capabilities: ["tool:search"],
            pendingApprovals: 2,
          },
        ],
        groupSummaries: [
          {
            roomId: 14,
            memberCount: 2,
            agentCount: 1,
            briefPreview: "Compact preview",
            briefVersion: 3,
          },
        ],
        roomContexts: {
          "14": {
            usedTokens: 1_200,
            maxTokens: 200_000,
            percent: 1,
            estimated: false,
            updatedAt: "2026-12-25T12:00:00.000Z",
          },
        },
        pinnedCounts: { "14": 4 },
        roomNotifications: { "14": { mode: "muted" as const } },
      };

      const meta =
        sid === "machine:wave2-sync"
          ? db.applySyncEnvelope(sid, summaryEnvelope, 'W/"sum-55"', { preserveCursor: true })
          : await db.applySyncEnvelopeAsync(sid, summaryEnvelope, 'W/"sum-55"', { preserveCursor: true });

      expect(meta.lastSeq).toBe(50);
      expect(meta.etag).toBe('W/"base-50"');
      expect(db.getEntity(sid, ENTITY_KINDS.AGENT_INFO, "helper-1")?.payload).toEqual(fullAgentInfo);
      expect(db.getEntity(sid, ENTITY_KINDS.GROUP_INFO, "14")?.payload).toEqual(fullGroupInfo);
      expect(db.getEntity(sid, ENTITY_KINDS.PINNED_MESSAGES, "14")?.payload).toEqual(fullPins);
      expect(db.getEntity(sid, ENTITY_KINDS.AGENT_SUMMARY, "helper-1")?.payload).toMatchObject({ agentId: "helper-1", role: "Analyst" });
      expect(db.getEntity(sid, ENTITY_KINDS.GROUP_SUMMARY, "14")?.payload).toMatchObject({ roomId: 14, briefPreview: "Compact preview" });
      expect(db.getEntity(sid, ENTITY_KINDS.ROOM_CONTEXT, "14")?.payload).toMatchObject({ usedTokens: 1_200 });
      expect(db.getEntity(sid, ENTITY_KINDS.PINNED_COUNT, "14")?.payload).toBe(4);
      expect(db.getEntity(sid, ENTITY_KINDS.ROOM_NOTIFICATIONS, "14")?.payload).toEqual({ mode: "muted" });
    }

    adapter.closeSync();
  });

  it("clears media_cache entries per server without affecting other servers or rooms", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);

    db.upsertRooms("s-a", [{ id: 1, name: "Alpha", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }]);
    db.upsertMediaEntry("s-a", { mediaKey: "/uploads/1.png", localPath: "media/a/1.png", mimeType: "image/png", byteSize: 100 });
    db.upsertMediaEntry("s-a", { mediaKey: "/uploads/2.png", localPath: "media/a/2.png", mimeType: "image/png", byteSize: 200 });
    db.upsertMediaEntry("s-b", { mediaKey: "/uploads/1.png", localPath: "media/b/1.png", mimeType: "image/png", byteSize: 300 });

    db.clearMediaEntries("s-a");
    expect(db.listMediaEntries("s-a")).toEqual([]);
    expect(db.getMediaTotalBytes("s-a")).toBe(0);
    expect(db.listRooms("s-a")).toHaveLength(1);
    expect(db.getMediaTotalBytes("s-b")).toBe(300);

    adapter.closeSync();
  });

  it("keeps rooms.unread_count and data_json.unread synchronized on updateRoomUnread", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);
    const sid = "machine:unread-sync";
    db.upsertRooms(sid, [
      { id: 7, name: "General", active: true, busy: false, needs: 0, project: null, unread: 5, space: 1, kind: "ongoing" },
    ]);
    expect(db.getRoom(sid, 7)?.unreadCount).toBe(5);
    expect(db.getRoom(sid, 7)?.data.unread).toBe(5);

    db.updateRoomUnread(sid, 7, 0);
    expect(db.getRoom(sid, 7)?.unreadCount).toBe(0);
    expect(db.getRoom(sid, 7)?.data.unread).toBe(0);

    db.updateRoomUnread(sid, 7, 2);
    expect(db.getRoom(sid, 7)?.unreadCount).toBe(2);
    expect(db.getRoom(sid, 7)?.data.unread).toBe(2);

    // Raw column divergence is still normalized by rowToRoom.
    adapter.runSync("UPDATE rooms SET unread_count = 0 WHERE server_id = ? AND id = ?", [sid, 7]);
    expect(db.getRoom(sid, 7)?.unreadCount).toBe(0);
    expect(db.getRoom(sid, 7)?.data.unread).toBe(0);

    adapter.closeSync();
  });

  it("upgrades v2 mirror databases to v3 by dropping legacy work_item_* tables while preserving local drafts, outbox, and media_cache", () => {
    const adapter = createNodeSqliteAdapter(":memory:");

    // Seed a simulated v2 database with legacy work_item_* tables, v2 threads columns, and local user state.
    adapter.execSync(`
      CREATE TABLE sync_meta (
        server_id TEXT PRIMARY KEY,
        last_seq INTEGER NOT NULL DEFAULT 0,
        bootstrap_at TEXT,
        schema_version INTEGER NOT NULL,
        server_schema_epoch TEXT,
        etag TEXT,
        updated_at TEXT NOT NULL
      );
      CREATE TABLE threads (
        server_id TEXT NOT NULL,
        id INTEGER NOT NULL,
        task_id INTEGER,
        work_stage TEXT,
        title TEXT NOT NULL,
        status TEXT NOT NULL,
        summary_json TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        PRIMARY KEY (server_id, id)
      );
      CREATE TABLE work_item_assignments (server_id TEXT, thread_id INTEGER, id INTEGER);
      CREATE TABLE work_item_checks (server_id TEXT, thread_id INTEGER, id INTEGER);
      CREATE TABLE work_item_evidence (server_id TEXT, thread_id INTEGER, id INTEGER);
      CREATE TABLE work_item_relations (server_id TEXT, thread_id INTEGER, id INTEGER);
      CREATE TABLE work_item_events (server_id TEXT, thread_id INTEGER, id INTEGER);
      CREATE TABLE drafts (
        server_id TEXT NOT NULL,
        room_id INTEGER NOT NULL,
        text TEXT NOT NULL DEFAULT '',
        quotes_json TEXT NOT NULL DEFAULT '[]',
        attachments_json TEXT NOT NULL DEFAULT '[]',
        updated_at TEXT NOT NULL,
        PRIMARY KEY (server_id, room_id)
      );
      CREATE TABLE outbox (
        server_id TEXT NOT NULL,
        client_id TEXT NOT NULL,
        kind TEXT NOT NULL,
        room_id INTEGER,
        target_id TEXT,
        payload_json TEXT NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('pending', 'sending', 'failed', 'review')),
        attempts INTEGER NOT NULL DEFAULT 0,
        next_retry_at TEXT,
        last_error TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        PRIMARY KEY (server_id, client_id)
      );
      CREATE TABLE media_cache (
        server_id TEXT NOT NULL,
        media_key TEXT NOT NULL,
        local_path TEXT NOT NULL,
        mime_type TEXT NOT NULL,
        width INTEGER,
        height INTEGER,
        byte_size INTEGER NOT NULL,
        etag TEXT,
        last_accessed_at TEXT NOT NULL,
        created_at TEXT NOT NULL,
        PRIMARY KEY (server_id, media_key)
      );
      INSERT INTO sync_meta (server_id, last_seq, bootstrap_at, schema_version, etag, updated_at)
      VALUES ('s-v2', 42, '2026-12-20T00:00:00Z', 2, 'W/"v2"', '2026-12-20T00:00:00Z');
      INSERT INTO drafts (server_id, room_id, text, updated_at)
      VALUES ('s-v2', 3, 'Unsent draft survives upgrade', '2026-12-20T00:00:00Z');
      INSERT INTO outbox (server_id, client_id, kind, room_id, payload_json, status, created_at, updated_at)
      VALUES ('s-v2', 'cid-1', 'send_message', 3, '{"text":"queued"}', 'pending', '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z');
      INSERT INTO media_cache (server_id, media_key, local_path, mime_type, byte_size, last_accessed_at, created_at)
      VALUES ('s-v2', '/uploads/a.png', 'media/a.png', 'image/png', 512, '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z');
    `);

    const db = createMirrorDb(adapter, { now: () => "2026-12-26T00:00:00.000Z" });
    expect(db.migration.upgraded).toBe(true);
    expect(db.migration.rebootstrapRequired).toBe(true);
    expect(db.migration.previousVersions).toEqual([2]);
    expect(db.migration.schemaVersion).toBe(3);

    const tables = adapter
      .getAllSync<{ name: string }>(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'messages_fts%'",
      )
      .map((r) => r.name)
      .sort();
    expect(tables).toEqual([...MIRROR_TABLES].sort());
    expect(tables).toHaveLength(11);

    const threadCols = adapter.getAllSync<{ name: string }>("PRAGMA table_info(threads)").map((c) => c.name);
    expect(threadCols).not.toContain("task_id");
    expect(threadCols).not.toContain("work_stage");

    // Local user tables survive upgrade losslessly while sync cursor resets for clean rebootstrap.
    expect(db.getSyncMeta("s-v2")).toMatchObject({ lastSeq: 0, bootstrapAt: null, schemaVersion: 3, etag: null });
    expect(db.getDraft("s-v2", 3)?.text).toBe("Unsent draft survives upgrade");
    expect(db.listOutbox("s-v2").map((o) => o.clientId)).toEqual(["cid-1"]);
    expect(db.getMediaEntry("s-v2", "/uploads/a.png")?.localPath).toBe("media/a.png");

    // Pure Core threads CRUD and generic extension entities_cache both work on v3.
    db.upsertThreads("s-v2", [
      {
        id: 101,
        handle: "thread-101",
        title: "Bounded thread",
        status: "active",
        statusLabel: "Active",
        statusSummary: "",
        surface: "default",
        threadGroup: "working",
        threadState: "running",
        activity: "running",
        channelId: 3,
        spaceId: 1,
        createdAt: "2026-12-26T00:00:00.000Z",
        updatedAt: "2026-12-26T00:00:00.000Z",
      },
    ]);
    expect(db.getThread("s-v2", 101)?.title).toBe("Bounded thread");
    expect(db.listThreads("s-v2")).toHaveLength(1);
    db.deleteThread("s-v2", 101);
    expect(db.getThread("s-v2", 101)).toBeNull();

    db.upsertEntity("s-v2", { kind: "tasks:item", entityKey: "T-1", roomId: 3, payload: { id: 1, title: "Ext record" } });
    expect(db.getEntity<{ id: number; title: string }>("s-v2", "tasks:item", "T-1")?.payload).toEqual({
      id: 1,
      title: "Ext record",
    });
    expect(db.listEntitiesByKind("s-v2", "tasks:item")).toHaveLength(1);
    db.deleteEntity("s-v2", "tasks:item", "T-1");
    expect(db.getEntity("s-v2", "tasks:item", "T-1")).toBeNull();

    adapter.closeSync();
  });
});
