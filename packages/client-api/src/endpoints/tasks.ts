// License: PolyForm-Noncommercial-1.0.0

import type {
  Issue,
  NewTaskReply,
  NewTaskRequest,
  NewTaskView,
  ParsedFilter,
  ScheduledPage,
  SendThreadMessageReply,
  TaskMessageRequest,
  TaskMessageResult,
  TaskPage,
  TaskPatch,
  TaskQueryAnswer,
  TaskQueryRequest,
  TaskView,
  TaskViewPatch,
  TaskViews,
  TasksPage,
  TasksQuery,
  ThreadDetail,
} from "@opensecond/api-types";
import type { Query } from "../fetch";
import type { OpenSecondHttp } from "../http";
import { ASSISTANT } from "../wire";
import { threadPath } from "../workItems";
import { fileForSend } from "./chat";
import { isUnsupportedThreadRoute, threadMessagesPath } from "./threads";

/** Structural HTTP surface required by tasks, task views, and scheduled items client helpers. */
export type TasksHttp = Pick<OpenSecondHttp, "get" | "post" | "patch" | "delete">;

/** Route for listing or creating tasks (`GET` / `POST /api/tasks`). */
export const TASKS_PATH = "/api/tasks";

/** Route for running structured filtered task queries (`POST /api/tasks/query`). */
export const TASKS_QUERY_PATH = "/api/tasks/query";

/** Route for parsing natural-language text into a task filter (`POST /api/tasks/parse`). */
export const TASKS_PARSE_PATH = "/api/tasks/parse";

/** Route for listing or saving task views (`GET` / `POST /api/task-views`). */
export const TASK_VIEWS_PATH = "/api/task-views";

/** Route for listing scheduled items (`GET /api/scheduled`). */
export const SCHEDULED_PATH = "/api/scheduled";

/** Timeout used for task messaging and non-quick filter parsing requests. */
export const TASKS_REQUEST_TIMEOUT_MS = 30_000;

/** Path helper for `GET` / `PATCH /api/tasks/{id}`. */
export function taskPath(id: number): string {
  return `${TASKS_PATH}/${encodeURIComponent(String(id))}`;
}

/** Path helper for `POST /api/tasks/{id}/message`. */
export function taskMessagePath(id: number): string {
  return `${taskPath(id)}/message`;
}

/** Path helper for `PATCH` / `DELETE /api/task-views/{id}`. */
export function taskViewPath(id: number | string): string {
  return `${TASK_VIEWS_PATH}/${encodeURIComponent(String(id))}`;
}

