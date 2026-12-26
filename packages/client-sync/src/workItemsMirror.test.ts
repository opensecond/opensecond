// License: PolyForm-Noncommercial-1.0.0

import type {
  ProofCheckView,
  ThreadDetail,
  ThreadSummary,
  WorkAssignment,
  WorkEventView,
  WorkEvidenceView,
  WorkItemDetail,
  WorkItemSummary,
  WorkRelationRef,
} from "@opensecond/api-types";
import { describe, expect, it } from "vitest";
import { createNodeSqliteAdapter } from "../test/nodeSqliteAdapter";
import { createMirrorDb, ENTITY_KINDS, MIRROR_SCHEMA_VERSION, MIRROR_TABLES, type SqliteAdapter } from "./index";

function makeAssignment(overrides: Partial<WorkAssignment> = {}): WorkAssignment {
  return {
    id: 1,
    principalKind: "agent",
    agentId: "agent-lead",
    displayName: "Lead Bot",
    role: "lead",
    assignedAt: "2026-12-26T10:00:00.000Z",
    ...overrides,
  };
}

function makeEvidence(overrides: Partial<WorkEvidenceView> = {}): WorkEvidenceView {
  return {
    id: 100,
    kind: "pr",
    externalUri: "https://github.com/org/repo/pull/42",
    externalId: "github:org/repo#42",
    commitSha: "abc123def456",
    state: "open",
    trustLevel: "verified_external",
    sourcePlugin: "jisr",
    observedAt: "2026-12-26T10:05:00.000Z",
    updatedAt: "2026-12-26T10:06:00.000Z",
    pr: {
      repo: "org/repo",
      number: 42,
      headSha: "abc123def456",
      mergeState: "checks_running",
      confirmedBy: "github",
    },
    ...overrides,
  };
}

function makeCheck(overrides: Partial<ProofCheckView> = {}): ProofCheckView {
  return {
    id: 200,
    kind: "pr_merged",
    label: "PR #42 merged",
    targetRef: "github:org/repo#42",
    required: true,
    status: "pending",
    ...overrides,
  };
}

function makeRelation(overrides: Partial<WorkRelationRef> = {}): WorkRelationRef {
  return {
    id: 300,
    kind: "depends_on",
    threadId: 50,
    key: "OS-50",
    title: "Prerequisite task",
    stage: "working",
    note: "Handoff copy",
    createdAt: "2026-12-26T09:00:00.000Z",
    ...overrides,
  };
}

function makeEvent(overrides: Partial<WorkEventView> = {}): WorkEventView {
  return {
    id: 400,
    kind: "status_changed",
    fromStatus: "todo",
    toStatus: "working",
    actor: { kind: "agent", id: "agent-lead", displayName: "Lead Bot" },
    reason: "Started work",
    at: "2026-12-26T10:00:00.000Z",
    ...overrides,
  };
}

function makeSummary(overrides: Partial<WorkItemSummary> = {}): WorkItemSummary {
  return {
    threadId: 10,
    key: "OS-10",
    workKind: "issue",
    stage: "working",
    childRequired: true,
    closureKind: null,
    firstDoneAt: null,
    needsYou: false,
    needsDecision: false,
    needsDecisionReason: null,
    blocked: false,
    blockedReason: null,
    blockedSince: null,
    buildTrackingEnabled: false,
    buildLabel: null,
    shippedLabel: null,
    regressionFound: false,
    regressions: [],
    regressionOf: null,
    lead: makeAssignment(),
    helpers: [makeAssignment({ id: 2, agentId: "agent-rev", displayName: "Reviewer", role: "reviewer" })],
    proofSummary: {
      requiredTotal: 1,
      requiredPassed: 0,
      requiredFailed: 0,
      requiredWaived: 0,
      childrenRequiredTotal: 0,
      childrenDone: 0,
      childrenCanceled: 0,
      nextMissingProof: "Waiting for PR merge",
    },
    startsAfter: [makeRelation()],
    blocks: [],
    latestStatusEvent: makeEvent(),
    statusLine: "PR #42, checks running",
    ...overrides,
  };
}

