import type { DecideApprovalMutationPayload, PinMessageMutationPayload } from "@opensecond/client-sync/outbox";
import type { QueryClient, QueryKey } from "@tanstack/react-query";
import {
  ApiError,
  isUnsupportedThreadRoute,
  type Approval,
  type ApprovalState,
  type ApprovalsPage,
  type ChatMsg,
  type GroupInfoResponse,
  type OpenSecondApi,
  type OpenSecondState,
  type PinMessageReply,
  type PinnedMessage,
  type RoomNotificationPage,
  type RoomNotificationPatch,
} from "@/api";
import { afterAnswer, type ApprovalAction } from "@/features/approvals/decision";
import { decisionFailure } from "@/features/approvals/model";
import {
  DEFAULT_ROOM_NOTIFICATION_PREFS,
  isRoomMuted,
  normalizeRoomNotificationPrefs,
  type NormalizedRoomNotificationPrefs,
} from "@/features/notifications/model";
import { inBackground } from "@/log";
import { queryKeys } from "./query";
import { applyRoomNotificationsToState } from "./roomNotifications";

export interface OptimisticChatStore {
  getState(): {
    chats: Record<number, ChatMsg[]>;
    setPinned(room: number, messageId: number, pinned: boolean): void;
    syncPinned(room: number, pinnedIds: ReadonlySet<number>): void;
    patchDecisionBlock(
      room: number,
      target: { messageId?: number; taskId?: number | null; threadId?: number | null },
      choice: string,
    ): ChatMsg[] | null;
    restoreRoomMessages(room: number, snapshot: ChatMsg[]): void;
  };
}

export interface OptimisticRoomNotificationsStore {
  getState(): {
    byRoom: Record<number, NormalizedRoomNotificationPrefs>;
    updatedAtByRoom: Record<number, string | null>;
    applyUpdate(update: RoomNotificationPage): void;
  };
  setState(
    updater: (current: { byRoom: Record<number, NormalizedRoomNotificationPrefs>; updatedAtByRoom: Record<number, string | null> }) => {
      byRoom: Record<number, NormalizedRoomNotificationPrefs>;
      updatedAtByRoom: Record<number, string | null>;
    },
  ): void;
}

type QuerySnapshot = [QueryKey, unknown][];

function snapshotQueries(queryClient: QueryClient, queryKey: QueryKey): QuerySnapshot {
  return queryClient.getQueriesData({ queryKey });
}

function restoreQueries(queryClient: QueryClient, snapshot: QuerySnapshot): void {
  for (const [key, data] of snapshot) {
    queryClient.setQueryData(key, data);
  }
}

function errorMessage(error: unknown, fallback: string): string {
  return error instanceof Error && error.message ? error.message : fallback;
}

