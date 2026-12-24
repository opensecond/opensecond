import { useIsFocused } from "@react-navigation/native";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { AppState } from "react-native";
import type { OpenSecondState } from "@/api";
import { api, syncEngine } from "@/services";
import { queryKeys } from "@/state/query";

/** Clears unread flags/counts for `room` in place across cached `/api/state` snapshots without triggering a refetch. */
export function markRoomSeenInState(prev: OpenSecondState | undefined, room: number): OpenSecondState | undefined {
  if (!prev) return prev;
  const clearUnreadFlag = prev.room === room && prev.unread === true;
  let roomsChanged = false;
  const nextRooms = prev.rooms?.map((row) => {
    if (row.id === room && row.unread > 0) {
      roomsChanged = true;
      return { ...row, unread: 0 };
    }
    return row;
  });
  if (!clearUnreadFlag && !roomsChanged) return prev;
  return {
    ...prev,
    ...(clearUnreadFlag ? { unread: false } : {}),
    ...(roomsChanged && nextRooms !== undefined ? { rooms: nextRooms } : {}),
  };
}

/**
 * OpenSecond's answers you have on screen are seen: once when the room opens with unread ones, and again for each new answer
 * that arrives while you're looking. Patches local unread state optimistically so room open never triggers an extra `/api/state` refetch.
 */
export function useSeen(room: number, unread: boolean, latest: number | undefined) {
  const client = useQueryClient();
  const focused = useIsFocused();
  const marked = useRef<string | null>(null);
  useEffect(() => {
    if (!focused || !unread || AppState.currentState !== "active") return;
    const key = `${room}:${latest ?? 0}`;
    if (marked.current === key) return;
    marked.current = key;
    client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => markRoomSeenInState(prev, room));
    const queued = syncEngine?.enqueueSeen?.(room, latest) === true;
    if (!queued) {
      api.chat.seen(room).catch(() => {
        marked.current = null;
      });
    }
  }, [client, focused, room, unread, latest]);
}
