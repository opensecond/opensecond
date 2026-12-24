import { useMemo } from "react";
import { useStore } from "zustand";
import type { Live } from "@/api";
import type { DiaryState } from "@/features/diary/store";
import type { NeedsUiState } from "@/features/needsYou/store";
import type { HealthState } from "@/health/sharing";
import type { PushState } from "@/push/registration";
import {
  actionsStore,
  activeServerId,
  chatStore,
  connectionStore,
  diaryStore,
  draftStore,
  fallbackStore,
  healthStore,
  liteStore,
  liveStore,
  needsUiStore,
  prefsStore,
  pushStore,
  roomNotificationsStore,
  roomSyncStore,
  serverKey,
  sessionStore,
  syncEngine,
  syncQueueStore,
  talkStore,
  themeStore,
} from "@/services";
import type { MirrorStoreState } from "@/sync";
import type { ActionsState } from "./actions";
import type { ChatState } from "./chat";
import type { ConnectionState } from "./connection";
import type { DraftState } from "./drafts";
import type { FallbackState } from "./fallback";
import type { LiteState } from "./lite";
import { liveAgentKey, liveLine, type LiveState } from "./live";
import type { PrefsState } from "./prefs";
import type { RoomNotificationsState } from "./roomNotifications";
import type { RoomSyncState } from "./roomSync";
import type { SessionState } from "./session";
import type { SyncQueueState } from "./syncQueue";
import type { TalkState } from "./talk";
import type { ThemeState } from "./theme";

export const useSession = <T>(select: (s: SessionState) => T): T => useStore(sessionStore, select);
export const usePrefs = <T>(select: (s: PrefsState) => T): T => useStore(prefsStore, select);
export const useChat = <T>(select: (s: ChatState) => T): T => useStore(chatStore, select);
export const useLive = <T>(select: (s: LiveState) => T): T => useStore(liveStore, select);

const NO_LANES: Record<string, Live> = {};

/**
 * Every live turn in a Channel, each Agent's apart: its own Agent's (the stream's, else the last poll's) first, then
 * the other Agents working beside it, in the order they started.
 */
export function useLiveTurns(room: number, polled?: Live | null): Live[] {
  const own = useLive((s) => liveLine(s, room, polled));
  const lanes = useLive((s) => (s.following[room] ? (s.lanes[room] ?? NO_LANES) : NO_LANES));
  return useMemo(() => {
    const others = Object.values(lanes).sort((a, b) => (a.turn ?? 0) - (b.turn ?? 0));
    return own ? [own, ...others] : others;
  }, [own, lanes]);
}

/** The Agents running a live turn in a Channel now, by their live key (`assistant` for an unnamed own turn). */
export function useActiveAgentIds(room: number, polled?: Live | null): ReadonlySet<string> {
  const turns = useLiveTurns(room, polled);
  return useMemo(() => new Set(turns.map(liveAgentKey)), [turns]);
}
export const useConnection = <T>(select: (s: ConnectionState) => T): T => useStore(connectionStore, select);
export const useFallback = <T>(select: (s: FallbackState) => T): T => useStore(fallbackStore, select);
/** The server requests go to now: a live stream opened on one is opened again on the other when it changes. */
export const useServerInUse = () => useFallback((s) => s.using);
export const useActions = <T>(select: (s: ActionsState) => T): T => useStore(actionsStore, select);
export const useHealth = <T>(select: (s: HealthState) => T): T => useStore(healthStore, select);
export const usePush = <T>(select: (s: PushState) => T): T => useStore(pushStore, select);
export const useRoomNotificationsStore = <T>(select: (s: RoomNotificationsState) => T): T => useStore(roomNotificationsStore, select);
export const useRoomSync = <T>(select: (s: RoomSyncState) => T): T => useStore(roomSyncStore, select);
export const useTalk = <T>(select: (s: TalkState) => T): T => useStore(talkStore, select);
export const useThemeStore = <T>(select: (s: ThemeState) => T): T => useStore(themeStore, select);
export const useDiary = <T>(select: (s: DiaryState) => T): T => useStore(diaryStore, select);
export const useDraftStore = <T>(select: (s: DraftState) => T): T => useStore(draftStore, select);
export function useServerKey(): string | null {
  const session = useSession((s) => s);
  const using = useFallback((s) => s.using);
  if (activeServerId) return activeServerId(session, using);
  if (using === "fallback") return session.fallback?.signedIn ? `fallback ${session.fallback.url}` : null;
  return serverKey(session);
}
export const useNeedsUi = <T>(select: (s: NeedsUiState) => T): T => useStore(needsUiStore, select);
export const useLite = <T>(select: (s: LiteState) => T): T => useStore(liteStore, select);
export const useSyncQueue = <T>(select: (s: SyncQueueState) => T): T => useStore(syncQueueStore, select);
export const useMirror = <T>(select: (s: MirrorStoreState) => T): T => useStore(syncEngine.mirrorStore, select);
export const useGroupBriefConflict = () => useMirror((s) => s.groupBriefConflict);