function isRetryableOfflineError(error: unknown): boolean {
  if (error instanceof ApiError) {
    return error.unreachable || error.status === 0 || error.status === 408 || error.status === 429 || error.status >= 500;
  }
  return true;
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

/** Optimistically inserts or removes a message pin inside a cached `OpenSecondState` snapshot. */
export function applyOptimisticPinToState(
  prev: OpenSecondState | undefined,
  message: ChatMsg,
  pinned: boolean,
): OpenSecondState | undefined {
  if (!prev) return prev;
  const existing = prev.pinned ?? [];
  if (pinned) {
    if (message.event || existing.some((entry) => entry.id === message.id)) return prev;
    return { ...prev, pinned: [optimisticPinnedSummary(message), ...existing] };
  }
  const next = existing.filter((entry) => entry.id !== message.id);
  if (next.length === existing.length) return prev;
  return { ...prev, pinned: next };
}

export interface RunOptimisticMessagePinParams {
  api: Pick<OpenSecondApi, "chat">;
  queryClient: QueryClient;
  chat?: OptimisticChatStore;
  room: number;
  message: ChatMsg;
  pinned: boolean;
  onError?: (message: string, error: unknown) => void;
  enqueueOfflineRetry?: (payload: PinMessageMutationPayload, error: unknown) => void;
}

/** Pins or unpins a message optimistically across `chatStore` and query cache, rolling back on failure. */
export async function runOptimisticMessagePin(params: RunOptimisticMessagePinParams): Promise<boolean> {
  const { api, queryClient, chat, room, message, pinned, onError, enqueueOfflineRetry } = params;
  if (pinned && message.event) return false;

  await queryClient.cancelQueries({ queryKey: queryKeys.state(room) });
  const prevState = queryClient.getQueryData<OpenSecondState>(queryKeys.state(room));
  const prevHeld = chat?.getState().chats[room]?.find((m) => m.id === message.id);
  const prevPinned = Boolean(prevHeld?.pinned ?? message.pinned ?? prevState?.pinned?.some((entry) => entry.id === message.id));

  chat?.getState().setPinned(room, message.id, pinned);
  queryClient.setQueryData<OpenSecondState>(queryKeys.state(room), (old) => applyOptimisticPinToState(old, message, pinned));

  try {
    const reply: PinMessageReply = pinned ? await api.chat.pinMessage(message.id) : await api.chat.unpinMessage(message.id);
    const pinnedList = reply.pinned ?? [];
    chat?.getState().syncPinned(reply.room, new Set(pinnedList.map((entry) => entry.id)));
    queryClient.setQueryData<OpenSecondState>(queryKeys.state(reply.room), (old) => (old ? { ...old, pinned: pinnedList } : old));
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.state(room) }), "optimisticPin: invalidate");
    return true;
  } catch (error) {
    if (enqueueOfflineRetry && isRetryableOfflineError(error)) {
      try {
        enqueueOfflineRetry({ roomId: room, messageId: message.id, pinned }, error);
        return true;
      } catch {
        // Fall through to standard rollback if durable queueing fails.
      }
    }
    chat?.getState().setPinned(room, message.id, prevPinned);
    if (prevState !== undefined) {
      queryClient.setQueryData(queryKeys.state(room), prevState);
    }
    onError?.(errorMessage(error, pinned ? "Couldn't pin message." : "Couldn't unpin message."), error);
    return false;
  }
}

export interface RoomStatusPatch {
  roomId?: number;
  projectId?: number;
  status: string;
  pausedUntil?: string;
}

/** Optimistically updates room and project status (`active`, `paused`, `archived`) inside cached state. */
export function applyOptimisticRoomStatusToState(prev: OpenSecondState | undefined, patch: RoomStatusPatch): OpenSecondState | undefined {
  if (!prev) return prev;
  const active = patch.status !== "archived";
  const nextPausedUntil = patch.status === "paused" ? (patch.pausedUntil ?? null) : null;
  let roomsChanged = false;
  const nextRooms = prev.rooms?.map((entry) => {
    const matchesRoom = patch.roomId !== undefined && entry.id === patch.roomId;
    const matchesProject = patch.projectId !== undefined && entry.project === patch.projectId;
    if (!matchesRoom && !matchesProject) return entry;
    if (entry.status === patch.status && entry.active === active && (entry.pausedUntil ?? null) === nextPausedUntil) return entry;
    roomsChanged = true;
    return { ...entry, status: patch.status, active, pausedUntil: nextPausedUntil };
  });

  let projectsChanged = false;
  const nextProjects = prev.projects?.map((proj) => {
    if (patch.projectId === undefined || proj.id !== patch.projectId) return proj;
    if (proj.status === patch.status) return proj;
    projectsChanged = true;
    return { ...proj, status: patch.status };
  });

  if (!roomsChanged && !projectsChanged) return prev;
  return {
    ...prev,
    ...(roomsChanged && nextRooms !== undefined ? { rooms: nextRooms } : {}),
    ...(projectsChanged && nextProjects !== undefined ? { projects: nextProjects } : {}),
  };
}

export interface OptimisticRoomStatusInput extends RoomStatusPatch {
  threadArchive?: boolean;
}

export interface RunOptimisticRoomStatusParams extends OptimisticRoomStatusInput {
  api: Pick<OpenSecondApi, "settings" | "threads">;
  queryClient: QueryClient;
  onError?: (message: string, error: unknown) => void;
}

