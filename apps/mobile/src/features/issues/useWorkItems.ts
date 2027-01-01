// License: PolyForm-Noncommercial-1.0.0

import {
  buildWorkItemMetaIndex,
  computePr5BoardCounts,
  DEFAULT_DONE_WINDOW_DAYS,
  findWorkItems,
  projectIssuesBoard,
  projectLegacyOlderIssuesFallback,
  projectPr5BoardCard,
  projectPr5IssueDetail,
  projectPr5OlderIssues,
  type Pr5BoardCardView,
  type Pr5BoardCounts,
  type Pr5IssueDetailView,
  type Pr5NeedsBannerItem,
  type Pr5OlderIssueRowView,
  type ProjectedIssuesBoard,
} from "@opensecond/ext-tasks/work-items";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";
import { Alert } from "react-native";
import {
  isWorkItemRefusalError,
  type AddWorkCheckRequest,
  type AddWorkRelationRequest,
  type Issue,
  type IssuesBoardResponse,
  type ThreadDetail,
  type ThreadSummary,
  type TransitionWorkStageRequest,
  type UpdateWorkCheckRequest,
  type UpsertWorkAssignmentRequest,
  type WorkItemDetail,
  type WorkStatus,
} from "@/api";
import type { MirrorThreadRecord } from "@/mirror";
import { api, syncEngine, tasksMirror } from "@/services";
import { useMirror } from "@/state/hooks";
import { useOpenSecondState } from "@/state/queries";
import { queryKeys } from "@/state/query";

function toThreadSummaries(records: readonly (MirrorThreadRecord | ThreadSummary)[]): ThreadSummary[] {
  return records.map((entry) =>
    "summary" in entry && typeof entry.summary === "object" && entry.summary !== null ? entry.summary : (entry as ThreadSummary),
  );
}

function errorMessage(err: unknown): string {
  if (err instanceof Error && err.message.trim()) return err.message;
  return "Could not update this issue.";
}

function showMutationError(err: unknown): void {
  Alert.alert(isWorkItemRefusalError(err) ? "Blocked by proof rules" : "Action failed", errorMessage(err));
}

export interface UseIssuesBoardResult {
  board: ProjectedIssuesBoard;
  counts: Pr5BoardCounts;
  cardsByStage: {
    todo: Pr5BoardCardView[];
    working: Pr5BoardCardView[];
    in_review: Pr5BoardCardView[];
    done: Pr5BoardCardView[];
  };
  needsBannerItems: Pr5NeedsBannerItem[];
  isLoading: boolean;
  isFetching: boolean;
  refetch: () => void;
}

/**
 * Offline-first PR 5 board hook: projects frame-0 cards from the SQLite mirror (`threads`),
 * then refreshes via `GET /api/issues/board?doneWindowDays=14` + `GET /api/threads`.
 */
