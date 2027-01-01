// License: PolyForm-Noncommercial-1.0.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { buildPreviewState } from "@/state/previewFixtures.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { bindTasksStateToWorkspace } from "./bindTasksState.ts";
import { resetTasksState, tasksStateStore } from "./tasksStateStore.ts";

afterEach(() => {
  resetTasksState();
  vi.restoreAllMocks();
});

describe("tasksStateStore & Core workspaceStore decoupling", () => {
  it("keeps Core workspaceStore free of hardcoded task-domain fields and exposes generic pluginState", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const raw = store.getState() as unknown as Record<string, unknown>;
    expect("taskLauncher" in raw).toBe(false);
    expect("taskLiveById" in raw).toBe(false);
    expect("taskLiveSeq" in raw).toBe(false);
    expect("goalsVersion" in raw).toBe(false);
    expect("seenNeedTaskIds" in raw).toBe(false);
    expect(store.getState().pluginState).toEqual({});
    expect(store.getState().pluginEvents).toEqual([]);
    store.getState().dispose();
  });

  it("handles tasks plugin_event frames (task_live and goals) via generic workspaceStore.applyPluginEvent", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const baseState = buildPreviewState(1);
    const issue = baseState.issues?.[0];
    expect(issue).toBeDefined();
    store.setState({ state: { ...baseState, issues: [issue!] } });

    const refreshSpy = vi.spyOn(store.getState(), "refreshRoomState").mockResolvedValue(undefined);
    const unbind = bindTasksStateToWorkspace(store);

    store.getState().applyPluginEvent({
      pluginId: "tasks",
      topic: "task_live",
      payload: {
        taskId: issue!.id,
        status: "working",
        state: "running",
        doing: "Checking tests",
        planStep: "Run suite",
        updatedAt: "2026-12-28T10:00:00Z",
      },
      emittedAt: "2026-12-28T10:00:00Z",
    });

    expect(tasksStateStore.getState().taskLiveSeq).toBe(1);
    expect(tasksStateStore.getState().taskLiveById[issue!.id]).toMatchObject({
      taskId: issue!.id,
      doing: "Checking tests",
      state: "running",
    });
    expect(store.getState().state?.issues?.[0]?.live?.doing).toBe("Checking tests");
    expect(refreshSpy).toHaveBeenCalled();

    store.getState().applyPluginEvent({
      pluginId: "tasks",
      topic: "goals",
      payload: { goalId: 7, change: "updated" },
      emittedAt: "2026-12-28T10:01:00Z",
    });
    expect(tasksStateStore.getState().goalsVersion).toBe(1);

    // Non-tasks plugin events are ignored by the tasks state store.
    store.getState().applyPluginEvent({
      pluginId: "focus",
      topic: "goals",
      payload: {},
      emittedAt: "2026-12-28T10:02:00Z",
    });
    expect(tasksStateStore.getState().goalsVersion).toBe(1);

    // Resets taskLiveById when switching servers.
    store.setState({ primaryUrl: "http://127.0.0.1:19999" });
    expect(tasksStateStore.getState().taskLiveById).toEqual({});
    expect(tasksStateStore.getState().taskLiveSeq).toBe(0);

    unbind();
    store.getState().dispose();
  });

  it("deduplicates task need notifications per task id using plugin-owned seenNeedTaskIds", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const baseState = buildPreviewState(1);
    const notifySpy = vi.fn();
    store.setState({
      connectionMode: "live",
      primaryUrl: "http://127.0.0.1:18990",
      state: null,
      notifyRoom: notifySpy,
    });

    const unbind = bindTasksStateToWorkspace(store);

    // First live state establishes baseline without firing OS notifications.
    store.setState({
      state: {
        ...baseState,
        working: [{ id: "t-1", kind: "task", task: 101, title: "Existing need", state: "needs_you", who: "assistant" }],
      },
    });
    expect(notifySpy).not.toHaveBeenCalled();

    // Second live state with a new task needing input fires once; repeating it does not re-fire.
    store.setState({
      state: {
        ...baseState,
        working: [
          { id: "t-1", kind: "task", task: 101, title: "Existing need", state: "needs_you", who: "assistant" },
          { id: "t-2", kind: "task", task: 202, title: "Approve deploy", state: "needs_you", who: "assistant" },
        ],
      },
    });
    expect(notifySpy).toHaveBeenCalledTimes(1);
    expect(notifySpy).toHaveBeenCalledWith(
      expect.objectContaining({
        importance: "important",
        eventTitle: "Needs your input",
        body: "Approve deploy",
        deepLink: "opensecond://task/202",
      }),
    );

    store.setState({
      state: {
        ...baseState,
        working: [
          { id: "t-1", kind: "task", task: 101, title: "Existing need", state: "needs_you", who: "assistant" },
          { id: "t-2", kind: "task", task: 202, title: "Approve deploy", state: "needs_you", who: "assistant" },
        ],
      },
    });
    expect(notifySpy).toHaveBeenCalledTimes(1);

    unbind();
    store.getState().dispose();
  });
});
