import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef } from "react";
import { AppState } from "react-native";
import {
  ApiError,
  LIVE_DELIVERY_BUFFERED,
  failureKindOf,
  followRoomLive,
  isUnsupportedThreadRoute,
  type LiveDeliveryMode,
  type AcpRegistryQuery,
  type AgentBrainView,
  type AgentBrainWrite,
  type AgentChange,
  type AgentDmRequest,
  type AgentSupervisionActionRequest,
  type AgentSupervisionChange,
  type ApprovalsQuery,
  type Approver,
  type ApproverChange,
  type AssignThreadRequest,
  type BuiltinAiUpdate,
  type CancelDelegationRequest,
  type ChatMsg,
  type CloudVmSleepRequest,
  type CloudVmWakeRequest,
  type FailoverHistoryQuery,
  type FocusConfigUpdate,
  type NewAgentRequest,
  type PinMessageReply,
  type PinnedMessage,
  type PoliciesRequest,
  type PickerChange,
  type PoolsPage,
  type PickerPage,
  type PoolWrite,
  type ProviderCreate,
  type ProviderInstance,
  type ProviderPatch,
  type ProviderPreferences,
  type ProvidersPage,
  type ProviderWrite,
  type RegistryInstallReply,
  type RegistryInstallRequest,
  type RegistryUpdateRequest,
  type RoomContextUsage,
  type RoomNotificationPage,
  type RoomNotificationPatch,
  type RoomRow,
  type RoomTargetChange,
  type OpenSecondState,
  type NewTaskView,
  type SettingsChange,
  type TaskQueryRequest,
  type TasksQuery,
  type TaskViewPatch,
  type ThreadDetail,
  type ThreadListQuery,
  type TaskPage,
  type TrustedRequestersPage,
} from "@/api";
import { getNativeCryptoBackend } from "@/connect/nativeCrypto";
import { threadDetailToTaskPage } from "@/features/chat/threadSecondScreen";
import { isOlderServer } from "@/features/diary/store";
import { renameEmber, type RenameOutcome } from "@/features/ember/name";
import { buildBrainWriteForSelection, composePickerPage, roomAgentId } from "@/features/ember/picker";
import { applyOptimistic, replaceInstance, rollback } from "@/features/providers/list";
import { resolveHomeDeviceName } from "@/features/machines/huts";
import { inBackground } from "@/log";
import { syncRoomNotificationChannels, syncRoomNotificationChannelsFromState } from "@/push/native";
import {
  api,
  chatStore,
  connectionStore,
  diaryStore,
  liveStore,
  prefsStore,
  roomNotificationsStore,
  serverKey,
  sessionStore,
  stateSnapshot,
  syncEngine,
  talkStore,
  themeStore,
} from "@/services";
import { delivered } from "./talk";
import { applyRoomStreamEvent, clearPolledRoomLive, reconcilePolledState, shouldUsePerRoomSse } from "./live";
import { useMirror, usePrefs, useRoomSync, useServerInUse, useSession } from "./hooks";
import { normalizeAcpRegistryQuery, normalizeFailoverHistoryQuery, queryClient, queryKeys } from "./query";
import { isRoomChatStale, shouldRefreshRoomOnOpen, staleRoomIdsFromState, type RoomPreviewLike } from "./roomSync";
import { coalesced, effectiveStatePollMs } from "./statePolling";
import { applyRoomNotificationsToState } from "./roomNotifications";
import { METADATA_GC_TIME_MS, METADATA_STALE_TIME_MS } from "./metadataCache";
import { notifyBackgroundRoomAnswers } from "./answerPeek";
import { spaceKeys } from "./spaces";

/** Patches a committed SSE `chat_message` into cached `/api/state` snapshots so we skip full state refetches. */
export function patchStateWithChatMessage(prev: OpenSecondState | undefined, room: number, message: ChatMsg): OpenSecondState | undefined {
  if (!prev) return prev;
  let nextChat = prev.chat;
  let chatChanged = false;
  if (prev.room === room) {
    const existing = prev.chat ?? [];
    const idx = existing.findIndex((m) => m.id === message.id);
    if (idx >= 0) {
      if (existing[idx] !== message) {
        nextChat = [...existing];
        nextChat[idx] = message;
        chatChanged = true;
      }
    } else {
      nextChat = [...existing, message].sort((a, b) => a.id - b.id);
      chatChanged = true;
    }
  }
  let roomsChanged = false;
  const preview = message.text.replace(/\s+/g, " ").trim().slice(0, 160);
  const nextRooms = prev.rooms?.map((row) => {
    if (row.id !== room) return row;
    if (row.lastId != null && message.id < row.lastId) return row;
    roomsChanged = true;
    return {
      ...row,
      ...(preview ? { last: preview } : {}),
      ...(message.at ? { lastAt: message.at } : {}),
      lastMine: Boolean(message.mine),
      lastId: message.id,
      ...(message.mine ? {} : { busy: false }),
    };
  });
  if (!chatChanged && !roomsChanged) return prev;
  return {
    ...prev,
    ...(chatChanged ? { chat: nextChat } : {}),
    ...(roomsChanged && nextRooms !== undefined ? { rooms: nextRooms } : {}),
    ...(prev.room === room && !message.mine ? { busy: false, live: null } : {}),
  };
}

/** When the server last answered with each room's state. */
const answeredAt = new Map<number, number>();
/** Per-room monotonic request sequence to ignore superseded in-flight responses. */
const stateRequestSeq = new Map<number, number>();

/**
 * Fetches a room's state via `/api/state` (`slim=1` + `If-None-Match` ETag) so live and workspace
 * fields (`agentsNow`, `executions`, `rooms[].busy/doing/working`, `projects`, `areas`, `goals`,
 * `settings`, `pinned`, `roomContext`, `queued`, `externalConnections`) stay accurate while ingesting
 * into the local SQLite mirror.
 */
export async function fetchOpenSecondState(room: number, signal?: AbortSignal): Promise<OpenSecondState> {
  const seq = (stateRequestSeq.get(room) ?? 0) + 1;
  stateRequestSeq.set(room, seq);
  try {
    const from = serverKey();
    const raw = await api.state.get({ room, looking: AppState.currentState === "active", signal });
    const reconciled = reconcilePolledState(liveStore.getState(), room, raw);
    // Preserve bounded/task thread rooms delivered via /api/sync or POST /api/threads because
    // GET /api/state intentionally excludes task/bounded rooms from state.rooms.
    const state = (() => {
      if (!reconciled.rooms) return reconciled;
      const incomingIds = new Set(reconciled.rooms.map((r) => r.id));
      const cachedRooms = [
        ...(syncEngine?.aroundState?.()?.rooms ?? []),
        ...(queryClient.getQueryData<OpenSecondState>(queryKeys.state(room))?.rooms ?? []),
      ];
      const preserved = new Map<number, (typeof reconciled.rooms)[number]>();
      for (const r of cachedRooms) {
        if ((r.kind === "bounded" || r.task != null) && !incomingIds.has(r.id) && !preserved.has(r.id)) {
          preserved.set(r.id, r);
        }
      }
      return preserved.size > 0 ? { ...reconciled, rooms: [...reconciled.rooms, ...preserved.values()] } : reconciled;
    })();
    // Superseded by a newer request for this room: never roll back timestamps, snapshot, or chat state.
    if (signal?.aborted || stateRequestSeq.get(room) !== seq) {
      return state;
    }
    answeredAt.set(room, Date.now());
    if (from !== null && from === serverKey()) {
      stateSnapshot?.note?.(from, room, raw, api.state.tagOf(room));
      const sid = syncEngine?.getActiveServerId?.();
      if (sid) syncEngine.ingestLegacyState(sid, room, raw, api.state.tagOf(room));
    }
    connectionStore.getState().noteSuccess();
    chatStore.getState().hold(room, state.chat);
    chatStore.getState().syncPinned(room, new Set((state.pinned ?? []).map((entry) => entry.id)));
    themeStore.getState().noteState(state.theme);
    roomNotificationsStore.getState().hydrateFromState(state);
    notifyBackgroundRoomAnswers(state.rooms);
    inBackground(syncRoomNotificationChannelsFromState(state), "queries: syncAndroidChannels");
    const chats = chatStore.getState().chats;
    const knownChats: Record<number, readonly ChatMsg[] | undefined> = { ...chats };
    for (const row of state.rooms ?? []) {
      if (knownChats[row.id] === undefined) {
        knownChats[row.id] = queryClient.getQueryData<OpenSecondState>(queryKeys.state(row.id))?.chat;
      }
    }
    for (const staleId of staleRoomIdsFromState(state, knownChats)) {
      stateSnapshot.markStale(staleId);
      inBackground(
        queryClient.invalidateQueries({ queryKey: queryKeys.state(staleId), refetchType: "active" }),
        "queries: staleRoomPreview",
      );
    }
    return state;
  } catch (cause) {
    if (!signal?.aborted) {
      const kind = failureKindOf(cause);
      connectionStore
        .getState()
        .noteFailure(
          cause instanceof ApiError && !cause.unreachable
            ? cause.message
            : kind === "timeout"
              ? "Connection timed out"
              : "Can't reach OpenSecond",
          undefined,
          { failureKind: kind },
        );
    }
    throw cause;
  }
}

/**
 * A room's state, polled while the app is in front (every 3 s, or 15 s while the room's live stream is connected:
 * `statePollMs`); its chat joins the room's held chat. A room shown before opens on what was last answered for it, and a
 * new one on the names around it, while the server is asked. Without a room, the room on screen, followed as it changes:
 * every page and the tab badge then read the one same state.
 */
