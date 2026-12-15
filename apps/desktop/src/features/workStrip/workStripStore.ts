import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";

/** Something you pinned to a room's strip: a task, or an HTML report you want one click away. */
export interface StripPin {
  /** The strip item it becomes: `task-<id>` or `report-<url>`. */
  id: string;
  kind: "task" | "report";
  title: string;
  taskId?: number;
  url?: string;
}

/** One room's strip: what you pinned, what you closed, and the task docked beside its chat. */
export interface RoomStrip {
  pins: StripPin[];
  /** Closed items, each with whether it was waiting on you then: one that starts waiting on you comes back. */
  dismissed: Record<string, boolean>;
  /** The task docked beside the chat (Chat ◫ Task), if one is. */
  split: number | null;
  /** A New tab is open on this strip (the + button or ⌘T); it lives until you close it or open something in it. */
  newTab: boolean;
}

export interface WorkStripState {
  rooms: Record<number, RoomStrip>;
  /** Tasks finished from here: their tabs leave at once, before the server's next state says so. */
  finished: number[];
  /** The Focus rail beside the chat (remembered across launches). */
  focusOpen: boolean;
  /** While a task is docked, the Focus rail peeks over the chat instead. */
  focusPeek: boolean;
  /** What opening a split tucked away, so closing it can bring it back. */
  beforeSplit: { focusOpen: boolean; sidebarOpen: boolean | null } | null;
  /** The room whose strip is drawn open above the card; any other room keeps its floating island. */
  openRoom: number | null;
}

const FOCUS_OPEN_KEY = "opensecond:chat-focus-inspector";
const PINS_KEY = "opensecond:work-strip-pins";
const NO_ROOM: RoomStrip = { pins: [], dismissed: {}, split: null, newTab: false };

function read(key: string): string | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(key, value);
  } catch {
    // Storage can be unavailable in restricted contexts.
  }
}

function readPins(): Record<number, RoomStrip> {
  try {
    const raw = JSON.parse(read(PINS_KEY) ?? "{}") as Record<string, StripPin[]>;
    const rooms: Record<number, RoomStrip> = {};
    for (const [room, pins] of Object.entries(raw)) if (Array.isArray(pins)) rooms[Number(room)] = { ...NO_ROOM, pins };
    return rooms;
  } catch {
    return {};
  }
}

function initial(): WorkStripState {
  return {
    rooms: readPins(),
    finished: [],
    focusOpen: read(FOCUS_OPEN_KEY) === "true",
    focusPeek: false,
    beforeSplit: null,
    openRoom: null,
  };
}

export const workStripStore = createStore<WorkStripState>()(() => initial());

/** Back to what storage holds (tests). */
export function resetWorkStrip(): void {
  workStripStore.setState(initial(), true);
}

const roomOf = (roomId: number): RoomStrip => workStripStore.getState().rooms[roomId] ?? NO_ROOM;

function patchRoom(roomId: number, patch: Partial<RoomStrip>): void {
  workStripStore.setState((s) => ({ rooms: { ...s.rooms, [roomId]: { ...(s.rooms[roomId] ?? NO_ROOM), ...patch } } }));
}

function savePins(): void {
  const out: Record<number, StripPin[]> = {};
  for (const [room, strip] of Object.entries(workStripStore.getState().rooms)) if (strip.pins.length) out[Number(room)] = strip.pins;
  write(PINS_KEY, JSON.stringify(out));
}

export function useRoomStrip(roomId: number): RoomStrip {
  return useStore(workStripStore, (s) => s.rooms[roomId] ?? NO_ROOM);
}

export function useWorkStripState<T>(pick: (s: WorkStripState) => T): T {
  return useStore(workStripStore, pick);
}

export function setFocusOpen(open: boolean): void {
  write(FOCUS_OPEN_KEY, open ? "true" : "false");
  workStripStore.setState({ focusOpen: open, focusPeek: false });
}

export function setFocusPeek(peek: boolean): void {
  workStripStore.setState({ focusPeek: peek });
}

export function pinToStrip(roomId: number, pin: StripPin): void {
  const strip = roomOf(roomId);
  const dismissed = { ...strip.dismissed };
  delete dismissed[pin.id];
  patchRoom(roomId, { pins: [...strip.pins.filter((p) => p.id !== pin.id), pin], dismissed });
  savePins();
}

