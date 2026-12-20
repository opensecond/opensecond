import { createContext, useContext } from "react";
import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import type { ChatFile, Fact, NodeCard, NodeLink, Note, RoomTarget } from "@/api/types.ts";

export type RightSidebarTab = "threads" | "context";
export type ThreadFilterMode = "all" | "waiting" | "working" | "idle" | "resolved";

export const SIDEBAR_LIST_DEFAULT_PX = 440;
export const SIDEBAR_THREAD_DEFAULT_PX = 600;
export const SIDEBAR_MIN_PX = 340;
export const SIDEBAR_MIN_CHAT_PX = 380;

const OPEN_KEY = "opensecond:room-right-sidebar-open";
const LIST_W_KEY = "opensecond:room-right-sidebar-list-width";
const THREAD_W_KEY = "opensecond:room-right-sidebar-thread-width";

export interface PreviewThreadReply {
  id: string;
  mine: boolean;
  author: string;
  time: string;
  text: string;
}

export interface PreviewPinnedFile {
  id: string;
  file: ChatFile;
  addedAt: string;
}

export interface PreviewCreatedThread {
  id: string;
  title: string;
  body: string;
  createdAt: string;
}

export interface RoomPreviewEdits {
  repliesByThread: Record<string, PreviewThreadReply[]>;
  answeredDecisions: Record<string, string>;
  resolvedThreadIds: string[];
  reopenedThreadIds: string[];
  stoppedThreadIds: string[];
  dismissedResolutionIds: string[];
  postedResolutionIds: string[];
  createdThreads: PreviewCreatedThread[];
  card?: NodeCard | null;
  links?: NodeLink[] | null;
  facts?: Fact[] | null;
  notes?: Note[] | null;
  pinnedFiles?: PreviewPinnedFile[] | null;
  targetOverride?: { folder: string; device: string; mode: string; raw: RoomTarget } | null;
}

export interface RoomSidebarRoomState {
  tab: RightSidebarTab;
  activeThreadId: string | null;
  searchQuery: string;
  filterMode: ThreadFilterMode;
}

export interface RoomSidebarState {
  open: boolean;
  expanded: boolean;
  listWidthPx: number;
  threadWidthPx: number;
  demoVariant: string | null;
  rooms: Record<number, RoomSidebarRoomState>;
  previewEdits: Record<number, RoomPreviewEdits>;
}

const DEFAULT_ROOM_STATE: RoomSidebarRoomState = {
  tab: "threads",
  activeThreadId: null,
  searchQuery: "",
  filterMode: "all",
};

const EMPTY_PREVIEW_EDITS: RoomPreviewEdits = {
  repliesByThread: {},
  answeredDecisions: {},
  resolvedThreadIds: [],
  reopenedThreadIds: [],
  stoppedThreadIds: [],
  dismissedResolutionIds: [],
  postedResolutionIds: [],
  createdThreads: [],
};

const RIGHT_SIDEBAR_DEMO_MODES = new Set([
  "rc1",
  "rc2",
  "rc3",
  "rc4",
  "rc5",
  "threads",
  "thread-working",
  "thread-waiting",
  "thread-discussion",
  "context",
]);

export function isRightSidebarDemo(mode: string | null | undefined): boolean {
  return typeof mode === "string" && RIGHT_SIDEBAR_DEMO_MODES.has(mode.toLowerCase());
}

function readStorage(key: string): string | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(key, value);
  } catch {
    // Ignore storage errors in restricted contexts.
  }
}

function readWidth(key: string, fallback: number): number {
  const raw = readStorage(key);
  if (!raw) return fallback;
  const parsed = Number.parseInt(raw, 10);
  return Number.isFinite(parsed) && parsed >= SIDEBAR_MIN_PX && parsed <= 960 ? parsed : fallback;
}

function initialState(): RoomSidebarState {
  return {
    open: readStorage(OPEN_KEY) === "true",
    expanded: false,
    listWidthPx: readWidth(LIST_W_KEY, SIDEBAR_LIST_DEFAULT_PX),
    threadWidthPx: readWidth(THREAD_W_KEY, SIDEBAR_THREAD_DEFAULT_PX),
    demoVariant: null,
    rooms: {},
    previewEdits: {},
  };
}

export const roomSidebarStore = createStore<RoomSidebarState>()(() => initialState());

/** True inside `WorkspaceShell` when the shell owns the outer right-sidebar split pane. */
export const RoomSidebarHostContext = createContext(false);

export function useRoomSidebarHosted(): boolean {
  return useContext(RoomSidebarHostContext);
}