export function useOpenSecondState(asked?: number) {
  const onScreen = usePrefs((s) => s.room);
  const room = asked ?? onScreen;
  // Nothing to ask before secure storage is read, or before there is a server at all.
  const ready = useSession((s) => s.status !== "starting" && s.serverUrl !== null);
  return useQuery<OpenSecondState>({
    queryKey: queryKeys.state(room),
    enabled: ready,
    retry: false,
    initialData: () => syncEngine?.seedState?.(room)?.state ?? stateSnapshot?.seed?.(room)?.state,
    initialDataUpdatedAt: () => {
      const mirrored = syncEngine?.seedState?.(room);
      if (mirrored) return mirrored.at;
      const seed = stateSnapshot?.seed?.(room);
      return !seed || seed.stale ? 0 : seed.at;
    },
    placeholderData: () => syncEngine?.aroundState?.() ?? stateSnapshot?.around?.(),
    refetchInterval: (query) => {
      const answered = answeredAt.get(room);
      return effectiveStatePollMs({
        failing: query.state.status === "error",
        following: liveStore.getState().following[room] === true,
        homeFollowing: syncEngine?.isHomeFollowing?.() ?? false,
        answeredAgo: answered === undefined ? undefined : Date.now() - answered,
        osOffline: !connectionStore.getState().osOnline && !connectionStore.getState().serverIsLoopback,
      });
    },
    queryFn: ({ signal }) => fetchOpenSecondState(room, signal),
  });
}

/**
 * Forces a fresh fetch whenever a chat room opens or regains focus, and reconciles immediately if the
 * room's preview row in `rooms[]` is strictly newer than the messages currently held locally.
 */
export function useRoomOpenRefresh(
  room: number,
  focused: boolean,
  currentRow: RoomPreviewLike | Pick<RoomRow, "id" | "last" | "lastAt" | "lastMine" | "lastId" | "unread"> | undefined,
  chat: readonly ChatMsg[] | undefined,
) {
  const client = useQueryClient();
  const ready = useSession((s) => s.status !== "starting" && s.serverUrl !== null);
  const lastOpenKey = useRef<string | null>(null);
  const reconciledWatermark = useRef<string | null>(null);
  const stale = isRoomChatStale(currentRow, chat);
  const watermark =
    currentRow != null
      ? `${room}:${currentRow.lastId ?? ""}:${currentRow.lastAt ?? ""}:${currentRow.last ?? ""}:${currentRow.unread}`
      : null;

  useEffect(() => {
    if (!ready || !focused) {
      if (!focused) lastOpenKey.current = null;
      return;
    }
    const openKey = String(room);
    if (lastOpenKey.current === openKey) return;
    lastOpenKey.current = openKey;
    const queryState = client.getQueryState<OpenSecondState>(queryKeys.state(room));
    const cachedRow =
      client.getQueryData<OpenSecondState>(queryKeys.state(room))?.rooms?.find((r) => r.id === room) ??
      currentRow ??
      syncEngine?.getMirrorRoomRow?.(room);
    const held = chatStore.getState().chats[room] ?? syncEngine?.readCachedRoomChat?.(room)?.messages;
    const hasChat = held !== undefined;
    const previewAhead = isRoomChatStale(cachedRow, held);
    const seedStale = stateSnapshot.seed(room)?.stale === true;
    const sid = syncEngine?.getActiveServerId?.() ?? null;
    const deltaSyncHealthy = Boolean(sid && syncEngine?.isDeltaSyncCapable?.(sid) && syncEngine?.isHomeFollowing?.());
    if (shouldRefreshRoomOnOpen({ hasChat, previewAhead, seedStale, deltaSyncHealthy })) {
      stateSnapshot.markStale(room);
      if (previewAhead || queryState?.fetchStatus !== "fetching") {
        inBackground(client.invalidateQueries({ queryKey: queryKeys.state(room) }), "queries: roomOpenRefresh");
      }
    }
  }, [client, ready, focused, room, currentRow]);

  useEffect(() => {
    if (!ready || !focused || !stale || watermark === null) return;
    if (reconciledWatermark.current === watermark) return;
    reconciledWatermark.current = watermark;
    stateSnapshot.markStale(room);
    inBackground(client.invalidateQueries({ queryKey: queryKeys.state(room) }), "queries: roomPreviewAhead");
  }, [client, ready, focused, room, stale, watermark]);
}

const MAX_PRIORITIZED_VISIBLE_ROOMS = 12;

/** Proactively warms visible uncached room message histories (bypassing idle cooldown, deduping in-flight). */
export function usePrioritizeVisibleRooms(roomIds: readonly number[], enabled = true): void {
  const ready = useSession((s) => s.status !== "starting" && s.serverUrl !== null);
  const mirrorServerId = useMirror((s) => s.serverId ?? null);
  const key = useMemo(() => {
    if (!enabled || !ready || roomIds.length === 0) return "";
    const out: number[] = [];
    const seen = new Set<number>();
    for (const id of roomIds) {
      if (!Number.isFinite(id) || id <= 0 || seen.has(id)) continue;
      seen.add(id);
      out.push(id);
      if (out.length >= MAX_PRIORITIZED_VISIBLE_ROOMS) break;
    }
    return out.join(",");
  }, [enabled, ready, roomIds]);

  useEffect(() => {
    if (!key) return;
    const sid = mirrorServerId ?? syncEngine?.getActiveServerId?.();
    if (!sid || typeof syncEngine?.prioritizeRooms !== "function") return;
    const ids = key.split(",").map(Number);
    inBackground(syncEngine.prioritizeRooms(sid, ids), "queries: prioritizeVisibleRooms");
  }, [key, mirrorServerId]);
}

/** Fetches a task page via canonical `GET /api/threads/task:{id}`, falling back to `GET /api/tasks/{id}` on older servers. */
export async function fetchTaskPage(
  id: number,
  signal?: AbortSignal,
  client: Pick<typeof api, "threads" | "tasks"> = api,
): Promise<TaskPage> {
  try {
    const detail = await client.threads.get(`task:${id}`, signal);
    return threadDetailToTaskPage(detail);
  } catch (err) {
    if (!isUnsupportedThreadRoute(err)) throw err;
    return client.tasks.get(id, signal);
  }
}

/** One task's page; skipped while `id` is nullish, and a live one asks again every 4 s. */
export function useTask(id: number | null | undefined, live = false) {
  return useQuery({
    queryKey: queryKeys.task(id ?? -1),
    enabled: id != null,
    queryFn: ({ signal }) => fetchTaskPage(id!, signal),
    refetchInterval: live && id != null ? 4_000 : false,
  });
}

export interface ThreadQueryResult {
  detail: ThreadDetail | null;
  taskPage: TaskPage | undefined;
}

/** Lists canonical unified Threads (`GET /api/threads`). */
export function useThreads(query: ThreadListQuery = {}, enabled = true) {
  return useQuery({
    queryKey: queryKeys.threads(query),
    enabled,
    initialData: () => {
      if (Object.keys(query).length > 0) return undefined;
      const seeded = syncEngine?.seedThreads?.();
      return seeded ? { threads: seeded, total: seeded.length } : undefined;
    },
    queryFn: async ({ signal }) => {
      const page = await api.threads.list(query, signal);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid && page?.threads) syncEngine.ingestThreads(sid, page.threads);
      return page;
    },
  });
}

/** Fetches a canonical unified Thread via `GET /api/threads/{roomId|task:<taskId>}`, falling back to `GET /api/tasks/{taskId}` on older servers. */
export async function fetchThreadDetail(
  roomId: number | null | undefined,
  taskId: number | null | undefined,
  signal?: AbortSignal,
  client: Pick<typeof api, "threads" | "tasks"> = api,
): Promise<ThreadQueryResult> {
  const ref = roomId ?? (taskId != null ? `task:${taskId}` : null);
  if (ref != null) {
    try {
      const detail = await client.threads.get(ref, signal);
      return { detail, taskPage: threadDetailToTaskPage(detail) };
    } catch (err) {
      if (!isUnsupportedThreadRoute(err) || taskId == null) throw err;
    }
  }
  if (taskId != null) {
    const taskPage = await client.tasks.get(taskId, signal);
    return { detail: null, taskPage };
  }
  return { detail: null, taskPage: undefined };
}

/** Fetches a canonical unified Thread via `GET /api/threads/{roomId|task:<taskId>}`, falling back to `GET /api/tasks/{taskId}` on older servers. */
export function useThread(roomId: number | null | undefined, taskId: number | null | undefined, live = false) {
  const ref = roomId ?? (taskId != null ? `task:${taskId}` : null);
  const keyId = ref ?? -1;
  return useQuery<ThreadQueryResult>({
    queryKey: queryKeys.thread(keyId),
    enabled: ref != null,
    initialData: () => {
      if (roomId == null) return undefined;
      const detail = syncEngine?.seedThreadDetail?.(roomId);
      return detail ? { detail, taskPage: threadDetailToTaskPage(detail) } : undefined;
    },
    queryFn: async ({ signal }): Promise<ThreadQueryResult> => {
      const result = await fetchThreadDetail(roomId, taskId, signal);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid && result.detail) syncEngine.ingestThreadDetail(sid, result.detail);
      return result;
    },
    refetchInterval: live && ref != null ? 4_000 : false,
  });
}

/** Lists delegation groups for a bounded parent Thread (`GET /api/threads/{id}/delegations`). */
export function useThreadDelegations(roomId: number | null | undefined, enabled = true, live = false) {
  return useQuery({
    queryKey: queryKeys.threadDelegations(roomId ?? -1),
    enabled: enabled && roomId != null,
    queryFn: async ({ signal }) => {
      try {
        return await api.threads.delegations(roomId!, signal);
      } catch (err) {
        if (isUnsupportedThreadRoute(err)) return { threadId: roomId!, groups: [] };
        throw err;
      }
    },
    refetchInterval: live && roomId != null ? 4_000 : false,
  });
}

