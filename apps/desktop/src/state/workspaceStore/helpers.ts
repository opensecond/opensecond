import type { ChatMsg, OpenSecondState, PinnedMessage, RoomNotificationPrefs } from "@/api/types.ts";
import { inferFileMimeType } from "@/features/fileViewer/fileViewerUtils.ts";
import { isDefaultRoomNotificationPrefs, normalizeRoomNotificationPrefs } from "../roomNotifications.ts";
import { PREVIEW_MESSAGES_BY_ROOM, PREVIEW_PINNED_BY_ROOM } from "../previewFixtures.ts";
import { isW1Demo, w1MessagesByRoom } from "../w1Fixtures.ts";
import type { ComposerAttachment, WorkspaceState } from "./types.ts";

const MAX_PLUGIN_EVENTS = 50;

function mergeMessagesById(older: readonly ChatMsg[], newer: readonly ChatMsg[]): ChatMsg[] {
  const byId = new Map<number, ChatMsg>();
  for (const m of older) byId.set(m.id, m);
  for (const m of newer) byId.set(m.id, m);
  return [...byId.values()].sort((a, b) => a.id - b.id);
}

function syncMessagePinFlags(messages: readonly ChatMsg[], pinned: readonly PinnedMessage[]): ChatMsg[] {
  const pinnedIds = new Set(pinned.map((p) => p.id));
  let changed = false;
  const next = messages.map((m) => {
    const isPinned = pinnedIds.has(m.id);
    if (Boolean(m.pinned) === isPinned) return m;
    changed = true;
    return { ...m, pinned: isPinned };
  });
  return changed ? next : [...messages];
}

export function resolveAttachmentMimeType(data: Blob | Uint8Array | ArrayBuffer, name: string, contentType?: string): string | undefined {
  const explicit = contentType?.trim();
  if (explicit && explicit !== "application/octet-stream") return explicit;
  const blobType = data instanceof Blob ? data.type.trim() : "";
  if (blobType && blobType !== "application/octet-stream") return blobType;
  const inferred = inferFileMimeType(name);
  if (inferred !== "application/octet-stream") return inferred;
  return explicit || blobType || undefined;
}

export function createLocalImagePreviewUrl(data: Blob | Uint8Array | ArrayBuffer, mimeType?: string): string | null {
  if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return null;
  try {
    const blob =
      data instanceof Blob
        ? data.type || !mimeType
          ? data
          : new Blob([data], { type: mimeType })
        : data instanceof Uint8Array
          ? new Blob([new Uint8Array(data)], mimeType ? { type: mimeType } : undefined)
          : new Blob([data], mimeType ? { type: mimeType } : undefined);
    return URL.createObjectURL(blob);
  } catch {
    return null;
  }
}

export function revokePreviewUrl(url?: string | null): void {
  if (url && url.startsWith("blob:") && typeof URL !== "undefined" && typeof URL.revokeObjectURL === "function") {
    URL.revokeObjectURL(url);
  }
}

function revokeAttachmentList(list?: readonly ComposerAttachment[]): void {
  if (!list) return;
  for (const att of list) {
    revokePreviewUrl(att.previewUrl);
  }
}

function revokeAllAttachments(byRoom: Record<number, ComposerAttachment[]>): void {
  for (const list of Object.values(byRoom)) {
    revokeAttachmentList(list);
  }
}

async function readBlobArrayBuffer(blob: Blob): Promise<ArrayBuffer> {
  if (typeof blob.arrayBuffer === "function") {
    return blob.arrayBuffer();
  }
  return new Promise<ArrayBuffer>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (reader.result instanceof ArrayBuffer) {
        resolve(reader.result);
      } else {
        reject(new Error("Expected ArrayBuffer from FileReader"));
      }
    };
    reader.onerror = () => reject(reader.error ?? new Error("Failed to read Blob bytes"));
    reader.readAsArrayBuffer(blob);
  });
}

function extractRoomNotificationsMap(state: OpenSecondState | null | undefined): Record<number, RoomNotificationPrefs> {
  const map: Record<number, RoomNotificationPrefs> = {};
  if (!state) return map;
  for (const r of state.rooms ?? []) {
    if (r.notifications) {
      map[r.id] = normalizeRoomNotificationPrefs(r.notifications);
    } else if (r.id === state.room && state.roomNotifications) {
      map[r.id] = normalizeRoomNotificationPrefs(state.roomNotifications);
    } else {
      map[r.id] = normalizeRoomNotificationPrefs(null);
    }
  }
  if (state.roomNotifications && !(state.room in map)) {
    map[state.room] = normalizeRoomNotificationPrefs(state.roomNotifications);
  }
  return map;
}

function applyRoomNotificationPrefsToState(
  prev: WorkspaceState,
  roomId: number,
  prefs: RoomNotificationPrefs,
): Pick<WorkspaceState, "roomNotificationsByRoom" | "state"> {
  const normalized = normalizeRoomNotificationPrefs(prefs);
  const wirePrefs = isDefaultRoomNotificationPrefs(normalized) ? null : normalized;
  const nextByRoom = { ...prev.roomNotificationsByRoom, [roomId]: normalized };
  if (!prev.state) {
    return { roomNotificationsByRoom: nextByRoom, state: prev.state };
  }
  const nextRooms = prev.state.rooms
    ? prev.state.rooms.map((r) => (r.id === roomId ? { ...r, notifications: wirePrefs } : r))
    : prev.state.rooms;
  const nextRoomNotifications = prev.state.room === roomId ? wirePrefs : prev.state.roomNotifications;
  return {
    roomNotificationsByRoom: nextByRoom,
    state: {
      ...prev.state,
      ...(nextRooms !== undefined ? { rooms: nextRooms } : {}),
      ...(prev.state.room === roomId ? { roomNotifications: nextRoomNotifications } : {}),
    },
  };
}

/** The W1 demo has no earlier pages to load. */
const emptyEarlier = (): Record<number, boolean> => ({});

export function buildInitialPreviewRooms(
  demoMode: string | null | undefined,
  roomId: number,
  previewChat: readonly ChatMsg[],
): { initialPinned: Record<number, PinnedMessage[]>; initialMsgs: Record<number, ChatMsg[]>; w1: boolean } {
  const initialPinned: Record<number, PinnedMessage[]> = {};
  for (const [k, v] of Object.entries(PREVIEW_PINNED_BY_ROOM)) {
    initialPinned[Number(k)] = [...v];
  }
  const initialMsgs: Record<number, ChatMsg[]> = {};
  for (const [k, v] of Object.entries(PREVIEW_MESSAGES_BY_ROOM)) {
    initialMsgs[Number(k)] = [...v];
  }
  const w1 = isW1Demo(demoMode);
  if (w1) {
    for (const key of Object.keys(initialPinned)) delete initialPinned[Number(key)];
    for (const key of Object.keys(initialMsgs)) delete initialMsgs[Number(key)];
    Object.assign(initialMsgs, w1MessagesByRoom());
  }
  initialMsgs[roomId] = [...previewChat];
  return { initialPinned, initialMsgs, w1 };
}

export {
  MAX_PLUGIN_EVENTS,
  applyRoomNotificationPrefsToState,
  emptyEarlier,
  extractRoomNotificationsMap,
  mergeMessagesById,
  readBlobArrayBuffer,
  revokeAllAttachments,
  revokeAttachmentList,
  syncMessagePinFlags,
};
