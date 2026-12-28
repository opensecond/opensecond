import { useCallback, useEffect, useMemo, useSyncExternalStore } from "react";
import type { RoomFocusStateProvider } from "@opensecond/ext-focus/store";
import type { FocusRoomStateResponse, Issue, PluginDescriptor } from "@/api/types.ts";
import type { RingState } from "@/design-system/index.ts";
import { useRoomAgentThreads, agentTaskRoomId, type RoomAgentThread } from "@/features/shell/liveAgentWork.ts";
import { getDesktopKernel, getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { useRoomStrip, useWorkStripState, type StripPin } from "./workStripStore.ts";

const ROOM_FOCUS_CONTRIBUTION_POINT = "work_strip.room_focus";
const NOOP_SUBSCRIBE = () => () => undefined;
const NULL_SNAPSHOT = () => null;

const EMPTY_ISSUES: readonly Issue[] = [];
const EMPTY_PLUGINS: readonly PluginDescriptor[] = [];

/** One tab on a room's strip: a task or run at work, a Focus frame, or something you pinned. */
export interface StripItem {
  /** `task-<id>`, `session-<id>`, `frame-<id>` or `report-<url>`. */
  id: string;
  kind: "task" | "session" | "frame" | "report";
  taskId: number | null;
  sessionId: string | null;
  title: string;
  /** A task's key, for a task. */
  label: string | null;
  done: number | null;
  total: number | null;
  ring: RingState;
  waiting: boolean;
  /** Focus's active frame. */
  focusActive: boolean;
  pinned: boolean;
  url: string | null;
}

export interface StripInput {
  focus: FocusRoomStateResponse | null;
  threads: readonly RoomAgentThread[];
  pins: readonly StripPin[];
  dismissed: Readonly<Record<string, boolean>>;
  finished: readonly number[];
  issues: readonly Issue[];
  /** A task of this room open on its own page: it shows as a tab even when nothing else would show it. */
  openTaskId?: number | null;
}

/** Off the strip for good: done, canceled or archived. */
function gone(issue: Issue | undefined): boolean {
  return Boolean(issue && (issue.status === "done" || issue.status === "canceled" || issue.section === "archived"));
}

function ringOf(thread: RoomAgentThread | undefined): RingState {
  if (!thread) return "idle";
  return thread.waiting ? "waiting" : thread.running ? "running" : thread.finished ? "done" : "idle";
}

/**
 * A room's strip, left to right after Chat: Focus's active frame, its paused frames in stack order, other live work in
 * the room (running or waiting on you), then pins. Each task shows once, wherever it came from; finished (marked done,
 * or popped from Focus with Complete & Pop), closed and archived work never shows, and a closed item comes back only
 * when it starts waiting on you.
 */
export function buildStripItems({ focus, threads, pins, dismissed, finished, issues, openTaskId = null }: StripInput): StripItem[] {
  const issueById = new Map(issues.map((i) => [i.id, i]));
  const threadByTask = new Map(threads.filter((t) => t.taskId != null).map((t) => [t.taskId!, t]));
  const done = new Set(finished);
  // Complete & Pop finished a task's frame: its tab leaves with it, even while its last run winds down.
  const popped = new Set((focus?.frames ?? []).filter((f) => f.status === "completed" && f.taskId != null).map((f) => f.taskId!));
  const out = new Map<string, StripItem>();

  const taskItem = (taskId: number, title: string, extra: Partial<StripItem> = {}): StripItem => {
    const thread = threadByTask.get(taskId);
    const plan = issueById.get(taskId)?.plan;
    const total = thread?.planTotal ?? (plan?.total || null);
    return {
      id: `task-${taskId}`,
      kind: "task",
      taskId,
      sessionId: thread?.sessionId ?? null,
      title: thread?.title ?? issueById.get(taskId)?.title ?? title,
      label: issueById.get(taskId)?.key ?? `T-${taskId}`,
      done: total ? (thread?.planDone ?? plan?.done ?? 0) : null,
      total,
      ring: ringOf(thread),
      waiting: Boolean(thread?.waiting),
      focusActive: false,
      pinned: false,
      url: null,
      ...extra,
    };
  };
  const add = (item: StripItem) => {
    if (!out.has(item.id)) out.set(item.id, item);
  };

  if (focus) {
    const order = new Map((focus.returnStack ?? []).map((r, i) => [r.frameId, i]));
    const frames = (focus.frames ?? [])
      .filter((f) => f.status !== "archived" && f.status !== "completed")
      .sort((a, b) => {
        const rank = (id: string) => (id === focus.activeFrameId ? -1 : (order.get(id) ?? 1e9));
        return rank(a.id) - rank(b.id);
      });
    for (const frame of frames) {
      const focusActive = frame.id === focus.activeFrameId;
      if (frame.taskId != null) {
        add(taskItem(frame.taskId, frame.title, focusActive ? { focusActive } : {}));
        continue;
      }
      const steps = (focus.steps ?? []).filter((s) => s.frameId === frame.id);
      const stepsDone = steps.filter((s) => s.status === "done" || s.status === "skipped").length;
      add({
        id: `frame-${frame.id}`,
        kind: "frame",
        taskId: null,
        sessionId: null,
        title: frame.title,
        label: null,
        done: steps.length ? stepsDone : null,
        total: steps.length || null,
        ring: focusActive ? "running" : "idle",
        waiting: false,
        focusActive,
        pinned: false,
        url: null,
      });
    }
  }

  for (const thread of threads) {
    if (thread.taskId != null) {
      if (thread.finished && gone(issueById.get(thread.taskId))) continue;
      add(taskItem(thread.taskId, thread.title));
    } else if (thread.sessionId && !thread.finished) {
      add({
        id: `session-${thread.sessionId}`,
        kind: "session",
        taskId: null,
        sessionId: thread.sessionId,
        title: thread.title,
        label: null,
        done: null,
        total: null,
        ring: ringOf(thread),
        waiting: thread.waiting,
        focusActive: false,
        pinned: false,
        url: null,
      });
    }
  }

  for (const pin of pins) {
    const known = out.get(pin.id);
    if (known) known.pinned = true;
    else if (pin.kind === "task" && pin.taskId != null) add(taskItem(pin.taskId, pin.title, { pinned: true }));
    else if (pin.kind === "report" && pin.url)
      add({
        id: pin.id,
        kind: "report",
        taskId: null,
        sessionId: null,
        title: pin.title,
        label: null,
        done: null,
        total: null,
        ring: "idle",
        waiting: false,
        focusActive: false,
        pinned: true,
        url: pin.url,
      });
  }

  const items = [...out.values()].filter((item) => {
    if (item.taskId != null && (done.has(item.taskId) || popped.has(item.taskId) || gone(issueById.get(item.taskId)))) return false;
    if (!(item.id in dismissed)) return true;
    // Closed while it didn't need you, and now it does: it comes back.
    return item.waiting && !dismissed[item.id];
  });

  if (openTaskId != null && !items.some((i) => i.taskId === openTaskId) && !done.has(openTaskId)) {
    const issue = issueById.get(openTaskId);
    if (issue && !gone(issue)) items.push(taskItem(openTaskId, issue.title));
  }
  return items;
}

/**
 * Resolves the highest-priority `work_strip.room_focus` kernel contribution without importing any extension directly.
 * Returns `null` when the kernel has not booted or the contributing extension is disabled/unregistered.
 */
export function useKernelRoomFocusState(roomId: number, enabled: boolean): FocusRoomStateResponse | null {
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const client = useWorkspace((s) => s.getClient());

  const provider = useMemo(() => {
    void kernelVersion;
    return getDesktopKernel()?.resolveContributions<RoomFocusStateProvider>(ROOM_FOCUS_CONTRIBUTION_POINT)[0]?.value ?? null;
  }, [kernelVersion]);

  const subscribe = useCallback((listener: () => void) => (provider ? provider.subscribe(listener) : NOOP_SUBSCRIBE()), [provider]);
  const getSnapshot = provider ? () => provider.getRoomState(roomId) : NULL_SNAPSHOT;
  const state = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);

  useEffect(() => {
    if (!enabled || !provider) return;
    provider.ensureRoomLoaded(roomId);
  }, [enabled, provider, roomId, connectionMode, client]);

  return enabled && provider ? state : null;
}