/** Reassigns a bounded Thread's DRI (`POST /api/threads/{id}/assign`). */
export function useAssignThread(roomId: number | null | undefined) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (request: AssignThreadRequest) => api.threads.assign(roomId!, request),
    onSettled: async () => {
      await Promise.all([
        ...(roomId != null ? [client.invalidateQueries({ queryKey: queryKeys.thread(roomId) })] : []),
        client.invalidateQueries({ queryKey: queryKeys.allThreads }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
        client.invalidateQueries({ queryKey: queryKeys.agents }),
      ]);
    },
  });
}

/** Cancels delegated work under a Thread (`POST /api/threads/{id}/delegation/cancel`). */
export function useCancelDelegation(parentRoomId?: number | null) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ threadId, request }: { threadId: string | number; request?: CancelDelegationRequest }) =>
      api.threads.cancelDelegation(threadId, request),
    onSettled: async (_data, _err, vars) => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.threadDelegations(vars.threadId) }),
        ...(parentRoomId != null ? [client.invalidateQueries({ queryKey: queryKeys.threadDelegations(parentRoomId) })] : []),
        ...(parentRoomId != null ? [client.invalidateQueries({ queryKey: queryKeys.thread(parentRoomId) })] : []),
        client.invalidateQueries({ queryKey: queryKeys.thread(vars.threadId) }),
        client.invalidateQueries({ queryKey: queryKeys.allThreads }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]);
    },
  });
}

/** Lazily creates/opens an Agent's private 1:1 `direct` DM room (and optional spun-out Thread). */
export function useOpenAgentDm() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, request }: { id: string; request?: AgentDmRequest }) => api.agents.openDm(id, request),
    onSettled: async (_data, _err, vars) => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.agents }),
        client.invalidateQueries({ queryKey: queryKeys.agent(vars.id) }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
        client.invalidateQueries({ queryKey: queryKeys.allThreads }),
      ]);
    },
  });
}

/** Tasks from the server's whole list; `enabled` false asks nothing yet (a search not typed, a fold not opened). */
export function useTasks(query: TasksQuery, enabled = true) {
  return useQuery({ queryKey: queryKeys.tasks(query), queryFn: () => api.tasks.list(query), enabled });
}

/**
 * The tasks a filter keeps, sorted, with each value's count (POST /api/tasks/query); asked again every 10 s while
 * `enabled`, the last answer kept on screen while a changed filter is asked. A 404 (an older server) isn't asked again.
 */
export function useTaskQuery(request: TaskQueryRequest, enabled = true) {
  return useQuery({
    queryKey: queryKeys.taskQuery(request),
    queryFn: ({ signal }) => api.taskViews.query(request, signal),
    enabled,
    placeholderData: keepPreviousData,
    refetchInterval: (q) => (enabled && !notThere(q.state.error) ? 10_000 : false),
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/**
 * Typed words read as a filter to offer (POST /api/tasks/parse): `quick` reads known words at once, the other asks the
 * assistant's model, which can take ten seconds. Nothing is asked for empty words; an answer is kept for the same words.
 */
export function useTaskParse(text: string, quick: boolean) {
  return useQuery({
    queryKey: queryKeys.taskParse(text, quick),
    queryFn: ({ signal }) => api.taskViews.parse(text, quick, signal),
    enabled: text.trim() !== "",
    staleTime: 5 * 60_000,
    retry: false,
  });
}

/** Saves, changes or drops a saved view; then the states (which carry the views and their counts) are fetched again. */
export function useTaskViewChange() {
  const client = useQueryClient();
  const settle = () => client.invalidateQueries({ queryKey: queryKeys.allStates });
  return {
    save: useMutation({ mutationFn: (view: NewTaskView) => api.taskViews.save(view), onSettled: settle }),
    change: useMutation({
      mutationFn: ({ id, patch }: { id: string; patch: TaskViewPatch }) => api.taskViews.change(id, patch),
      onSettled: settle,
    }),
    drop: useMutation({ mutationFn: (id: string) => api.taskViews.drop(id), onSettled: settle }),
  };
}

export const useHasServer = () => useSession((s) => s.status !== "starting" && s.serverUrl !== null);

export function useFacts() {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.facts,
    queryFn: () => api.settings.facts(),
    enabled: hasServer,
    staleTime: METADATA_STALE_TIME_MS,
    gcTime: METADATA_GC_TIME_MS,
  });
}

/**
 * The diary: what waits on this phone is sent, then the notes are read as the server has them (the screens show the
 * diary store's book, which holds both). Asked as the diary or a quick note opens, and on a pull; a 404 (a server on
 * older code, without the diary) isn't asked again until the screen opens again.
 */
export function useNotes() {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.notes,
    queryFn: () => diaryStore.getState().sync(),
    enabled: hasServer,
    staleTime: 0,
    retry: (failures, error) => !isOlderServer(error) && failures < 2,
  });
}

export function useSwitches() {
  const hasServer = useHasServer();
  return useQuery({ queryKey: queryKeys.switches, queryFn: () => api.settings.switches(), enabled: hasServer });
}

/** The model provider saved for the agent; `enabled` false asks nothing (not signed in). */
export function useAgentProvider(enabled = true) {
  return useQuery({ queryKey: queryKeys.agentProvider, queryFn: ({ signal }) => api.agentProvider.provider(signal), enabled });
}

/** Whether Focus is on, and how it stands (`GET /api/plugins/focus/config`). */
export function useFocusConfig(enabled = true) {
  return useQuery({ queryKey: queryKeys.focusConfig, queryFn: ({ signal }) => api.focus.config(signal), enabled });
}

/** Turns Focus on or off; the answer is how it stands after. */
export function useSetFocusConfig() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (update: FocusConfigUpdate) => api.focus.setConfig(update),
    onSuccess: (config) => client.setQueryData(queryKeys.focusConfig, config),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.focusConfig }),
  });
}

/** How the built-in services run (`GET /api/settings/builtin-ai`). */
export function useBuiltinAi(enabled = true) {
  return useQuery({ queryKey: queryKeys.builtinAi, queryFn: ({ signal }) => api.settings.builtinAi(signal), enabled });
}

/** Saves how the built-in services run; Focus's status follows it, so it is read again too. */
export function useSetBuiltinAi() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (update: BuiltinAiUpdate) => api.settings.setBuiltinAi(update),
    onSuccess: (view) => client.setQueryData(queryKeys.builtinAi, view),
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.builtinAi }),
        client.invalidateQueries({ queryKey: queryKeys.focusConfig }),
      ]),
  });
}

/** Has the built-in AI read a sample message: with `update` unsaved, or with what is saved. */
export function useTestBuiltinAi() {
  return useMutation({ mutationFn: (update?: BuiltinAiUpdate) => api.settings.testBuiltinAi(update) });
}

/**
 * Every provider instance on every device, with its health; `enabled` false asks nothing yet. A server without
 * `/api/providers` (404) isn't asked again: the badges then fall back to what the older routes say.
 */
export function useProviders(enabled = true) {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.providers,
    queryFn: ({ signal }) => api.providers.list(signal),
    enabled: enabled && hasServer,
    staleTime: 30_000,
    retry: (failures, error) => !(error instanceof ApiError && error.status === 404) && failures < 2,
  });
}

/** A change to one provider instance: which, and what. */
export interface ProviderChange {
  device: string;
  id: string;
  patch: ProviderPatch;
}

const providerPatchKey = ["providers", "patch"] as const;

/**
 * Changes a provider instance (its switch, label or accent): shown at once, the server's answer kept, and on a refusal
 * only what this change touched goes back. The list is read again once the last change in flight settles.
 */
export function usePatchProvider() {
  const client = useQueryClient();
  return useMutation({
    mutationKey: providerPatchKey,
    mutationFn: ({ device, id, patch }: ProviderChange) => api.providers.patch(device, id, patch),
    onMutate: async ({ device, id, patch }) => {
      await client.cancelQueries({ queryKey: queryKeys.providers });
      const page = client.getQueryData<ProvidersPage>(queryKeys.providers);
      if (!page) return { before: undefined };
      const { next, before } = applyOptimistic(page, device, id, patch);
      client.setQueryData(queryKeys.providers, next);
      return { before };
    },
    onError: (_error, { patch }, context) => {
      client.setQueryData<ProvidersPage>(queryKeys.providers, (page) => (page ? rollback(page, context?.before, patch) : page));
    },
    onSuccess: (instance) => {
      client.setQueryData<ProvidersPage>(queryKeys.providers, (page) => (page ? replaceInstance(page, instance) : page));
    },
    onSettled: () => {
      if (client.isMutating({ mutationKey: providerPatchKey }) <= 1) {
        return Promise.all([
          client.invalidateQueries({ queryKey: queryKeys.providers }),
          client.invalidateQueries({ queryKey: queryKeys.pools }),
        ]);
      }
    },
  });
}

/** Puts a new or changed instance in the cached list (added last when it isn't there), so the screens show it at once. */
function keepInstance(page: ProvidersPage | undefined, instance: ProviderInstance): ProvidersPage | undefined {
  if (!page) return page;
  const listed = page.instances.some((i) => i.device === instance.device && i.id === instance.id);
  return listed ? replaceInstance(page, instance) : { ...page, instances: [...page.instances, instance] };
}

/** After a provider is added, changed or removed: the list and pools are read again. */
function providersChanged(client: ReturnType<typeof useQueryClient>) {
  return Promise.all([
    client.invalidateQueries({ queryKey: queryKeys.providers }),
    client.invalidateQueries({ queryKey: queryKeys.pools }),
  ]);
}