export function useIssuesBoard(spaceId: number | null | undefined, hostRoomId: number): UseIssuesBoardResult {
  const mirrorThreadRecords = useMirror((s) => s.threads);
  const mirrorThreads = useMemo(() => toThreadSummaries(mirrorThreadRecords), [mirrorThreadRecords]);
  const stateQuery = useOpenSecondState(hostRoomId);

  const query = useQuery({
    queryKey: queryKeys.issuesBoard(spaceId, DEFAULT_DONE_WINDOW_DAYS),
    queryFn: async () => {
      const [boardRes, threadRes] = await Promise.all([
        api.workItems.getBoard({
          spaceId: spaceId ?? undefined,
          includeBacklog: false,
          doneWindowDays: DEFAULT_DONE_WINDOW_DAYS,
        }),
        api.threads.list({ spaceId: spaceId ?? undefined, limit: 200 }).catch(() => ({ threads: [] as ThreadSummary[] })),
      ]);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid && threadRes.threads && threadRes.threads.length > 0) {
        syncEngine.ingestThreads(sid, threadRes.threads);
      }
      return { boardRes, threads: threadRes.threads ?? [] };
    },
  });

  const boardRes: IssuesBoardResponse | undefined = query.data?.boardRes;
  const liveThreads = query.data?.threads;

  const board = useMemo<ProjectedIssuesBoard>(() => {
    if (boardRes) {
      return {
        spaceId: boardRes.spaceId,
        doneWindowDays: boardRes.doneWindowDays,
        needsYou: boardRes.needsYou,
        columns: boardRes.columns,
        olderDone: [],
        olderDoneCount: boardRes.olderDoneCount,
        canceled: [],
        canceledCount: boardRes.canceledCount,
      };
    }
    return projectIssuesBoard(liveThreads?.length ? liveThreads : mirrorThreads, {
      spaceId: spaceId ?? undefined,
      includeBacklog: false,
      doneWindowDays: DEFAULT_DONE_WINDOW_DAYS,
    });
  }, [boardRes, liveThreads, mirrorThreads, spaceId]);

  const counts = useMemo(() => computePr5BoardCounts(board), [board]);

  const metaIndex = useMemo(
    () =>
      buildWorkItemMetaIndex({
        threads: [...mirrorThreads, ...(liveThreads ?? [])],
        issues: stateQuery.data?.issues,
        rooms: stateQuery.data?.rooms,
      }),
    [liveThreads, mirrorThreads, stateQuery.data?.issues, stateQuery.data?.rooms],
  );

  const { cardsByStage, needsBannerItems } = useMemo(() => {
    const mapStage = (items: typeof board.columns.todo) =>
      items.map((item) => {
        const meta = metaIndex.byThreadId.get(item.threadId) ?? metaIndex.byKey.get(item.key.toLowerCase());
        return projectPr5BoardCard(item, meta);
      });
    const nextCards = {
      todo: mapStage(board.columns.todo),
      working: mapStage(board.columns.working),
      in_review: mapStage(board.columns.inReview),
      done: mapStage(board.columns.done),
    };
    const banner: Pr5NeedsBannerItem[] = [];
    for (const stageCards of [nextCards.todo, nextCards.working, nextCards.in_review]) {
      for (const card of stageCards) {
        if (card.needsBannerItem) banner.push(card.needsBannerItem);
      }
    }
    return { cardsByStage: nextCards, needsBannerItems: banner };
  }, [board, metaIndex]);

  return {
    board,
    counts,
    cardsByStage,
    needsBannerItems,
    isLoading: query.isLoading && !boardRes && mirrorThreads.length === 0,
    isFetching: query.isFetching,
    refetch: () => {
      query.refetch().catch(() => undefined);
    },
  };
}

export interface UseWorkItemDetailResult {
  thread: ThreadDetail | null;
  detail: WorkItemDetail | null;
  view: Pr5IssueDetailView | null;
  isLoading: boolean;
  error: string | null;
  taskId: number | null;
  refetch: () => void;
}

/** Offline-first PR 5 finish-line detail hook hydrated from `tasksMirror.getWorkItemDetail` + `GET /api/threads/{id}`. */
export function useWorkItemDetail(threadId: number): UseWorkItemDetailResult {
  const activeServerId = useMirror((s) => s.serverId);
  const stateQuery = useOpenSecondState(threadId);
  const chiefName = stateQuery.data?.emberName?.name?.trim() || "Maya";

  const cachedDetail = useMemo<WorkItemDetail | null>(() => {
    const sid = activeServerId ?? syncEngine?.getActiveServerId?.();
    if (!sid || !tasksMirror?.getWorkItemDetail) return null;
    return tasksMirror.getWorkItemDetail(sid, threadId) ?? null;
  }, [activeServerId, threadId]);

  const query = useQuery({
    queryKey: queryKeys.workItemDetail(threadId),
    queryFn: async () => {
      const res = await api.workItems.getThread(threadId);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid && syncEngine.ingestThreadDetail) {
        syncEngine.ingestThreadDetail(sid, res, null);
      }
      if (sid && res.workItemDetail && tasksMirror?.saveWorkItemDetail) {
        tasksMirror.saveWorkItemDetail(sid, res.workItemDetail, null);
      }
      return res;
    },
  });

  const thread = query.data ?? null;
  const detail = thread?.workItemDetail ?? cachedDetail;

  const metaIndex = useMemo(
    () =>
      buildWorkItemMetaIndex({
        threads: thread ? [thread] : [],
        issues: stateQuery.data?.issues,
        rooms: stateQuery.data?.rooms,
      }),
    [stateQuery.data?.issues, stateQuery.data?.rooms, thread],
  );

  const meta = metaIndex.byThreadId.get(threadId) ?? (detail?.key ? metaIndex.byKey.get(detail.key.toLowerCase()) : undefined);

  const view = useMemo(() => (detail ? projectPr5IssueDetail(detail, meta, { chiefName }) : null), [chiefName, detail, meta]);

  return {
    thread,
    detail,
    view,
    isLoading: query.isLoading && !detail,
    error: query.isError && !detail ? errorMessage(query.error) : null,
    taskId: meta?.taskId ?? thread?.work?.taskId ?? null,
    refetch: () => {
      query.refetch().catch(() => undefined);
    },
  };
}