/** Archives, unarchives, or pauses a room/project optimistically with clean rollback on failure. */
export async function runOptimisticRoomStatus(params: RunOptimisticRoomStatusParams): Promise<boolean> {
  const { api, queryClient, roomId, projectId, status, pausedUntil, threadArchive = false, onError } = params;
  const stateSnap = snapshotQueries(queryClient, queryKeys.allStates);
  const groupSnap = roomId !== undefined ? snapshotQueries(queryClient, queryKeys.groupInfo(roomId)) : [];

  queryClient.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) =>
    applyOptimisticRoomStatusToState(prev, { roomId, projectId, status, pausedUntil }),
  );
  if (roomId !== undefined) {
    queryClient.setQueryData<GroupInfoResponse>(queryKeys.groupInfo(roomId), (prev) =>
      prev ? { ...prev, archived: status === "archived" } : prev,
    );
  }

  try {
    if (threadArchive && roomId !== undefined) {
      await api.threads.update(roomId, { status });
      inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allThreads }), "optimisticRoomStatus: threads");
    } else if (projectId !== undefined) {
      await api.settings.apply({ projectSet: { id: projectId, status, ...(pausedUntil ? { pausedUntil } : {}) } });
    } else {
      throw new Error("Missing room or project target.");
    }
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "optimisticRoomStatus: states");
    if (roomId !== undefined) {
      inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.groupInfo(roomId) }), "optimisticRoomStatus: groupInfo");
    }
    return true;
  } catch (error) {
    restoreQueries(queryClient, stateSnap);
    restoreQueries(queryClient, groupSnap);
    onError?.(errorMessage(error, "Couldn't update channel."), error);
    return false;
  }
}

function mergeNotificationPatch(base: NormalizedRoomNotificationPrefs, patch: RoomNotificationPatch): NormalizedRoomNotificationPrefs {
  return normalizeRoomNotificationPrefs({
    mode: patch.mode !== undefined && patch.mode !== null ? patch.mode : base.mode,
    mutedUntil: patch.mutedUntil !== undefined ? patch.mutedUntil : patch.mode && patch.mode !== "muted" ? null : base.mutedUntil,
    priority: patch.priority !== undefined && patch.priority !== null ? patch.priority : base.priority,
    sound: patch.sound !== undefined && patch.sound !== null ? patch.sound : base.sound,
    preview: patch.preview !== undefined && patch.preview !== null ? patch.preview : base.preview,
    customTitle: patch.customTitle !== undefined ? patch.customTitle : base.customTitle,
    icon: patch.icon !== undefined ? patch.icon : base.icon,
  });
}

/** Applies optimistic room notification/mute prefs across store, roomNotifications, groupInfo, and state caches. */
export function applyOptimisticRoomMuteToCaches(params: {
  queryClient: QueryClient;
  roomNotifications?: OptimisticRoomNotificationsStore;
  room: number;
  nextPrefs: NormalizedRoomNotificationPrefs;
}): void {
  const { queryClient, roomNotifications, room, nextPrefs } = params;
  const pageUpdate: RoomNotificationPage = {
    room,
    notifications: nextPrefs,
    effectiveMode: isRoomMuted(nextPrefs) ? "muted" : nextPrefs.mode,
    updatedAt: null,
  };
  roomNotifications?.getState().applyUpdate(pageUpdate);
  queryClient.setQueryData<RoomNotificationPage>(queryKeys.roomNotifications(room), (prev) =>
    prev ? { ...prev, notifications: nextPrefs, effectiveMode: pageUpdate.effectiveMode } : prev,
  );
  queryClient.setQueryData<GroupInfoResponse>(queryKeys.groupInfo(room), (prev) =>
    prev ? { ...prev, muted: isRoomMuted(nextPrefs) } : prev,
  );
  queryClient.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => applyRoomNotificationsToState(prev, pageUpdate));
}

export interface RunOptimisticRoomMuteParams {
  api: Pick<OpenSecondApi, "roomNotifications">;
  queryClient: QueryClient;
  roomNotifications?: OptimisticRoomNotificationsStore;
  room: number;
  patch: RoomNotificationPatch;
  currentPrefs?: NormalizedRoomNotificationPrefs;
  onError?: (message: string, error: unknown) => void;
}