function buildTasksQuery(query: TasksQuery): Query | undefined {
  const params: Query = {};
  if (query.q !== undefined) params.q = query.q;
  if (query.limit !== undefined) params.limit = query.limit;
  if (query.project !== undefined) params.project = query.project;
  if (query.closed) params.closed = 1;
  if (query.archived) params.archived = 1;
  if (query.area !== undefined) params.area = query.area;
  if (query.status !== undefined && query.status.length > 0) params.status = query.status.join(",");
  if (query.owner !== undefined) params.owner = query.owner;
  if (query.spaceId !== undefined) params.spaceId = query.spaceId;
  if (query.channelId !== undefined) params.channelId = query.channelId;
  return Object.keys(params).length > 0 ? params : undefined;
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

function threadMessageReplyToTaskMessageResult(reply: SendThreadMessageReply): TaskMessageResult {
  const to = reply.delivery === "worker" ? "worker" : reply.delivery === "runner_session" ? "session" : ASSISTANT;
  return {
    ok: reply.ok,
    to,
    ...(reply.sessionId != null ? { session: reply.sessionId } : {}),
    ...(reply.queued ? { queued: true } : {}),
  };
}

/** Creates a typed client facade bound to `http` covering tasks, task views, and scheduled items endpoints. */
export function createTasksClient(http: TasksHttp) {
  const listPage = (query: TasksQuery = {}, signal?: AbortSignal): Promise<TasksPage> =>
    http.get<TasksPage>(TASKS_PATH, buildTasksQuery(query), signal ? { signal } : undefined);

  const sendMessage = (id: number, request: TaskMessageRequest): Promise<TaskMessageResult> =>
    http.post<TaskMessageResult>(
      taskMessagePath(id),
      { text: request.text, files: (request.files ?? []).map(fileForSend) },
      { timeoutMs: TASKS_REQUEST_TIMEOUT_MS },
    );

  const listViewsPage = (signal?: AbortSignal): Promise<TaskViews> =>
    http.get<TaskViews>(TASK_VIEWS_PATH, undefined, signal ? { signal } : undefined);

  return {
    /** GET /api/tasks: returns the raw `TasksPage` envelope. */
    listPage,
    /** GET /api/tasks: lists tasks matching `query`. */
    list: async (query: TasksQuery = {}, signal?: AbortSignal): Promise<Issue[]> => (await listPage(query, signal)).tasks,
    /** POST /api/tasks: creates a task (program-key gated on the server). */
    create: (request: NewTaskRequest): Promise<NewTaskReply> => http.post<NewTaskReply>(TASKS_PATH, request),
    /** GET /api/tasks/{id}: reads one task page with history, subtasks, findings, links, and runs. */
    get: (id: number, signal?: AbortSignal): Promise<TaskPage> =>
      http.get<TaskPage>(taskPath(id), undefined, signal ? { signal } : undefined),
    /** PATCH /api/tasks/{id}: updates a task's title, Space, or Channel. */
    patch: (id: number, patch: TaskPatch): Promise<Issue> => http.patch<Issue>(taskPath(id), patch),
    /** Renames a task via canonical `PATCH /api/threads/{ref}`, falling back to `PATCH /api/tasks/{id}` on older servers. */
    rename: async (id: number, title: string, roomId?: number | null): Promise<Issue> => {
      const ref = roomId != null ? String(roomId) : `task:${id}`;
      try {
        const detail = await http.patch<ThreadDetail>(threadPath(ref), { title });
        return threadDetailToIssue(detail, id);
      } catch (err) {
        if (!isUnsupportedThreadRoute(err)) throw err;
        return http.patch<Issue>(taskPath(id), { title });
      }
    },
    /** POST /api/tasks/{id}/message: sends a reply directly to the legacy task message endpoint. */
    sendMessage,
    /** Sends a task reply via canonical `POST /api/threads/{ref}/messages`, falling back to `POST /api/tasks/{id}/message` on older servers. */
    message: async (id: number, request: TaskMessageRequest, roomId?: number | null): Promise<TaskMessageResult> => {
      const ref = roomId != null ? String(roomId) : `task:${id}`;
      const body = { text: request.text, files: (request.files ?? []).map(fileForSend) };
      try {
        const reply = await http.post<SendThreadMessageReply>(threadMessagesPath(ref), body, { timeoutMs: TASKS_REQUEST_TIMEOUT_MS });
        return threadMessageReplyToTaskMessageResult(reply);
      } catch (err) {
        if (!isUnsupportedThreadRoute(err)) throw err;
        return sendMessage(id, request);
      }
    },
    /** POST /api/tasks/query: runs a structured task filter query with facet counts. */
    query: (request: TaskQueryRequest, signal?: AbortSignal): Promise<TaskQueryAnswer> =>
      http.post<TaskQueryAnswer>(TASKS_QUERY_PATH, request, signal ? { signal } : undefined),
    /** POST /api/tasks/parse: parses plain text into a suggested task filter. */
    parse: (text: string, quick: boolean, signal?: AbortSignal): Promise<ParsedFilter> =>
      http.post<ParsedFilter>(
        TASKS_PARSE_PATH,
        { text, quick },
        quick
          ? signal
            ? { signal }
            : undefined
          : signal
            ? { signal, timeoutMs: TASKS_REQUEST_TIMEOUT_MS }
            : { timeoutMs: TASKS_REQUEST_TIMEOUT_MS },
      ),
    /** GET /api/task-views: returns the raw `TaskViews` envelope. */
    listViewsPage,
    /** GET /api/task-views: lists built-in and saved task views. */
    listViews: async (signal?: AbortSignal): Promise<TaskView[]> => (await listViewsPage(signal)).views,
    /** POST /api/task-views: saves a new task view. */
    createView: (view: NewTaskView): Promise<TaskView> => http.post<TaskView>(TASK_VIEWS_PATH, view),
    /** PATCH /api/task-views/{id}: updates a saved task view. */
    updateView: (id: number | string, patch: TaskViewPatch): Promise<TaskView> => http.patch<TaskView>(taskViewPath(id), patch),
    /** DELETE /api/task-views/{id}: deletes a saved task view. */
    deleteView: async (id: number | string): Promise<void> => {
      await http.delete<unknown>(taskViewPath(id));
    },
    /** GET /api/scheduled: lists everything with a next scheduled run. */
    listScheduled: (signal?: AbortSignal): Promise<ScheduledPage> =>
      http.get<ScheduledPage>(SCHEDULED_PATH, undefined, signal ? { signal } : undefined),
  };
}

export type TasksClient = ReturnType<typeof createTasksClient>;