/** Searches older Done (> 14d) + cancelled issues pre-search, and all issues when typing. */
export function useOlderIssuesSearch(
  spaceId: number | null | undefined,
  queryText: string,
): {
  rows: Pr5OlderIssueRowView[];
  isLoading: boolean;
} {
  const mirrorThreadRecords = useMirror((s) => s.threads);
  const mirrorThreads = useMemo(() => toThreadSummaries(mirrorThreadRecords), [mirrorThreadRecords]);
  const stateQuery = useOpenSecondState(1);
  const trimmed = queryText.trim();
  const [debouncedQuery, setDebouncedQuery] = useState(trimmed);

  useEffect(() => {
    if (trimmed === debouncedQuery) return;
    const timer = setTimeout(() => setDebouncedQuery(trimmed), 220);
    return () => clearTimeout(timer);
  }, [debouncedQuery, trimmed]);

  const liveQuery = useQuery({
    queryKey: ["olderIssuesSearch", spaceId ?? "all", debouncedQuery],
    queryFn: async () => {
      const [threadRes, taskRes] = await Promise.all([
        api.threads
          .list({ spaceId: spaceId ?? undefined, includeArchived: true, q: debouncedQuery || undefined, limit: 200 })
          .catch(() => ({ threads: [] as ThreadSummary[] })),
        api.tasks
          .list({ spaceId: spaceId ?? undefined, closed: true, archived: true, q: debouncedQuery || undefined, limit: 100 })
          .catch(() => [] as Issue[]),
      ]);
      return { threads: threadRes.threads ?? [], tasks: taskRes ?? [] };
    },
  });

  const rows = useMemo<Pr5OlderIssueRowView[]>(() => {
    const mergedThreads = liveQuery.data?.threads?.length ? liveQuery.data.threads : mirrorThreads;
    const hits = findWorkItems(mergedThreads, {
      spaceId: spaceId ?? undefined,
      query: trimmed || undefined,
      doneWindowDays: DEFAULT_DONE_WINDOW_DAYS,
      includeCanceled: true,
      includeOlderDone: true,
    });
    const projected = projectPr5OlderIssues(hits, { query: trimmed, doneWindowDays: DEFAULT_DONE_WINDOW_DAYS });
    if (projected.length > 0) return projected;

    return projectLegacyOlderIssuesFallback([...(liveQuery.data?.tasks ?? []), ...(stateQuery.data?.issues ?? [])], {
      spaceId,
      query: trimmed,
      doneWindowDays: DEFAULT_DONE_WINDOW_DAYS,
      excludeThreadIds: new Set(projected.map((r) => r.threadId)),
    });
  }, [liveQuery.data, mirrorThreads, spaceId, stateQuery.data?.issues, trimmed]);

  return {
    rows,
    isLoading: liveQuery.isLoading && rows.length === 0,
  };
}

