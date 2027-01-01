import { createThreadsClient } from "@opensecond/client-api/endpoints/threads";
import type { Issue, TaskPatch, TasksQuery } from "../types.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import { loadTasksDomainApi } from "./tasksApiLazy.ts";
import type { DesktopTasksApi } from "./tasksApiRuntime.ts";
import type { ApiTransport } from "./transport.ts";

export function createThreadsEndpoints(t: ApiTransport) {
  const threads = createThreadsClient(toOpenSecondHttp(t));
  const callTask =
    <K extends keyof DesktopTasksApi["tasks"]>(key: K) =>
    async (...args: Parameters<DesktopTasksApi["tasks"][K]>): Promise<Awaited<ReturnType<DesktopTasksApi["tasks"][K]>>> => {
      const api = await loadTasksDomainApi(t);
      return (api.tasks[key] as (...a: unknown[]) => unknown)(...args) as Awaited<ReturnType<DesktopTasksApi["tasks"][K]>>;
    };
  const callGoal =
    <K extends keyof DesktopTasksApi["goals"]>(key: K) =>
    async (...args: Parameters<DesktopTasksApi["goals"][K]>): Promise<Awaited<ReturnType<DesktopTasksApi["goals"][K]>>> => {
      const api = await loadTasksDomainApi(t);
      return (api.goals[key] as (...a: unknown[]) => unknown)(...args) as Awaited<ReturnType<DesktopTasksApi["goals"][K]>>;
    };

  return {
    listThreads: threads.list,
    createThread: threads.create,
    getThread: threads.get,
    updateThread: threads.update,
    sendThreadMessage: threads.sendMessage,
    sendNowThread: threads.sendNow,
    updateThreadWork: callTask("updateThreadWork"),
    assignThread: threads.assign,
    listThreadDelegations: threads.listDelegations,
    cancelThreadDelegation: threads.cancelDelegation,

    listTasks(query: TasksQuery = {}, signal?: AbortSignal): Promise<Issue[]> {
      return loadTasksDomainApi(t).then((api) => api.tasks.list({ ...query, q: query.q ?? "" }, signal));
    },
    createTask: callTask("create"),
    patchTask(id: number, patch: TaskPatch): Promise<Issue> {
      return loadTasksDomainApi(t).then((api) =>
        typeof patch.title === "string" && patch.spaceId === undefined && patch.channelId === undefined
          ? api.tasks.rename(id, patch.title)
          : api.tasks.patch(id, patch),
      );
    },
    getTask: callTask("get"),
    renameTask: callTask("rename"),
    messageTask: callTask("sendMessage"),
    getGoalsCompass: callGoal("getGoalsCompass"),
    patchGoal: callGoal("patchGoal"),
    getGoalLinks: callGoal("getGoalLinks"),
    putGoalLinks: callGoal("putGoalLinks"),
    addGoalLink: callGoal("addGoalLink"),
    deleteGoalLink: callGoal("deleteGoalLink"),
    snoozeGoalNudge: callGoal("snoozeGoalNudge"),
  };
}

export type ThreadsEndpoints = ReturnType<typeof createThreadsEndpoints>;
