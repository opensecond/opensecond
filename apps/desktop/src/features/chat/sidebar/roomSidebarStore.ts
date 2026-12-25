import { createContext, useContext } from "react";
import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import type { ChatFile, Fact, NodeCard, NodeLink, Note, RoomTarget } from "@/api/types.ts";

/** Threads, Context, (W1.5) routines, or (W13) Group / Agent Info inspector. */
export type RightSidebarTab = "threads" | "context" | "team" | "info";
export type ThreadFilterMode = "all" | "waiting" | "working" | "paused" | "idle" | "resolved";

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
  inspectAgentId: string | null;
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
  inspectAgentId: null,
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

/** The W1 demo's working thread: Coder's Billing PR #419. */
export const W1_DEMO_THREAD_ID = "task:419";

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

/**
 * The W1 demo (`?demo=1`, `?demo=w1`, `?demo=w1-…`): its threads, context and routines come from the W1 fixtures.
 * `w1-threads`, `w1-thread`, `w1-context` and `w1-team` open the sidebar on that screen; the others leave it closed.
 */
export function isW1SidebarDemo(mode: string | null | undefined): boolean {
  const m = mode?.trim().toLowerCase();
  return m === "1" || m === "w1" || m === "true" || Boolean(m?.startsWith("w1-"));
}

export function isRightSidebarDemo(mode: string | null | undefined): boolean {
  return typeof mode === "string" && (RIGHT_SIDEBAR_DEMO_MODES.has(mode.toLowerCase()) || isW1SidebarDemo(mode));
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

let agentInfoReturnFocusEl: HTMLElement | null = null;
let agentInfoReturnFocusKey: string | null = null;

export function setRoomSidebarOpen(open: boolean): void {
  writeStorage(OPEN_KEY, open ? "true" : "false");
  roomSidebarStore.setState({ open, ...(open ? {} : { expanded: false }) });
  if (!open && (agentInfoReturnFocusEl || agentInfoReturnFocusKey)) {
    const savedEl = agentInfoReturnFocusEl;
    const savedKey = agentInfoReturnFocusKey;
    agentInfoReturnFocusEl = null;
    agentInfoReturnFocusKey = null;
    const restore = () => {
      const target =
        savedEl && savedEl.isConnected
          ? savedEl
          : savedKey && typeof document !== "undefined"
            ? (Array.from(document.querySelectorAll<HTMLElement>("[data-mention-focus-key]")).find(
                (el) => el.dataset.mentionFocusKey === savedKey,
              ) ?? null)
            : null;
      target?.focus({ preventScroll: true });
    };
    if (typeof requestAnimationFrame === "function") requestAnimationFrame(restore);
    else restore();
  }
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
  patchRoom(roomId, { tab, ...(tab !== "threads" ? { activeThreadId: null } : {}) });
}

/** Opens the sidebar on a tab (the header's Threads / Context pill, or a channel's teammates); a thread closes. */
export function openRoomSidebarTab(roomId: number, tab: RightSidebarTab): void {
  writeStorage(OPEN_KEY, "true");
  roomSidebarStore.setState((s) => ({
    open: true,
    expanded: false,
    rooms: { ...s.rooms, [roomId]: { ...(s.rooms[roomId] ?? DEFAULT_ROOM_STATE), tab, activeThreadId: null } },
  }));
}

/** The open tab while the sidebar is open in this room, or null when it is closed. */
export function useRoomSidebarOpenTab(roomId: number): RightSidebarTab | null {
  return useStore(roomSidebarStore, (s) => (s.open ? (s.rooms[roomId]?.tab ?? DEFAULT_ROOM_STATE.tab) : null));
}

/** True while a thread is open beside the list in this room (W1.2): the header then leaves the look switch to the thread. */
export function useRoomSidebarThreadOpen(roomId: number): boolean {
  return useStore(roomSidebarStore, (s) => s.open && (s.rooms[roomId]?.activeThreadId ?? null) != null);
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

/** Opens the W13 Group Info inspector in the right sidebar (`W13.5`). */
export function openRoomSidebarGroupInfo(roomId: number): void {
  writeStorage(OPEN_KEY, "true");
  roomSidebarStore.setState((s) => ({
    open: true,
    expanded: false,
    rooms: {
      ...s.rooms,
      [roomId]: { ...(s.rooms[roomId] ?? DEFAULT_ROOM_STATE), tab: "info", activeThreadId: null, inspectAgentId: null },
    },
  }));
}

/** Opens the W13 Agent Info inspector in the right sidebar (`W13.8`, or drilling in from a group member). */
export function openRoomSidebarAgentInfo(
  roomId: number,
  agentId: string,
  returnFocusEl?: HTMLElement | null,
  returnFocusKey?: string | null,
): void {
  agentInfoReturnFocusEl = returnFocusEl ?? null;
  agentInfoReturnFocusKey = returnFocusKey ?? returnFocusEl?.dataset.mentionFocusKey ?? null;
  writeStorage(OPEN_KEY, "true");
  roomSidebarStore.setState((s) => ({
    open: true,
    expanded: false,
    rooms: {
      ...s.rooms,
      [roomId]: { ...(s.rooms[roomId] ?? DEFAULT_ROOM_STATE), tab: "info", activeThreadId: null, inspectAgentId: agentId },
    },
  }));
}

/** Returns from a group member's Agent Info back to the Group Info inspector. */
export function clearRoomSidebarInspectAgent(roomId: number): void {
  patchRoom(roomId, { inspectAgentId: null });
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
  if (isW1SidebarDemo(key)) {
    const w1Tabs: Record<string, Pick<RoomSidebarRoomState, "tab" | "activeThreadId">> = {
      "w1-threads": { tab: "threads", activeThreadId: null },
      "w1-thread": { tab: "threads", activeThreadId: W1_DEMO_THREAD_ID },
      "w1-context": { tab: "context", activeThreadId: null },
      "w1-team": { tab: "team", activeThreadId: null },
    };
    const open = w1Tabs[key];
    roomSidebarStore.setState((s) => ({
      open: open != null,
      expanded: false,
      demoVariant: key,
      rooms: open ? { ...s.rooms, [roomId]: { ...DEFAULT_ROOM_STATE, ...open } } : s.rooms,
    }));
    return;
  }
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
