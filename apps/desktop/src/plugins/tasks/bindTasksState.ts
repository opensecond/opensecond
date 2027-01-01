// License: PolyForm-Noncommercial-1.0.0

import type { StoreApi } from "zustand/vanilla";
import type { OpenSecondState, PluginLiveEvent, TaskLiveEvent } from "@/api/types.ts";
import type { WorkspaceState } from "@/state/workspaceStore.ts";
import { getBoundTasksWorkspaceStore, setBoundTasksWorkspaceStore, tasksStateStore } from "./tasksStateStore.ts";

function isTaskLiveEventPayload(payload: unknown): payload is TaskLiveEvent {
  if (!payload || typeof payload !== "object") return false;
  const candidate = payload as Partial<TaskLiveEvent>;
  return typeof candidate.taskId === "number" && Number.isFinite(candidate.taskId);
}

function findNewPluginEvents(prev: readonly PluginLiveEvent[], next: readonly PluginLiveEvent[]): readonly PluginLiveEvent[] {
  if (next.length === 0) return [];
  if (prev.length === 0) return next;
  const maxOverlap = Math.min(prev.length, next.length);
  for (let overlap = maxOverlap; overlap >= 1; overlap -= 1) {
    const prevStart = prev.length - overlap;
    let matched = true;
    for (let i = 0; i < overlap; i += 1) {
      if (prev[prevStart + i] !== next[i]) {
        matched = false;
        break;
      }
    }
    if (matched) {
      return next.slice(overlap);
    }
  }
  return next;
}

function extractWorkingRows(state: OpenSecondState, pluginState: Record<string, unknown>): NonNullable<OpenSecondState["working"]> {
  if (Array.isArray(state.working) && state.working.length > 0) return state.working;
  const tasksSlice = pluginState.tasks;
  if (tasksSlice && typeof tasksSlice === "object" && "working" in tasksSlice) {
    const candidate = (tasksSlice as { working?: unknown }).working;
    if (Array.isArray(candidate)) return candidate as NonNullable<OpenSecondState["working"]>;
  }
  return state.working ?? [];
}

/**
 * Subscribes the Tasks plugin store to generic Core `workspaceStore` `pluginEvents` and `state`
 * snapshots, handling `task_live`, `goals`, and `seenNeedTaskIds` notification deduplication
 * without any hardcoded task-domain state in Core `workspaceStore`.
 */
export function bindTasksStateToWorkspace(store: StoreApi<WorkspaceState>): () => void {
  setBoundTasksWorkspaceStore(store);
  const seenNeedTaskIds = new Set<number>();

  const initial = store.getState();
  let hasBaselineState = initial.connectionMode !== "preview" && initial.state !== null;
  if (hasBaselineState && initial.state) {
    for (const row of extractWorkingRows(initial.state, initial.pluginState)) {
      if (row.kind === "task" && (row.state === "needs_you" || Boolean(row.need)) && row.task && row.task > 0) {
        seenNeedTaskIds.add(row.task);
      }
    }
  }

  let lastPluginEvents: readonly PluginLiveEvent[] = initial.pluginEvents;
  let lastState: OpenSecondState | null = initial.state;
  let lastPrimaryUrl: string | null = initial.primaryUrl;
  let lastConnectionMode = initial.connectionMode;

  const unsub = store.subscribe((now, before) => {
    const serverChanged = now.primaryUrl !== lastPrimaryUrl;
    const enteredPreview = lastConnectionMode !== "preview" && now.connectionMode === "preview";
    const freshLiveConnect = before.state !== null && now.state === null && now.connectionMode === "live";
    if (serverChanged || enteredPreview || freshLiveConnect) {
      seenNeedTaskIds.clear();
      hasBaselineState = false;
      tasksStateStore.getState().resetTaskLive();
    }
    lastPrimaryUrl = now.primaryUrl;
    lastConnectionMode = now.connectionMode;

    if (now.pluginEvents !== lastPluginEvents) {
      const added = findNewPluginEvents(lastPluginEvents, now.pluginEvents);
      lastPluginEvents = now.pluginEvents;
      for (const evt of added) {
        if (evt.pluginId !== "tasks") continue;
        if (evt.topic === "task_live" && isTaskLiveEventPayload(evt.payload)) {
          const taskEvt = evt.payload;
          const prevEvt = tasksStateStore.getState().taskLiveById[taskEvt.taskId];
          const seenInStore = Boolean(now.state?.issues?.some((iss) => iss.id === taskEvt.taskId));
          const seenInExecutions = Boolean(now.state?.executions?.some((e) => e.task === taskEvt.taskId));
          const prevRunning = prevEvt ? prevEvt.state === "running" || prevEvt.state === "queued" : false;
          const nextRunning = taskEvt.state === "running" || taskEvt.state === "queued";
          tasksStateStore.getState().applyTaskLiveEvent(taskEvt, store);
          if (!seenInStore || prevRunning !== nextRunning || (nextRunning && !seenInExecutions)) {
            store
              .getState()
              .refreshRoomState(now.activeRoom)
              .catch(() => undefined);
          }
        } else if (evt.topic === "goals" || evt.topic === "goals_changed") {
          tasksStateStore.getState().bumpGoalsVersion();
        }
      }
    }

    if (now.state !== lastState) {
      lastState = now.state;
      if (now.state) {
        const nextNeedRows = extractWorkingRows(now.state, now.pluginState).filter(
          (w) => w.kind === "task" && (w.state === "needs_you" || Boolean(w.need)),
        );
        if (hasBaselineState && now.connectionMode !== "preview") {
          for (const row of nextNeedRows) {
            const tid = row.task ?? 0;
            if (tid > 0 && !seenNeedTaskIds.has(tid)) {
              const targetRoomId = now.state.rooms?.find((r) => row.pid != null && r.project === row.pid)?.id ?? 1;
              store.getState().notifyRoom({
                roomId: targetRoomId,
                importance: "important",
                eventTitle: "Needs your input",
                body: row.title,
                deepLink: `opensecond://task/${tid}`,
              });
            }
          }
        }
        hasBaselineState = true;
        for (const row of nextNeedRows) {
          if (row.task && row.task > 0) seenNeedTaskIds.add(row.task);
        }
      }
    }
  });

  return () => {
    unsub();
    if (getBoundTasksWorkspaceStore() === store) {
      setBoundTasksWorkspaceStore(null);
    }
  };
}