/** Shared lifecycle mutations for `IssueDetailScreen`, invalidating board, detail, threads, and state. */
export function useWorkItemMutations(threadId: number) {
  const qc = useQueryClient();

  const invalidateAll = () => {
    qc.invalidateQueries({ queryKey: queryKeys.allIssuesBoards }).catch(() => undefined);
    qc.invalidateQueries({ queryKey: queryKeys.workItemDetail(threadId) }).catch(() => undefined);
    qc.invalidateQueries({ queryKey: queryKeys.allThreads }).catch(() => undefined);
    qc.invalidateQueries({ queryKey: queryKeys.allStates }).catch(() => undefined);
  };

  const accept = useMutation({
    mutationFn: (note?: string) => api.workItems.accept(threadId, note ? { note } : {}),
    onSuccess: invalidateAll,
    onError: showMutationError,
  });

  const transitionStage = useMutation({
    mutationFn: (request: TransitionWorkStageRequest) => api.workItems.transitionStage(threadId, request),
    onSuccess: invalidateAll,
    onError: showMutationError,
  });

  const upsertAssignment = useMutation({
    mutationFn: (request: UpsertWorkAssignmentRequest) => api.workItems.upsertAssignment(threadId, request),
    onSuccess: invalidateAll,
    onError: showMutationError,
  });

  const removeAssignment = useMutation({
    mutationFn: (assignmentId: number) => api.workItems.removeAssignment(threadId, assignmentId),
    onSuccess: invalidateAll,
    onError: showMutationError,
  });

  const addCheck = useMutation({
    mutationFn: (request: AddWorkCheckRequest) => api.workItems.addCheck(threadId, request),
    onSuccess: invalidateAll,
    onError: showMutationError,
  });

  const updateCheck = useMutation({
    mutationFn: ({ targetThreadId, checkId, request }: { targetThreadId?: number; checkId: number; request: UpdateWorkCheckRequest }) =>
      api.workItems.updateCheck(targetThreadId ?? threadId, checkId, request),
    onSuccess: (_res, vars) => {
      invalidateAll();
      if (vars.targetThreadId != null && vars.targetThreadId !== threadId) {
        qc.invalidateQueries({ queryKey: queryKeys.workItemDetail(vars.targetThreadId) }).catch(() => undefined);
      }
    },
    onError: showMutationError,
  });

  const addWork = useMutation({
    mutationFn: async ({ channelId, title, currentStage }: { channelId: number; title: string; currentStage: WorkStatus }) => {
      await api.threads.create({ channelId, parentThreadId: threadId, title });
      if (currentStage !== "working") {
        await api.workItems.transitionStage(threadId, { stage: "working", reason: `Added work: ${title}` });
      } else {
        await api.workItems.getThread(threadId);
      }
    },
    onSuccess: invalidateAll,
    onError: showMutationError,
  });

  const deleteCheck = useMutation({
    mutationFn: (checkId: number) => api.workItems.deleteCheck(threadId, checkId),
    onSuccess: invalidateAll,
    onError: showMutationError,
  });

  const addRelation = useMutation({
    mutationFn: (request: AddWorkRelationRequest) => api.workItems.addRelation(threadId, request),
    onSuccess: invalidateAll,
    onError: showMutationError,
  });

  const removeRelation = useMutation({
    mutationFn: (relationId: number) => api.workItems.removeRelation(threadId, relationId),
    onSuccess: invalidateAll,
    onError: showMutationError,
  });

  const busy =
    accept.isPending ||
    transitionStage.isPending ||
    upsertAssignment.isPending ||
    removeAssignment.isPending ||
    addCheck.isPending ||
    updateCheck.isPending ||
    deleteCheck.isPending ||
    addRelation.isPending ||
    removeRelation.isPending ||
    addWork.isPending;

  return {
    accept,
    transitionStage,
    upsertAssignment,
    removeAssignment,
    addCheck,
    updateCheck,
    deleteCheck,
    addRelation,
    removeRelation,
    addWork,
    busy,
    invalidateAll,
  };
}
