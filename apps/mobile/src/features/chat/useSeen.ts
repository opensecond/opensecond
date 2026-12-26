import { useIsFocused } from "@react-navigation/native";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { AppState } from "react-native";
import type { OpenSecondState } from "@/api";
import { inBackground } from "@/log";
import { api, syncEngine } from "@/services";
import { applyOptimisticMarkReadToState, runOptimisticMarkRoomRead } from "@/state/optimisticMutations";
import { queryKeys } from "@/state/query";

/** Clears unread flags/counts for `room` in place across cached `/api/state` snapshots without triggering a refetch. */
export const markRoomSeenInState = applyOptimisticMarkReadToState;

export interface SeenSessionState {
  room: number;
  baseline: number | null;
}

export interface EvaluateSeenActionInput {
  focused: boolean;
  appActive: boolean;
  room: number;
  unread: boolean;
  latest: number | undefined;
  chatLoaded: boolean;
  session: SeenSessionState | null;
  marked: string | null;
}

export interface EvaluateSeenActionResult {
  shouldMark: boolean;
  key: string | null;
  nextSession: SeenSessionState | null;
  nextMarked: string | null;
  prevBaseline: number | null;
}

/**
 * Pure decision helper for `useSeen`. Marks a room seen when:
 * - focused + active and `unread` is true (either `data.unread` or `current.unread > 0`), OR
 * - focused + active and a strictly newer committed non-user, non-event message (`latest`) arrives after the session baseline.
 *
 * Resets cleanly when switching rooms, blurring, or transitioning `unread` back to false.
 */
export function evaluateSeenAction(input: EvaluateSeenActionInput): EvaluateSeenActionResult {
  const { focused, appActive, room, unread, latest, chatLoaded } = input;
  if (!focused) {
    return { shouldMark: false, key: null, nextSession: null, nextMarked: null, prevBaseline: null };
  }
  const activeSession: SeenSessionState = input.session && input.session.room === room ? { ...input.session } : { room, baseline: null };
  const activeMarked = input.session && input.session.room === room ? input.marked : null;

  if (!appActive) {
    return {
      shouldMark: false,
      key: null,
      nextSession: activeSession,
      nextMarked: null,
      prevBaseline: activeSession.baseline,
    };
  }

  const positiveLatest = latest !== undefined && latest > 0 ? latest : undefined;
  const hasNewLiveReply = positiveLatest !== undefined && activeSession.baseline !== null && positiveLatest > activeSession.baseline;

  if (!unread && !hasNewLiveReply) {
    if (positiveLatest !== undefined) {
      activeSession.baseline = Math.max(activeSession.baseline ?? 0, positiveLatest);
    } else if (chatLoaded && activeSession.baseline === null) {
      activeSession.baseline = 0;
    }
    return {
      shouldMark: false,
      key: null,
      nextSession: activeSession,
      nextMarked: null,
      prevBaseline: activeSession.baseline,
    };
  }

  const key = `${room}:${positiveLatest ?? 0}`;
  if (activeMarked === key) {
    return {
      shouldMark: false,
      key,
      nextSession: activeSession,
      nextMarked: activeMarked,
      prevBaseline: activeSession.baseline,
    };
  }

  const prevBaseline = activeSession.baseline;
  if (positiveLatest !== undefined) {
    activeSession.baseline = Math.max(activeSession.baseline ?? 0, positiveLatest);
  } else if (chatLoaded && activeSession.baseline === null) {
    activeSession.baseline = 0;
  }

  return {
    shouldMark: true,
    key,
    nextSession: activeSession,
    nextMarked: key,
    prevBaseline,
  };
}

/**
 * OpenSecond's answers you have on screen are seen: once when the room opens with unread ones, and again for each new answer
 * that arrives while you're looking. Patches local unread state optimistically so room open never triggers an extra `/api/state` refetch.
 */
export function useSeen(room: number, unread: boolean, latest: number | undefined, chatLoaded = true) {
  const client = useQueryClient();
  const focused = useIsFocused();
  const [appActive, setAppActive] = useState(() => (AppState?.currentState ?? "active") === "active");
  const marked = useRef<string | null>(null);
  const session = useRef<SeenSessionState | null>(null);

  useEffect(() => {
    const subscription = AppState?.addEventListener?.("change", (nextState) => {
      setAppActive(nextState === "active");
    });
    return () => {
      subscription?.remove?.();
    };
  }, []);

  useEffect(() => {
    const isActive = appActive && (AppState?.currentState ?? "active") === "active";
    const result = evaluateSeenAction({
      focused,
      appActive: isActive,
      room,
      unread,
      latest,
      chatLoaded,
      session: session.current,
      marked: marked.current,
    });
    session.current = result.nextSession;
    marked.current = result.nextMarked;
    if (!result.shouldMark) return;

    const prevBaseline = result.prevBaseline;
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
          if (session.current?.room === room) {
            session.current.baseline = prevBaseline;
          }
        },
      }),
      "useSeen: markRead",
    );
  }, [appActive, chatLoaded, client, focused, room, unread, latest]);
}
