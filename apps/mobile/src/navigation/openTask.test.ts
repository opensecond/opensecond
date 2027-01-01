import { describe, expect, it, vi } from "vitest";
import { taskKey, type OpenSecondState } from "@/api";
import {
  openRoom,
  openRoomThread,
  openSessionThread,
  openTask,
  resolveSessionThread,
  resolveThreadRoom,
  type RoomNavigator,
  type ThreadNavigator,
} from "./openTask";

describe("resolveThreadRoom", () => {
  const baseState = {
    issues: [{ id: 10, threadRoom: 20 }],
    taskThreads: [{ room: 30, task: 11, key: taskKey(11), title: "Indexed", status: "open", replies: 0 }],
    rooms: [{ id: 40, name: "Room 40", task: 12, unread: 0, needs: 0, busy: false, active: true }],
  } as unknown as OpenSecondState;

  it("prefers an explicit thread room id, then issue.threadRoom, then state.taskThreads, then state.rooms, else null", () => {
    expect(resolveThreadRoom(baseState, 10, 99)).toBe(99);
    expect(resolveThreadRoom(baseState, 10)).toBe(20);
    expect(resolveThreadRoom(baseState, 11)).toBe(30);
    expect(resolveThreadRoom(baseState, 12)).toBe(40);
    expect(resolveThreadRoom(baseState, 404)).toBeNull();
    expect(resolveThreadRoom(undefined, 10)).toBeNull();
  });
});

describe("openRoom and openTask", () => {
  it("uses popTo when available on pushed stack screens", () => {
    const setRoom = vi.fn();
    const nav: RoomNavigator = {
      navigate: vi.fn(),
      popTo: vi.fn(),
    };
    openTask(nav, setRoom, 12, 44);
    expect(setRoom).toHaveBeenCalledWith(44);
    expect(nav.popTo).toHaveBeenCalledWith("Chat", { room: 44 });
    expect(nav.navigate).not.toHaveBeenCalled();
  });

  it("pushes a Chat screen when push is requested and supported", () => {
    const setRoom = vi.fn();
    const nav: RoomNavigator = {
      navigate: vi.fn(),
      popTo: vi.fn(),
      push: vi.fn(),
    };
    openRoom(nav, setRoom, 66, { push: true });
    expect(setRoom).toHaveBeenCalledWith(66);
    expect(nav.push).toHaveBeenCalledWith("Chat", { room: 66 });
    expect(nav.popTo).not.toHaveBeenCalled();
    expect(nav.navigate).not.toHaveBeenCalled();
  });

  it("falls back to navigate('Chat', ...) when popTo and push are absent", () => {
    const setRoom = vi.fn();
    const nav: RoomNavigator = {
      navigate: vi.fn(),
    };
    openRoom(nav, setRoom, 55);
    expect(setRoom).toHaveBeenCalledWith(55);
    expect(nav.navigate).toHaveBeenCalledWith("Chat", { room: 55 });
  });

  it("falls back cleanly from push when push is absent", () => {
    const setRoom = vi.fn();
    const nav: RoomNavigator = {
      navigate: vi.fn(),
      popTo: vi.fn(),
    };
    openRoom(nav, setRoom, 77, { push: true });
    expect(setRoom).toHaveBeenCalledWith(77);
    expect(nav.popTo).toHaveBeenCalledWith("Chat", { room: 77 });
  });

  it("replaces the current screen when replace is requested on openRoom, openTask, and openSessionThread", () => {
    const setRoom = vi.fn();
    const nav: ThreadNavigator = {
      navigate: vi.fn(),
      popTo: vi.fn(),
      push: vi.fn(),
      replace: vi.fn(),
    };
    openRoom(nav, setRoom, 88, { replace: true });
    expect(setRoom).toHaveBeenCalledWith(88);
    expect(nav.replace).toHaveBeenCalledWith("Chat", { room: 88 });
    expect(nav.push).not.toHaveBeenCalled();
    expect(nav.popTo).not.toHaveBeenCalled();

    setRoom.mockClear();
    openTask(nav, setRoom, 18, null, { replace: true });
    expect(nav.replace).toHaveBeenLastCalledWith("ExtensionRoute", { routeId: "tasks.detail", title: "Task", params: { id: 18 } });

    openSessionThread(nav, setRoom, { id: "r-solo", title: "Solo" }, undefined, { replace: true });
    expect(nav.replace).toHaveBeenLastCalledWith("Session", { id: "r-solo", title: "Solo" });

    // Falls back gracefully when replace is absent.
    const fallbackNav: ThreadNavigator = { navigate: vi.fn(), popTo: vi.fn() };
    openRoom(fallbackNav, setRoom, 91, { replace: true });
    expect(fallbackNav.popTo).toHaveBeenCalledWith("Chat", { room: 91 });
    openTask(fallbackNav, setRoom, 19, null, { replace: true });
    expect(fallbackNav.navigate).toHaveBeenCalledWith("ExtensionRoute", { routeId: "tasks.detail", title: "Task", params: { id: 19 } });
    openSessionThread(fallbackNav, setRoom, { id: "r-solo-2" }, undefined, { replace: true });
    expect(fallbackNav.navigate).toHaveBeenCalledWith("Session", { id: "r-solo-2" });
  });

  it("opens the tasks.detail ExtensionRoute when no thread room is known", () => {
    const setRoom = vi.fn();
    const nav: RoomNavigator = {
      navigate: vi.fn(),
      popTo: vi.fn(),
    };
    openTask(nav, setRoom, 18, null);
    expect(setRoom).not.toHaveBeenCalled();
    expect(nav.navigate).toHaveBeenCalledWith("ExtensionRoute", { routeId: "tasks.detail", title: "Task", params: { id: 18 } });
  });
});

