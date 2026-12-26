// License: PolyForm-Noncommercial-1.0.0

import type {
  AcceptWorkItemRequest,
  AcceptWorkItemResponse,
  AddWorkCheckRequest,
  AddWorkRelationRequest,
  IssuesBoardQuery,
  IssuesBoardResponse,
  LinkPrEvidenceRequest,
  LinkPrEvidenceResponse,
  RecordBuildProvenanceRequest,
  RecordBuildProvenanceResponse,
  RevertBeforeShipRequest,
  RevertBeforeShipResponse,
  ThreadDetail,
  TransitionWorkStageRequest,
  TransitionWorkStageResponse,
  UpdateWorkCheckRequest,
  UpsertWorkAssignmentRequest,
  WorkAssignmentResponse,
  WorkCheckResponse,
  WorkItemDetail,
  WorkRelationResponse,
} from "@opensecond/api-types";
import { errorCodeOf } from "./errors";
import type { Query } from "./fetch";
import type { OpenSecondHttp, RequestOptions } from "./http";
import { CALLER_SCOPE_HEADER } from "./wire";

/** Structural HTTP surface required by the work-item lifecycle client helpers. */
export type WorkItemsHttp = Pick<OpenSecondHttp, "get" | "post" | "patch" | "delete">;

/** Optional per-request controls supported on work-item lifecycle endpoints. */
export interface WorkItemRequestOptions {
  signal?: AbortSignal;
  timeoutMs?: number;
  headers?: Record<string, string>;
  /** Optional `x-opensecond-scope` room identifier header. */
  callerScope?: number;
}

/** Route for fetching the Space issues board projection (`GET /api/issues/board`). */
export const ISSUES_BOARD_PATH = "/api/issues/board";

/** Route for recording repository- and commit-scoped release build provenance (`POST /api/builds/provenance`). */
export const BUILDS_PROVENANCE_PATH = "/api/builds/provenance";

/** Machine-readable refusal codes emitted by the server's work-item lifecycle routes. */
export const WORK_ITEM_ERROR_CODES = {
  OWNER_REQUIRED: "owner_required",
  LEAD_OR_OWNER_REQUIRED: "lead_or_owner_required",
  ZERO_CHECKS_MANUAL_CLOSE_REQUIRED: "zero_checks_manual_close_required",
  INVALID_TRANSITION: "invalid_transition",
  UNMET_CHECKS: "unmet_checks",
  ALL_REQUIRED_CHILDREN_CANCELED: "all_required_children_canceled",
  CANNOT_REVERT_SHIPPED_ITEM: "cannot_revert_shipped_item",
  INSUFFICIENT_EVIDENCE_TRUST: "insufficient_evidence_trust",
  RELATION_CYCLE: "relation_cycle",
  WORK_ITEM_REFUSED: "work_item_refused",
} as const;

export type WorkItemErrorCode = (typeof WORK_ITEM_ERROR_CODES)[keyof typeof WORK_ITEM_ERROR_CODES];

const WORK_ITEM_ERROR_CODE_SET = new Set<string>(Object.values(WORK_ITEM_ERROR_CODES));

function assertPositiveId(id: number, label: string): number {
  if (!Number.isSafeInteger(id) || id <= 0) {
    throw new RangeError(`${label} must be a positive safe integer, got ${String(id)}`);
  }
  return id;
}

function encodeThreadRef(threadRef: string | number): string {
  if (typeof threadRef === "number") {
    return String(assertPositiveId(threadRef, "threadRef"));
  }
  const trimmed = threadRef.trim();
  if (trimmed === "") {
    throw new RangeError("threadRef must be a non-empty string or positive safe integer");
  }
  return encodeURIComponent(trimmed);
}

function buildRequestOptions(options?: WorkItemRequestOptions): Omit<RequestOptions, "query" | "json" | "method"> {
  if (!options) return {};
  const headers: Record<string, string> | undefined =
    options.headers || options.callerScope !== undefined ? { ...options.headers } : undefined;
  if (options.callerScope !== undefined && headers) {
    headers[CALLER_SCOPE_HEADER] = String(assertPositiveId(options.callerScope, "callerScope"));
  }
  return {
    ...(options.signal !== undefined ? { signal: options.signal } : {}),
    ...(options.timeoutMs !== undefined ? { timeoutMs: options.timeoutMs } : {}),
    ...(headers !== undefined ? { headers } : {}),
  };
}