/** Adds a provider instance on a device (`POST /api/providers`). */
export function useCreateProvider() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (create: ProviderCreate) => api.providers.create(create),
    onSuccess: (instance) => client.setQueryData<ProvidersPage>(queryKeys.providers, (page) => keepInstance(page, instance)),
    onSettled: () => providersChanged(client),
  });
}

/** A whole write to one instance: which, and what. */
export interface ProviderWriteChange {
  device: string;
  id: string;
  write: ProviderWrite;
}

/** Changes an instance's identity, configuration, secrets or environment (`PUT /api/providers/{device}/{id}`). */
export function useWriteProvider() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ device, id, write }: ProviderWriteChange) => api.providers.write(device, id, write),
    onSuccess: (instance) => client.setQueryData<ProvidersPage>(queryKeys.providers, (page) => keepInstance(page, instance)),
    onSettled: () => providersChanged(client),
  });
}

/** Takes an instance off its device (`DELETE /api/providers/{device}/{id}`). */
export function useRemoveProvider() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ device, id }: { device: string; id: string }) => api.providers.remove(device, id),
    onSuccess: (_none, { device, id }) =>
      client.setQueryData<ProvidersPage>(queryKeys.providers, (page) =>
        page ? { ...page, instances: page.instances.filter((i) => !(i.device === device && i.id === id)) } : page,
      ),
    onSettled: () => providersChanged(client),
  });
}

/** Host-compatible ACP Registry catalog (`GET /api/acp-registry`). */
export function useAcpRegistry(query: AcpRegistryQuery = {}, enabled = true) {
  const hasServer = useHasServer();
  const normalized = normalizeAcpRegistryQuery(query);
  return useQuery({
    queryKey: queryKeys.acpRegistry(normalized),
    queryFn: ({ signal }) => api.providers.registry(normalized, signal),
    enabled: enabled && hasServer,
    staleTime: 60_000,
    placeholderData: keepPreviousData,
    retry: (failures, error) => !(error instanceof ApiError && error.status === 404) && failures < 2,
  });
}

/** Runs a Proof-gated registry install/update: approves an `install_agent` request as owner and retries with `approvalId`. */
export async function runWithInstallApproval<TBody extends { approvalId?: number }>(
  send: (body: TBody) => Promise<RegistryInstallReply>,
  approve: (id: number, payloadHash: string) => Promise<unknown>,
  body: TBody,
): Promise<ProviderInstance> {
  const first = await send(body);
  if (first.status === "installed" && first.instance) return first.instance;
  if (first.status !== "approval_required" || !first.approval) {
    throw new Error("Installation requires owner approval.");
  }
  if (body.approvalId !== undefined) {
    throw new Error("Approval was not accepted.");
  }
  const approvalId = first.approval.id;
  await approve(approvalId, first.approval.payloadHash);
  const second = await send({ ...body, approvalId });
  if (second.status !== "installed" || !second.instance) {
    throw new Error("Installation did not complete.");
  }
  return second.instance;
}

export interface RegistryInstallChange {
  device: string;
  request: RegistryInstallRequest;
}

export interface RegistryUpdateChange {
  device: string;
  id: string;
  request: RegistryUpdateRequest;
}

/** Installs an ACP Registry agent on a runner, approving its owner-only Proof `install_agent` request. */
export function useInstallRegistryProvider() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ device, request }: RegistryInstallChange) =>
      runWithInstallApproval(
        (body) => api.providers.installRegistry(device, { ...request, ...body }),
        (id, payloadHash) => api.approvals.decide(id, "approve", payloadHash),
        { ...request, approvalId: request.approvalId ?? undefined },
      ),
    onSuccess: (instance) => client.setQueryData<ProvidersPage>(queryKeys.providers, (page) => keepInstance(page, instance)),
    onSettled: () => providersChanged(client),
  });
}

/** Updates a registry-installed provider on a runner, approving its owner-only Proof `install_agent` request. */
export function useUpdateRegistryProvider() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ device, id, request }: RegistryUpdateChange) =>
      runWithInstallApproval(
        (body) => api.providers.updateRegistry(device, id, { ...request, ...body }),
        (approvalId, payloadHash) => api.approvals.decide(approvalId, "approve", payloadHash),
        { ...request, approvalId: request.approvalId ?? undefined },
      ),
    onSuccess: (instance) => client.setQueryData<ProvidersPage>(queryKeys.providers, (page) => keepInstance(page, instance)),
    onSettled: () => providersChanged(client),
  });
}

/** Configured cross-provider compute policies (`GET /api/compute/policies`). */
export function useComputePolicies(enabled = true) {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.computePolicies,
    queryFn: ({ signal }) => api.providers.computePolicies(signal),
    enabled: enabled && hasServer,
    staleTime: 30_000,
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

function isUnsupportedRoomPickerRoute(error: unknown): boolean {
  return isUnsupportedThreadRoute(error);
}

/** Composes `room`'s model picker view. Non-Main rooms read `GET /api/rooms/{id}/picker`, falling back to agent brain on 404/405/501. */
export function usePicker(room: number, enabled = true) {
  const hasServer = useHasServer();
  const isNonMainRoom = room > 1;
  const roomPicker = useQuery<PickerPage | null>({
    queryKey: queryKeys.roomPicker(room),
    enabled: enabled && hasServer && isNonMainRoom,
    staleTime: 15_000,
    retry: (failures, error) => !isUnsupportedRoomPickerRoute(error) && failures < 2,
    queryFn: async ({ signal }): Promise<PickerPage | null> => {
      try {
        return await api.http.get<PickerPage>(`/api/rooms/${room}/picker`, undefined, { signal });
      } catch (err) {
        if (isUnsupportedRoomPickerRoute(err)) return null;
        throw err;
      }
    },
  });
  const needsFallback = !isNonMainRoom || roomPicker.data === null || roomPicker.isError;
  const state = useOpenSecondState();
  const agentId = roomAgentId(state.data, room);
  const providers = useProviders(enabled && needsFallback);
  const preferences = useProviderPreferences(enabled && needsFallback);
  const pools = usePools(enabled && needsFallback);
  const brain = useAgentBrain(agentId, enabled && needsFallback);
  const policies = useComputePolicies(enabled && needsFallback);
  const fallbackData = useMemo(
    () =>
      composePickerPage({
        providers: providers.data,
        preferences: preferences.data,
        pools: pools.data,
        brain: brain.data,
        policies: policies.data,
      }),
    [providers.data, preferences.data, pools.data, brain.data, policies.data],
  );
  const refetch = () =>
    Promise.all([
      ...(isNonMainRoom ? [roomPicker.refetch()] : []),
      ...(needsFallback ? [providers.refetch(), preferences.refetch(), pools.refetch(), brain.refetch(), policies.refetch()] : []),
    ]);
  if (isNonMainRoom && roomPicker.data) {
    return {
      data: roomPicker.data,
      isPending: false as const,
      isError: false as const,
      error: null,
      refetch,
    };
  }
  if (isNonMainRoom && roomPicker.isPending) {
    return {
      data: undefined,
      isPending: true as const,
      isError: false as const,
      error: null,
      refetch,
    };
  }
  if (providers.isError) {
    return {
      data: fallbackData,
      isPending: false as const,
      isError: true as const,
      error: providers.error,
      refetch,
    };
  }
  return {
    data: fallbackData,
    isPending: providers.isPending,
    isError: false as const,
    error: null,
    refetch,
  };
}

function syncedPrefsUpdate(change: Pick<PickerChange, "favorites" | "modelOrder" | "hiddenModels">): boolean {
  return change.favorites != null || change.modelOrder != null || change.hiddenModels != null;
}

/**
 * Picks a model, an option or a mode. Non-Main rooms write `PUT /api/rooms/{id}/picker` (falling back to
 * `PUT /api/agents/{id}/brain` on 404/405/501) so per-thread overrides persist in `room_compute_overrides`.
 */
export function useChangePicker(room: number) {
  const client = useQueryClient();
  const state = useOpenSecondState();
  const agentId = roomAgentId(state.data, room);
  const brainKey = queryKeys.agentBrain(agentId);
  const roomPickerKey = queryKeys.roomPicker(room);
  const isNonMainRoom = room > 1;
  return useMutation({
    mutationFn: async (change: PickerChange): Promise<void> => {
      if (isNonMainRoom) {
        try {
          const saved = await api.http.put<PickerPage>(`/api/rooms/${room}/picker`, change);
          client.setQueryData(roomPickerKey, saved);
          return;
        } catch (err) {
          if (!isUnsupportedRoomPickerRoute(err)) throw err;
        }
      }
      if (syncedPrefsUpdate(change)) {
        const cached = client.getQueryData<ProviderPreferences>(queryKeys.providerPreferences);
        const base = cached ?? (await api.providers.preferences());
        const next: ProviderPreferences = {
          ...base,
          ...(change.favorites != null ? { favorites: change.favorites } : {}),
          ...(change.modelOrder != null ? { modelOrder: change.modelOrder } : {}),
          ...(change.hiddenModels != null ? { hiddenModels: change.hiddenModels } : {}),
        };
        const saved = await api.providers.savePreferences(next);
        client.setQueryData(queryKeys.providerPreferences, saved);
      }
      if (change.selection) {
        const providers = client.getQueryData<ProvidersPage>(queryKeys.providers);
        const brain = client.getQueryData<AgentBrainView | null>(brainKey);
        const savedBrain = await api.agents.setBrain(
          agentId,
          buildBrainWriteForSelection({ selection: change.selection, providers, brain }),
        );
        client.setQueryData(brainKey, savedBrain);
      }
      if (change.startAfresh) {
        await api.ember.resetRoomSession(room);
      }
    },
    onMutate: async (change) => {
      const touchesPrefs = syncedPrefsUpdate(change);
      const cancels: Promise<unknown>[] = [];
      if (isNonMainRoom) cancels.push(client.cancelQueries({ queryKey: roomPickerKey }));
      if (touchesPrefs) cancels.push(client.cancelQueries({ queryKey: queryKeys.providerPreferences }));
      if (change.selection) cancels.push(client.cancelQueries({ queryKey: brainKey }));
      if (cancels.length > 0) await Promise.all(cancels);

      const previousRoomPicker = isNonMainRoom ? client.getQueryData<PickerPage | null>(roomPickerKey) : undefined;
      const previousPrefs = touchesPrefs ? client.getQueryData<ProviderPreferences>(queryKeys.providerPreferences) : undefined;
      const previousBrain = change.selection ? client.getQueryData<AgentBrainView | null>(brainKey) : undefined;

      if (isNonMainRoom && previousRoomPicker) {
        client.setQueryData<PickerPage | null>(roomPickerKey, (prev) =>
          prev
            ? {
                ...prev,
                ...(change.selection ? { selection: change.selection } : {}),
                ...(change.favorites != null ? { favorites: change.favorites } : {}),
                ...(change.modelOrder != null ? { modelOrder: change.modelOrder } : {}),
                ...(change.hiddenModels != null ? { hiddenModels: change.hiddenModels } : {}),
              }
            : prev,
        );
      }
      if (touchesPrefs) {
        client.setQueryData<ProviderPreferences>(queryKeys.providerPreferences, (prev) =>
          prev
            ? {
                ...prev,
                ...(change.favorites != null ? { favorites: change.favorites } : {}),
                ...(change.modelOrder != null ? { modelOrder: change.modelOrder } : {}),
                ...(change.hiddenModels != null ? { hiddenModels: change.hiddenModels } : {}),
              }
            : prev,
        );
      }
      if (!isNonMainRoom && change.selection) {
        const providers = client.getQueryData<ProvidersPage>(queryKeys.providers);
        const write = buildBrainWriteForSelection({ selection: change.selection, providers, brain: previousBrain });
        client.setQueryData<AgentBrainView | null>(brainKey, (prev) =>
          prev
            ? {
                ...prev,
                primary: write.primary ?? null,
                options: write.options ?? {},
                mode: write.mode ?? prev.mode ?? null,
              }
            : {
                agentId,
                primary: write.primary ?? null,
                policyId: write.policyId ?? null,
                options: write.options ?? {},
                mode: write.mode ?? null,
              },
        );
      }
      return { previousRoomPicker, previousPrefs, previousBrain, touchesPrefs, touchedSelection: Boolean(change.selection) };
    },
    onError: (_error, _change, context) => {
      if (!context) return;
      if (isNonMainRoom && context.previousRoomPicker !== undefined) {
        client.setQueryData(roomPickerKey, context.previousRoomPicker);
      }
      if (context.touchesPrefs && context.previousPrefs !== undefined) {
        client.setQueryData(queryKeys.providerPreferences, context.previousPrefs);
      }
      if (!isNonMainRoom && context.touchedSelection && context.previousBrain !== undefined) {
        client.setQueryData(brainKey, context.previousBrain);
      }
    },
    onSettled: (_data, _error, change) => {
      const tasks: Promise<unknown>[] = [client.invalidateQueries({ queryKey: queryKeys.allStates })];
      if (isNonMainRoom) tasks.push(client.invalidateQueries({ queryKey: roomPickerKey }));
      if (syncedPrefsUpdate(change)) tasks.push(client.invalidateQueries({ queryKey: queryKeys.providerPreferences }));
      if (!isNonMainRoom && change.selection) tasks.push(client.invalidateQueries({ queryKey: brainKey }));
      if (change.startAfresh) tasks.push(client.invalidateQueries({ queryKey: queryKeys.allFailoverHistory }));
      return Promise.all(tasks);
    },
  });
}

/** Configured failover pools (`GET /api/pools`). */
export function usePools(enabled = true) {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.pools,
    queryFn: ({ signal }) => api.providers.pools(signal),
    enabled: enabled && hasServer,
    staleTime: 30_000,
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** One configured failover pool (`GET /api/pools/{id}`). */
export function usePool(id: string, enabled = true) {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.pool(id),
    queryFn: ({ signal }) => api.providers.pool(id, signal),
    enabled: enabled && hasServer && id !== "",
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Creates a failover pool (`POST /api/pools`). */
export function useCreatePool() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (body: PoolWrite) => api.providers.createPool(body),
    onSuccess: (pool) => {
      client.setQueryData(queryKeys.pool(pool.id), pool);
      client.setQueryData<PoolsPage>(queryKeys.pools, (prev) =>
        prev ? { ...prev, pools: [...prev.pools.filter((p) => p.id !== pool.id), pool] } : prev,
      );
    },
    onSettled: () =>
      Promise.all([client.invalidateQueries({ queryKey: queryKeys.pools }), client.invalidateQueries({ queryKey: queryKeys.providers })]),
  });
}

