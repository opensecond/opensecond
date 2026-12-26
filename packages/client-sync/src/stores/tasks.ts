import type { ActorKind, ClosureKind, ThreadSummary, WorkItemDetail, WorkItemSummary, WorkKind, WorkStatus } from "@opensecond/api-types";
import {
  asString,
  extractWorkItemDetailFromThreadDetail,
  extractWorkItemSummaryFromDetail,
  parseJsonSafe,
  serializeThread,
  type MirrorThreadRecord,
} from "../mappers";
import { assertServerId, safeMirrorJson } from "../serverId";
import type { SqliteAsyncTransaction, SqlParam, SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";

export interface TasksStoreWorkItemHooks {
  syncFromSummaryInTx(sid: string, summary: WorkItemSummary, ts: string): void;
  syncFromSummaryAsync(tx: SqliteAsyncTransaction, sid: string, summary: WorkItemSummary, ts: string): Promise<void>;
  syncFromDetailInTx(sid: string, detail: WorkItemDetail, ts: string): void;
  updateThreadProjectionFromSummaryInTx(sid: string, summary: WorkItemSummary, ts: string): void;
  upsertDetailEntityInTx(sid: string, detail: WorkItemDetail, etag: string | null | undefined, syncSeq: number, ts: string): void;
  deleteWorkItemInTx(sid: string, threadId: number): void;
  deleteWorkItemAsync(tx: SqliteAsyncTransaction, sid: string, threadId: number): Promise<void>;
}

const UPSERT_THREAD_SQL = `INSERT INTO threads (
  server_id, id, room_id, space_id, parent_room_id, task_id,
  title, status, phase, urgency_tier, assignee_agent_id, needs_you,
  work_stage, work_kind, closure_kind, first_done_at, needs_decision,
  blocked, shipped_label, regression_found, lead_kind, lead_agent_id,
  summary_json, updated_at, deleted_at
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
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
  work_stage = excluded.work_stage,
  work_kind = excluded.work_kind,
  closure_kind = excluded.closure_kind,
  first_done_at = excluded.first_done_at,
  needs_decision = excluded.needs_decision,
  blocked = excluded.blocked,
  shipped_label = excluded.shipped_label,
  regression_found = excluded.regression_found,
  lead_kind = excluded.lead_kind,
  lead_agent_id = excluded.lead_agent_id,
  summary_json = excluded.summary_json,
  updated_at = excluded.updated_at,
  deleted_at = NULL`;

export function rowToThread(row: SqlRow): MirrorThreadRecord {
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
      createdAt: asString(row.updated_at),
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
    workStage: (row.work_stage as WorkStatus | null) ?? null,
    workKind: (row.work_kind as WorkKind | null) ?? null,
    closureKind: (row.closure_kind as ClosureKind | null) ?? null,
    firstDoneAt: (row.first_done_at as string | null) ?? null,
    needsDecision: Number(row.needs_decision ?? 0) === 1,
    blocked: Number(row.blocked ?? 0) === 1,
    shippedLabel: (row.shipped_label as string | null) ?? null,
    regressionFound: Number(row.regression_found ?? 0) === 1,
    leadKind: (row.lead_kind as ActorKind | null) ?? null,
    leadAgentId: (row.lead_agent_id as string | null) ?? null,
    summary,
    detailJson: (row.detail_json as string | null) ?? null,
    etag: (row.etag as string | null) ?? null,
    detailFetchedAt: (row.detail_fetched_at as string | null) ?? null,
    updatedAt: asString(row.updated_at),
    deletedAt: (row.deleted_at as string | null) ?? null,
  };
}

function threadParams(sid: string, thread: ThreadSummary, ts: string): SqlParam[] {
  const serialized = serializeThread(thread, ts);
  return [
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
    serialized.work_stage,
    serialized.work_kind,
    serialized.closure_kind,
    serialized.first_done_at,
    serialized.needs_decision,
    serialized.blocked,
    serialized.shipped_label,
    serialized.regression_found,
    serialized.lead_kind,
    serialized.lead_agent_id,
    serialized.summary_json,
    serialized.updated_at,
  ];
}

function isWorkItemSummaryLike(value: unknown): value is WorkItemSummary {
  if (typeof value !== "object" || value === null) return false;
  const obj = value as Record<string, unknown>;
  return typeof obj.threadId === "number" && typeof obj.stage === "string" && typeof obj.workKind === "string";
}

