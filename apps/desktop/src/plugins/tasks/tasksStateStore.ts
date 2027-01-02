// License: PolyForm-Noncommercial-1.0.0

import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import type { TaskLiveEvent } from "@/api/types.ts";
import { applyTaskLiveOverlay } from "@/features/chat/sidebar/threadHelpers.ts";
import { persistWorkspaceSnapshot } from "@/state/offlineCache.ts";
import type { WorkspaceState } from "@/state/workspaceStore.ts";

/** What the task launcher opens: a new task, or a run on a device for a task (a new one when `taskId` is absent). */
export type TaskLauncherState = { mode: "create"; owner?: "owner" | "assistant" } | { mode: "run"; taskId?: number; title?: string };

export interface TasksStateStore {
  /** The New Task / Run on device launcher (ADR 0038): a run on a device always belongs to a task. */
  taskLauncher: TaskLauncherState | null;
  /** Latest live SSE overlay per task id. */
  taskLiveById: Record<number, TaskLiveEvent>;
  /** Monotonic sequence counter incremented on every task-live update. */
  taskLiveSeq: number;
  /** Monotonic version counter incremented on every goals change event. */
  goalsVersion: number;

  openTaskLauncher: (launcher: TaskLauncherState | null) => void;
  applyTaskLiveEvent: (event: TaskLiveEvent, workspaceStore?: StoreApi<WorkspaceState> | null) => void;
  bumpGoalsVersion: () => void;
  resetTaskLive: () => void;
  reset: () => void;
}

let activeBoundWorkspaceStore: StoreApi<WorkspaceState> | null = null;

/** Sets the bound workspace store reference used by `applyTaskLiveEvent` when no explicit store is passed. */
export function setBoundTasksWorkspaceStore(store: StoreApi<WorkspaceState> | null): void {
  activeBoundWorkspaceStore = store;
}

/** Returns the currently bound workspace store reference, if any. */
export function getBoundTasksWorkspaceStore(): StoreApi<WorkspaceState> | null {
  return activeBoundWorkspaceStore;
}

/**
 * Plugin-side store holding Tasks & Goals live state (`taskLauncher`, `taskLiveById`, `taskLiveSeq`,
 * `goalsVersion`) decoupled from Core `workspaceStore`.
 */
export const tasksStateStore = createStore<TasksStateStore>((set) => ({
  taskLauncher: null,
  taskLiveById: {},
  taskLiveSeq: 0,
  goalsVersion: 0,

  openTaskLauncher: (taskLauncher) => set({ taskLauncher }),

  applyTaskLiveEvent: (event, workspaceStore) => {
    set((s) => ({
      taskLiveById: { ...s.taskLiveById, [event.taskId]: event },
      taskLiveSeq: s.taskLiveSeq + 1,
    }));

    const targetStore = workspaceStore !== undefined ? workspaceStore : activeBoundWorkspaceStore;
    if (!targetStore) return;
    const cur = targetStore.getState();
    const issues = cur.state?.issues;
    if (issues && cur.state) {
      const idx = issues.findIndex((iss) => iss.id === event.taskId);
      if (idx !== -1) {
        const nextIssues = [...issues];
        nextIssues[idx] = applyTaskLiveOverlay(issues[idx]!, event);
        targetStore.setState({ state: { ...cur.state, issues: nextIssues } });
      }
    }
    const next = targetStore.getState();
    if (next.connectionMode !== "preview" && next.primaryUrl && next.state) {
      persistWorkspaceSnapshot(next.primaryUrl, next.state.room, next.state);
    }
  },

  bumpGoalsVersion: () => set((s) => ({ goalsVersion: s.goalsVersion + 1 })),

  resetTaskLive: () => set({ taskLiveById: {}, taskLiveSeq: 0 }),

  reset: () => set({ taskLauncher: null, taskLiveById: {}, taskLiveSeq: 0, goalsVersion: 0 }),
}));

/** React selector hook over the plugin-side Tasks & Goals client state store. */
export function useTasksState<T>(selector: (state: TasksStateStore) => T): T {
  return useStore(tasksStateStore, selector);
}

/** Resets all plugin-side Tasks & Goals state (tests and full sign-out). */
export function resetTasksState(): void {
  activeBoundWorkspaceStore = null;
  tasksStateStore.getState().reset();
}
