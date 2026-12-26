import type {
  AssignThreadRequest,
  AssignThreadResponse,
  CancelDelegationRequest,
  CancelDelegationResponse,
  CreateThreadRequest,
  DelegationGroupListResponse,
  Goal,
  GoalCompass,
  GoalLinkWrite,
  GoalLinks,
  GoalPatch,
  Issue,
  NewTaskReply,
  NewTaskRequest,
  SendNowThreadReply,
  SendNowThreadRequest,
  SendThreadMessageReply,
  SendThreadMessageRequest,
  SnoozeNudge,
  TaskMessageRequest,
  TaskMessageResult,
  TaskPage,
  TaskPatch,
  TasksPage,
  TasksQuery,
  ThreadDetail,
  ThreadListQuery,
  ThreadListResponse,
  UpdateThreadRequest,
  UpdateThreadWorkRequest,
} from "../types.ts";
import { ASSISTANT, TASK_PATH } from "../wire.ts";
import { ApiError } from "./errors.ts";
import type { ApiTransport } from "./transport.ts";
import { T30, enc, filesFor, type QueryParams } from "./types.ts";

function isUnsupportedThreadRoute(err: unknown): boolean {
  return err instanceof ApiError && (err.status === 404 || err.status === 405 || err.status === 501);
}

function threadDetailToIssue(detail: ThreadDetail, fallbackTaskId: number): Issue {
  const work = detail.work;
  return {
    id: work?.taskId ?? fallbackTaskId,
    key: work?.key ?? detail.handle,
    title: detail.title,
    body: work?.brief ?? null,
    owner: work?.owner ?? ASSISTANT,
    status:
      work?.taskStatus ??
      (detail.status === "done"
        ? "done"
        : detail.status === "needs_you"
          ? "waiting"
          : detail.status === "archived"
            ? "canceled"
            : "working"),
    priority: work?.priority ?? 0,
    size: work?.size ?? null,
    due: work?.due ?? null,
    hard: work?.hard ?? false,
    deadline: work?.deadline ?? null,
    goal: work?.goal ?? null,
    pid: work?.project ?? null,
    today: work?.today ?? false,
    parkedUntil: work?.parkedUntil ?? null,
    eta: work?.eta ?? null,
    model: work?.model ?? null,
    tracked: work?.tracked ?? false,
    ultra: work?.ultra ?? false,
    progress: work?.progress ?? null,
    total: work?.total ?? null,
    unit: work?.unit ?? null,
    action: work?.action ?? null,
    decision: work?.decision ?? null,
    plan: work?.plan ?? detail.plan?.summary ?? null,
    updated: detail.updatedAt,
    spaceId: detail.spaceId,
    channelId: detail.channelId,
    threadRoom: detail.id,
    artifacts: detail.artifacts ?? [],
  };
}

