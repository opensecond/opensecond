import { createAnswerPeekEvent, type AnswerPeekEvent } from "@opensecond/client-sync/chatMotions";
import { createStore } from "zustand/vanilla";
import type { RoomRow } from "@/api";
import { clearAnswerPeekHistory } from "@/push/native";

export interface AnswerPeekState {
  event: AnswerPeekEvent | null;
  show: (event: AnswerPeekEvent) => void;
  dismiss: () => void;
}

/** Root overlay store backing the global `#14` top `AnswerPeekBanner`. */
export const answerPeekStore = createStore<AnswerPeekState>()((set) => ({
  event: null,
  show: (event) => set({ event }),
  dismiss: () => set({ event: null }),
}));

const seenRoomLastIds = new Map<number, number>();
let activeChatRoomId: number | null = null;
let seeded = false;

/** Tracks which room is currently open on screen inside `ChatScreen` (null when outside chat). */
export function setActiveAnswerPeekRoom(roomId: number | null): void {
  activeChatRoomId = roomId;
  if (roomId != null) {
    const current = answerPeekStore.getState().event;
    if (current?.roomId === roomId) {
      answerPeekStore.getState().dismiss();
    }
  }
}

/**
 * Inspects freshly fetched `rooms[]` summaries and emits an `AnswerPeekEvent` when a room other
 * than the active chat receives a newer non-user message. The first fetch seeds watermarks silently.
 */
export function notifyBackgroundRoomAnswers(rooms: readonly RoomRow[] | undefined, nowMs = Date.now()): AnswerPeekEvent | null {
  if (!rooms || rooms.length === 0) return null;
  let emitted: AnswerPeekEvent | null = null;
  for (const row of rooms) {
    const lastId = row.lastId;
    if (lastId == null || !Number.isFinite(lastId)) continue;
    const prevId = seenRoomLastIds.get(row.id);
    if (prevId === undefined) {
      seenRoomLastIds.set(row.id, lastId);
      continue;
    }
    if (lastId <= prevId) continue;
    seenRoomLastIds.set(row.id, lastId);
    if (!seeded) continue;
    if (row.lastMine || row.unread <= 0 || !row.last || row.last.trim().length === 0) continue;
    const event = createAnswerPeekEvent({
      incomingRoomId: row.id,
      activeRoomId: activeChatRoomId,
      roomTitle: row.name,
      preview: row.last,
      messageId: lastId,
      nowMs,
    });
    if (event) emitted = event;
  }
  seeded = true;
  if (emitted) {
    answerPeekStore.getState().show(emitted);
  }
  return emitted;
}

/** Resets peek tracking state (used on sign-out and tests). */
export function clearAnswerPeekTracking(): void {
  seenRoomLastIds.clear();
  activeChatRoomId = null;
  seeded = false;
  answerPeekStore.getState().dismiss();
  clearAnswerPeekHistory();
}