export function createTasksStore(ctx: MirrorStoreContext, workItemHooks?: TasksStoreWorkItemHooks) {
  function listThreads(serverId: string): MirrorThreadRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM threads WHERE server_id = ? AND deleted_at IS NULL ORDER BY needs_you DESC, updated_at DESC, id DESC", [
        sid,
      ])
      .map(rowToThread);
  }

  function getThread(serverId: string, id: number): MirrorThreadRecord | null {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync("SELECT * FROM threads WHERE server_id = ? AND id = ? AND deleted_at IS NULL", [sid, id]);
    return row ? rowToThread(row) : null;
  }

  function upsertThreadsInTx(sid: string, threads: readonly ThreadSummary[], ts: string): void {
    for (const thread of threads) {
      ctx.adapter.runSync(UPSERT_THREAD_SQL, threadParams(sid, thread, ts));
      if (workItemHooks && thread.workItem) {
        workItemHooks.syncFromSummaryInTx(sid, thread.workItem, ts);
      }
    }
  }

  function upsertThreads(serverId: string, threads: readonly ThreadSummary[]): void {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    ctx.adapter.withTransactionSync(() => {
      upsertThreadsInTx(sid, threads, ts);
    });
  }

  async function upsertThreadsAsync(tx: SqliteAsyncTransaction, serverId: string, threads: readonly ThreadSummary[]): Promise<void> {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    for (const thread of threads) {
      await tx.runAsync(UPSERT_THREAD_SQL, threadParams(sid, thread, ts));
      if (workItemHooks && thread.workItem) {
        await workItemHooks.syncFromSummaryAsync(tx, sid, thread.workItem, ts);
      }
    }
  }

  function saveThreadDetail(serverId: string, id: number, detail: unknown, etag?: string | null, fetchedAt?: string): void {
    const sid = assertServerId(serverId);
    const ts = fetchedAt ?? ctx.now();
    const detailJson = safeMirrorJson(detail);
    const workItemDetail = extractWorkItemDetailFromThreadDetail(detail);
    const summaryCandidate =
      !workItemDetail && typeof detail === "object" && detail !== null && "workItem" in detail
        ? (detail as { workItem?: unknown }).workItem
        : undefined;
    ctx.adapter.withTransactionSync(() => {
      ctx.adapter.runSync(
        `UPDATE threads SET detail_json = ?, etag = ?, detail_fetched_at = ?, updated_at = ?
         WHERE server_id = ? AND id = ?`,
        [detailJson, etag ?? null, ts, ts, sid, id],
      );
      if (workItemHooks) {
        if (workItemDetail) {
          workItemHooks.upsertDetailEntityInTx(sid, workItemDetail, etag, 0, ts);
          workItemHooks.syncFromDetailInTx(sid, workItemDetail, ts);
          workItemHooks.updateThreadProjectionFromSummaryInTx(sid, extractWorkItemSummaryFromDetail(workItemDetail), ts);
        } else if (isWorkItemSummaryLike(summaryCandidate)) {
          workItemHooks.syncFromSummaryInTx(sid, summaryCandidate, ts);
          workItemHooks.updateThreadProjectionFromSummaryInTx(sid, summaryCandidate, ts);
        }
      }
    });
  }

  function deleteThreadInTx(sid: string, id: number): void {
    ctx.adapter.runSync("DELETE FROM threads WHERE server_id = ? AND id = ?", [sid, id]);
    workItemHooks?.deleteWorkItemInTx(sid, id);
  }

  function deleteThread(serverId: string, id: number): void {
    const sid = assertServerId(serverId);
    ctx.adapter.withTransactionSync(() => {
      deleteThreadInTx(sid, id);
    });
  }

  async function deleteThreadAsync(tx: SqliteAsyncTransaction, serverId: string, id: number): Promise<void> {
    const sid = assertServerId(serverId);
    await tx.runAsync("DELETE FROM threads WHERE server_id = ? AND id = ?", [sid, id]);
    await workItemHooks?.deleteWorkItemAsync(tx, sid, id);
  }

  return {
    listThreads,
    getThread,
    upsertThreads,
    upsertThreadsInTx,
    upsertThreadsAsync,
    saveThreadDetail,
    deleteThread,
    deleteThreadInTx,
    deleteThreadAsync,
  };
}
