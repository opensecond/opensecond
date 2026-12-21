import { describe, expect, it, vi } from "vitest";
import { taskKey, type OpenSecondState } from "@/api";
import { openRoom, openRoomThread, openTask, resolveThreadRoom, type RoomNavigator, type ThreadNavigator } from "./openTask";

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
    expect(nav.popTo).toHaveBeenCalledWith("Tabs", { screen: "Chat", params: { room: 44 } });
    expect(nav.navigate).not.toHaveBeenCalled();
  });

  it("falls back to navigate('Tabs', ...) when popTo is absent on tab navigators", () => {
    const setRoom = vi.fn();
    const nav: RoomNavigator = {
      navigate: vi.fn(),
    };
    openRoom(nav, setRoom, 55);
    expect(setRoom).toHaveBeenCalledWith(55);
    expect(nav.navigate).toHaveBeenCalledWith("Tabs", { screen: "Chat", params: { room: 55 } });
  });

  it("opens the Task screen when no thread room is known", () => {
    const setRoom = vi.fn();
    const nav: RoomNavigator = {
      navigate: vi.fn(),
      popTo: vi.fn(),
    };
    openTask(nav, setRoom, 18, null);
    expect(setRoom).not.toHaveBeenCalled();
    expect(nav.navigate).toHaveBeenCalledWith("Task", { id: 18 });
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
    expect(nav.popTo).toHaveBeenCalledWith("Tabs", { screen: "Chat", params: { room: 99 } });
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
    expect(nav.navigate).toHaveBeenLastCalledWith("Tabs", { screen: "Chat", params: { room: 40 } });
  });

  it("falls back to Task only when no thread room exists", () => {
    const setRoom = vi.fn();
    const nav: ThreadNavigator = { navigate: vi.fn(), popTo: vi.fn() };
    openRoomThread(nav, setRoom, { id: "task:404", task: 404, session: null, title: "No room", threadRoom: null }, state);
    expect(setRoom).not.toHaveBeenCalled();
    expect(nav.navigate).toHaveBeenCalledWith("Task", { id: 404 });
  });

  it("opens Session for standalone session threads", () => {
    const setRoom = vi.fn();
    const nav: ThreadNavigator = { navigate: vi.fn() };
    openRoomThread(nav, setRoom, { id: "session:r-1", task: null, session: "r-1", title: "Live run", threadRoom: null }, state);
    expect(setRoom).not.toHaveBeenCalled();
    expect(nav.navigate).toHaveBeenCalledWith("Session", { id: "r-1", title: "Live run" });
  });
});
