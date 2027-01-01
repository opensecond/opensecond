import { describe, expect, it, vi } from "vitest";
import { createTasksMirrorStore } from "@opensecond/ext-tasks/mirror";
import type { AgentInfoResponse, GroupMemberView, RoomRow, SpaceView } from "@/api";
import { createNodeSqliteAdapter } from "./nodeSqliteAdapter";
import {
  assertServerId,
  createMirrorDb,
  deriveServerId,
  ENTITY_KINDS,
  MESSAGES_FTS_TABLE,
  MIRROR_SCHEMA_VERSION,
  MIRROR_TABLES,
  safeMirrorJson,
  serverIdHash,
  stripForbiddenSecrets,
} from "./index";

function sampleSpace(id = 1, name = "Personal"): SpaceView {
  return { id, name, kind: id === 1 ? "personal" : "shared", personal: id === 1, createdAt: "2026-12-24T10:00:00Z" };
}

function sampleRoom(id = 10, name = "General", space = 1): RoomRow {
  return {
    id,
    name,
    space,
    kind: "ongoing",
    visibility: "public",
    active: true,
    busy: false,
    needs: 0,
    project: null,
    unread: 2,
    groupBrief: "Ship cleanly",
    groupBriefVersion: 3,
    groupBriefUpdatedBy: "owner",
    leadAgentId: "lead-agent",
  };
}

function sampleAgentInfo(id = "lead-agent", name = "Planner", homeSpaceId = 1): AgentInfoResponse {
  return {
    id,
    name,
    role: "Lead Architect",
    instructions: "Keep plans concise",
    homeSpaceId,
    homeSpaceName: "Personal",
    principal: "owner",
    principalKind: "internal_specialist",
    active: true,
    availabilityStatus: "active",
    dmRoomId: 42,
    notifications: "important",
    counts: { media: 3, memory: 7, starred: 1, threads: 4 },
    appsTools: { count: 2, items: [] },
    approvalsLimits: {
      escalationPolicy: "direct_owner",
      exemptionsCount: 0,
      maxConcurrentThreads: 4,
      pendingApprovals: 1,
      summary: "4 threads",
      workerShell: true,
    },
    modelCompute: { brain: null, defaultModel: "claude-sonnet", defaultProvider: "claude", label: "claude-sonnet" },
    monthlyLimit: { brake: "ok", limitCents: 2500, periodMonth: "2026-12", reservedCents: 0, spentCents: 410, utilizationPct: 16 },
    groupsInCommon: [],
    availableGroups: [],
  };
}

function sampleMember(agentId = "guest-agent", isGuest = true): GroupMemberView {
  return {
    agentId,
    name: "Guest Analyst",
    role: "Researcher",
    homeSpaceId: 2,
    homeSpaceName: "Research",
    isGuest,
    isLead: false,
    joinedAt: "2026-12-24T10:00:00Z",
    mode: "mention",
    principalKind: "internal_specialist",
    scopeRole: isGuest ? "channel_guest" : "member",
    sharePastMessages: false,
    historyCutoffMessageId: 120,
    availabilityStatus: "idle",
  };
}