/** Updates an existing failover pool (`PUT /api/pools/{id}`). */
export function useUpdatePool() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, body }: { id: string; body: PoolWrite }) => api.providers.updatePool(id, body),
    onSuccess: (pool) => {
      client.setQueryData(queryKeys.pool(pool.id), pool);
      client.setQueryData<PoolsPage>(queryKeys.pools, (prev) =>
        prev ? { ...prev, pools: prev.pools.map((p) => (p.id === pool.id ? pool : p)) } : prev,
      );
    },
    onSettled: (_data, _error, { id }) =>
      Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.pools }),
        client.invalidateQueries({ queryKey: queryKeys.pool(id) }),
        client.invalidateQueries({ queryKey: queryKeys.providers }),
      ]),
  });
}

/** Deletes a failover pool (`DELETE /api/pools/{id}`). */
export function useDeletePool() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api.providers.deletePool(id),
    onSuccess: (_none, id) => {
      client.removeQueries({ queryKey: queryKeys.pool(id) });
      client.setQueryData<PoolsPage>(queryKeys.pools, (prev) => (prev ? { ...prev, pools: prev.pools.filter((p) => p.id !== id) } : prev));
    },
    onSettled: () =>
      Promise.all([client.invalidateQueries({ queryKey: queryKeys.pools }), client.invalidateQueries({ queryKey: queryKeys.providers })]),
  });
}

/** Structured failover history timeline (`GET /api/pools/failover-history`). */
export function useFailoverHistory(query: FailoverHistoryQuery = {}, enabled = true) {
  const hasServer = useHasServer();
  const normalized = normalizeFailoverHistoryQuery(query);
  return useQuery({
    queryKey: queryKeys.failoverHistory(normalized),
    queryFn: ({ signal }) => api.providers.failoverHistory(normalized, signal),
    enabled: enabled && hasServer,
    staleTime: 15_000,
    placeholderData: keepPreviousData,
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Owner-synced provider preferences across devices (`GET /api/providers/preferences`). */
export function useProviderPreferences(enabled = true) {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.providerPreferences,
    queryFn: ({ signal }) => api.providers.preferences(signal),
    enabled: enabled && hasServer,
    staleTime: 30_000,
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Saves owner-synced provider preferences (`PUT /api/providers/preferences`). */
export function useSaveProviderPreferences() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (prefs: ProviderPreferences) => api.providers.savePreferences(prefs),
    onMutate: async (prefs) => {
      await client.cancelQueries({ queryKey: queryKeys.providerPreferences });
      const beforePrefs = client.getQueryData<ProviderPreferences>(queryKeys.providerPreferences);
      client.setQueryData(queryKeys.providerPreferences, prefs);
      return { beforePrefs };
    },
    onError: (_error, _prefs, ctx) => {
      if (ctx?.beforePrefs !== undefined) client.setQueryData(queryKeys.providerPreferences, ctx.beforePrefs);
    },
    onSuccess: (prefs) => {
      client.setQueryData(queryKeys.providerPreferences, prefs);
    },
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.providerPreferences }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]),
  });
}

/** `room`'s execution target, huts, and unavailable models (`GET /api/rooms/{id}/target`). */
export function useRoomTarget(room: number, enabled = true) {
  return useQuery({
    queryKey: queryKeys.roomTarget(room),
    queryFn: ({ signal }) => api.ember.roomTarget(room, signal),
    enabled,
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Evicts a permanently deleted channel and its bounded child threads from all local caches. */
export function evictDeletedRoom(client: ReturnType<typeof useQueryClient>, roomId: number): void {
  const removed = new Set<number>([roomId]);
  const cachedStates = client.getQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates });
  let grew = true;
  while (grew) {
    grew = false;
    for (const [, state] of cachedStates) {
      for (const r of state?.rooms ?? []) {
        if (r.parent != null && removed.has(r.parent) && !removed.has(r.id)) {
          removed.add(r.id);
          grew = true;
        }
      }
    }
  }
  client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => {
    if (!prev) return prev;
    const rooms = prev.rooms?.filter((r) => !removed.has(r.id) && (r.parent == null || !removed.has(r.parent)));
    const starred = prev.starred?.filter((id) => !removed.has(id));
    const taskThreads = prev.taskThreads?.filter((t) => !removed.has(t.room));
    return {
      ...prev,
      ...(rooms !== undefined ? { rooms } : {}),
      ...(starred !== undefined ? { starred } : {}),
      ...(taskThreads !== undefined ? { taskThreads } : {}),
    };
  });
  for (const id of removed) {
    answeredAt.delete(id);
    stateRequestSeq.delete(id);
    chatStore.getState().forgetRoom(id);
    stateSnapshot.forgetRoom(id);
    client.removeQueries({ queryKey: queryKeys.state(id) });
    client.removeQueries({ queryKey: queryKeys.roomTarget(id) });
    client.removeQueries({ queryKey: queryKeys.roomNotifications(id) });
  }
  inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "queries: evictDeletedRoom");
}