/** Optimistically updates room mute/notification settings with full store and query-cache rollback on failure. */
export async function runOptimisticRoomMute(params: RunOptimisticRoomMuteParams): Promise<boolean> {
  const { api, queryClient, roomNotifications, room, patch, currentPrefs, onError } = params;
  const storeState = roomNotifications?.getState();
  const hadByRoom = storeState ? room in storeState.byRoom : false;
  const prevByRoomEntry = storeState?.byRoom[room];
  const hadUpdatedAt = storeState ? room in storeState.updatedAtByRoom : false;
  const prevUpdatedAt = storeState?.updatedAtByRoom[room];

  const notifSnap = snapshotQueries(queryClient, queryKeys.roomNotifications(room));
  const groupSnap = snapshotQueries(queryClient, queryKeys.groupInfo(room));
  const stateSnap = snapshotQueries(queryClient, queryKeys.allStates);

  const base = currentPrefs ?? prevByRoomEntry ?? DEFAULT_ROOM_NOTIFICATION_PREFS;
  const nextPrefs = mergeNotificationPatch(base, patch);
  applyOptimisticRoomMuteToCaches({ queryClient, roomNotifications, room, nextPrefs });

  try {
    const page = await api.roomNotifications.patchRoomNotifications(room, patch);
    roomNotifications?.getState().applyUpdate(page);
    queryClient.setQueryData(queryKeys.roomNotifications(room), page);
    queryClient.setQueryData<GroupInfoResponse>(queryKeys.groupInfo(room), (prev) =>
      prev ? { ...prev, muted: isRoomMuted(page.notifications) } : prev,
    );
    queryClient.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => applyRoomNotificationsToState(prev, page));
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.roomNotifications(room) }), "optimisticMute: roomNotifications");
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.groupInfo(room) }), "optimisticMute: groupInfo");
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "optimisticMute: states");
    return true;
  } catch (error) {
    if (roomNotifications) {
      roomNotifications.setState((current) => {
        const byRoom = { ...current.byRoom };
        if (hadByRoom && prevByRoomEntry !== undefined) byRoom[room] = prevByRoomEntry;
        else delete byRoom[room];
        const updatedAtByRoom = { ...current.updatedAtByRoom };
        if (hadUpdatedAt) updatedAtByRoom[room] = prevUpdatedAt ?? null;
        else delete updatedAtByRoom[room];
        return { byRoom, updatedAtByRoom };
      });
    }
    restoreQueries(queryClient, notifSnap);
    restoreQueries(queryClient, groupSnap);
    restoreQueries(queryClient, stateSnap);
    onError?.(errorMessage(error, "Couldn't update notifications."), error);
    return false;
  }
}

/** Clears unread flags and counts for `room` in place, returning the exact `prev` reference when already seen. */
export function applyOptimisticMarkReadToState(prev: OpenSecondState | undefined, room: number): OpenSecondState | undefined {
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

export interface RunOptimisticMarkRoomReadParams {
  api: Pick<OpenSecondApi, "chat">;
  queryClient: QueryClient;
  room: number;
  send?: () => Promise<unknown>;
  onError?: (message: string, error: unknown) => void;
}

/** Marks a room read immediately across cached states and rolls back if the request fails. */
export async function runOptimisticMarkRoomRead(params: RunOptimisticMarkRoomReadParams): Promise<boolean> {
  const { api, queryClient, room, send, onError } = params;
  const stateSnap = snapshotQueries(queryClient, queryKeys.allStates);
  queryClient.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => applyOptimisticMarkReadToState(prev, room));
  try {
    await (send ? send() : api.chat.seen(room));
    return true;
  } catch (error) {
    restoreQueries(queryClient, stateSnap);
    onError?.(errorMessage(error, "Couldn't mark channel read."), error);
    return false;
  }
}