export function useRoomSidebar<T>(pick: (s: RoomSidebarState) => T): T {
  return useStore(roomSidebarStore, pick);
}

export function useRoomSidebarRoom(roomId: number): RoomSidebarRoomState {
  return useStore(roomSidebarStore, (s) => s.rooms[roomId] ?? DEFAULT_ROOM_STATE);
}

export function useRoomPreviewEdits(roomId: number): RoomPreviewEdits {
  return useStore(roomSidebarStore, (s) => s.previewEdits[roomId] ?? EMPTY_PREVIEW_EDITS);
}

function patchRoom(roomId: number, patch: Partial<RoomSidebarRoomState>): void {
  roomSidebarStore.setState((s) => ({
    rooms: { ...s.rooms, [roomId]: { ...(s.rooms[roomId] ?? DEFAULT_ROOM_STATE), ...patch } },
  }));
}

export function patchRoomPreviewEdits(roomId: number, updater: (prev: RoomPreviewEdits) => RoomPreviewEdits): void {
  roomSidebarStore.setState((s) => ({
    previewEdits: {
      ...s.previewEdits,
      [roomId]: updater(s.previewEdits[roomId] ?? EMPTY_PREVIEW_EDITS),
    },
  }));
}

export function setRoomSidebarOpen(open: boolean): void {
  writeStorage(OPEN_KEY, open ? "true" : "false");
  roomSidebarStore.setState({ open, ...(open ? {} : { expanded: false }) });
}

export function toggleRoomSidebar(): void {
  setRoomSidebarOpen(!roomSidebarStore.getState().open);
}

export function setRoomSidebarExpanded(expanded: boolean): void {
  roomSidebarStore.setState({ expanded });
}

export function setRoomSidebarWidth(mode: "list" | "thread", widthPx: number): void {
  const rounded = Math.round(widthPx);
  if (mode === "thread") {
    writeStorage(THREAD_W_KEY, String(rounded));
    roomSidebarStore.setState({ threadWidthPx: rounded });
  } else {
    writeStorage(LIST_W_KEY, String(rounded));
    roomSidebarStore.setState({ listWidthPx: rounded });
  }
}

export function setRoomSidebarTab(roomId: number, tab: RightSidebarTab): void {
  patchRoom(roomId, { tab, ...(tab === "context" ? { activeThreadId: null } : {}) });
}

export function openRoomSidebarThread(roomId: number, threadId: string): void {
  writeStorage(OPEN_KEY, "true");
  roomSidebarStore.setState((s) => ({
    open: true,
    rooms: {
      ...s.rooms,
      [roomId]: { ...(s.rooms[roomId] ?? DEFAULT_ROOM_STATE), tab: "threads", activeThreadId: threadId },
    },
  }));
}

export function closeRoomSidebarThread(roomId: number): void {
  patchRoom(roomId, { activeThreadId: null });
}

export function setRoomSidebarSearch(roomId: number, searchQuery: string): void {
  patchRoom(roomId, { searchQuery });
}

export function setRoomSidebarFilter(roomId: number, filterMode: ThreadFilterMode): void {
  patchRoom(roomId, { filterMode });
}

export function initRoomSidebarForDemo(demoMode: string | null | undefined, roomId = 1): void {
  if (!isRightSidebarDemo(demoMode)) return;
  const key = demoMode!.toLowerCase();
  let roomState: RoomSidebarRoomState = { ...DEFAULT_ROOM_STATE, tab: "threads", activeThreadId: null };
  if (key === "rc2" || key === "thread-working" || key === "rc3" || key === "thread-waiting") {
    roomState = { ...DEFAULT_ROOM_STATE, tab: "threads", activeThreadId: "task:401" };
  } else if (key === "rc4" || key === "thread-discussion") {
    roomState = { ...DEFAULT_ROOM_STATE, tab: "threads", activeThreadId: "room:402" };
  } else if (key === "rc5" || key === "context") {
    roomState = { ...DEFAULT_ROOM_STATE, tab: "context", activeThreadId: null };
  }
  roomSidebarStore.setState((s) => ({
    open: true,
    expanded: false,
    demoVariant: key,
    rooms: { ...s.rooms, [roomId]: roomState },
  }));
}

export function resetRoomSidebar(): void {
  roomSidebarStore.setState(
    {
      open: false,
      expanded: false,
      listWidthPx: SIDEBAR_LIST_DEFAULT_PX,
      threadWidthPx: SIDEBAR_THREAD_DEFAULT_PX,
      demoVariant: null,
      rooms: {},
      previewEdits: {},
    },
    true,
  );
}