/** Permanently deletes a channel (`DELETE /api/rooms/{id}`) and evicts it from local caches. */
export function useDeleteRoom() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (roomId: number) => api.scopes.deleteRoom(roomId),
    onSuccess: (_reply, roomId) => {
      evictDeletedRoom(client, roomId);
    },
  });
}

/** Updates `room`'s execution target or asks to answer waiting messages on the server once. */
export function useSetRoomTarget(room: number) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (change: RoomTargetChange) => api.ember.setRoomTarget(room, change),
    onSuccess: (page) => client.setQueryData(queryKeys.roomTarget(room), page),
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
        client.invalidateQueries({ queryKey: queryKeys.roomTarget(room) }),
      ]),
  });
}

/** Per-room notification preferences (`GET /api/rooms/{id}/notifications`). */
export function useRoomNotifications(room: number, enabled = true) {
  return useQuery({
    queryKey: queryKeys.roomNotifications(room),
    queryFn: async ({ signal }) => {
      const page = await api.roomNotifications.getRoomNotifications(room, signal);
      roomNotificationsStore.getState().applyUpdate(page);
      return page;
    },
    enabled,
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Updates `room`'s notification preferences (`PATCH /api/rooms/{id}/notifications`) and syncs caches immediately. */
export function usePatchRoomNotifications(room: number) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (patch: RoomNotificationPatch) => api.roomNotifications.patchRoomNotifications(room, patch),
    onSuccess: (page) => {
      roomNotificationsStore.getState().applyUpdate(page);
      client.setQueryData(queryKeys.roomNotifications(room), page);
      client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => applyRoomNotificationsToState(prev, page));
      const roomRow = client
        .getQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates })
        .flatMap(([, s]) => s?.rooms ?? [])
        .find((r) => r.id === page.room);
      inBackground(
        syncRoomNotificationChannels([{ id: page.room, name: roomRow?.name ?? `Room ${page.room}`, notifications: page.notifications }]),
        "queries: syncRoomNotificationChannel",
      );
    },
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.roomNotifications(room) }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]),
  });
}

/** Triggers a live usage check on the server (`POST /api/usage/check`). */
export function useCheckUsage() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => api.settings.checkUsage(),
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
        client.invalidateQueries({ queryKey: queryKeys.providers }),
        client.invalidateQueries({ queryKey: queryKeys.pools }),
      ]),
  });
}

/** Lazy trace fetch for an expanded assistant answer (`GET /api/messages/{id}/trace`). */
export function useMessageTrace(id: number, enabled: boolean) {
  return useQuery({
    queryKey: queryKeys.messageTrace(id),
    queryFn: ({ signal }) => api.chat.messageTrace(id, signal),
    enabled,
    staleTime: Infinity,
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

function optimisticPinnedSummary(message: ChatMsg): PinnedMessage {
  const oneLine = message.text.replace(/\s+/g, " ").trim();
  const preview = oneLine.length > 160 ? `${oneLine.slice(0, 159)}…` : oneLine;
  const media = message.files?.find((file) => file.kind !== "file") ?? message.files?.[0] ?? null;
  const now = new Date().toISOString();
  return {
    id: message.id,
    mine: message.mine,
    at: message.at ?? now,
    pinnedAt: now,
    text: preview,
    file: media,
  };
}

/** Pin or unpin messages in `room` with optimistic state + chatStore synchronization. */
export function useMessagePin(room: number) {
  const client = useQueryClient();

  const applyAuthoritative = (reply: PinMessageReply) => {
    const pinnedList = reply.pinned ?? [];
    const ids = new Set(pinnedList.map((entry) => entry.id));
    chatStore.getState().syncPinned(reply.room, ids);
    client.setQueryData<OpenSecondState>(queryKeys.state(reply.room), (old) => (old ? { ...old, pinned: pinnedList } : old));
  };

  const pin = useMutation({
    mutationFn: (message: ChatMsg) => api.chat.pinMessage(message.id),
    onMutate: async (message) => {
      if (message.event) {
        return { prevState: undefined as OpenSecondState | undefined, prevPinned: Boolean(message.pinned) };
      }
      await client.cancelQueries({ queryKey: queryKeys.state(room) });
      const prevState = client.getQueryData<OpenSecondState>(queryKeys.state(room));
      const prevPinned = Boolean(message.pinned);
      chatStore.getState().setPinned(room, message.id, true);
      client.setQueryData<OpenSecondState>(queryKeys.state(room), (old) => {
        if (!old) return old;
        const existing = old.pinned ?? [];
        if (existing.some((entry) => entry.id === message.id)) return old;
        return { ...old, pinned: [optimisticPinnedSummary(message), ...existing] };
      });
      return { prevState, prevPinned };
    },
    onError: (_error, message, ctx) => {
      if (!ctx) return;
      chatStore.getState().setPinned(room, message.id, ctx.prevPinned);
      if (ctx.prevState !== undefined) {
        client.setQueryData(queryKeys.state(room), ctx.prevState);
      }
    },
    onSuccess: applyAuthoritative,
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.state(room) }),
  });

  const unpin = useMutation({
    mutationFn: (messageId: number) => api.chat.unpinMessage(messageId),
    onMutate: async (messageId) => {
      await client.cancelQueries({ queryKey: queryKeys.state(room) });
      const prevState = client.getQueryData<OpenSecondState>(queryKeys.state(room));
      const prevHeld = chatStore.getState().chats[room]?.find((m) => m.id === messageId);
      const prevPinned = Boolean(prevHeld?.pinned ?? prevState?.pinned?.some((entry) => entry.id === messageId));
      chatStore.getState().setPinned(room, messageId, false);
      client.setQueryData<OpenSecondState>(queryKeys.state(room), (old) => {
        if (!old) return old;
        const existing = old.pinned ?? [];
        return { ...old, pinned: existing.filter((entry) => entry.id !== messageId) };
      });
      return { prevState, prevPinned };
    },
    onError: (_error, messageId, ctx) => {
      if (!ctx) return;
      chatStore.getState().setPinned(room, messageId, ctx.prevPinned);
      if (ctx.prevState !== undefined) {
        client.setQueryData(queryKeys.state(room), ctx.prevState);
      }
    },
    onSuccess: applyAuthoritative,
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.state(room) }),
  });

  return { pin, unpin };
}

export function useEnvironments() {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.environments,
    queryFn: () => api.settings.environments(),
    enabled: hasServer,
    refetchInterval: 10_000,
  });
}

const notThere = (error: unknown) => error instanceof ApiError && error.status === 404;

function cacheHomeName(machines: Parameters<typeof resolveHomeDeviceName>[0]): void {
  if (!machines || machines.length === 0) return;
  const session = sessionStore.getState();
  const resolved = resolveHomeDeviceName(machines, {
    homeMachineId: session.machineId,
    serverHost: session.serverUrl,
    cachedName: prefsStore.getState().homeDeviceName,
  });
  if (resolved && prefsStore.getState().homeDeviceName !== resolved) {
    prefsStore.getState().setHomeDeviceName(resolved);
  }
}

/**
 * Each runner machine's live capacity, every 10 s while `polling` (its screen in front). A 404 (a server on older code)
 * isn't asked again until the screen opens again.
 */
export function useMachines(polling: boolean) {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.machines,
    queryFn: async ({ signal }) => {
      const page = await api.machines.list(signal);
      cacheHomeName(page.machines);
      return page;
    },
    enabled: hasServer,
    refetchInterval: (query) => (polling && !notThere(query.state.error) ? 10_000 : false),
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/**
 * Managed zero-open-ports cloud VMs, polled every 10 s while `polling`. A 404 (older server) stops
 * retries and polling silently.
 */
export function useCloudVms(polling: boolean) {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.cloudVms,
    queryFn: ({ signal }) => api.cloudVm.list(signal),
    enabled: hasServer,
    refetchInterval: (query) => (polling && !notThere(query.state.error) ? 10_000 : false),
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Wakes a sleeping or hibernated cloud VM and refreshes the list cache. */
export function useWakeCloudVm() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, request }: { id: string; request?: CloudVmWakeRequest }) => api.cloudVm.wake(id, request),
    onSuccess: () => {
      inBackground(client.invalidateQueries({ queryKey: queryKeys.cloudVms }), "useWakeCloudVm: invalidate");
    },
  });
}

/** Requests display sleep or hibernation for a cloud VM and refreshes the list cache. */
export function useSleepCloudVm() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, request }: { id: string; request?: CloudVmSleepRequest }) => api.cloudVm.sleep(id, request),
    onSuccess: () => {
      inBackground(client.invalidateQueries({ queryKey: queryKeys.cloudVms }), "useSleepCloudVm: invalidate");
    },
  });
}

/**
 * The machines without their day of history (`?history=0`): their names and whether they take new work. Names hardly
 * change, so by default they're asked again only after 5 minutes; New session asks for a fresh one.
 */