/** Optimistically applies an approval state transition across detail, list, and state caches. */
export function applyOptimisticApprovalToCaches(queryClient: QueryClient, params: { id: number; nextState: ApprovalState }): void {
  const { id, nextState } = params;
  queryClient.setQueryData<Approval>(queryKeys.approval(id), (prev) => (prev ? { ...prev, state: nextState } : prev));
  queryClient.setQueriesData<ApprovalsPage>({ queryKey: queryKeys.allApprovals }, (prev) => {
    if (!prev?.approvals) return prev;
    let changed = false;
    const approvals = prev.approvals.map((entry) => {
      if (entry.id !== id || entry.state === nextState) return entry;
      changed = true;
      return { ...entry, state: nextState };
    });
    return changed ? { ...prev, approvals } : prev;
  });
  queryClient.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) => {
    if (!prev?.approvals) return prev;
    let wasPending = false;
    let changed = false;
    const approvals = prev.approvals.map((entry) => {
      if (entry.id !== id || entry.state === nextState) return entry;
      if (entry.state === "pending" && nextState !== "pending") wasPending = true;
      changed = true;
      return { ...entry, state: nextState };
    });
    if (!changed) return prev;
    const needs =
      wasPending && prev.needs
        ? {
            ...prev.needs,
            approvals: Math.max(0, prev.needs.approvals - 1),
            total: Math.max(0, prev.needs.total - 1),
          }
        : prev.needs;
    return { ...prev, approvals, needs };
  });
}

export interface RunOptimisticApprovalDecisionParams {
  api: Pick<OpenSecondApi, "approvals">;
  queryClient: QueryClient;
  id: number;
  action: ApprovalAction;
  onError?: (message: string, error: unknown) => void;
  enqueueOfflineRetry?: (payload: DecideApprovalMutationPayload, error: unknown) => void;
}

/** Sends an approval decision/withdrawal with immediate local updates and rollback + 404/409 refresh on error. */
export async function runOptimisticApprovalDecision(params: RunOptimisticApprovalDecisionParams): Promise<Approval | null> {
  const { api, queryClient, id, action, onError, enqueueOfflineRetry } = params;
  const detailSnap = snapshotQueries(queryClient, queryKeys.approval(id));
  const listSnap = snapshotQueries(queryClient, queryKeys.allApprovals);
  const stateSnap = snapshotQueries(queryClient, queryKeys.allStates);

  const nextState: ApprovalState = action.kind === "withdraw" ? "withdrawn" : action.decision === "approve" ? "approved" : "rejected";
  applyOptimisticApprovalToCaches(queryClient, { id, nextState });

  try {
    const updated =
      action.kind === "decide" ? await api.approvals.decide(id, action.decision, action.payloadHash) : await api.approvals.withdraw(id);
    const after = afterAnswer(id, { ok: updated });
    if (after.set) queryClient.setQueryData(queryKeys.approval(id), after.set);
    for (const queryKey of after.invalidate) {
      inBackground(queryClient.invalidateQueries({ queryKey }), "optimisticApproval: invalidate");
    }
    return updated;
  } catch (error) {
    if (enqueueOfflineRetry && isRetryableOfflineError(error)) {
      try {
        enqueueOfflineRetry(
          {
            approvalId: id,
            decision: action.kind === "withdraw" ? "withdraw" : action.decision,
          },
          error,
        );
        return null;
      } catch {
        // Fall through to standard rollback if durable queueing fails.
      }
    }
    restoreQueries(queryClient, detailSnap);
    restoreQueries(queryClient, listSnap);
    restoreQueries(queryClient, stateSnap);
    const after = afterAnswer(id, { error });
    if (after.remove) queryClient.removeQueries({ queryKey: queryKeys.approval(id), exact: true });
    for (const queryKey of after.invalidate) {
      inBackground(queryClient.invalidateQueries({ queryKey }), "optimisticApproval: invalidateAfterError");
    }
    onError?.(decisionFailure(error).message, error);
    return null;
  }
}

