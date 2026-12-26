// License: PolyForm-Noncommercial-1.0.0

import type {
  ActorKind,
  AssignmentRole,
  CheckKind,
  CheckStatus,
  EvidenceKind,
  EvidenceState,
  EvidenceTrustLevel,
  ProofCheckView,
  RelationKind,
  ThreadSummary,
  WorkAssignment,
  WorkEventKind,
  WorkEventView,
  WorkEvidenceView,
  WorkItemDetail,
  WorkItemSummary,
  WorkKind,
  WorkRelationRef,
  WorkStatus,
} from "@opensecond/api-types";
import {
  asString,
  ENTITY_KINDS,
  extractWorkItemDetailFromThreadDetail,
  extractWorkItemDetailRelations,
  extractWorkItemSummaryFromDetail,
  extractWorkItemSummaryRelations,
  isWorkItemDetail,
  parseJsonSafe,
  serializeWorkItemAssignment,
  serializeWorkItemCheck,
  serializeWorkItemEvent,
  serializeWorkItemEvidence,
  serializeWorkItemRelation,
  type DirectedWorkRelationEntry,
  type MirrorThreadRecord,
  type MirrorWorkItemAssignmentRecord,
  type MirrorWorkItemCheckRecord,
  type MirrorWorkItemEventRecord,
  type MirrorWorkItemEvidenceRecord,
  type MirrorWorkItemRelationRecord,
  type WorkItemRelationDirection,
} from "../mappers";
import { assertServerId, safeMirrorJson } from "../serverId";
import type { SqliteAsyncTransaction, SqlParam, SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";
import { rowToThread } from "./tasks";

export interface WorkItemListFilter {
  spaceId?: number;
  workKind?: WorkKind;
  stages?: readonly WorkStatus[];
  leadAgentId?: string;
  needsYouOnly?: boolean;
  needsDecisionOnly?: boolean;
  blockedOnly?: boolean;
  regressionFoundOnly?: boolean;
}

const INSERT_ASSIGNMENT_SQL = `INSERT INTO work_item_assignments (
  server_id, thread_id, id, principal_kind, agent_id, display_name, role, assigned_at, data_json, updated_at
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`;

const INSERT_CHECK_SQL = `INSERT INTO work_item_checks (
  server_id, thread_id, id, kind, label, target_ref, required, status,
  satisfied_by_evidence_id, satisfied_at, waive_reason, data_json, updated_at
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`;

const INSERT_EVIDENCE_SQL = `INSERT INTO work_item_evidence (
  server_id, thread_id, id, kind, external_uri, external_id, commit_sha,
  state, trust_level, source_plugin, observed_at, updated_at, data_json
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`;

const INSERT_RELATION_SQL = `INSERT INTO work_item_relations (
  server_id, thread_id, id, direction, kind, related_thread_id,
  related_key, related_title, related_stage, note, created_at, data_json, updated_at
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`;

const UPSERT_EVENT_SQL = `INSERT INTO work_item_events (
  server_id, thread_id, id, kind, from_status, to_status,
  actor_kind, actor_id, reason, evidence_id, at, data_json, updated_at
)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT(server_id, thread_id, id) DO UPDATE SET
  kind = excluded.kind,
  from_status = excluded.from_status,
  to_status = excluded.to_status,
  actor_kind = excluded.actor_kind,
  actor_id = excluded.actor_id,
  reason = excluded.reason,
  evidence_id = excluded.evidence_id,
  at = excluded.at,
  data_json = excluded.data_json,
  updated_at = excluded.updated_at`;

const UPSERT_DETAIL_ENTITY_SQL = `INSERT INTO entities_cache (server_id, kind, entity_key, room_id, payload_json, etag, sync_seq, updated_at, expires_at)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL)
ON CONFLICT(server_id, kind, entity_key) DO UPDATE SET
  room_id = excluded.room_id,
  payload_json = excluded.payload_json,
  etag = COALESCE(excluded.etag, entities_cache.etag),
  sync_seq = excluded.sync_seq,
  updated_at = excluded.updated_at,
  expires_at = NULL`;

const UPDATE_THREAD_PROJECTION_SQL = `UPDATE threads SET
  assignee_agent_id = ?,
  needs_you = ?,
  work_stage = ?,
  work_kind = ?,
  closure_kind = ?,
  first_done_at = ?,
  needs_decision = ?,
  blocked = ?,
  shipped_label = ?,
  regression_found = ?,
  lead_kind = ?,
  lead_agent_id = ?,
  summary_json = ?,
  updated_at = ?
WHERE server_id = ? AND id = ?`;

function deduplicateAssignments(lead: WorkAssignment | null | undefined, helpers: readonly WorkAssignment[] | undefined): WorkAssignment[] {
  const seenIds = new Set<number>();
  let hasLead = false;
  const result: WorkAssignment[] = [];
  const candidates: WorkAssignment[] = [...(lead ? [lead] : []), ...(helpers ?? [])];
  for (const assignment of candidates) {
    if (seenIds.has(assignment.id)) continue;
    if (assignment.role === "lead") {
      if (hasLead) continue;
      hasLead = true;
    }
    seenIds.add(assignment.id);
    result.push(assignment);
  }
  return result;
}

function assignmentParams(sid: string, threadId: number, assignment: WorkAssignment, ts: string): SqlParam[] {
  const s = serializeWorkItemAssignment(threadId, assignment, ts);
  return [sid, s.thread_id, s.id, s.principal_kind, s.agent_id, s.display_name, s.role, s.assigned_at, s.data_json, s.updated_at];
}

function checkParams(sid: string, threadId: number, check: ProofCheckView, ts: string): SqlParam[] {
  const s = serializeWorkItemCheck(threadId, check, ts);
  return [
    sid,
    s.thread_id,
    s.id,
    s.kind,
    s.label,
    s.target_ref,
    s.required,
    s.status,
    s.satisfied_by_evidence_id,
    s.satisfied_at,
    s.waive_reason,
    s.data_json,
    s.updated_at,
  ];
}

function evidenceParams(sid: string, threadId: number, evidence: WorkEvidenceView, ts: string): SqlParam[] {
  const s = serializeWorkItemEvidence(threadId, evidence, ts);
  return [
    sid,
    s.thread_id,
    s.id,
    s.kind,
    s.external_uri,
    s.external_id,
    s.commit_sha,
    s.state,
    s.trust_level,
    s.source_plugin,
    s.observed_at,
    s.updated_at,
    s.data_json,
  ];
}

function relationParams(sid: string, threadId: number, entry: DirectedWorkRelationEntry, ts: string): SqlParam[] {
  const s = serializeWorkItemRelation(threadId, entry.direction, entry.relation, ts);
  return [
    sid,
    s.thread_id,
    s.id,
    s.direction,
    s.kind,
    s.related_thread_id,
    s.related_key,
    s.related_title,
    s.related_stage,
    s.note,
    s.created_at,
    s.data_json,
    s.updated_at,
  ];
}

function eventParams(sid: string, threadId: number, event: WorkEventView, ts: string): SqlParam[] {
  const s = serializeWorkItemEvent(threadId, event, ts);
  return [
    sid,
    s.thread_id,
    s.id,
    s.kind,
    s.from_status,
    s.to_status,
    s.actor_kind,
    s.actor_id,
    s.reason,
    s.evidence_id,
    s.at,
    s.data_json,
    s.updated_at,
  ];
}

function rowToAssignment(row: SqlRow): MirrorWorkItemAssignmentRecord {
  const id = Number(row.id);
  const principalKind = String(row.principal_kind) as ActorKind;
  const agentId = (row.agent_id as string | null) ?? null;
  const displayName = String(row.display_name);
  const role = String(row.role) as AssignmentRole;
  const assignedAt = asString(row.assigned_at);
  return {
    serverId: String(row.server_id),
    threadId: Number(row.thread_id),
    id,
    principalKind,
    agentId,
    displayName,
    role,
    assignedAt,
    data: parseJsonSafe<WorkAssignment>(row.data_json as string, {
      id,
      principalKind,
      agentId,
      displayName,
      role,
      assignedAt,
    }),
    updatedAt: asString(row.updated_at),
  };
}

function rowToCheck(row: SqlRow): MirrorWorkItemCheckRecord {
  const id = Number(row.id);
  const kind = String(row.kind) as CheckKind;
  const label = String(row.label);
  const targetRef = (row.target_ref as string | null) ?? null;
  const required = Number(row.required ?? 0) === 1;
  const status = String(row.status) as CheckStatus;
  const satisfiedByEvidenceId = row.satisfied_by_evidence_id == null ? null : Number(row.satisfied_by_evidence_id);
  const satisfiedAt = (row.satisfied_at as string | null) ?? null;
  const waiveReason = (row.waive_reason as string | null) ?? null;
  return {
    serverId: String(row.server_id),
    threadId: Number(row.thread_id),
    id,
    kind,
    label,
    targetRef,
    required,
    status,
    satisfiedByEvidenceId,
    satisfiedAt,
    waiveReason,
    data: parseJsonSafe<ProofCheckView>(row.data_json as string, {
      id,
      kind,
      label,
      targetRef,
      required,
      status,
      satisfiedByEvidenceId,
      satisfiedAt,
      waiveReason,
    }),
    updatedAt: asString(row.updated_at),
  };
}

function rowToEvidence(row: SqlRow): MirrorWorkItemEvidenceRecord {
  const id = Number(row.id);
  const kind = String(row.kind) as EvidenceKind;
  const externalUri = String(row.external_uri);
  const externalId = (row.external_id as string | null) ?? null;
  const commitSha = (row.commit_sha as string | null) ?? null;
  const state = String(row.state) as EvidenceState;
  const trustLevel = String(row.trust_level) as EvidenceTrustLevel;
  const sourcePlugin = String(row.source_plugin);
  const observedAt = asString(row.observed_at);
  const updatedAt = asString(row.updated_at);
  return {
    serverId: String(row.server_id),
    threadId: Number(row.thread_id),
    id,
    kind,
    externalUri,
    externalId,
    commitSha,
    state,
    trustLevel,
    sourcePlugin,
    observedAt,
    updatedAt,
    data: parseJsonSafe<WorkEvidenceView>(row.data_json as string, {
      id,
      kind,
      externalUri,
      externalId,
      commitSha,
      state,
      trustLevel,
      sourcePlugin,
      observedAt,
      updatedAt,
    }),
  };
}

function rowToRelation(row: SqlRow): MirrorWorkItemRelationRecord {
  const id = Number(row.id);
  const direction = String(row.direction) as WorkItemRelationDirection;
  const kind = String(row.kind) as RelationKind;
  const relatedThreadId = Number(row.related_thread_id);
  const relatedKey = String(row.related_key);
  const relatedTitle = String(row.related_title);
  const relatedStage = String(row.related_stage) as WorkStatus;
  const note = (row.note as string | null) ?? null;
  const createdAt = asString(row.created_at);
  return {
    serverId: String(row.server_id),
    threadId: Number(row.thread_id),
    id,
    direction,
    kind,
    relatedThreadId,
    relatedKey,
    relatedTitle,
    relatedStage,
    note,
    createdAt,
    data: parseJsonSafe<WorkRelationRef>(row.data_json as string, {
      id,
      kind,
      threadId: relatedThreadId,
      key: relatedKey,
      title: relatedTitle,
      stage: relatedStage,
      note,
      createdAt,
    }),
    updatedAt: asString(row.updated_at),
  };
}

function rowToEvent(row: SqlRow): MirrorWorkItemEventRecord {
  const id = Number(row.id);
  const kind = String(row.kind) as WorkEventKind;
  const fromStatus = (row.from_status as WorkStatus | null) ?? null;
  const toStatus = (row.to_status as WorkStatus | null) ?? null;
  const actorKind = String(row.actor_kind) as ActorKind;
  const actorId = (row.actor_id as string | null) ?? null;
  const reason = (row.reason as string | null) ?? null;
  const evidenceId = row.evidence_id == null ? null : Number(row.evidence_id);
  const at = asString(row.at);
  return {
    serverId: String(row.server_id),
    threadId: Number(row.thread_id),
    id,
    kind,
    fromStatus,
    toStatus,
    actorKind,
    actorId,
    reason,
    evidenceId,
    at,
    data: parseJsonSafe<WorkEventView>(row.data_json as string, {
      id,
      kind,
      fromStatus,
      toStatus,
      actor: { kind: actorKind, id: actorId, displayName: actorId ?? actorKind },
      reason,
      evidenceId,
      at,
    }),
    updatedAt: asString(row.updated_at),
  };
}

function buildThreadProjectionUpdateParams(sid: string, summary: WorkItemSummary, existingSummaryJson: string, ts: string): SqlParam[] {
  const parsed = parseJsonSafe<Partial<ThreadSummary>>(existingSummaryJson, {});
  const merged: ThreadSummary = {
    ...(parsed as ThreadSummary),
    workItem: summary,
  };
  const assigneeAgentId = summary.lead ? (summary.lead.agentId ?? null) : (parsed.assigneeAgentId ?? parsed.work?.assigneeAgentId ?? null);
  return [
    assigneeAgentId,
    summary.needsYou ? 1 : 0,
    summary.stage,
    summary.workKind,
    summary.closureKind ?? null,
    summary.firstDoneAt ?? null,
    summary.needsDecision ? 1 : 0,
    summary.blocked ? 1 : 0,
    summary.shippedLabel ?? null,
    summary.regressionFound ? 1 : 0,
    summary.lead?.principalKind ?? null,
    summary.lead?.agentId ?? null,
    safeMirrorJson(merged),
    ts,
    sid,
    summary.threadId,
  ];
}

export function createWorkItemsStore(ctx: MirrorStoreContext) {
  function syncFromSummaryInTx(sid: string, summary: WorkItemSummary, ts: string): void {
    const threadId = summary.threadId;
    ctx.adapter.runSync("DELETE FROM work_item_assignments WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const assignment of deduplicateAssignments(summary.lead, summary.helpers)) {
      ctx.adapter.runSync(INSERT_ASSIGNMENT_SQL, assignmentParams(sid, threadId, assignment, ts));
    }

    ctx.adapter.runSync("DELETE FROM work_item_relations WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const entry of extractWorkItemSummaryRelations(summary)) {
      ctx.adapter.runSync(INSERT_RELATION_SQL, relationParams(sid, threadId, entry, ts));
    }

    if (summary.latestStatusEvent) {
      ctx.adapter.runSync(UPSERT_EVENT_SQL, eventParams(sid, threadId, summary.latestStatusEvent, ts));
    }
  }

  async function syncFromSummaryAsync(tx: SqliteAsyncTransaction, sid: string, summary: WorkItemSummary, ts: string): Promise<void> {
    const threadId = summary.threadId;
    await tx.runAsync("DELETE FROM work_item_assignments WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const assignment of deduplicateAssignments(summary.lead, summary.helpers)) {
      await tx.runAsync(INSERT_ASSIGNMENT_SQL, assignmentParams(sid, threadId, assignment, ts));
    }

    await tx.runAsync("DELETE FROM work_item_relations WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const entry of extractWorkItemSummaryRelations(summary)) {
      await tx.runAsync(INSERT_RELATION_SQL, relationParams(sid, threadId, entry, ts));
    }

    if (summary.latestStatusEvent) {
      await tx.runAsync(UPSERT_EVENT_SQL, eventParams(sid, threadId, summary.latestStatusEvent, ts));
    }
  }

  function syncFromDetailInTx(sid: string, detail: WorkItemDetail, ts: string): void {
    const threadId = detail.threadId;
    ctx.adapter.runSync("DELETE FROM work_item_assignments WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const assignment of deduplicateAssignments(detail.lead, detail.helpers)) {
      ctx.adapter.runSync(INSERT_ASSIGNMENT_SQL, assignmentParams(sid, threadId, assignment, ts));
    }

    ctx.adapter.runSync("DELETE FROM work_item_checks WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const check of detail.proofChecks) {
      ctx.adapter.runSync(INSERT_CHECK_SQL, checkParams(sid, threadId, check, ts));
    }

    ctx.adapter.runSync("DELETE FROM work_item_evidence WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const evidence of detail.evidence) {
      ctx.adapter.runSync(INSERT_EVIDENCE_SQL, evidenceParams(sid, threadId, evidence, ts));
    }

    ctx.adapter.runSync("DELETE FROM work_item_relations WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const entry of extractWorkItemDetailRelations(detail)) {
      ctx.adapter.runSync(INSERT_RELATION_SQL, relationParams(sid, threadId, entry, ts));
    }

    ctx.adapter.runSync("DELETE FROM work_item_events WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const event of detail.statusHistory) {
      ctx.adapter.runSync(UPSERT_EVENT_SQL, eventParams(sid, threadId, event, ts));
    }
  }

  async function syncFromDetailAsync(tx: SqliteAsyncTransaction, sid: string, detail: WorkItemDetail, ts: string): Promise<void> {
    const threadId = detail.threadId;
    await tx.runAsync("DELETE FROM work_item_assignments WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const assignment of deduplicateAssignments(detail.lead, detail.helpers)) {
      await tx.runAsync(INSERT_ASSIGNMENT_SQL, assignmentParams(sid, threadId, assignment, ts));
    }

    await tx.runAsync("DELETE FROM work_item_checks WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const check of detail.proofChecks) {
      await tx.runAsync(INSERT_CHECK_SQL, checkParams(sid, threadId, check, ts));
    }

    await tx.runAsync("DELETE FROM work_item_evidence WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const evidence of detail.evidence) {
      await tx.runAsync(INSERT_EVIDENCE_SQL, evidenceParams(sid, threadId, evidence, ts));
    }

    await tx.runAsync("DELETE FROM work_item_relations WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const entry of extractWorkItemDetailRelations(detail)) {
      await tx.runAsync(INSERT_RELATION_SQL, relationParams(sid, threadId, entry, ts));
    }

    await tx.runAsync("DELETE FROM work_item_events WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    for (const event of detail.statusHistory) {
      await tx.runAsync(UPSERT_EVENT_SQL, eventParams(sid, threadId, event, ts));
    }
  }

  function updateThreadProjectionFromSummaryInTx(sid: string, summary: WorkItemSummary, ts: string): void {
    const row = ctx.adapter.getFirstSync<{ summary_json: string }>("SELECT summary_json FROM threads WHERE server_id = ? AND id = ?", [
      sid,
      summary.threadId,
    ]);
    if (!row) return;
    ctx.adapter.runSync(UPDATE_THREAD_PROJECTION_SQL, buildThreadProjectionUpdateParams(sid, summary, row.summary_json, ts));
  }

  async function updateThreadProjectionFromSummaryAsync(
    tx: SqliteAsyncTransaction,
    sid: string,
    summary: WorkItemSummary,
    ts: string,
  ): Promise<void> {
    const row = await tx.getFirstAsync<{ summary_json: string }>("SELECT summary_json FROM threads WHERE server_id = ? AND id = ?", [
      sid,
      summary.threadId,
    ]);
    if (!row) return;
    await tx.runAsync(UPDATE_THREAD_PROJECTION_SQL, buildThreadProjectionUpdateParams(sid, summary, row.summary_json, ts));
  }

  function upsertDetailEntityInTx(sid: string, detail: WorkItemDetail, etag: string | null | undefined, syncSeq: number, ts: string): void {
    ctx.adapter.runSync(UPSERT_DETAIL_ENTITY_SQL, [
      sid,
      ENTITY_KINDS.WORK_ITEM_DETAIL,
      String(detail.threadId),
      detail.threadId,
      safeMirrorJson(detail),
      etag ?? null,
      syncSeq,
      ts,
    ]);
  }

  function deleteWorkItemInTx(sid: string, threadId: number): void {
    ctx.adapter.runSync("DELETE FROM work_item_assignments WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    ctx.adapter.runSync("DELETE FROM work_item_checks WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    ctx.adapter.runSync("DELETE FROM work_item_evidence WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    ctx.adapter.runSync("DELETE FROM work_item_relations WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    ctx.adapter.runSync("DELETE FROM work_item_events WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    ctx.adapter.runSync("DELETE FROM entities_cache WHERE server_id = ? AND kind = ? AND entity_key = ?", [
      sid,
      ENTITY_KINDS.WORK_ITEM_DETAIL,
      String(threadId),
    ]);
  }

  async function deleteWorkItemAsync(tx: SqliteAsyncTransaction, sid: string, threadId: number): Promise<void> {
    await tx.runAsync("DELETE FROM work_item_assignments WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    await tx.runAsync("DELETE FROM work_item_checks WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    await tx.runAsync("DELETE FROM work_item_evidence WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    await tx.runAsync("DELETE FROM work_item_relations WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    await tx.runAsync("DELETE FROM work_item_events WHERE server_id = ? AND thread_id = ?", [sid, threadId]);
    await tx.runAsync("DELETE FROM entities_cache WHERE server_id = ? AND kind = ? AND entity_key = ?", [
      sid,
      ENTITY_KINDS.WORK_ITEM_DETAIL,
      String(threadId),
    ]);
  }

  function saveWorkItemDetail(serverId: string, detail: WorkItemDetail, etag?: string | null, fetchedAt?: string): void {
    const sid = assertServerId(serverId);
    const ts = fetchedAt ?? ctx.now();
    const summary = extractWorkItemSummaryFromDetail(detail);
    ctx.adapter.withTransactionSync(() => {
      upsertDetailEntityInTx(sid, detail, etag, 0, ts);
      syncFromDetailInTx(sid, detail, ts);
      updateThreadProjectionFromSummaryInTx(sid, summary, ts);
      const threadRow = ctx.adapter.getFirstSync<{ detail_json: string | null }>(
        "SELECT detail_json FROM threads WHERE server_id = ? AND id = ?",
        [sid, detail.threadId],
      );
      if (threadRow?.detail_json) {
        const parsed = parseJsonSafe<unknown>(threadRow.detail_json, null);
        if (typeof parsed === "object" && parsed !== null && !Array.isArray(parsed)) {
          const updatedDetail = {
            ...(parsed as Record<string, unknown>),
            workItem: summary,
            workItemDetail: detail,
          };
          ctx.adapter.runSync("UPDATE threads SET detail_json = ? WHERE server_id = ? AND id = ?", [
            safeMirrorJson(updatedDetail),
            sid,
            detail.threadId,
          ]);
        }
      }
    });
  }

  function getWorkItemDetail(serverId: string, threadId: number): WorkItemDetail | null {
    const sid = assertServerId(serverId);
    const cached = ctx.adapter.getFirstSync<{ payload_json: string }>(
      "SELECT payload_json FROM entities_cache WHERE server_id = ? AND kind = ? AND entity_key = ?",
      [sid, ENTITY_KINDS.WORK_ITEM_DETAIL, String(threadId)],
    );
    if (cached) {
      const parsed = parseJsonSafe<unknown>(cached.payload_json, null);
      if (isWorkItemDetail(parsed)) return parsed;
    }
    const threadRow = ctx.adapter.getFirstSync<{ detail_json: string | null }>(
      "SELECT detail_json FROM threads WHERE server_id = ? AND id = ? AND deleted_at IS NULL",
      [sid, threadId],
    );
    if (threadRow?.detail_json) {
      const parsed = parseJsonSafe<unknown>(threadRow.detail_json, null);
      return extractWorkItemDetailFromThreadDetail(parsed);
    }
    return null;
  }

  function deleteWorkItem(serverId: string, threadId: number): void {
    const sid = assertServerId(serverId);
    ctx.adapter.withTransactionSync(() => {
      deleteWorkItemInTx(sid, threadId);
    });
  }

  function listWorkItems(serverId: string, filter: WorkItemListFilter = {}): MirrorThreadRecord[] {
    const sid = assertServerId(serverId);
    const clauses: string[] = ["server_id = ?", "deleted_at IS NULL", "work_kind IS NOT NULL"];
    const params: SqlParam[] = [sid];

    if (filter.spaceId !== undefined) {
      clauses.push("space_id = ?");
      params.push(filter.spaceId);
    }
    if (filter.workKind !== undefined) {
      clauses.push("work_kind = ?");
      params.push(filter.workKind);
    }
    if (filter.stages !== undefined) {
      if (filter.stages.length === 0) return [];
      clauses.push(`work_stage IN (${filter.stages.map(() => "?").join(", ")})`);
      params.push(...filter.stages);
    }
    if (filter.leadAgentId !== undefined) {
      clauses.push("lead_agent_id = ?");
      params.push(filter.leadAgentId);
    }
    if (filter.needsYouOnly) {
      clauses.push("needs_you = 1");
    }
    if (filter.needsDecisionOnly) {
      clauses.push("needs_decision = 1");
    }
    if (filter.blockedOnly) {
      clauses.push("blocked = 1");
    }
    if (filter.regressionFoundOnly) {
      clauses.push("regression_found = 1");
    }

    return ctx.adapter
      .getAllSync(`SELECT * FROM threads WHERE ${clauses.join(" AND ")} ORDER BY needs_you DESC, updated_at DESC, id DESC`, params)
      .map(rowToThread);
  }

  function listWorkItemAssignments(serverId: string, threadId: number): MirrorWorkItemAssignmentRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM work_item_assignments WHERE server_id = ? AND thread_id = ? ORDER BY id ASC", [sid, threadId])
      .map(rowToAssignment);
  }

  function listWorkItemsForAgent(serverId: string, agentId: string, role?: AssignmentRole): MirrorWorkItemAssignmentRecord[] {
    const sid = assertServerId(serverId);
    if (role !== undefined) {
      return ctx.adapter
        .getAllSync(
          "SELECT * FROM work_item_assignments WHERE server_id = ? AND agent_id = ? AND role = ? ORDER BY thread_id ASC, id ASC",
          [sid, agentId, role],
        )
        .map(rowToAssignment);
    }
    return ctx.adapter
      .getAllSync("SELECT * FROM work_item_assignments WHERE server_id = ? AND agent_id = ? ORDER BY thread_id ASC, id ASC", [sid, agentId])
      .map(rowToAssignment);
  }

  function listWorkItemChecks(serverId: string, threadId: number): MirrorWorkItemCheckRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM work_item_checks WHERE server_id = ? AND thread_id = ? ORDER BY id ASC", [sid, threadId])
      .map(rowToCheck);
  }

  function listWorkItemEvidence(serverId: string, threadId: number): MirrorWorkItemEvidenceRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM work_item_evidence WHERE server_id = ? AND thread_id = ? ORDER BY observed_at ASC, id ASC", [
        sid,
        threadId,
      ])
      .map(rowToEvidence);
  }

  function listWorkItemRelations(serverId: string, threadId: number): MirrorWorkItemRelationRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM work_item_relations WHERE server_id = ? AND thread_id = ? ORDER BY id ASC", [sid, threadId])
      .map(rowToRelation);
  }

  function listWorkItemEvents(serverId: string, threadId: number): MirrorWorkItemEventRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM work_item_events WHERE server_id = ? AND thread_id = ? ORDER BY at ASC, id ASC", [sid, threadId])
      .map(rowToEvent);
  }

  return {
    syncFromSummaryInTx,
    syncFromSummaryAsync,
    syncFromDetailInTx,
    syncFromDetailAsync,
    updateThreadProjectionFromSummaryInTx,
    updateThreadProjectionFromSummaryAsync,
    upsertDetailEntityInTx,
    deleteWorkItemInTx,
    deleteWorkItemAsync,
    saveWorkItemDetail,
    getWorkItemDetail,
    deleteWorkItem,
    listWorkItems,
    listWorkItemAssignments,
    listWorkItemsForAgent,
    listWorkItemChecks,
    listWorkItemEvidence,
    listWorkItemRelations,
    listWorkItemEvents,
  };
}