/** Path helper for `GET /api/threads/{id}`. */
export function threadPath(threadRef: string | number): string {
  return `/api/threads/${encodeThreadRef(threadRef)}`;
}

/** Path helper for `POST /api/threads/{id}/work/stage`. */
export function threadWorkStagePath(threadRef: string | number): string {
  return `${threadPath(threadRef)}/work/stage`;
}

/** Path helper for `POST /api/threads/{id}/work/accept`. */
export function threadWorkAcceptPath(threadRef: string | number): string {
  return `${threadPath(threadRef)}/work/accept`;
}

/** Path helper for `POST /api/threads/{id}/work/checks`. */
export function threadWorkChecksPath(threadRef: string | number): string {
  return `${threadPath(threadRef)}/work/checks`;
}

/** Path helper for `PATCH` / `DELETE /api/threads/{id}/work/checks/{check_id}`. */
export function threadWorkCheckPath(threadRef: string | number, checkId: number): string {
  return `${threadWorkChecksPath(threadRef)}/${assertPositiveId(checkId, "checkId")}`;
}

/** Path helper for `POST /api/threads/{id}/work/assignments`. */
export function threadWorkAssignmentsPath(threadRef: string | number): string {
  return `${threadPath(threadRef)}/work/assignments`;
}

/** Path helper for `DELETE /api/threads/{id}/work/assignments/{assignment_id}`. */
export function threadWorkAssignmentPath(threadRef: string | number, assignmentId: number): string {
  return `${threadWorkAssignmentsPath(threadRef)}/${assertPositiveId(assignmentId, "assignmentId")}`;
}

/** Path helper for `POST /api/threads/{id}/work/relations`. */
export function threadWorkRelationsPath(threadRef: string | number): string {
  return `${threadPath(threadRef)}/work/relations`;
}

/** Path helper for `DELETE /api/threads/{id}/work/relations/{relation_id}`. */
export function threadWorkRelationPath(threadRef: string | number, relationId: number): string {
  return `${threadWorkRelationsPath(threadRef)}/${assertPositiveId(relationId, "relationId")}`;
}

/** Path helper for `POST /api/threads/{id}/work/revert-before-ship`. */
export function threadWorkRevertBeforeShipPath(threadRef: string | number): string {
  return `${threadPath(threadRef)}/work/revert-before-ship`;
}

/** Path helper for `POST /api/threads/{id}/work/evidence/link-pr`. */
export function threadWorkLinkPrPath(threadRef: string | number): string {
  return `${threadPath(threadRef)}/work/evidence/link-pr`;
}

/** Returns `true` when `error` is an `ApiError` carrying a work-item lifecycle refusal code (or `code` when specified). */
export function isWorkItemRefusalError(error: unknown, code?: WorkItemErrorCode): boolean {
  const errCode = errorCodeOf(error);
  if (errCode === undefined) return false;
  return code !== undefined ? errCode === code : WORK_ITEM_ERROR_CODE_SET.has(errCode);
}

/** Fetches the grouped Space issues board projection (`GET /api/issues/board`). */
export function getIssuesBoard(
  http: WorkItemsHttp,
  query: IssuesBoardQuery = {},
  options?: WorkItemRequestOptions,
): Promise<IssuesBoardResponse> {
  const params: Query = {
    spaceId: query.spaceId,
    includeBacklog: query.includeBacklog,
    doneWindowDays: query.doneWindowDays,
  };
  return http.get<IssuesBoardResponse>(ISSUES_BOARD_PATH, params, buildRequestOptions(options));
}

/** Fetches full canonical thread detail including `workItem` and `workItemDetail` (`GET /api/threads/{id}`). */
export function getWorkItemThread(
  http: WorkItemsHttp,
  threadRef: string | number,
  options?: WorkItemRequestOptions,
): Promise<ThreadDetail> {
  return http.get<ThreadDetail>(threadPath(threadRef), undefined, buildRequestOptions(options));
}