describe("openRoomThread", () => {
  const state = {
    issues: [{ id: 10, threadRoom: 20 }],
    taskThreads: [{ room: 30, task: 11, key: taskKey(11), title: "Indexed", status: "open", replies: 0 }],
    rooms: [{ id: 40, name: "Room 40", task: 12, unread: 0, needs: 0, busy: false, active: true }],
  } as unknown as OpenSecondState;

  it("jumps straight into thread.threadRoom when present", () => {
    const setRoom = vi.fn();
    const nav: ThreadNavigator = { navigate: vi.fn(), popTo: vi.fn() };
    openRoomThread(nav, setRoom, { id: "task:10", task: 10, session: null, title: "Draft", threadRoom: 99 }, state);
    expect(setRoom).toHaveBeenCalledWith(99);
    expect(nav.popTo).toHaveBeenCalledWith("Chat", { room: 99 });
    expect(nav.navigate).not.toHaveBeenCalled();
  });

  it("resolves threadRoom from state when thread.threadRoom is null", () => {
    const setRoom = vi.fn();
    const nav: ThreadNavigator = { navigate: vi.fn() };
    openRoomThread(nav, setRoom, { id: "task:10", task: 10, session: null, title: "From issue", threadRoom: null }, state);
    expect(setRoom).toHaveBeenLastCalledWith(20);
    openRoomThread(nav, setRoom, { id: "task:11", task: 11, session: null, title: "From taskThreads", threadRoom: null }, state);
    expect(setRoom).toHaveBeenLastCalledWith(30);
    openRoomThread(nav, setRoom, { id: "task:12", task: 12, session: null, title: "From rooms", threadRoom: null }, state);
    expect(setRoom).toHaveBeenLastCalledWith(40);
    expect(nav.navigate).toHaveBeenLastCalledWith("Chat", { room: 40 });
  });

  it("falls back to ExtensionRoute tasks.detail only when no thread room exists", () => {
    const setRoom = vi.fn();
    const nav: ThreadNavigator = { navigate: vi.fn(), popTo: vi.fn() };
    openRoomThread(nav, setRoom, { id: "task:404", task: 404, session: null, title: "No room", threadRoom: null }, state);
    expect(setRoom).not.toHaveBeenCalled();
    expect(nav.navigate).toHaveBeenCalledWith("ExtensionRoute", { routeId: "tasks.detail", title: "Task", params: { id: 404 } });
  });

  it("opens Session for standalone session threads", () => {
    const setRoom = vi.fn();
    const nav: ThreadNavigator = { navigate: vi.fn() };
    openRoomThread(nav, setRoom, { id: "session:r-1", task: null, session: "r-1", title: "Live run", threadRoom: null }, state);
    expect(setRoom).not.toHaveBeenCalled();
    expect(nav.navigate).toHaveBeenCalledWith("Session", { id: "r-1", title: "Live run" });
  });
});

describe("resolveSessionThread and openSessionThread", () => {
  const state = {
    issues: [{ id: 10, threadRoom: 20, live: { run: { session: "r-issue" } } }],
    sessions: [{ id: "r-direct", threadRoom: 55, tasks: [] }],
    mySessions: [{ id: "r-via-task", threadRoom: null, tasks: [10] }],
    executions: [{ id: "task:10", session: "r-exec", task: 10 }],
    taskThreads: [],
    rooms: [],
  } as unknown as OpenSecondState;

  it("resolves linked thread rooms from session.threadRoom, session.tasks, executions, and issues", () => {
    expect(resolveSessionThread(state, "r-direct")).toEqual({ threadRoom: 55, taskId: null });
    expect(resolveSessionThread(state, "r-via-task")).toEqual({ threadRoom: 20, taskId: 10 });
    expect(resolveSessionThread(state, "r-exec")).toEqual({ threadRoom: 20, taskId: 10 });
    expect(resolveSessionThread(state, "r-issue")).toEqual({ threadRoom: 20, taskId: 10 });
    expect(resolveSessionThread(state, "r-unknown")).toEqual({ threadRoom: null, taskId: null });
  });

  it("opens linked Chat thread with push when available, and falls back to Session when unlinked", () => {
    const setRoom = vi.fn();
    const nav: ThreadNavigator = { navigate: vi.fn(), push: vi.fn() };
    openSessionThread(nav, setRoom, { id: "r-via-task", title: "Via task" }, state, { push: true });
    expect(setRoom).toHaveBeenCalledWith(20);
    expect(nav.push).toHaveBeenCalledWith("Chat", { room: 20 });

    setRoom.mockClear();
    openSessionThread(nav, setRoom, { id: "r-orphan", title: "Orphan" }, state, { push: true, transcript: true });
    expect(nav.navigate).toHaveBeenCalledWith("Session", { id: "r-orphan", title: "Orphan", transcript: true });
  });
});