function makeDetail(overrides: Partial<WorkItemDetail> = {}): WorkItemDetail {
  const summary = makeSummary();
  return {
    ...summary,
    children: [],
    proofChecks: [makeCheck()],
    evidence: [makeEvidence()],
    regressionLinks: [],
    statusHistory: [
      makeEvent({ id: 399, kind: "created", fromStatus: null, toStatus: "todo", at: "2026-12-26T08:00:00.000Z" }),
      makeEvent(),
    ],
    ...overrides,
  };
}

function makeThread(threadId = 10, workItem?: WorkItemSummary | null, overrides: Partial<ThreadSummary> = {}): ThreadSummary {
  return {
    id: threadId,
    handle: `thread-${threadId}`,
    title: `Issue ${threadId}`,
    status: "working",
    statusLabel: "Working",
    statusSummary: "In progress",
    surface: "silent",
    threadGroup: "working",
    threadState: "working",
    activity: "idle",
    channelId: 5,
    spaceId: 1,
    createdAt: "2026-12-26T08:00:00.000Z",
    updatedAt: "2026-12-26T10:00:00.000Z",
    ...(workItem !== undefined ? { workItem } : {}),
    ...overrides,
  };
}

function seedV1Database(adapter: SqliteAdapter, serverId: string): void {
  adapter.execSync(`
    CREATE TABLE sync_meta (
      server_id           TEXT PRIMARY KEY,
      last_seq            INTEGER NOT NULL DEFAULT 0,
      bootstrap_at        TEXT,
      schema_version      INTEGER NOT NULL,
      server_schema_epoch TEXT,
      etag                TEXT,
      updated_at          TEXT NOT NULL
    );
    CREATE TABLE spaces (
      server_id TEXT NOT NULL, id INTEGER NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL, icon TEXT,
      is_personal INTEGER NOT NULL DEFAULT 0, sort_order INTEGER NOT NULL DEFAULT 0, archived INTEGER NOT NULL DEFAULT 0,
      data_json TEXT NOT NULL, updated_at TEXT NOT NULL, deleted_at TEXT, PRIMARY KEY (server_id, id)
    );
    CREATE TABLE rooms (
      server_id TEXT NOT NULL, id INTEGER NOT NULL, space_id INTEGER NOT NULL, parent_id INTEGER, task_id INTEGER,
      name TEXT NOT NULL, kind TEXT NOT NULL, visibility TEXT NOT NULL, archived INTEGER NOT NULL DEFAULT 0,
      starred INTEGER NOT NULL DEFAULT 0, unread_count INTEGER NOT NULL DEFAULT 0, needs_count INTEGER NOT NULL DEFAULT 0,
      last_message_id INTEGER, last_message_preview TEXT, last_message_at TEXT, last_mine INTEGER NOT NULL DEFAULT 0,
      lead_agent_id TEXT, group_brief TEXT, group_brief_version INTEGER NOT NULL DEFAULT 0, group_brief_updated_by TEXT,
      notification_mode TEXT, oldest_loaded_msg_id INTEGER, newest_loaded_msg_id INTEGER, has_earlier INTEGER NOT NULL DEFAULT 1,
      data_json TEXT NOT NULL, updated_at TEXT NOT NULL, deleted_at TEXT, PRIMARY KEY (server_id, id)
    );
    CREATE TABLE agents (
      server_id TEXT NOT NULL, id TEXT NOT NULL, name TEXT NOT NULL, role TEXT, persona_summary TEXT, instructions TEXT,
      avatar TEXT, home_space_id INTEGER NOT NULL, principal_kind TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1,
      availability_status TEXT NOT NULL DEFAULT 'available', dm_room_id INTEGER, brain_model TEXT, brain_provider TEXT,
      brain_json TEXT, spaces_json TEXT NOT NULL DEFAULT '[]', notification_mode TEXT, monthly_limit_cents INTEGER,
      budget_spent_cents INTEGER NOT NULL DEFAULT 0, data_json TEXT NOT NULL, etag TEXT, updated_at TEXT NOT NULL,
      deleted_at TEXT, PRIMARY KEY (server_id, id)
    );
    CREATE TABLE room_members (
      server_id TEXT NOT NULL, room_id INTEGER NOT NULL, agent_id TEXT NOT NULL, mode TEXT NOT NULL,
      is_lead INTEGER NOT NULL DEFAULT 0, is_guest INTEGER NOT NULL DEFAULT 0, share_past_messages INTEGER NOT NULL DEFAULT 1,
      history_cutoff_message_id INTEGER, joined_at TEXT NOT NULL, availability_status TEXT NOT NULL DEFAULT 'available',
      data_json TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY (server_id, room_id, agent_id)
    );
    CREATE TABLE messages (
      server_id TEXT NOT NULL, room_id INTEGER NOT NULL, id INTEGER NOT NULL, client_id TEXT, sender_kind TEXT NOT NULL,
      sender_id TEXT, agent_id TEXT, author_name TEXT, body_text TEXT NOT NULL DEFAULT '', blocks_json TEXT NOT NULL DEFAULT '[]',
      reply_to_id INTEGER, is_guest_authored INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
      deleted_at TEXT, PRIMARY KEY (server_id, room_id, id)
    );
    CREATE TABLE threads (
      server_id TEXT NOT NULL, id INTEGER NOT NULL, room_id INTEGER, space_id INTEGER, parent_room_id INTEGER,
      task_id INTEGER, title TEXT NOT NULL, status TEXT NOT NULL, phase TEXT, urgency_tier TEXT, assignee_agent_id TEXT,
      needs_you INTEGER NOT NULL DEFAULT 0, summary_json TEXT NOT NULL, detail_json TEXT, etag TEXT,
      detail_fetched_at TEXT, updated_at TEXT NOT NULL, deleted_at TEXT, PRIMARY KEY (server_id, id)
    );
    CREATE TABLE entities_cache (
      server_id TEXT NOT NULL, kind TEXT NOT NULL, entity_key TEXT NOT NULL, room_id INTEGER, payload_json TEXT NOT NULL,
      etag TEXT, sync_seq INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL, expires_at TEXT,
      PRIMARY KEY (server_id, kind, entity_key)
    );
    CREATE TABLE drafts (
      server_id TEXT NOT NULL, room_id INTEGER NOT NULL, text TEXT NOT NULL DEFAULT '', quotes_json TEXT NOT NULL DEFAULT '[]',
      attachments_json TEXT NOT NULL DEFAULT '[]', updated_at TEXT NOT NULL, PRIMARY KEY (server_id, room_id)
    );
    CREATE TABLE outbox (
      server_id TEXT NOT NULL, client_id TEXT NOT NULL, kind TEXT NOT NULL, room_id INTEGER, target_id TEXT,
      payload_json TEXT NOT NULL, status TEXT NOT NULL CHECK (status IN ('pending', 'sending', 'failed', 'review')),
      attempts INTEGER NOT NULL DEFAULT 0, next_retry_at TEXT, last_error TEXT, created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL, PRIMARY KEY (server_id, client_id)
    );
    CREATE TABLE media_cache (
      server_id TEXT NOT NULL, media_key TEXT NOT NULL, local_path TEXT NOT NULL, mime_type TEXT NOT NULL,
      width INTEGER, height INTEGER, byte_size INTEGER NOT NULL, etag TEXT, last_accessed_at TEXT NOT NULL,
      created_at TEXT NOT NULL, PRIMARY KEY (server_id, media_key)
    );
  `);
  adapter.runSync(
    `INSERT INTO sync_meta (server_id, last_seq, bootstrap_at, schema_version, etag, updated_at)
     VALUES (?, 77, '2026-12-25T10:00:00Z', 1, 'W/"v1"', '2026-12-25T10:00:00Z')`,
    [serverId],
  );
  adapter.runSync(
    `INSERT INTO spaces (server_id, id, name, kind, data_json, updated_at)
     VALUES (?, 1, 'Personal', 'personal', '{}', '2026-12-25T10:00:00Z')`,
    [serverId],
  );
  adapter.runSync(
    `INSERT INTO rooms (server_id, id, space_id, name, kind, visibility, data_json, updated_at)
     VALUES (?, 5, 1, 'issues', 'ongoing', 'public', '{}', '2026-12-25T10:00:00Z')`,
    [serverId],
  );
  adapter.runSync(
    `INSERT INTO messages (server_id, room_id, id, sender_kind, body_text, blocks_json, created_at, updated_at)
     VALUES (?, 5, 1, 'owner', 'old msg', '{}', '2026-12-25T10:00:00Z', '2026-12-25T10:00:00Z')`,
    [serverId],
  );
  adapter.runSync(
    `INSERT INTO drafts (server_id, room_id, text, quotes_json, attachments_json, updated_at)
     VALUES (?, 5, 'kept draft', '[]', '[]', '2026-12-25T10:00:00Z')`,
    [serverId],
  );
  adapter.runSync(
    `INSERT INTO outbox (server_id, client_id, kind, room_id, payload_json, status, created_at, updated_at)
     VALUES (?, 'cid-1', 'send_message', 5, '{"text":"queued"}', 'pending', '2026-12-25T10:00:00Z', '2026-12-25T10:00:00Z')`,
    [serverId],
  );
  adapter.runSync(
    `INSERT INTO media_cache (server_id, media_key, local_path, mime_type, byte_size, last_accessed_at, created_at)
     VALUES (?, '/uploads/a.png', '/cache/a.png', 'image/png', 512, '2026-12-25T10:00:00Z', '2026-12-25T10:00:00Z')`,
    [serverId],
  );
}