/** Transitions a work item's canonical lifecycle stage (`POST /api/threads/{id}/work/stage`). */
export function transitionWorkStage(
  http: WorkItemsHttp,
  threadRef: string | number,
  request: TransitionWorkStageRequest,
  options?: WorkItemRequestOptions,
): Promise<TransitionWorkStageResponse> {
  return http.post<TransitionWorkStageResponse>(threadWorkStagePath(threadRef), request, buildRequestOptions(options));
}

/** Records human-owner acceptance (`POST /api/threads/{id}/work/accept`). */
export function acceptWorkItem(
  http: WorkItemsHttp,
  threadRef: string | number,
  request: AcceptWorkItemRequest = {},
  options?: WorkItemRequestOptions,
): Promise<AcceptWorkItemResponse> {
  return http.post<AcceptWorkItemResponse>(threadWorkAcceptPath(threadRef), request, buildRequestOptions(options));
}

/** Adds a Definition-of-Done check (`POST /api/threads/{id}/work/checks`). */
export function addWorkCheck(
  http: WorkItemsHttp,
  threadRef: string | number,
  request: AddWorkCheckRequest,
  options?: WorkItemRequestOptions,
): Promise<WorkCheckResponse> {
  return http.post<WorkCheckResponse>(threadWorkChecksPath(threadRef), request, buildRequestOptions(options));
}

/** Updates a Definition-of-Done check (`PATCH /api/threads/{id}/work/checks/{check_id}`). */
export function updateWorkCheck(
  http: WorkItemsHttp,
  threadRef: string | number,
  checkId: number,
  request: UpdateWorkCheckRequest,
  options?: WorkItemRequestOptions,
): Promise<WorkCheckResponse> {
  return http.patch<WorkCheckResponse>(threadWorkCheckPath(threadRef, checkId), request, buildRequestOptions(options));
}

/** Removes a Definition-of-Done check (`DELETE /api/threads/{id}/work/checks/{check_id}`). */
export function deleteWorkCheck(
  http: WorkItemsHttp,
  threadRef: string | number,
  checkId: number,
  options?: WorkItemRequestOptions,
): Promise<WorkItemDetail> {
  return http.delete<WorkItemDetail>(threadWorkCheckPath(threadRef, checkId), buildRequestOptions(options));
}

/** Inserts or replaces a role assignment (`POST /api/threads/{id}/work/assignments`). */
export function upsertWorkAssignment(
  http: WorkItemsHttp,
  threadRef: string | number,
  request: UpsertWorkAssignmentRequest,
  options?: WorkItemRequestOptions,
): Promise<WorkAssignmentResponse> {
  return http.post<WorkAssignmentResponse>(threadWorkAssignmentsPath(threadRef), request, buildRequestOptions(options));
}

/** Removes a non-lead role assignment (`DELETE /api/threads/{id}/work/assignments/{assignment_id}`). */
export function removeWorkAssignment(
  http: WorkItemsHttp,
  threadRef: string | number,
  assignmentId: number,
  options?: WorkItemRequestOptions,
): Promise<WorkItemDetail> {
  return http.delete<WorkItemDetail>(threadWorkAssignmentPath(threadRef, assignmentId), buildRequestOptions(options));
}

/** Adds a directed work-item relation edge (`POST /api/threads/{id}/work/relations`). */
export function addWorkRelation(
  http: WorkItemsHttp,
  threadRef: string | number,
  request: AddWorkRelationRequest,
  options?: WorkItemRequestOptions,
): Promise<WorkRelationResponse> {
  return http.post<WorkRelationResponse>(threadWorkRelationsPath(threadRef), request, buildRequestOptions(options));
}

/** Removes a directed work-item relation edge (`DELETE /api/threads/{id}/work/relations/{relation_id}`). */
export function removeWorkRelation(
  http: WorkItemsHttp,
  threadRef: string | number,
  relationId: number,
  options?: WorkItemRequestOptions,
): Promise<WorkItemDetail> {
  return http.delete<WorkItemDetail>(threadWorkRelationPath(threadRef, relationId), buildRequestOptions(options));
}