export function createThreadsEndpoints(t: ApiTransport) {
  async function renameViaThread(id: number, title: string, roomId?: number | null): Promise<Issue> {
    const ref = roomId != null ? String(roomId) : `task:${id}`;
    try {
      const detail = await t.patch<ThreadDetail>(`threads/${enc(ref)}`, { title });
      return threadDetailToIssue(detail, id);
    } catch (err) {
      if (!isUnsupportedThreadRoute(err)) throw err;
      return t.patch<Issue>(`${TASK_PATH}${id}`, { title });
    }
  }

  return {
    listThreads(query: ThreadListQuery = {}, signal?: AbortSignal): Promise<ThreadListResponse> {
      return t.get<ThreadListResponse>("threads", query as QueryParams, signal);
    },

    createThread(request: CreateThreadRequest): Promise<ThreadDetail> {
      return t.post<ThreadDetail>("threads", request);
    },

    getThread(id: string | number, signal?: AbortSignal): Promise<ThreadDetail> {
      return t.get<ThreadDetail>(`threads/${enc(id)}`, undefined, signal);
    },

    updateThread(id: string | number, patch: UpdateThreadRequest): Promise<ThreadDetail> {
      return t.patch<ThreadDetail>(`threads/${enc(id)}`, patch);
    },

    sendThreadMessage(id: string | number, request: SendThreadMessageRequest): Promise<SendThreadMessageReply> {
      return t.post<SendThreadMessageReply>(`threads/${enc(id)}/messages`, { ...request, files: filesFor(request.files) }, T30);
    },

    sendNowThread(id: string | number, request: SendNowThreadRequest = {}): Promise<SendNowThreadReply> {
      return t.post<SendNowThreadReply>(`threads/${enc(id)}/send-now`, request, T30);
    },

    updateThreadWork(id: string | number, patch: UpdateThreadWorkRequest): Promise<ThreadDetail> {
      return t.patch<ThreadDetail>(`threads/${enc(id)}/work`, patch);
    },

    assignThread(id: string | number, request: AssignThreadRequest): Promise<AssignThreadResponse> {
      return t.post<AssignThreadResponse>(`threads/${enc(id)}/assign`, request);
    },

    listThreadDelegations(id: string | number, signal?: AbortSignal): Promise<DelegationGroupListResponse> {
      return t.get<DelegationGroupListResponse>(`threads/${enc(id)}/delegations`, undefined, signal);
    },

    cancelThreadDelegation(id: string | number, request: CancelDelegationRequest = { mode: "cascade" }): Promise<CancelDelegationResponse> {
      return t.post<CancelDelegationResponse>(`threads/${enc(id)}/delegation/cancel`, request);
    },

    async listTasks(query: TasksQuery = {}): Promise<Issue[]> {
      const page = await t.get<TasksPage>("tasks", {
        q: query.q ?? "",
        limit: query.limit,
        project: query.project,
        closed: query.closed ? 1 : undefined,
        archived: query.archived ? 1 : undefined,
        area: query.area,
        status: query.status?.join(","),
        owner: query.owner,
        spaceId: query.spaceId,
        channelId: query.channelId,
      });
      return page.tasks;
    },

    createTask(request: NewTaskRequest): Promise<NewTaskReply> {
      return t.post<NewTaskReply>("tasks", request);
    },

    patchTask(id: number, patch: TaskPatch): Promise<Issue> {
      if (typeof patch.title === "string" && patch.spaceId === undefined && patch.channelId === undefined) {
        return renameViaThread(id, patch.title);
      }
      return t.patch<Issue>(`${TASK_PATH}${id}`, patch);
    },

    getTask(id: number, signal?: AbortSignal): Promise<TaskPage> {
      return t.get<TaskPage>(`tasks/${id}`, undefined, { signal });
    },

    renameTask(id: number, title: string, roomId?: number | null): Promise<Issue> {
      return renameViaThread(id, title, roomId);
    },

    messageTask(id: number, request: TaskMessageRequest): Promise<TaskMessageResult> {
      return t.post<TaskMessageResult>(`tasks/${id}/message`, { text: request.text, files: filesFor(request.files) }, T30);
    },

    getGoalsCompass(signal?: AbortSignal): Promise<GoalCompass> {
      return t.get<GoalCompass>("goals/compass", undefined, signal);
    },

    patchGoal(id: number, patch: GoalPatch): Promise<Goal> {
      return t.patch<Goal>(`goals/${enc(id)}`, patch);
    },

    getGoalLinks(id: number, signal?: AbortSignal): Promise<GoalLinks> {
      return t.get<GoalLinks>(`goals/${enc(id)}/links`, undefined, signal);
    },

    putGoalLinks(id: number, links: GoalLinkWrite[]): Promise<GoalLinks> {
      return t.put<GoalLinks>(`goals/${enc(id)}/links`, { links });
    },

    addGoalLink(id: number, link: GoalLinkWrite): Promise<GoalLinks> {
      return t.post<GoalLinks>(`goals/${enc(id)}/links`, link);
    },

    deleteGoalLink(id: number, link: GoalLinkWrite): Promise<GoalLinks> {
      return t.del<GoalLinks>(`goals/${enc(id)}/links`, {
        targetKind: link.targetKind,
        targetId: link.targetId,
      });
    },

    snoozeGoalNudge(id: number, body?: SnoozeNudge): Promise<Goal> {
      return t.post<Goal>(`goals/${enc(id)}/nudge/snooze`, body ?? {});
    },
  };
}

export type ThreadsEndpoints = ReturnType<typeof createThreadsEndpoints>;
