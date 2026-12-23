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
import { TASK_PATH } from "../wire.ts";
import type { ApiTransport } from "./transport.ts";
import { T30, enc, filesFor, type QueryParams } from "./types.ts";

export function createThreadsEndpoints(t: ApiTransport) {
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
      return t.patch<Issue>(`${TASK_PATH}${id}`, patch);
    },

    getTask(id: number, signal?: AbortSignal): Promise<TaskPage> {
      return t.get<TaskPage>(`tasks/${id}`, undefined, { signal });
    },

    renameTask(id: number, title: string): Promise<Issue> {
      return t.patch<Issue>(`${TASK_PATH}${id}`, { title });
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
