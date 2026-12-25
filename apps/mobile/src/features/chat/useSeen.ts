import { useIsFocused } from "@react-navigation/native";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { AppState } from "react-native";
import type { OpenSecondState } from "@/api";
import { inBackground } from "@/log";
import { api, syncEngine } from "@/services";
import { applyOptimisticMarkReadToState, runOptimisticMarkRoomRead } from "@/state/optimisticMutations";
import { queryKeys } from "@/state/query";

/** Clears unread flags/counts for `room` in place across cached `/api/state` snapshots without triggering a refetch. */
export const markRoomSeenInState = applyOptimisticMarkReadToState;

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
    const queued = syncEngine?.enqueueSeen?.(room, latest) === true;
    if (queued) {
      client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => markRoomSeenInState(prev, room));
      return;
    }
    inBackground(
      runOptimisticMarkRoomRead({
        api,
        queryClient: client,
        room,
        onError: () => {
          marked.current = null;
        },
      }),
      "useSeen: markRead",
    );
  }, [client, focused, room, unread, latest]);
}
