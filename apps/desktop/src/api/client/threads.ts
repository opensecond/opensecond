import { createScopesClient } from "@opensecond/client-api/endpoints/scopes";
import { createTasksClient } from "@opensecond/client-api/endpoints/tasks";
import { createThreadsClient } from "@opensecond/client-api/endpoints/threads";
import type { Issue, TaskPatch, TasksQuery, ThreadDetail } from "../types.ts";
import { ASSISTANT } from "../wire.ts";
import { ApiError } from "./errors.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";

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
  const http = toOpenSecondHttp(t);
  const threads = createThreadsClient(http);
  const tasks = createTasksClient(http);
  const scopes = createScopesClient(http);

  async function renameViaThread(id: number, title: string, roomId?: number | null): Promise<Issue> {
    const ref = roomId != null ? String(roomId) : `task:${id}`;
    try {
      const detail = await threads.update(ref, { title });
      return threadDetailToIssue(detail, id);
    } catch (err) {
      if (!isUnsupportedThreadRoute(err)) throw err;
      return tasks.patch(id, { title });
    }
  }

  return {
    listThreads: threads.list,
    createThread: threads.create,
    getThread: threads.get,
    updateThread: threads.update,
    sendThreadMessage: threads.sendMessage,
    sendNowThread: threads.sendNow,
    updateThreadWork: threads.updateWork,
    assignThread: threads.assign,
    listThreadDelegations: threads.listDelegations,
    cancelThreadDelegation: threads.cancelDelegation,

    listTasks(query: TasksQuery = {}, signal?: AbortSignal): Promise<Issue[]> {
      return tasks.list({ ...query, q: query.q ?? "" }, signal);
    },

    createTask: tasks.create,

    patchTask(id: number, patch: TaskPatch): Promise<Issue> {
      if (typeof patch.title === "string" && patch.spaceId === undefined && patch.channelId === undefined) {
        return renameViaThread(id, patch.title);
      }
      return tasks.patch(id, patch);
    },

    getTask: tasks.get,

    renameTask(id: number, title: string, roomId?: number | null): Promise<Issue> {
      return renameViaThread(id, title, roomId);
    },

    messageTask: tasks.sendMessage,
    getGoalsCompass: scopes.getGoalsCompass,
    patchGoal: scopes.patchGoal,
    getGoalLinks: scopes.getGoalLinks,
    putGoalLinks: scopes.putGoalLinks,
    addGoalLink: scopes.addGoalLink,
    deleteGoalLink: scopes.deleteGoalLink,
    snoozeGoalNudge: scopes.snoozeGoalNudge,
  };
}

export type ThreadsEndpoints = ReturnType<typeof createThreadsEndpoints>;