describe("mirrorDb (real node:sqlite)", () => {
  it("opens with WAL/NORMAL/foreign_keys pragmas and creates all 11 tables, indexes, and constraints", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);

    const fk = adapter.getFirstSync<{ foreign_keys: number }>("PRAGMA foreign_keys");
    expect(Number(fk?.foreign_keys)).toBe(1);
    const syncMode = adapter.getFirstSync<{ synchronous: number }>("PRAGMA synchronous");
    expect(Number(syncMode?.synchronous)).toBe(1); // NORMAL
    const tempStore = adapter.getFirstSync<{ temp_store: number }>("PRAGMA temp_store");
    expect(Number(tempStore?.temp_store)).toBe(2); // MEMORY
    const cacheSize = adapter.getFirstSync<{ cache_size: number }>("PRAGMA cache_size");
    expect(Number(cacheSize?.cache_size)).toBe(-16000);
    expect(db.migration.fts5Enabled).toBe(true);

    const tables = adapter
      .getAllSync<{ name: string }>(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'messages_fts%'",
      )
      .map((r) => r.name)
      .sort();
    expect(tables).toEqual([...MIRROR_TABLES].sort());
    expect(
      adapter.getFirstSync<{ name: string }>("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?", [MESSAGES_FTS_TABLE]),
    ).not.toBeNull();

    const indexes = adapter
      .getAllSync<{ name: string }>("SELECT name FROM sqlite_master WHERE type = 'index' AND name LIKE 'idx_%'")
      .map((r) => r.name)
      .sort();
    expect(indexes).toEqual([
      "idx_agents_space",
      "idx_entities_cache_room",
      "idx_media_cache_lru",
      "idx_messages_client_id",
      "idx_messages_room_page",
      "idx_outbox_pending",
      "idx_room_members_agent",
      "idx_rooms_space_activity",
      "idx_threads_needs_updated",
    ]);

    // room_members.mode CHECK constraint rejects invalid values.
    expect(() =>
      adapter.runSync(
        `INSERT INTO room_members (server_id, room_id, agent_id, mode, joined_at, data_json, updated_at)
         VALUES ('s1', 1, 'a1', 'invalid_mode', '2026-12-24T00:00:00Z', '{}', '2026-12-24T00:00:00Z')`,
      ),
    ).toThrow(/CHECK constraint failed/i);

    // outbox.status CHECK constraint rejects invalid values.
    expect(() =>
      adapter.runSync(
        `INSERT INTO outbox (server_id, client_id, kind, payload_json, status, created_at, updated_at)
         VALUES ('s1', 'c1', 'send_message', '{}', 'bogus', '2026-12-24T00:00:00Z', '2026-12-24T00:00:00Z')`,
      ),
    ).toThrow(/CHECK constraint failed/i);

    // Unique partial index on (server_id, client_id) WHERE client_id IS NOT NULL.
    db.upsertMessages("s1", 10, [
      { id: 1, text: "a", mine: true, at: "2026-12-24T10:00:00Z", time: "1m", clientId: null },
      { id: 2, text: "b", mine: true, at: "2026-12-24T10:00:01Z", time: "1m", clientId: null },
    ]);
    expect(db.listMessages("s1", 10)).toHaveLength(2);
    expect(() =>
      adapter.runSync(
        `INSERT INTO messages (server_id, room_id, id, client_id, sender_kind, body_text, blocks_json, created_at, updated_at)
         VALUES ('s1', 10, 100, 'dup-id', 'owner', 'x', '{}', '2026-12-24T10:00:00Z', '2026-12-24T10:00:00Z'),
                ('s1', 10, 101, 'dup-id', 'owner', 'y', '{}', '2026-12-24T10:00:01Z', '2026-12-24T10:00:01Z')`,
      ),
    ).toThrow(/UNIQUE constraint failed/i);

    expect(db.migration.rebootstrapRequired).toBe(false);
    adapter.closeSync();
  });

  it("drops and resets server-synced tables on schema version upgrade while preserving drafts and pending outbox", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const sid = "machine:alpha";
    const v1 = createMirrorDb(adapter, { targetVersion: MIRROR_SCHEMA_VERSION });

    v1.upsertSyncMeta(sid, { lastSeq: 55, bootstrapAt: "2026-12-24T10:00:00Z", etag: 'W/"sync-55"' });
    v1.upsertSpaces(sid, [sampleSpace()]);
    v1.upsertRooms(sid, [sampleRoom()]);
    v1.upsertAgents(sid, [sampleAgentInfo()]);
    v1.upsertRoomMember(sid, 10, sampleMember());
    v1.upsertMessages(sid, 10, [{ id: 50, text: "hello", mine: false, at: "2026-12-24T10:01:00Z", time: "1m", isGuestAuthored: true }]);
    v1.upsertDraft(sid, 10, {
      text: "Unsent draft survives upgrade",
      quotes: [{ id: 50, mine: false, text: "hello" }],
      attachments: [{ name: "note.txt", url: "/uploads/note.txt", kind: "file" }],
    });
    v1.enqueueOutbox(sid, {
      clientId: "pending-msg-1",
      kind: "send_message",
      roomId: 10,
      payload: { text: "queued offline" },
    });

    // Re-open with an incompatible newer schema version.
    const nextVersion = MIRROR_SCHEMA_VERSION + 1;
    const upgraded = createMirrorDb(adapter, { targetVersion: nextVersion });
    expect(upgraded.migration.upgraded).toBe(true);
    expect(upgraded.migration.rebootstrapRequired).toBe(true);
    expect(upgraded.migration.previousVersions).toEqual([MIRROR_SCHEMA_VERSION]);

    expect(upgraded.getSyncMeta(sid)?.lastSeq).toBe(0);
    expect(upgraded.getSyncMeta(sid)?.schemaVersion).toBe(nextVersion);
    expect(upgraded.getSyncMeta(sid)?.etag).toBeNull();
    expect(upgraded.listSpaces(sid)).toEqual([]);
    expect(upgraded.listRooms(sid)).toEqual([]);
    expect(upgraded.listAgents(sid)).toEqual([]);
    expect(upgraded.listRoomMembers(sid, 10)).toEqual([]);
    expect(upgraded.listMessages(sid, 10)).toEqual([]);

    // Drafts and pending outbox are 100% preserved.
    const keptDraft = upgraded.getDraft(sid, 10);
    expect(keptDraft?.text).toBe("Unsent draft survives upgrade");
    expect(keptDraft?.quotes).toHaveLength(1);
    expect(keptDraft?.attachments).toHaveLength(1);
    expect(upgraded.listOutbox(sid).map((o) => o.clientId)).toEqual(["pending-msg-1"]);

    adapter.closeSync();
  });

  it("enforces strict multi-server server_id isolation and atomic wipeServer across all 11 tables + media dir", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const removedDirs: string[] = [];
    const onRemoveMediaDir = vi.fn((hash: string) => {
      removedDirs.push(hash);
    });
    const db = createMirrorDb(adapter, { onRemoveMediaDir });
    const tasksMirror = createTasksMirrorStore(db);
    const serverA = "machine:alpha";
    const serverB = "machine:beta";

    expect(() => assertServerId("   ")).toThrow(/non-empty server_id/);
    expect(() => db.listRooms("")).toThrow(/non-empty server_id/);

    for (const sid of [serverA, serverB]) {
      db.upsertSyncMeta(sid, { lastSeq: sid === serverA ? 10 : 20, bootstrapAt: "2026-12-24T10:00:00Z" });
      db.upsertSpaces(sid, [sampleSpace(1, sid === serverA ? "Alpha" : "Beta")]);
      db.upsertRooms(sid, [sampleRoom(10, sid === serverA ? "Alpha Room" : "Beta Room")]);
      db.upsertAgents(sid, [sampleAgentInfo("lead-agent", sid === serverA ? "Alpha Lead" : "Beta Lead")]);
      db.upsertRoomMember(sid, 10, sampleMember("guest-agent", true));
      db.upsertMessages(sid, 10, [
        { id: 1, text: `msg-${sid}`, mine: false, at: "2026-12-24T10:00:00Z", time: "1m", isGuestAuthored: true },
      ]);
      db.upsertThreads(sid, [
        {
          id: 99,
          handle: "thread-99",
          title: `Thread ${sid}`,
          status: "active",
          statusLabel: "Active",
          statusSummary: "Running",
          surface: "silent",
          threadGroup: "active",
          threadState: "working",
          activity: "idle",
          channelId: 10,
          spaceId: 1,
          createdAt: "2026-12-24T10:00:00Z",
          updatedAt: "2026-12-24T10:00:00Z",
        },
      ]);
      tasksMirror.saveWorkItemDetail(sid, {
        threadId: 99,
        key: "OS-99",
        workKind: "issue",
        stage: "working",
        childRequired: true,
        needsYou: false,
        needsDecision: false,
        blocked: false,
        buildTrackingEnabled: false,
        regressionFound: false,
        lead: {
          id: 1,
          principalKind: "agent",
          agentId: "lead-agent",
          displayName: "Lead",
          role: "lead",
          assignedAt: "2026-12-24T10:00:00Z",
        },
        helpers: [],
        proofSummary: {
          requiredTotal: 1,
          requiredPassed: 0,
          requiredFailed: 0,
          requiredWaived: 0,
          childrenRequiredTotal: 0,
          childrenDone: 0,
          childrenCanceled: 0,
        },
        startsAfter: [
          {
            id: 1,
            kind: "depends_on",
            threadId: 50,
            key: "OS-50",
            title: "Upstream",
            stage: "todo",
            createdAt: "2026-12-24T10:00:00Z",
          },
        ],
        blocks: [],
        regressions: [],
        statusLine: "Working",
        children: [],
        proofChecks: [{ id: 1, kind: "custom", label: "Check", required: true, status: "pending" }],
        evidence: [
          {
            id: 1,
            kind: "artifact",
            externalUri: "https://example.com/artifact",
            state: "passed",
            trustLevel: "kernel_observed",
            sourcePlugin: "core",
            observedAt: "2026-12-24T10:00:00Z",
            updatedAt: "2026-12-24T10:00:00Z",
          },
        ],
        regressionLinks: [],
        statusHistory: [
          {
            id: 1,
            kind: "created",
            actor: { kind: "system", displayName: "System" },
            at: "2026-12-24T10:00:00Z",
          },
        ],
      });
      db.upsertEntity(sid, { kind: ENTITY_KINDS.FACTS, entityKey: "f1", payload: { sid } });
      db.upsertDraft(sid, 10, { text: `draft-${sid}`, quotes: [], attachments: [] });
      db.enqueueOutbox(sid, { clientId: `out-${sid}`, kind: "seen", roomId: 10, payload: { roomId: 10 } });
      db.upsertMediaEntry(sid, {
        mediaKey: "/uploads/thumb.webp?w=400&fmt=webp",
        localPath: `/cache/media/${serverIdHash(sid)}/thumb.webp`,
        mimeType: "image/webp",
        byteSize: 1024,
      });
    }

    // Read isolation.
    expect(db.listRooms(serverA).map((r) => r.name)).toEqual(["Alpha Room"]);
    expect(db.listRooms(serverB).map((r) => r.name)).toEqual(["Beta Room"]);
    expect(db.listMessages(serverA, 10)[0]?.isGuestAuthored).toBe(true);
    expect(tasksMirror.getWorkItemDetail(serverA, 99)?.key).toBe("OS-99");
    expect(tasksMirror.getWorkItemDetail(serverB, 99)?.key).toBe("OS-99");

    // Atomic wipeServer deletes all 11 tables for serverA only + triggers media dir deletion.
    await db.wipeServer(serverA);
    expect(onRemoveMediaDir).toHaveBeenCalledTimes(1);
    expect(removedDirs).toEqual([serverIdHash(serverA)]);
    expect(tasksMirror.getWorkItemDetail(serverA, 99)).toBeNull();
    expect(tasksMirror.getWorkItemDetail(serverB, 99)?.key).toBe("OS-99");

    for (const table of MIRROR_TABLES) {
      const countA = adapter.getFirstSync<{ c: number }>(`SELECT COUNT(*) AS c FROM ${table} WHERE server_id = ?`, [serverA]);
      const countB = adapter.getFirstSync<{ c: number }>(`SELECT COUNT(*) AS c FROM ${table} WHERE server_id = ?`, [serverB]);
      expect(Number(countA?.c)).toBe(0);
      expect(Number(countB?.c)).toBe(table === "entities_cache" ? 7 : 1);
    }

    adapter.closeSync();
  });

  it("derives canonical server_id from machineId or normalized URL + slot prefix and strips secrets", () => {
    expect(deriveServerId({ machineId: "abc-123", serverUrl: "https://home.example.com" })).toBe("machine:abc-123");
    expect(deriveServerId({ serverUrl: "https://Home.Example.com/", slot: "server" })).toBe("opensecond.https://home.example.com");
    expect(deriveServerId({ serverUrl: "https://Backup.Example.com/", slot: "fallback" })).toBe(
      "opensecond.fallback.https://backup.example.com",
    );
    expect(deriveServerId({ serverUrl: null, machineId: null })).toBeNull();

    const cleaned = stripForbiddenSecrets({
      name: "Agent",
      accessToken: "secret-access",
      refresh_token: "secret-refresh",
      devicePrivateKey: "secret-key",
      liteToken: "secret-lite",
      nested: { bearerToken: "secret-bearer", safe: "ok" },
    });
    expect(cleaned).toEqual({ name: "Agent", nested: { safe: "ok" } });
    expect(safeMirrorJson({ refreshToken: "nope", title: "yes" })).toBe('{"title":"yes"}');
  });

  it("supports outbox review status and migrates legacy outbox CHECK constraint preserving rows", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    // Simulate legacy schema created before 'review' status was added.
    adapter.execSync(`
      CREATE TABLE outbox (
        server_id     TEXT NOT NULL,
        client_id     TEXT NOT NULL,
        kind          TEXT NOT NULL,
        room_id       INTEGER,
        target_id     TEXT,
        payload_json  TEXT NOT NULL,
        status        TEXT NOT NULL CHECK (status IN ('pending', 'sending', 'failed')),
        attempts      INTEGER NOT NULL DEFAULT 0,
        next_retry_at TEXT,
        last_error    TEXT,
        created_at    TEXT NOT NULL,
        updated_at    TEXT NOT NULL,
        PRIMARY KEY (server_id, client_id)
      );
      INSERT INTO outbox (server_id, client_id, kind, room_id, target_id, payload_json, status, attempts, created_at, updated_at)
      VALUES ('s1', 'legacy-1', 'report_ops', 10, '99', '{"messageId":99}', 'pending', 0, '2026-12-24T10:00:00Z', '2026-12-24T10:00:00Z');
    `);

    const db = createMirrorDb(adapter);
    expect(db.listOutbox("s1").map((o) => o.clientId)).toEqual(["legacy-1"]);

    const reviewed = db.markOutboxReview("s1", "legacy-1", {
      error: "The message changed.",
      payload: { messageId: 99, reviewReason: "message_changed" },
    });
    expect(reviewed?.status).toBe("review");
    expect(db.listOutbox("s1", ["review"]).map((o) => o.clientId)).toEqual(["legacy-1"]);

    const updated = db.updateOutboxPayload("s1", "legacy-1", {
      payload: { messageId: 99, note: "kept note" },
      status: "pending",
      nextRetryAt: null,
    });
    expect(updated?.status).toBe("pending");
    expect(JSON.parse(updated!.payloadJson)).toMatchObject({ messageId: 99, note: "kept note" });

    adapter.closeSync();
  });

  it("searches synced messages case-insensitively with LIKE escaping, room filter, and newest hit per room", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);
    const sid = "s1";
    db.upsertMessages(sid, 1, [
      { id: 10, text: "First search vendor note", mine: false, at: "2026-12-25T09:00:00Z", time: "9:00" },
      { id: 11, text: "Second SEARCH vendor decision", mine: true, at: "2026-12-25T09:05:00Z", time: "9:05" },
      { id: 12, text: "Discount is 100%_final", mine: false, at: "2026-12-25T09:10:00Z", time: "9:10" },
      { id: 13, text: "Deleted vendor message", mine: false, at: "2026-12-25T09:11:00Z", time: "9:11" },
    ]);
    db.upsertMessages(sid, 2, [
      { id: 20, text: "Other room search vendor match", mine: false, at: "2026-12-25T09:12:00Z", time: "9:12" },
      { id: 21, text: "Discount is 1000Xfinal", mine: false, at: "2026-12-25T09:13:00Z", time: "9:13" },
    ]);
    adapter.runSync("UPDATE messages SET deleted_at = '2026-12-25T09:15:00Z' WHERE server_id = ? AND room_id = 1 AND id = 13", [sid]);

    const hits = db.searchMessages(sid, "search vendor");
    expect([...hits.keys()].sort()).toEqual([1, 2]);
    expect(hits.get(1)).toMatchObject({ messageId: 11, text: "Second SEARCH vendor decision", mine: true });
    expect(hits.get(2)).toMatchObject({ messageId: 20, mine: false });

    const filtered = db.searchMessages(sid, "search vendor", [1]);
    expect([...filtered.keys()]).toEqual([1]);
    expect(db.searchMessages(sid, "search vendor", []).size).toBe(0);
    expect(db.searchMessages(sid, "   ").size).toBe(0);

    // Wildcard characters % and _ match literally.
    const wildcardHits = db.searchMessages(sid, "100%_final");
    expect([...wildcardHits.keys()]).toEqual([1]);
    expect(wildcardHits.get(1)?.messageId).toBe(12);

    // Preserves ChatFile.{width,height,thumbhash} across async message persistence.
    await db.applySyncEnvelopeAsync(
      sid,
      {
        seq: 99,
        messagesByRoom: {
          "1": [
            {
              id: 30,
              text: "Image preview",
              mine: false,
              at: "2026-12-25T09:20:00Z",
              time: "9:20",
              files: [
                {
                  name: "photo.webp",
                  url: "/uploads/photo.webp",
                  kind: "image",
                  path: "photo.webp",
                  width: 800,
                  height: 600,
                  thumbhash: "1QcSHQRnh493V4dIh4eXh1h4kJUI",
                },
              ],
            },
          ],
        },
      },
      'W/"sync-99"',
    );
    expect(db.listMessages(sid, 1).find((m) => m.id === 30)?.files?.[0]).toEqual({
      name: "photo.webp",
      url: "/uploads/photo.webp",
      kind: "image",
      path: "photo.webp",
      width: 800,
      height: 600,
      thumbhash: "1QcSHQRnh493V4dIh4eXh1h4kJUI",
    });

    adapter.closeSync();
  });
});