/** Reverts an unshipped `done` work item back to `in_review` (`POST /api/threads/{id}/work/revert-before-ship`). */
export function revertWorkItemBeforeShip(
  http: WorkItemsHttp,
  threadRef: string | number,
  request: RevertBeforeShipRequest = {},
  options?: WorkItemRequestOptions,
): Promise<RevertBeforeShipResponse> {
  return http.post<RevertBeforeShipResponse>(threadWorkRevertBeforeShipPath(threadRef), request, buildRequestOptions(options));
}

/** Binds a pull request as an unverified claim with pending `pr_merged` and `ci_green` checks (`POST /api/threads/{id}/work/evidence/link-pr`). */
export function linkWorkItemPr(
  http: WorkItemsHttp,
  threadRef: string | number,
  request: LinkPrEvidenceRequest,
  options?: WorkItemRequestOptions,
): Promise<LinkPrEvidenceResponse> {
  return http.post<LinkPrEvidenceResponse>(threadWorkLinkPrPath(threadRef), request, buildRequestOptions(options));
}

/** Records repository- and commit-scoped release build provenance (`POST /api/builds/provenance`). */
export function recordBuildProvenance(
  http: WorkItemsHttp,
  request: RecordBuildProvenanceRequest,
  options?: WorkItemRequestOptions,
): Promise<RecordBuildProvenanceResponse> {
  return http.post<RecordBuildProvenanceResponse>(BUILDS_PROVENANCE_PATH, request, buildRequestOptions(options));
}

/** Creates a typed client facade bound to `http` covering all work-item lifecycle endpoints. */
export function createWorkItemsClient(http: WorkItemsHttp) {
  return {
    getBoard: (query?: IssuesBoardQuery, options?: WorkItemRequestOptions) => getIssuesBoard(http, query, options),
    getThread: (threadRef: string | number, options?: WorkItemRequestOptions) => getWorkItemThread(http, threadRef, options),
    transitionStage: (threadRef: string | number, request: TransitionWorkStageRequest, options?: WorkItemRequestOptions) =>
      transitionWorkStage(http, threadRef, request, options),
    accept: (threadRef: string | number, request?: AcceptWorkItemRequest, options?: WorkItemRequestOptions) =>
      acceptWorkItem(http, threadRef, request, options),
    addCheck: (threadRef: string | number, request: AddWorkCheckRequest, options?: WorkItemRequestOptions) =>
      addWorkCheck(http, threadRef, request, options),
    updateCheck: (threadRef: string | number, checkId: number, request: UpdateWorkCheckRequest, options?: WorkItemRequestOptions) =>
      updateWorkCheck(http, threadRef, checkId, request, options),
    deleteCheck: (threadRef: string | number, checkId: number, options?: WorkItemRequestOptions) =>
      deleteWorkCheck(http, threadRef, checkId, options),
    upsertAssignment: (threadRef: string | number, request: UpsertWorkAssignmentRequest, options?: WorkItemRequestOptions) =>
      upsertWorkAssignment(http, threadRef, request, options),
    removeAssignment: (threadRef: string | number, assignmentId: number, options?: WorkItemRequestOptions) =>
      removeWorkAssignment(http, threadRef, assignmentId, options),
    addRelation: (threadRef: string | number, request: AddWorkRelationRequest, options?: WorkItemRequestOptions) =>
      addWorkRelation(http, threadRef, request, options),
    removeRelation: (threadRef: string | number, relationId: number, options?: WorkItemRequestOptions) =>
      removeWorkRelation(http, threadRef, relationId, options),
    revertBeforeShip: (threadRef: string | number, request?: RevertBeforeShipRequest, options?: WorkItemRequestOptions) =>
      revertWorkItemBeforeShip(http, threadRef, request, options),
    linkPr: (threadRef: string | number, request: LinkPrEvidenceRequest, options?: WorkItemRequestOptions) =>
      linkWorkItemPr(http, threadRef, request, options),
    recordBuildProvenance: (request: RecordBuildProvenanceRequest, options?: WorkItemRequestOptions) =>
      recordBuildProvenance(http, request, options),
  };
}

export type WorkItemsClient = ReturnType<typeof createWorkItemsClient>;