describe("work-item lifecycle mirror v2", () => {
  it("creates all 16 tables, indexes, CHECK constraints, and single-lead partial unique index", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);

    expect(db.schemaVersion).toBe(2);
    expect(MIRROR_SCHEMA_VERSION).toBe(2);

    const tables = adapter
      .getAllSync<{ name: string }>(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'messages_fts%'",
      )
      .map((r) => r.name)
      .sort();
    expect(tables).toEqual([...MIRROR_TABLES].sort());
    expect(tables).toHaveLength(16);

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
      "idx_threads_board_stage",
      "idx_threads_needs_updated",
      "idx_wia_agent_role",
      "idx_wia_single_lead",
      "idx_wic_thread_status",
      "idx_wie_commit_sha",
      "idx_wie_thread_kind",
      "idx_wiev_thread_time",
      "idx_wir_thread_kind",
    ]);

    // Single-lead partial unique index enforces at most one lead per (server_id, thread_id).
    adapter.runSync(
      `INSERT INTO work_item_assignments (server_id, thread_id, id, principal_kind, agent_id, display_name, role, assigned_at, data_json, updated_at)
       VALUES ('s1', 10, 1, 'agent', 'a1', 'One', 'lead', '2026-12-26T00:00:00Z', '{}', '2026-12-26T00:00:00Z')`,
    );
    expect(() =>
      adapter.runSync(
        `INSERT INTO work_item_assignments (server_id, thread_id, id, principal_kind, agent_id, display_name, role, assigned_at, data_json, updated_at)
         VALUES ('s1', 10, 2, 'agent', 'a2', 'Two', 'lead', '2026-12-26T00:00:00Z', '{}', '2026-12-26T00:00:00Z')`,
      ),
    ).toThrow(/UNIQUE constraint failed/i);

    // CHECK constraints reject invalid enum values across work-item tables.
    expect(() =>
      adapter.runSync(
        `INSERT INTO work_item_checks (server_id, thread_id, id, kind, label, required, status, data_json, updated_at)
         VALUES ('s1', 10, 1, 'bad_kind', 'x', 1, 'pending', '{}', '2026-12-26T00:00:00Z')`,
      ),
    ).toThrow(/CHECK constraint failed/i);
    expect(() =>
      adapter.runSync(
        `INSERT INTO work_item_evidence (server_id, thread_id, id, kind, external_uri, state, trust_level, source_plugin, observed_at, updated_at, data_json)
         VALUES ('s1', 10, 1, 'pr', 'https://x', 'open', 'bogus_trust', 'jisr', '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z', '{}')`,
      ),
    ).toThrow(/CHECK constraint failed/i);
    expect(() =>
      adapter.runSync(
        `INSERT INTO work_item_relations (server_id, thread_id, id, direction, kind, related_thread_id, related_key, related_title, related_stage, created_at, data_json, updated_at)
         VALUES ('s1', 10, 1, 'sideways', 'depends_on', 11, 'OS-11', 't', 'todo', '2026-12-26T00:00:00Z', '{}', '2026-12-26T00:00:00Z')`,
      ),
    ).toThrow(/CHECK constraint failed/i);
    expect(() =>
      adapter.runSync(
        `INSERT INTO work_item_events (server_id, thread_id, id, kind, actor_kind, at, data_json, updated_at)
         VALUES ('s1', 10, 1, 'bad_event', 'agent', '2026-12-26T00:00:00Z', '{}', '2026-12-26T00:00:00Z')`,
      ),
    ).toThrow(/CHECK constraint failed/i);

    adapter.closeSync();
  });

  it("upgrades a seeded v1 database to v2 while preserving drafts, outbox, and media_cache", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const sid = "machine:upgrade";
    seedV1Database(adapter, sid);

    const db = createMirrorDb(adapter);
    expect(db.migration.upgraded).toBe(true);
    expect(db.migration.rebootstrapRequired).toBe(true);
    expect(db.migration.previousVersions).toEqual([1]);
    expect(db.migration.schemaVersion).toBe(2);

    expect(db.getSyncMeta(sid)?.lastSeq).toBe(0);
    expect(db.getSyncMeta(sid)?.etag).toBeNull();
    expect(db.getSyncMeta(sid)?.schemaVersion).toBe(2);
    expect(db.listSpaces(sid)).toEqual([]);
    expect(db.listRooms(sid)).toEqual([]);
    expect(db.listMessages(sid, 5)).toEqual([]);

    expect(db.getDraft(sid, 5)?.text).toBe("kept draft");
    expect(db.listOutbox(sid).map((o) => o.clientId)).toEqual(["cid-1"]);
    expect(db.getMediaEntry(sid, "/uploads/a.png")?.byteSize).toBe(512);

    const threadCols = adapter.getAllSync<{ name: string }>("PRAGMA table_info(threads)").map((c) => c.name);
    expect(threadCols).toEqual(
      expect.arrayContaining([
        "work_stage",
        "work_kind",
        "closure_kind",
        "first_done_at",
        "needs_decision",
        "blocked",
        "shipped_label",
        "regression_found",
        "lead_kind",
        "lead_agent_id",
      ]),
    );
    adapter.closeSync();
  });

  it("upgrades an unseeded legacy v1 threads table with zero sync_meta rows", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    adapter.execSync(`
      CREATE TABLE threads (
        server_id TEXT NOT NULL, id INTEGER NOT NULL, room_id INTEGER, space_id INTEGER, parent_room_id INTEGER,
        task_id INTEGER, title TEXT NOT NULL, status TEXT NOT NULL, phase TEXT, urgency_tier TEXT, assignee_agent_id TEXT,
        needs_you INTEGER NOT NULL DEFAULT 0, summary_json TEXT NOT NULL, detail_json TEXT, etag TEXT,
        detail_fetched_at TEXT, updated_at TEXT NOT NULL, deleted_at TEXT, PRIMARY KEY (server_id, id)
      );
      CREATE TABLE drafts (
        server_id TEXT NOT NULL, room_id INTEGER NOT NULL, text TEXT NOT NULL DEFAULT '', quotes_json TEXT NOT NULL DEFAULT '[]',
        attachments_json TEXT NOT NULL DEFAULT '[]', updated_at TEXT NOT NULL, PRIMARY KEY (server_id, room_id)
      );
      INSERT INTO drafts (server_id, room_id, text, updated_at) VALUES ('s-unseeded', 9, 'survives', '2026-12-25T10:00:00Z');
    `);

    const db = createMirrorDb(adapter);
    expect(db.migration.upgraded).toBe(true);
    expect(db.migration.rebootstrapRequired).toBe(true);
    expect(db.getDraft("s-unseeded", 9)?.text).toBe("survives");
    const cols = adapter.getAllSync<{ name: string }>("PRAGMA table_info(threads)").map((c) => c.name);
    expect(cols).toContain("work_stage");
    adapter.closeSync();
  });

  it("persists ThreadSummary.workItem and work_item_detail entities across sync and async envelopes plus tombstones", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter, { yieldTurn: () => Promise.resolve() });

    for (const mode of ["sync", "async"] as const) {
      const sid = `machine:${mode}`;
      const detail = makeDetail({
        threadId: 10,
        stage: "in_review",
        needsYou: true,
        regressionFound: true,
        shippedLabel: "In build 410",
        closureKind: "verified",
        firstDoneAt: "2026-12-26T11:00:00.000Z",
        regressionLinks: [
          makeRelation({ id: 301, kind: "regression_of", threadId: 77, key: "OS-77", title: "Regression issue", stage: "working" }),
        ],
      });
      const envelope = {
        seq: 10,
        threads: [makeThread(10, makeSummary({ threadId: 10, stage: "working", needsYou: false }))],
        entities: [
          {
            kind: ENTITY_KINDS.WORK_ITEM_DETAIL,
            entityKey: "10",
            roomId: 10,
            payload: detail,
            etag: 'W/"wi-10"',
          },
        ],
      };

      if (mode === "sync") {
        db.applySyncEnvelope(sid, envelope);
      } else {
        await db.applySyncEnvelopeAsync(sid, envelope);
      }

      const row = db.getThread(sid, 10);
      expect(row?.workStage).toBe("in_review");
      expect(row?.workKind).toBe("issue");
      expect(row?.needsYou).toBe(true);
      expect(row?.shippedLabel).toBe("In build 410");
      expect(row?.regressionFound).toBe(true);
      expect(row?.leadKind).toBe("agent");
      expect(row?.leadAgentId).toBe("agent-lead");
      expect(row?.summary.workItem?.stage).toBe("in_review");

      expect(db.listWorkItemAssignments(sid, 10)).toHaveLength(2);
      expect(db.listWorkItemChecks(sid, 10)).toHaveLength(1);
      expect(db.listWorkItemEvidence(sid, 10)).toHaveLength(1);
      expect(db.listWorkItemRelations(sid, 10)).toHaveLength(2);
      expect(db.listWorkItemEvents(sid, 10)).toHaveLength(2);
      expect(db.getWorkItemDetail(sid, 10)?.stage).toBe("in_review");

      const tombEnvelope = {
        seq: 11,
        tombstones: [{ entityKind: mode === "sync" ? ("thread" as const) : ("work_item" as const), entityId: "10" }],
      };
      if (mode === "sync") {
        db.applySyncEnvelope(sid, tombEnvelope);
      } else {
        await db.applySyncEnvelopeAsync(sid, tombEnvelope);
      }

      expect(db.getThread(sid, 10)).toBeNull();
      expect(db.getWorkItemDetail(sid, 10)).toBeNull();
      expect(db.listWorkItemAssignments(sid, 10)).toEqual([]);
      expect(db.listWorkItemChecks(sid, 10)).toEqual([]);
      expect(db.listWorkItemEvidence(sid, 10)).toEqual([]);
      expect(db.listWorkItemRelations(sid, 10)).toEqual([]);
      expect(db.listWorkItemEvents(sid, 10)).toEqual([]);
    }

    adapter.closeSync();
  });

  it("syncs normalized tables and cached detail on saveThreadDetail and saveWorkItemDetail, with fallback reads", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);
    const sid = "machine:detail";
    const scoped = db.forServer(sid);

    scoped.upsertThreads([makeThread(20, makeSummary({ threadId: 20, key: "OS-20", stage: "todo" }))]);
    const threadDetail = {
      ...makeThread(20, makeSummary({ threadId: 20, key: "OS-20", stage: "working" })),
      messages: [],
      workItemDetail: makeDetail({
        threadId: 20,
        key: "OS-20",
        stage: "working",
        lead: makeAssignment({ id: 21, agentId: "agent-a", displayName: "Alpha", role: "lead" }),
        helpers: [],
      }),
    } as unknown as ThreadDetail;

    scoped.saveThreadDetail(20, threadDetail, 'W/"td-20"', "2026-12-26T10:10:00.000Z");
    expect(scoped.getThread(20)?.workStage).toBe("working");
    expect(scoped.getThread(20)?.leadAgentId).toBe("agent-a");
    expect(scoped.getWorkItemDetail(20)?.key).toBe("OS-20");

    // Fallback when entities_cache entry is removed but threads.detail_json retains workItemDetail.
    scoped.deleteEntity(ENTITY_KINDS.WORK_ITEM_DETAIL, "20");
    expect(scoped.getWorkItemDetail(20)?.key).toBe("OS-20");

    // saveWorkItemDetail refreshes all 5 tables, summary_json.workItem, and threads.detail_json.
    const updatedDetail = makeDetail({
      threadId: 20,
      key: "OS-20",
      stage: "done",
      closureKind: "verified",
      firstDoneAt: "2026-12-26T11:30:00.000Z",
      blocked: false,
      needsYou: false,
    });
    scoped.saveWorkItemDetail(updatedDetail, 'W/"wi-20"', "2026-12-26T11:30:00.000Z");
    expect(scoped.getThread(20)?.workStage).toBe("done");
    expect(scoped.getThread(20)?.closureKind).toBe("verified");
    expect(scoped.getThread(20)?.summary.workItem?.stage).toBe("done");
    const cachedDetail = JSON.parse(scoped.getThread(20)?.detailJson ?? "{}") as {
      workItem?: WorkItemSummary;
      workItemDetail?: WorkItemDetail;
    };
    expect(cachedDetail.workItem?.stage).toBe("done");
    expect(cachedDetail.workItemDetail?.closureKind).toBe("verified");

    // Upsert summary preserves earlier statusHistory events already cached by detail.
    scoped.upsertThreads([
      makeThread(
        20,
        makeSummary({
          threadId: 20,
          key: "OS-20",
          stage: "done",
          latestStatusEvent: makeEvent({ id: 500, kind: "manual_close", toStatus: "done" }),
        }),
      ),
    ]);
    expect(scoped.listWorkItemEvents(20).map((e) => e.id)).toEqual([399, 400, 500]);

    scoped.deleteWorkItem(20);
    expect(scoped.listWorkItemChecks(20)).toEqual([]);
    expect(scoped.listWorkItemEvidence(20)).toEqual([]);
    adapter.closeSync();
  });

  it("filters listWorkItems and listWorkItemsForAgent using indexed columns and isolates servers on wipeServer", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const db = createMirrorDb(adapter);

    db.upsertThreads("srv-a", [
      makeThread(
        1,
        makeSummary({
          threadId: 1,
          key: "OS-1",
          stage: "working",
          needsYou: true,
          blocked: true,
          needsDecision: true,
          regressionFound: true,
          lead: makeAssignment({ id: 1, agentId: "agent-lead", role: "lead" }),
          helpers: [makeAssignment({ id: 2, agentId: "agent-rev", role: "reviewer" })],
        }),
        { spaceId: 1 },
      ),
      makeThread(
        2,
        makeSummary({
          threadId: 2,
          key: "OS-2",
          workKind: "subtask",
          stage: "todo",
          lead: makeAssignment({ id: 3, agentId: "agent-other", role: "lead" }),
          helpers: [],
        }),
        { spaceId: 2 },
      ),
    ]);
    db.saveWorkItemDetail(
      "srv-a",
      makeDetail({
        threadId: 1,
        key: "OS-1",
        stage: "working",
        needsYou: true,
        blocked: true,
        needsDecision: true,
        regressionFound: true,
      }),
    );
    db.saveWorkItemDetail("srv-b", makeDetail({ threadId: 1, key: "OS-1", stage: "done", closureKind: "manual" }));
    db.upsertThreads("srv-b", [makeThread(1, makeSummary({ threadId: 1, key: "OS-1", stage: "done" }), { spaceId: 1 })]);

    expect(db.listWorkItems("srv-a", { spaceId: 1, workKind: "issue", stages: ["working"] }).map((t) => t.id)).toEqual([1]);
    expect(db.listWorkItems("srv-a", { stages: [] })).toEqual([]);
    expect(
      db
        .listWorkItems("srv-a", {
          leadAgentId: "agent-lead",
          needsYouOnly: true,
          needsDecisionOnly: true,
          blockedOnly: true,
          regressionFoundOnly: true,
        })
        .map((t) => t.id),
    ).toEqual([1]);
    expect(db.listWorkItemsForAgent("srv-a", "agent-rev", "reviewer").map((a) => a.threadId)).toEqual([1]);
    expect(db.listWorkItemsForAgent("srv-a", "agent-rev", "lead")).toEqual([]);

    await db.wipeServer("srv-a");
    for (const table of [
      "threads",
      "work_item_assignments",
      "work_item_checks",
      "work_item_evidence",
      "work_item_relations",
      "work_item_events",
    ] as const) {
      const countA = adapter.getFirstSync<{ c: number }>(`SELECT COUNT(*) AS c FROM ${table} WHERE server_id = 'srv-a'`);
      const countB = adapter.getFirstSync<{ c: number }>(`SELECT COUNT(*) AS c FROM ${table} WHERE server_id = 'srv-b'`);
      expect(Number(countA?.c)).toBe(0);
      expect(Number(countB?.c)).toBeGreaterThan(0);
    }
    adapter.closeSync();
  });
});