export function useMachineSummary(staleTime = 5 * 60_000) {
  const hasServer = useHasServer();
  return useQuery({
    queryKey: queryKeys.machineSummary,
    queryFn: async ({ signal }) => {
      const page = await api.machines.list(signal, { history: false });
      cacheHomeName(page.machines);
      return page;
    },
    enabled: hasServer,
    staleTime,
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/**
 * Approval requests (GET /api/approvals), every 10 s while `polling` (the list in front) and at once on the live stream's
 * `approvals` event. A 404 (a server without agents) isn't asked again until the screen opens again.
 */
export function useApprovals(query: ApprovalsQuery, polling = false) {
  return useQuery({
    queryKey: queryKeys.approvals(query),
    queryFn: ({ signal }) => api.approvals.list(query, signal),
    refetchInterval: (q) => (polling && !notThere(q.state.error) ? 10_000 : false),
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** One approval request as it is now (GET /api/approvals/{id}). */
export function useApproval(id: number) {
  return useQuery({
    queryKey: queryKeys.approval(id),
    queryFn: ({ signal }) => api.approvals.get(id, signal),
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Every agent with its settings (GET /api/agents): a payment's currency is its agent's. Asked again after a minute. */
export function useAgents(enabled = true) {
  return useQuery({
    queryKey: queryKeys.agents,
    initialData: () => syncEngine?.seedAgents?.() as unknown as Awaited<ReturnType<typeof api.agents.list>> | undefined,
    queryFn: async ({ signal }) => {
      const agents = await api.agents.list(signal);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid) syncEngine.ingestAgents(sid, agents);
      return agents;
    },
    staleTime: 60_000,
    gcTime: METADATA_GC_TIME_MS,
    enabled,
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** One configured agent with its channels, tools, accounts and policies (GET /api/agents/{id}). */
export function useAgent(id: string) {
  return useQuery({
    queryKey: queryKeys.agent(id),
    queryFn: ({ signal }) => api.agents.get(id, signal),
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** An agent's two-role model configuration (GET /api/agents/{id}/brain); null on older servers. */
export function useAgentBrain(id: string, enabled = true) {
  return useQuery({
    queryKey: queryKeys.agentBrain(id),
    queryFn: ({ signal }) => api.agents.brain(id, signal),
    enabled: enabled && Boolean(id),
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Updates an agent's two-role model configuration (PUT /api/agents/{id}/brain). */
export function useUpdateAgentBrain(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (body: AgentBrainWrite) => api.agents.setBrain(id, body),
    onSuccess: (saved) => {
      client.setQueryData(queryKeys.agentBrain(id), saved);
    },
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.agentBrain(id) }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]);
    },
  });
}

/** Creates a configured agent (POST /api/agents). */
export function useCreateAgent() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (request: NewAgentRequest) => api.agents.create(request),
    onSuccess: (page) => {
      client.setQueryData(queryKeys.agent(page.agent.id), page);
    },
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.agents }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]);
    },
  });
}

/** Deletes a configured agent (DELETE /api/agents/{id}). */
export function useDeleteAgent() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api.agents.remove(id),
    onSettled: async (_data, _error, id) => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.agents }),
        client.invalidateQueries({ queryKey: queryKeys.agent(id) }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]);
    },
  });
}

/** Updates a configured agent's persona or enabled toggle (PATCH /api/agents/{id}). */
export function useUpdateAgent(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (change: AgentChange) => api.agents.update(id, change),
    onSuccess: (page) => {
      client.setQueryData(queryKeys.agent(id), page);
    },
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.agents }),
        client.invalidateQueries({ queryKey: queryKeys.agent(id) }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]);
    },
  });
}

/** Updates an agent's supervision hierarchy, budget, visibility, and escalation policy. */
export function useUpdateAgentSupervision(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (change: AgentSupervisionChange) => api.agents.updateSupervision(id, change),
    onSuccess: (page) => {
      client.setQueryData(queryKeys.agent(id), page);
    },
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.agents }),
        client.invalidateQueries({ queryKey: queryKeys.agent(id) }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]);
    },
  });
}

/** Runs a supervision action (pause, resume, escalate, takeover, resolve) on an agent. */
export function useAgentSupervisionAction(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (request: AgentSupervisionActionRequest) => api.agents.supervisionAction(id, request),
    onSuccess: (reply) => {
      client.setQueryData(queryKeys.agent(id), reply.agent);
    },
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.agents }),
        client.invalidateQueries({ queryKey: queryKeys.agent(id) }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]);
    },
  });
}

/** Replaces an agent's approval policies (PUT /api/agents/{id}/policies). */
export function useReplaceAgentPolicies(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (request: PoliciesRequest) => api.agents.replacePolicies(id, request),
    onSuccess: (page) => {
      client.setQueryData(queryKeys.agent(id), page);
    },
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.agent(id) }),
        client.invalidateQueries({ queryKey: queryKeys.agents }),
        client.invalidateQueries({ queryKey: queryKeys.allApprovals }),
      ]);
    },
  });
}

/** Every external approver (GET /api/approvers). */
export function useApprovers() {
  return useQuery({
    queryKey: queryKeys.approvers,
    queryFn: ({ signal }) => api.agents.approvers(signal),
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Creates an external approver (POST /api/approvers). */
export function useCreateApprover() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (approver: Approver) => api.agents.createApprover(approver),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.approvers }),
  });
}

/** Updates an external approver (PATCH /api/approvers/{id}). */
export function useUpdateApprover() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, change }: { id: string; change: ApproverChange }) => api.agents.updateApprover(id, change),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.approvers }),
  });
}

/** Deletes an external approver (DELETE /api/approvers/{id}). */
export function useDeleteApprover() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api.agents.deleteApprover(id),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.approvers }),
  });
}

/** All configured trusted requesters (GET /api/trusted-requesters). */
export function useTrustedRequesters() {
  return useQuery({
    queryKey: queryKeys.trustedRequesters,
    queryFn: ({ signal }) => api.agents.trustedRequesters(signal),
    retry: (failures, error) => !notThere(error) && failures < 2,
  });
}

/** Replaces the trusted requesters list (PUT /api/trusted-requesters). */
export function useReplaceTrustedRequesters() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (request: TrustedRequestersPage) => api.agents.replaceTrustedRequesters(request),
    onSuccess: (page) => {
      client.setQueryData(queryKeys.trustedRequesters, page);
    },
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.trustedRequesters }),
  });
}

/** A change through POST /api/settings; the states refresh after it. */
export function useApplySettings() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (change: SettingsChange) => api.settings.apply(change),
    onMutate: async (change) => {
      if (change.showContextIndicator === undefined) return undefined;
      await client.cancelQueries({ queryKey: queryKeys.allStates });
      const previousStates = client.getQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates });
      client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) =>
        prev ? { ...prev, showContextIndicator: change.showContextIndicator } : prev,
      );
      return { previousStates };
    },
    onError: (_err, _change, context) => {
      if (!context?.previousStates) return;
      for (const [key, value] of context.previousStates) {
        if (value !== undefined) client.setQueryData(key, value);
      }
    },
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.allStates }),
  });
}

/**
 * Moves a session to another task (a server that keeps plans). Settled, the states and every task page are fetched
 * again: the session leaves the page it was on and joins the new one's.
 */
export function useMoveSession() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ session, task }: { session: string; task: number }) => api.sessions.moveToTask(session, task),
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
        client.invalidateQueries({ queryKey: queryKeys.allTasks }),
        client.invalidateQueries({ queryKey: queryKeys.allThreads }),
      ]);
    },
  });
}

/**
 * Renames a task from its page. Settled, the states, task pages, and canonical threads are fetched again, so the list
 * and the page say the new title.
 */
export function useRenameTask() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ task, room, title }: { task: number; room?: number | null; title: string }) => api.tasks.rename(task, title, room),
    onSettled: async (_data, _err, vars) => {
      await Promise.all([
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
        client.invalidateQueries({ queryKey: queryKeys.allTasks }),
        client.invalidateQueries({ queryKey: queryKeys.allThreads }),
        client.invalidateQueries({ queryKey: queryKeys.thread(`task:${vars.task}`) }),
        ...(vars.room != null ? [client.invalidateQueries({ queryKey: queryKeys.thread(vars.room) })] : []),
      ]);
    },
  });
}

/**
 * Renames the ember (blank: back to "Your ember"): every state on hand shows the new name at once, and goes back to the
 * old one when the server refuses (`renameEmber`'s outcome says why). The states are fetched again either way.
 */
export function useRenameEmber() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (typed: string): Promise<RenameOutcome> => {
      await client.cancelQueries({ queryKey: queryKeys.allStates });
      return renameEmber(typed, {
        current: () =>
          client
            .getQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates })
            .map(([, state]) => state?.emberName)
            .find((name) => name !== undefined && name !== null) ?? undefined,
        show: (name) =>
          client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (state) => state && { ...state, emberName: name }),
        send: (name) => api.ember.rename(name),
      });
    },
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.allStates }),
  });
}

/**
 * Follows a room's live line while mounted. When a turn ends (null after a line), the answer is already in the server's
 * chat: the state is fetched again so the answer and the end of the working sign land together. An approval request's
 * change (the stream's `approvals` event) fetches the states and the approvals pages again.
 */