/** Whether Focus can show in rooms: its plugin is on and draws the chat's right rail. */
export function useFocusAvailable(): boolean {
  const plugins = useWorkspace((s) => s.plugins ?? EMPTY_PLUGINS);
  return plugins.some((p) => p.enabled && Array.isArray(p.uiSlots) && p.uiSlots.some((slot) => slot.slot === "chat.rightRail"));
}

/** A room's strip items, and whether the page open now is one of this room's tasks (the strip stays over it). */
export function useWorkStripItems(roomId: number): { items: StripItem[]; routeInRoom: boolean } {
  const focusOn = useFocusAvailable();
  const focus = useKernelRoomFocusState(roomId, focusOn);
  const threads = useRoomAgentThreads(roomId);
  const { pins, dismissed } = useRoomStrip(roomId);
  const finished = useWorkStripState((s) => s.finished);
  const issues = useWorkspace((s) => s.state?.issues ?? EMPTY_ISSUES);
  const rooms = useWorkspace((s) => s.state?.rooms);
  const taskThreads = useWorkspace((s) => s.state?.taskThreads);
  const route = useWorkspace((s) => s.route);
  const routeTask = route.kind === "task" ? route.taskId : null;

  return useMemo(() => {
    const issue = routeTask == null ? undefined : issues.find((i) => i.id === routeTask);
    const routeInRoom = Boolean(issue && issue.owner !== "owner" && agentTaskRoomId(issue, rooms ?? [], taskThreads) === roomId);
    const items = buildStripItems({ focus, threads, pins, dismissed, finished, issues, openTaskId: routeInRoom ? routeTask : null });
    return { items, routeInRoom: routeInRoom || items.some((i) => i.taskId != null && i.taskId === routeTask) };
  }, [dismissed, finished, focus, issues, pins, roomId, rooms, routeTask, taskThreads, threads]);
}