/**
 * Closes an item from the strip only (its tab's ×, or ⌘W): unpins it and keeps it off the strip. It never finishes,
 * archives or stops the task behind it; that stays where it lives, in Tasks and in its thread.
 */
export function dismissFromStrip(roomId: number, itemId: string, waiting: boolean): void {
  const strip = roomOf(roomId);
  const splitGone = strip.split != null && itemId === `task-${strip.split}`;
  patchRoom(roomId, {
    pins: strip.pins.filter((p) => p.id !== itemId),
    dismissed: { ...strip.dismissed, [itemId]: waiting },
  });
  if (splitGone) closeSplit(roomId);
  savePins();
}

/** Lets a closed item back onto the strip (it started waiting on you, or you opened it again). */
export function undismiss(roomId: number, itemId: string): void {
  const strip = roomOf(roomId);
  if (!(itemId in strip.dismissed)) return;
  const dismissed = { ...strip.dismissed };
  delete dismissed[itemId];
  patchRoom(roomId, { dismissed });
}

/**
 * Docks a task beside the room's chat. The Focus rail tucks into the header's Focus chip, and below 1000px the sidebar
 * folds to its rail so both panes stay readable; closing the split brings back both.
 */
export function openSplit(roomId: number, taskId: number, sidebar?: { open: boolean; setOpen: (open: boolean) => void }): void {
  const s = workStripStore.getState();
  const narrow = typeof window !== "undefined" && window.innerWidth < 1000;
  const foldSidebar = Boolean(sidebar?.open && narrow);
  if (foldSidebar) sidebar!.setOpen(false);
  workStripStore.setState({
    beforeSplit: s.beforeSplit ?? { focusOpen: s.focusOpen, sidebarOpen: foldSidebar ? true : null },
    focusOpen: false,
    focusPeek: false,
  });
  undismiss(roomId, `task-${taskId}`);
  patchRoom(roomId, { split: taskId });
}

/** Closes only the split: the chat goes back to full width and Focus comes back as it was. */
export function closeSplit(roomId: number, setSidebarOpen?: (open: boolean) => void): void {
  const { beforeSplit, rooms } = workStripStore.getState();
  if (rooms[roomId]?.split == null) return;
  patchRoom(roomId, { split: null });
  const stillSplit = Object.values(workStripStore.getState().rooms).some((r) => r.split != null);
  if (stillSplit || !beforeSplit) return;
  workStripStore.setState({ beforeSplit: null, focusOpen: beforeSplit.focusOpen, focusPeek: false });
  if (beforeSplit.sidebarOpen && setSidebarOpen) setSidebarOpen(true);
}

/** A task was marked done (or its Focus frame completed) here: its tab leaves every strip, and any split on it closes. */
export function finishStripTask(taskId: number, setSidebarOpen?: (open: boolean) => void): void {
  const s = workStripStore.getState();
  if (!s.finished.includes(taskId)) workStripStore.setState({ finished: [...s.finished, taskId] });
  for (const [room, strip] of Object.entries(workStripStore.getState().rooms)) {
    const roomId = Number(room);
    if (strip.split === taskId) closeSplit(roomId, setSidebarOpen);
    if (strip.pins.some((p) => p.taskId === taskId)) patchRoom(roomId, { pins: strip.pins.filter((p) => p.taskId !== taskId) });
  }
  savePins();
}

/** A finished task was reopened: it may come back. */
export function reopenStripTask(taskId: number): void {
  const s = workStripStore.getState();
  if (s.finished.includes(taskId)) workStripStore.setState({ finished: s.finished.filter((id) => id !== taskId) });
}

/** Opens or closes the strip's New tab (only the tab: nothing behind it is touched). */
export function setNewTabOpen(roomId: number, open: boolean): void {
  if (roomOf(roomId).newTab !== open) patchRoom(roomId, { newTab: open });
}

export function setStripOpenRoom(roomId: number | null): void {
  if (workStripStore.getState().openRoom !== roomId) workStripStore.setState({ openRoom: roomId });
}