/** Clears waiting flags and counts for an answered decision card task or thread in cached state. */
export function applyOptimisticDecisionToState(
  prev: OpenSecondState | undefined,
  target: { taskId?: number | null; threadRoom?: number | null },
): OpenSecondState | undefined {
  if (!prev) return prev;
  let cleared = false;
  let issuesChanged = false;
  const issues = prev.issues?.map((issue) => {
    const matchTask = target.taskId != null && issue.id === target.taskId;
    const matchThread = target.threadRoom != null && issue.threadRoom === target.threadRoom;
    if ((matchTask || matchThread) && issue.status === "waiting") {
      issuesChanged = true;
      cleared = true;
      return { ...issue, status: "todo" };
    }
    return issue;
  });

  let workingChanged = false;
  const working = prev.working?.filter((row) => {
    const matchTask = target.taskId != null && row.task === target.taskId && row.state === "waiting";
    if (matchTask) {
      workingChanged = true;
      cleared = true;
      return false;
    }
    return true;
  });

  if (!issuesChanged && !workingChanged) return prev;
  const needs =
    cleared && prev.needs
      ? {
          ...prev.needs,
          tasks: Math.max(0, prev.needs.tasks - 1),
          total: Math.max(0, prev.needs.total - 1),
        }
      : prev.needs;
  return {
    ...prev,
    ...(issuesChanged && issues !== undefined ? { issues } : {}),
    ...(workingChanged && working !== undefined ? { working } : {}),
    needs,
  };
}

export interface OptimisticDecisionCardInput {
  roomId: number;
  threadRoom?: number | null;
  taskId?: number | null;
  messageId?: number;
  choice: string;
}

export interface RunOptimisticDecisionResponseParams extends OptimisticDecisionCardInput {
  api: Pick<OpenSecondApi, "threads" | "settings">;
  queryClient: QueryClient;
  chat?: OptimisticChatStore;
  onError?: (message: string, error: unknown) => void;
}

/** Answers a decision card optimistically across chat messages, state caches, and thread queries. */
export async function runOptimisticDecisionResponse(params: RunOptimisticDecisionResponseParams): Promise<boolean> {
  const { api, queryClient, chat, roomId, threadRoom = null, taskId = null, messageId, choice, onError } = params;
  const stateSnap = snapshotQueries(queryClient, queryKeys.allStates);
  const roomThreadSnap = snapshotQueries(queryClient, queryKeys.thread(roomId));
  const targetThreadSnap = threadRoom != null && threadRoom !== roomId ? snapshotQueries(queryClient, queryKeys.thread(threadRoom)) : [];
  const taskSnap = taskId != null ? snapshotQueries(queryClient, queryKeys.task(taskId)) : [];
  const chatSnap = chat?.getState().patchDecisionBlock(roomId, { messageId, taskId, threadId: threadRoom }, choice) ?? null;

  queryClient.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, (prev) =>
    applyOptimisticDecisionToState(prev, { taskId, threadRoom }),
  );

  try {
    try {
      if (threadRoom != null) {
        await api.threads.updateWork(threadRoom, { decideChoice: choice });
      } else if (taskId != null) {
        await api.settings.apply({ taskDecide: taskId, choice });
      } else {
        throw new Error("Missing decision target.");
      }
    } catch (err) {
      if (threadRoom != null && taskId != null && isUnsupportedThreadRoute(err)) {
        await api.settings.apply({ taskDecide: taskId, choice });
      } else {
        throw err;
      }
    }
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.thread(roomId) }), "optimisticDecision: roomThread");
    if (threadRoom != null && threadRoom !== roomId) {
      inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.thread(threadRoom) }), "optimisticDecision: targetThread");
    }
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allThreads }), "optimisticDecision: threads");
    inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "optimisticDecision: states");
    if (taskId != null) {
      inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.task(taskId) }), "optimisticDecision: task");
    }
    return true;
  } catch (error) {
    if (chatSnap !== null) {
      chat?.getState().restoreRoomMessages(roomId, chatSnap);
    }
    restoreQueries(queryClient, stateSnap);
    restoreQueries(queryClient, roomThreadSnap);
    restoreQueries(queryClient, targetThreadSnap);
    restoreQueries(queryClient, taskSnap);
    onError?.(errorMessage(error, "Could not record your answer."), error);
    return false;
  }
}