export function useRoomLive(room: number, options?: { delivery?: LiveDeliveryMode }) {
  const delivery = options?.delivery ?? LIVE_DELIVERY_BUFFERED;
  const client = useQueryClient();
  const ready = useSession((s) => s.status !== "starting" && s.serverUrl !== null);
  const server = useServerInUse();
  const ssePaused = useRoomSync((s) => s.ssePaused);
  const reconnectSeq = useRoomSync((s) => s.reconnectSeq);
  const roomReconnectSeq = useRoomSync((s) => s.roomReconnectSeq[room] ?? 0);
  const homeSseSupported = useMirror((s) => s.homeSseSupported ?? true);
  const homeFocusSupported = useMirror((s) => s.homeFocusSupported ?? null);
  const homeFollowing = useMirror((s) => s.homeFollowing ?? false);
  const canMultiplex =
    typeof syncEngine?.setFocusedRoom === "function" &&
    typeof syncEngine?.subscribeFocusedLive === "function" &&
    typeof syncEngine?.subscribeFocusedMessage === "function";
  const useLegacyRoomStream = !canMultiplex || shouldUsePerRoomSse({ homeSseSupported, homeFocusSupported });

  // Mirror Home SSE connection status into liveStore[room].following when multiplexed onto the single stream.
  useEffect(() => {
    if (useLegacyRoomStream) return;
    liveStore.getState().setFollowing(room, ready && !ssePaused && homeFollowing);
  }, [room, ready, ssePaused, useLegacyRoomStream, homeFollowing]);

  // Preferred path: single multiplexed Home SSE stream updated via PUT /api/live/focus.
  useEffect(() => {
    if (!ready || ssePaused || useLegacyRoomStream || !syncEngine) return;
    const refresh = coalesced(() =>
      inBackground(client.invalidateQueries({ queryKey: queryKeys.state(room) }), "queries: invalidateQueries"),
    );
    const clearCachedLive = () => {
      client.setQueryData<OpenSecondState>(queryKeys.state(room), (prev) => clearPolledRoomLive(room, prev));
    };
    const updateCachedContext = (targetRoom: number, nextContext: RoomContextUsage | null) => {
      client.setQueryData<OpenSecondState>(queryKeys.state(targetRoom), (prev) => (prev ? { ...prev, roomContext: nextContext } : prev));
      client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) =>
        prev && (prev.room === targetRoom || (prev.room == null && targetRoom === room)) ? { ...prev, roomContext: nextContext } : prev,
      );
    };

    syncEngine.setFocusedRoom(room);

    const unsubscribeLive = syncEngine.subscribeFocusedLive((targetRoom, event) => {
      if (targetRoom !== room) return;
      applyRoomStreamEvent({
        room,
        event,
        liveStore,
        onUpdateContext: updateCachedContext,
        onClearCachedLive: clearCachedLive,
        onQueue: (rid, queued) => {
          client.setQueryData<OpenSecondState>(queryKeys.state(rid), (prev) => (prev ? { ...prev, queued } : prev));
        },
        onRefreshNeeded: () => refresh(),
        hasMessage: (rid, messageId) => (chatStore.getState().chats[rid] ?? []).some((m) => m.id === messageId),
      });
    });

    const unsubscribeMessages = syncEngine.subscribeFocusedMessage((event) => {
      if (event.roomId !== room) return;
      const msg = event.message;
      client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => patchStateWithChatMessage(prev, room, msg));
      const pending = talkStore.getState().pending[room];
      if (pending && delivered(pending, chatStore.getState().chats[room] ?? [])) {
        talkStore.getState().forget(room);
      }
      const handedOff = liveStore.getState().handOff(room, event.turn, msg.id, event.agentId);
      const busyUserQueued = msg.mine && (liveStore.getState().byRoom[room] ?? null) !== null;
      if (handedOff) {
        clearCachedLive();
      }
      if (busyUserQueued || Boolean(msg.event) || Boolean(msg.proposals?.length) || Boolean(msg.blocks?.length)) {
        refresh();
      }
    });

    return () => {
      unsubscribeLive();
      unsubscribeMessages();
      syncEngine.clearFocusedRoom(room);
      liveStore.getState().setFollowing(room, false);
    };
  }, [client, room, ready, server, ssePaused, useLegacyRoomStream]);

  // Legacy fallback: open a dedicated per-room SSE stream only for older servers returning 404/405 on /api/live/focus or Home SSE.
  useEffect(() => {
    if (!useLegacyRoomStream) return;
    if (!ready || ssePaused) {
      liveStore.getState().setFollowing(room, false);
      return;
    }
    const controller = new AbortController();
    const refresh = coalesced(() =>
      inBackground(client.invalidateQueries({ queryKey: queryKeys.state(room) }), "queries: invalidateQueries"),
    );
    let dropped = reconnectSeq > 0 || roomReconnectSeq > 0;
    const clearCachedLive = () => {
      client.setQueryData<OpenSecondState>(queryKeys.state(room), (prev) => clearPolledRoomLive(room, prev));
    };
    const updateCachedContext = (targetRoom: number, nextContext: RoomContextUsage | null) => {
      client.setQueryData<OpenSecondState>(queryKeys.state(targetRoom), (prev) => (prev ? { ...prev, roomContext: nextContext } : prev));
      client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) =>
        prev && (prev.room === targetRoom || (prev.room == null && targetRoom === room)) ? { ...prev, roomContext: nextContext } : prev,
      );
    };
    inBackground(
      followRoomLive(
        api.http,
        room,
        (live) => {
          const before = liveStore.getState().byRoom[room] ?? null;
          if (live === null && before !== null) {
            clearCachedLive();
            refresh();
          }
          liveStore.getState().set(room, live);
        },
        {
          signal: controller.signal,
          delivery,
          decompressZstd: (data) => getNativeCryptoBackend().decompressZstd(data),
          getLastEventId: () => {
            const seq = syncEngine?.gapTracker?.getAppliedSeq?.() ?? 0;
            return seq > 0 ? seq : null;
          },
          onEntityEvent: (event) => {
            const sid = syncEngine?.getActiveServerId?.();
            if (sid) syncEngine.handleSseEntityEvent(sid, event);
          },
          onConnection: (connected) => {
            liveStore.getState().setFollowing(room, connected);
            if (controller.signal.aborted) return;
            // Dropped: asked now, which also brings the poll back to its quick pace. Back: what was said in between.
            if (!connected || dropped) refresh();
            dropped = !connected;
          },
          onStreamEvent: (event) => {
            applyRoomStreamEvent({
              room,
              event,
              liveStore,
              onUpdateContext: updateCachedContext,
              onClearCachedLive: clearCachedLive,
              onChatMessage: (rid, msg, meta) => {
                chatStore.getState().hold(rid, [msg]);
                client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) =>
                  patchStateWithChatMessage(prev, rid, msg),
                );
                const pending = talkStore.getState().pending[rid];
                if (pending && delivered(pending, chatStore.getState().chats[rid] ?? [])) {
                  talkStore.getState().forget(rid);
                }
                const handedOff = liveStore.getState().handOff(rid, meta.turn, msg.id, meta.agentId);
                const busyUserQueued = msg.mine && (liveStore.getState().byRoom[rid] ?? null) !== null;
                if (handedOff) {
                  clearCachedLive();
                }
                const needsFullRefresh =
                  busyUserQueued || Boolean(msg.event) || Boolean(msg.proposals?.length) || Boolean(msg.blocks?.length);
                if (needsFullRefresh) {
                  refresh();
                }
              },
              onQueue: (rid, queued) => {
                // The tray follows the server's queue as it changes: queued, edited, cancelled, started.
                client.setQueryData<OpenSecondState>(queryKeys.state(rid), (prev) => (prev ? { ...prev, queued } : prev));
              },
              onRefreshNeeded: () => refresh(),
              hasMessage: (rid, messageId) => (chatStore.getState().chats[rid] ?? []).some((m) => m.id === messageId),
            });
          },
          // A request changed: the states carry the pending ones and the counts, the approvals pages the rest.
          onApprovals: () => {
            inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "queries: invalidateQueries");
            inBackground(client.invalidateQueries({ queryKey: queryKeys.allApprovals }), "queries: invalidateQueries");
          },
          onRoomNotifications: (event) => {
            roomNotificationsStore.getState().applyUpdate(event);
            client.setQueryData<RoomNotificationPage>(queryKeys.roomNotifications(event.room), {
              room: event.room,
              notifications: event.notifications,
              effectiveMode: event.effectiveMode,
              updatedAt: event.updatedAt,
            });
            client.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => applyRoomNotificationsToState(prev, event));
            const roomRow = client
              .getQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates })
              .flatMap(([, s]) => s?.rooms ?? [])
              .find((r) => r.id === event.room);
            inBackground(
              syncRoomNotificationChannels([
                { id: event.room, name: roomRow?.name ?? `Room ${event.room}`, notifications: event.notifications },
              ]),
              "queries: syncRoomNotificationChannel",
            );
          },
          onRoomContext: (event) => {
            updateCachedContext(event.room, event.context ?? null);
          },
          onRooms: (event) => {
            if (event.kind === "deleted") {
              evictDeletedRoom(client, event.room);
              if (prefsStore.getState().room === event.room) {
                prefsStore.getState().setRoom(1);
              }
            } else {
              inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "queries: rooms changed");
            }
            inBackground(client.invalidateQueries({ queryKey: spaceKeys.spaces }), "queries: spaces changed");
          },
          onTaskLive: (event) => {
            refresh();
            inBackground(client.invalidateQueries({ queryKey: queryKeys.task(event.taskId) }), "queries: invalidateTask");
            inBackground(client.invalidateQueries({ queryKey: queryKeys.thread(`task:${event.taskId}`) }), "queries: invalidateTaskThread");
            inBackground(client.invalidateQueries({ queryKey: queryKeys.thread(room) }), "queries: invalidateRoomThread");
          },
        },
      ),
      "useRoomLive: follow",
    );
    return () => {
      liveStore.getState().setFollowing(room, false);
      controller.abort();
    };
  }, [client, room, delivery, ready, server, ssePaused, reconnectSeq, roomReconnectSeq, useLegacyRoomStream]);
}

export {
  useAddAgentToGroup,
  useAddGroupMembers,
  useAgentInfo,
  useGroupInfo,
  useMentionCandidates,
  usePatchRoom,
  useRemoveGroupMember,
  useUpdateAgentInfo,
  useUpdateGroupMember,
} from "./w13Queries";
