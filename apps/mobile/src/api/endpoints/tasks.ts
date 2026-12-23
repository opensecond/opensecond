import type { OpenSecondHttp } from "../http";
import type {
  Issue,
  SendThreadMessageReply,
  TaskMessageRequest,
  TaskMessageResult,
  TaskPage,
  TasksPage,
  TasksQuery,
  ThreadDetail,
} from "../types";
import { ASSISTANT, TASK_PATH } from "../wire";
import { fileForSend } from "./chat";
import { isUnsupportedThreadRoute } from "./threads";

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

export function taskEndpoints(http: OpenSecondHttp) {
  return {
    /**
     * Tasks from the whole list, done and archived ones too, newest first.
     * Kept on `/api/tasks` until `/api/threads` supports `owner`, `project`, `area`, `closed`, and `doneAt`.
     */
    async list(query: TasksQuery = {}): Promise<Issue[]> {
      const page = await http.get<TasksPage>("/api/tasks", {
        q: query.q ?? "",
        limit: query.limit,
        project: query.project,
        closed: query.closed ? 1 : undefined,
        archived: query.archived ? 1 : undefined,
        area: query.area,
        status: query.status?.join(","),
        owner: query.owner,
      });
      return page.tasks;
    },
    /** Legacy compatibility fallback for servers lacking `GET /api/threads/{id}`. */
    get(id: number, signal?: AbortSignal): Promise<TaskPage> {
      return http.get<TaskPage>(`/api/tasks/${id}`, undefined, { signal });
    },
    /** Renames a task via canonical `PATCH /api/threads/{roomId|task:<id>}`, falling back to `PATCH /api/tasks/{id}` on older servers. */
    async rename(id: number, title: string, roomId?: number | null): Promise<Issue> {
      const ref = roomId != null ? String(roomId) : `task:${id}`;
      try {
        const detail = await http.patch<ThreadDetail>(`/api/threads/${encodeURIComponent(ref)}`, { title });
        return threadDetailToIssue(detail, id);
      } catch (err) {
        if (!isUnsupportedThreadRoute(err)) throw err;
        return http.patch<Issue>(`${TASK_PATH}${id}`, { title });
      }
    },
    /** Sends a reply via canonical `POST /api/threads/{roomId|task:<id>}/messages`, falling back to `POST /api/tasks/{id}/message` on older servers. */
    async message(id: number, request: TaskMessageRequest, roomId?: number | null): Promise<TaskMessageResult> {
      const ref = roomId != null ? String(roomId) : `task:${id}`;
      const body = { text: request.text, files: (request.files ?? []).map(fileForSend) };
      try {
        const reply = await http.post<SendThreadMessageReply>(`/api/threads/${encodeURIComponent(ref)}/messages`, body, {
          timeoutMs: 30_000,
        });
        return threadMessageReplyToTaskMessageResult(reply);
      } catch (err) {
        if (!isUnsupportedThreadRoute(err)) throw err;
        return http.post<TaskMessageResult>(`/api/tasks/${id}/message`, body, { timeoutMs: 30_000 });
      }
    },
  };
}
