import type {
  AddGroupMembersRequest,
  Agent,
  AgentInfoResponse,
  AgentInfoUpdateRequest,
  AgentRow,
  ChatFile,
  ChatMsg,
  ChatPage,
  ChatQuote,
  CreateOpsReportRequest,
  CreateOpsReportResponse,
  GroupInfoResponse,
  GroupMemberMutationResponse,
  OpenSecondState,
  QuoteInput,
  Reply,
  RoomNotificationPage,
  RoomNotificationPatch,
  RoomRow,
  RoomStreamEvent,
  RoomUpdateRequest,
  SendThreadMessageReply,
  SendThreadMessageRequest,
  SettingsChange,
  SpaceView,
  SpacesPage,
  TalkRequest,
  TalkResult,
  ThreadDetail,
  ThreadSummary,
  UpdateGroupMemberRequest,
} from "@opensecond/api-types";
import {
  ApiError,
  MAX_REPLY_QUOTES,
  REPLY_QUOTE_MAX,
  setLiveFocus,
  type LiveFocusHttp,
  type ZstdDecompressor,
} from "@opensecond/client-api";
import { followHomeLive, type HomeLiveEvent, type HomeLiveHttp } from "@opensecond/client-live/homeLive";
import { createStore } from "zustand/vanilla";
import {
  planStage2RoomBatches,
  STAGE1_MESSAGES_PER_ROOM,
  STAGE1_ROOMS_LIMIT,
  STAGE2_BATCH_SIZE,
  STAGE2_MAX_ROOMS_CELLULAR,
  STAGE2_MAX_ROOMS_FAST,
  STAGE2_MAX_ROOMS_SLOW,
  STAGE2_MESSAGES_PER_ROOM,
} from "./bootstrap";
import { createIdlePrefetcher, type PrefetchImageLoader } from "./idlePrefetch";
import {
  ENTITY_KINDS,
  projectAgentInfo,
  projectGroupInfo,
  projectOpenSecondState,
  roomPatchToRow,
  scopeAgentToGroupMember,
  toAgentRow,
  type MirrorAgentRecord,
  type MirrorChatMsg,
  type MirrorOutboxRecord,
  type MirrorRoomMemberRecord,
  type MirrorRoomRecord,
  type MirrorSpaceRecord,
  type MirrorThreadRecord,
  type RoomPatchResponse,
} from "./mappers";
import type { MirrorDb, MirrorMessageSearchHit } from "./mirrorDb";
import {
  createOutboxProcessor,
  type LocalOpsReportEntry,
  type OpsReportOutboxPayload,
  type OutboxExecutionResult,
  type OutboxKind,
  type PatchRoomOutboxPayload,
  type SeenOutboxPayload,
  type SendMessageOutboxPayload,
} from "./outbox";
import { isRoomChatStale, resolveNetworkPrefetchBudget } from "./prefetchPolicy";
import { createSseGapTracker, DEFAULT_GAP_GRACE_MS } from "./sseGapTracker";
import { createSyncClient, type SyncFetchOptions, type SyncHttp } from "./syncEndpoint";
import type { GroupBriefConflict, SyncSseEvent } from "./syncTypes";

const MAX_DELTA_PAGES = 50;
const TOP_ROOMS_HYDRATED = 16;
const ACTIVE_ROOM_MESSAGE_LIMIT = 60;

/** Optimistic send row projected from SQLite outbox + temp `id < 0` messages. */
export interface SyncPendingMessage {
  text: string;
  files: ChatFile[];
  reply: ChatQuote | null;
  quotes: ChatQuote[];
  /** The newest message held when sent: only a newer one of ours can be its copy. */
  after: number;
  /** Under the bubble: null while in flight, else what happened. */
  note: string | null;
  /** Not sent: a tap sends it again. */
  failed: boolean;
  /** Sent from a Task's or Thread's Scope (kept with a retry). */
  isThread?: boolean;
}

export interface CachedRoomChat {
  messages: ChatMsg[];
  hasEarlier: boolean;
}

export interface MirrorStoreState {
  serverId: string | null;
  hydrated: boolean;
  lastSeq: number;
  syncing: boolean;
  syncSupported: boolean;
  homeFollowing: boolean;
  homeSseSupported: boolean;
  /** `null` while unprobed, `true` after `PUT /api/live/focus` confirms `fullEphemeral: true`, `false` on older servers without full ephemeral forwarding (or 404/405). */
  homeFocusSupported: boolean | null;
  spaces: MirrorSpaceRecord[];
  rooms: MirrorRoomRecord[];
  agents: MirrorAgentRecord[];
  roomMembersByRoom: Record<number, MirrorRoomMemberRecord[]>;
  threads: MirrorThreadRecord[];
  pendingByRoom: Record<number, SyncPendingMessage | undefined>;
  pendingClientIdByRoom: Record<number, string | undefined>;
  opsReportsByMessage: Record<number, LocalOpsReportEntry | undefined>;
  groupBriefConflict: GroupBriefConflict | null;
  revision: number;
}

export interface LegacySnapshotAdapter {
  read: () => Promise<string | null>;
  remove: () => Promise<void>;
}

export interface SyncEngineDraftTarget {
  hydrateServer: (serverId: string) => void;
  clearDraft?: (serverId: string | null, roomId: number) => void;
  clearServerDrafts: (serverId: string | null) => void;
}

export interface SyncEngineChatStoreState {
  chats: Record<number, ChatMsg[]>;
  hold: (room: number, page: readonly ChatMsg[]) => void;
  forgetRoom: (room: number) => void;
  syncPinned?: (room: number, pinnedIds: ReadonlySet<number>) => void;
}

export interface SyncEngineChatStore {
  getState(): SyncEngineChatStoreState;
}

export interface SyncQueryBridge {
  getRoomState(roomId: number): OpenSecondState | undefined;
  setRoomState(roomId: number, updater: OpenSecondState | ((prev: OpenSecondState | undefined) => OpenSecondState | undefined)): void;
  updateAllRoomStates?(updater: (prev: OpenSecondState | undefined) => OpenSecondState | undefined): void;
  removeRoomState?(roomId: number): void;
  invalidateRoomState?(roomId: number): void;
  setSpaces?(page: SpacesPage): void;
  setAgents?(agents: AgentRow[]): void;
  setAgentInfo?(agentId: string, info: AgentInfoResponse): void;
  setGroupInfo?(roomId: number, info: GroupInfoResponse): void;
  invalidateWorkItem?(threadId: number): void;
}

export interface SyncPushPreHydrationResult {
  ingestedCount: number;
  updatedRoomIds: number[];
}

export interface SyncEngineApi {
  http: SyncHttp & HomeLiveHttp & LiveFocusHttp;
  state: {
    get(request: { room: number; looking: boolean; signal?: AbortSignal }): Promise<OpenSecondState>;
    tagOf(room: number): string | null;
  };
  spaces: {
    list(signal?: AbortSignal): Promise<SpacesPage | null>;
  };
  agents: {
    list(signal?: AbortSignal): Promise<Agent[]>;
    info(id: string, signal?: AbortSignal): Promise<AgentInfoResponse>;
    updateInfo(id: string, request: AgentInfoUpdateRequest): Promise<AgentInfoResponse>;
  };
  scopes: {
    groupInfo(room: number, signal?: AbortSignal): Promise<GroupInfoResponse>;
    patchRoom(room: number, patch: RoomUpdateRequest): Promise<RoomPatchResponse>;
    addMembers(room: number, request: AddGroupMembersRequest): Promise<GroupMemberMutationResponse>;
    updateMember(room: number, agentId: string, request: UpdateGroupMemberRequest): Promise<GroupMemberMutationResponse>;
    removeMember(room: number, agentId: string): Promise<GroupMemberMutationResponse>;
  };
  chat: {
    history(room: number, page: { before: number } | { after: number }, signal?: AbortSignal): Promise<ChatPage>;
    talk(request: TalkRequest): Promise<TalkResult>;
    seen(room: number): Promise<Reply>;
  };
  threads?: {
    sendMessage?(id: string | number, request: SendThreadMessageRequest): Promise<SendThreadMessageReply>;
  };
  roomNotifications?: {
    patchRoomNotifications(room: number, patch: RoomNotificationPatch): Promise<RoomNotificationPage>;
  };
  settings?: {
    apply(change: SettingsChange): Promise<Reply & OpenSecondState>;
  };
  /** @deprecated Legacy fallback; prefer injecting `outboxHandlers["report_ops"]` or calling `registerOutboxHandler`. */
  ops?: {
    createReport(body: CreateOpsReportRequest): Promise<CreateOpsReportResponse>;
  };
}

/** Pluggable handler invoked by the sync engine to execute an extension-owned or overridden outbox mutation kind. */
export type OutboxHandler = (serverId: string, item: MirrorOutboxRecord) => Promise<OutboxExecutionResult | void>;

export interface SyncEngineDeps<TPushResult extends SyncPushPreHydrationResult = SyncPushPreHydrationResult> {
  mirror: MirrorDb;
  api: SyncEngineApi;
  queryBridge?: SyncQueryBridge;
  chatStore?: SyncEngineChatStore;
  draftStore?: SyncEngineDraftTarget;
  imageLoader?: PrefetchImageLoader;
  legacySnapshot?: LegacySnapshotAdapter;
  drainPushPreHydration?: (serverId: string) => Promise<TPushResult | null>;
  /** Optional map of extension-registered outbox mutation handlers keyed by outbox kind. Overrides built-in dispatch when present. */
  outboxHandlers?: Readonly<Record<string, OutboxHandler>>;
  decompressZstd?: ZstdDecompressor;
  supportsZstdDictV1?: () => boolean;
  canNetwork?: () => boolean;
  isDeviceOffline?: () => boolean;
  isCellular?: () => boolean;
  isSlowConnection?: () => boolean;
  hasActiveTurn?: () => boolean;
  hasPendingSend?: () => boolean;
  onNetworkFailure?: (error: unknown) => void;
  isForeground?: () => boolean;
  isRoomLiveFollowing?: (roomId: number) => boolean;
  gapGraceMs?: number;
  idleDelayMs?: number;
  outboxBaseBackoffMs?: number;
  outboxMaxBackoffMs?: number;
  now?: () => number;
  randomBytes?: (size: number) => Uint8Array;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
  onLegacyStateMigrated?: (serverId: string, activeRoomId: number) => void;
}

function defaultRandomBytes(size: number): Uint8Array {
  if (typeof globalThis.crypto?.getRandomValues === "function") {
    return globalThis.crypto.getRandomValues(new Uint8Array(size));
  }
  return Uint8Array.from({ length: size }, () => Math.floor(Math.random() * 256));
}

function isUnsupportedThreadRoute(error: unknown): boolean {
  return error instanceof ApiError && (error.status === 404 || error.status === 405 || error.status === 501);
}

function normalizeQuoteExcerpt(text: string): string | null {
  const trimmed = text.trim();
  if (trimmed.length === 0) return null;
  const chars = [...trimmed];
  return chars.length <= REPLY_QUOTE_MAX ? trimmed : chars.slice(0, REPLY_QUOTE_MAX).join("");
}

/** Serializes attached quotes into `quotes` + legacy `replyTo`/`replyQuote` wire fields (capped at `MAX_REPLY_QUOTES`). */
export function quotesToWire(quotes: readonly ChatQuote[]): {
  replyTo?: number;
  replyQuote?: string;
  quotes?: QuoteInput[];
} {
  const bounded = quotes.slice(0, MAX_REPLY_QUOTES);
  if (bounded.length === 0) {
    return {};
  }
  const wireQuotes: QuoteInput[] = bounded.map((q) => {
    const excerpt = q.quoted ? normalizeQuoteExcerpt(q.text) : null;
    const comment = q.comment?.trim();
    return {
      messageId: q.id,
      ...(excerpt ? { excerpt } : {}),
      ...(comment ? { comment } : {}),
    };
  });
  const first = wireQuotes[0]!;
  return {
    replyTo: first.messageId,
    ...(first.excerpt ? { replyQuote: first.excerpt } : {}),
    quotes: wireQuotes,
  };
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

function toSyncSseEvent(event: HomeLiveEvent): SyncSseEvent {
  return event;
}

function stripTransientState(state: OpenSecondState): Partial<OpenSecondState> {
  const rest: Partial<OpenSecondState> = { ...state };
  delete rest.chat;
  delete rest.live;
  delete rest.queued;
  return {
    ...rest,
    busy: false,
    agentsNow: [],
    executions: [],
  };
}

function mergeMirrorStateWithLive(prev: OpenSecondState | undefined, projected: OpenSecondState): OpenSecondState {
  if (!prev) return projected;
  const sameRoom = prev.room === projected.room;
  const prevRoomsById = new Map((prev.rooms ?? []).map((r) => [r.id, r]));
  const mergedRooms = (projected.rooms ?? []).map((row) => {
    const prevRow = prevRoomsById.get(row.id);
    if (!prevRow) return row;
    return {
      ...prevRow,
      ...row,
      busy: prevRow.busy,
      ...(prevRow.doing !== undefined ? { doing: prevRow.doing } : {}),
      ...(prevRow.working !== undefined ? { working: prevRow.working } : {}),
    };
  });
  const mergedThread =
    sameRoom && prev.thread && projected.thread && prev.thread.room === projected.thread.room
      ? { ...projected.thread, running: prev.thread.running }
      : projected.thread;
  return {
    ...prev,
    ...projected,
    rooms: mergedRooms,
    busy: sameRoom ? prev.busy : projected.busy,
    live: sameRoom ? prev.live : projected.live,
    queued: sameRoom ? (prev.queued ?? projected.queued) : projected.queued,
    agentsNow: prev.agentsNow ?? projected.agentsNow,
    executions: prev.executions ?? projected.executions,
    thread: mergedThread,
  };
}

function parseActivityMs(iso: string | null | undefined): number {
  if (!iso) return 0;
  const parsed = Date.parse(iso);
  return Number.isFinite(parsed) ? parsed : 0;
}

function pickTopRoomIds(mirror: MirrorDb, serverId: string, activeRoomId?: number): number[] {
  const rooms = mirror.listRooms(serverId);
  const threads = mirror.listThreads(serverId);
  const archivedRoomIds = new Set(rooms.filter((r) => r.archived).map((r) => r.id));
  const candidates = new Map<number, { roomId: number; activityMs: number; needsYou: number }>();

  for (const room of rooms) {
    if (room.archived) continue;
    candidates.set(room.id, {
      roomId: room.id,
      activityMs: Math.max(parseActivityMs(room.lastMessageAt), parseActivityMs(room.updatedAt)),
      needsYou: room.needsCount > 0 ? 1 : 0,
    });
  }
  for (const thread of threads) {
    const rid = thread.roomId ?? thread.id;
    if (rid <= 0 || archivedRoomIds.has(rid) || thread.status === "archived") continue;
    const threadMs = Math.max(parseActivityMs(thread.summary.lastAt), parseActivityMs(thread.updatedAt));
    const existing = candidates.get(rid);
    if (existing) {
      existing.activityMs = Math.max(existing.activityMs, threadMs);
      existing.needsYou = Math.max(existing.needsYou, thread.needsYou ? 1 : 0);
    } else {
      candidates.set(rid, {
        roomId: rid,
        activityMs: threadMs,
        needsYou: thread.needsYou ? 1 : 0,
      });
    }
  }

  const ids: number[] = [];
  if (activeRoomId !== undefined && activeRoomId > 0 && !archivedRoomIds.has(activeRoomId)) {
    ids.push(activeRoomId);
  }
  const sorted = [...candidates.values()].sort((a, b) => b.activityMs - a.activityMs || b.needsYou - a.needsYou || b.roomId - a.roomId);
  for (const item of sorted) {
    if (ids.length >= TOP_ROOMS_HYDRATED) break;
    if (!ids.includes(item.roomId)) ids.push(item.roomId);
  }
  return ids;
}

function sameMessageAtRest(msgs: readonly MirrorChatMsg[]): ChatMsg[] {
  return msgs.filter((m) => m.id > 0);
}

function samePending(a: SyncPendingMessage | undefined, b: SyncPendingMessage): boolean {
  if (!a) return false;
  if (
    a.text !== b.text ||
    a.after !== b.after ||
    a.note !== b.note ||
    a.failed !== b.failed ||
    Boolean(a.isThread) !== Boolean(b.isThread)
  ) {
    return false;
  }
  if ((a.reply?.id ?? null) !== (b.reply?.id ?? null) || (a.reply?.text ?? null) !== (b.reply?.text ?? null)) {
    return false;
  }
  if (a.files.length !== b.files.length) return false;
  for (let i = 0; i < a.files.length; i += 1) {
    const fa = a.files[i]!;
    const fb = b.files[i]!;
    if (fa.url !== fb.url || fa.name !== fb.name || fa.kind !== fb.kind || (fa.path ?? "") !== (fb.path ?? "")) {
      return false;
    }
  }
  if (a.quotes.length !== b.quotes.length) return false;
  for (let i = 0; i < a.quotes.length; i += 1) {
    const qa = a.quotes[i]!;
    const qb = b.quotes[i]!;
    if (qa.id !== qb.id || qa.text !== qb.text || Boolean(qa.quoted) !== Boolean(qb.quoted) || (qa.comment ?? "") !== (qb.comment ?? "")) {
      return false;
    }
  }
  return true;
}

function sameRecordValues<T>(a: Record<number, T>, b: Record<number, T>): boolean {
  const keysA = Object.keys(a);
  const keysB = Object.keys(b);
  if (keysA.length !== keysB.length) return false;
  for (const key of keysA) {
    const k = Number(key);
    if (a[k] !== b[k]) return false;
  }
  return true;
}

/**
 * Shared platform-neutral client Sync Engine coordinating:
 * - Instant synchronous SQLite cold hydration
 * - 2-phase cursor delta sync (`GET /api/sync`) with graceful pre-Wave-2A fallback (`404`/`405`)
 * - Live SSE `v=5` monotonic `seq` patching with 250 ms gap coalescing + Global Home SSE
 * - Durable FIFO Outbox with `client_id` reconciliation and `group_brief_version` 409 handling
 * - Network-aware background prefetching and `prioritizeRooms` for visible uncached rooms
 */
export function createSyncEngine<TPushResult extends SyncPushPreHydrationResult = SyncPushPreHydrationResult>(
  deps: SyncEngineDeps<TPushResult>,
) {
  const {
    mirror,
    api,
    queryBridge,
    chatStore,
    draftStore,
    imageLoader,
    legacySnapshot,
    canNetwork = () => true,
    isDeviceOffline = () => false,
    isCellular = () => false,
    isSlowConnection = () => false,
    hasActiveTurn = () => false,
    hasPendingSend = () => false,
    onNetworkFailure,
    isForeground = () => true,
    isRoomLiveFollowing = () => false,
    gapGraceMs = DEFAULT_GAP_GRACE_MS,
    idleDelayMs = 400,
    outboxBaseBackoffMs = 1_000,
    outboxMaxBackoffMs = 60_000,
    now = () => Date.now(),
    randomBytes,
    timers = globalThis,
  } = deps;

  const resolvedRandomBytes = randomBytes ?? defaultRandomBytes;
  const syncClient = createSyncClient(api.http, { supportsZstdDictV1: deps.supportsZstdDictV1 });
  const dynamicOutboxHandlers = new Map<string, OutboxHandler>();
  if (deps.outboxHandlers) {
    for (const [kind, handler] of Object.entries(deps.outboxHandlers)) {
      const trimmedKind = kind.trim();
      if (trimmedKind === "" || trimmedKind !== kind) {
        throw new Error(`Invalid outbox handler kind "${kind}": must be non-empty and trimmed.`);
      }
      dynamicOutboxHandlers.set(trimmedKind, handler);
    }
  }

  function registerOutboxHandler(kind: string, handler: OutboxHandler): () => void {
    const trimmedKind = kind.trim();
    if (trimmedKind === "" || trimmedKind !== kind) {
      throw new Error(`Invalid outbox handler kind "${kind}": must be non-empty and trimmed.`);
    }
    dynamicOutboxHandlers.set(trimmedKind, handler);
    let disposed = false;
    return () => {
      if (disposed) return;
      disposed = true;
      if (dynamicOutboxHandlers.get(trimmedKind) === handler) {
        dynamicOutboxHandlers.delete(trimmedKind);
      }
    };
  }

  const mirrorStore = createStore<MirrorStoreState>()(() => ({
    serverId: null,
    hydrated: false,
    lastSeq: 0,
    syncing: false,
    syncSupported: true,
    homeFollowing: false,
    homeSseSupported: true,
    homeFocusSupported: null,
    spaces: [],
    rooms: [],
    agents: [],
    roomMembersByRoom: {},
    threads: [],
    pendingByRoom: {},
    pendingClientIdByRoom: {},
    opsReportsByMessage: {},
    groupBriefConflict: null,
    revision: 0,
  }));

  let activeServerId: string | null = null;
  let activeRoomId = 1;
  let focusedRoomId: number | null = null;
  let activeHomeStreamId: string | null = null;
  let focusSyncSeq = 0;
  let estimatedRttMs: number | null = null;
  let foreground = isForeground();
  let homeController: AbortController | null = null;
  let stage2Timer: ReturnType<typeof setTimeout> | undefined;
  let stage2Controller: AbortController | null = null;
  let stage2InFlight: Promise<void> | null = null;
  let legacyMigrated = false;
  let pushPreHydrationInFlight: Promise<TPushResult | null> | null = null;
  const syncInFlight = new Map<string, Promise<void>>();
  const syncQueued = new Set<string>();
  const pendingAfterByClientId = new Map<string, number>();
  const focusedLiveListeners = new Set<(roomId: number, event: RoomStreamEvent) => void>();
  const focusedMessageListeners = new Set<(event: Extract<SyncSseEvent, { kind: "chat_message" }>) => void>();

  function recordRttSample(ms: number): void {
    if (!Number.isFinite(ms) || ms < 0) return;
    estimatedRttMs = estimatedRttMs === null ? ms : estimatedRttMs * 0.7 + ms * 0.3;
  }

  async function fetchDeltaWithRtt(serverId: string, options: SyncFetchOptions) {
    const startMs = now();
    const result = await syncClient.fetchDelta(serverId, options);
    if (result.kind !== "unsupported") {
      recordRttSample(now() - startMs);
    }
    return result;
  }

  function hasPendingSendMessage(): boolean {
    if (hasPendingSend()) return true;
    if (!activeServerId) return false;
    return mirror.listOutbox(activeServerId, ["pending", "sending"]).some((item) => item.kind === "send_message");
  }

  function cancelStage2Bootstrap(): void {
    if (stage2Timer !== undefined) {
      timers.clearTimeout(stage2Timer);
      stage2Timer = undefined;
    }
    if (stage2Controller) {
      stage2Controller.abort();
      stage2Controller = null;
    }
  }

  async function pushFocusToServer(streamId: string, roomId: number | null): Promise<void> {
    const seq = ++focusSyncSeq;
    try {
      const result = await setLiveFocus(api.http, { streamId, room: roomId });
      if (seq !== focusSyncSeq || activeHomeStreamId !== streamId) return;
      if (result.ok) {
        const supported = result.fullEphemeral === true;
        if (mirrorStore.getState().homeFocusSupported !== supported) {
          mirrorStore.setState({ homeFocusSupported: supported });
        }
      } else if (result.unsupported) {
        if (mirrorStore.getState().homeFocusSupported !== false) {
          mirrorStore.setState({ homeFocusSupported: false });
        }
      }
      // Transient "Active live stream not found." 404 leaves homeFocusSupported intact for the next reconnect.
    } catch {
      // Network blip leaves focus capability unchanged until the next stream ready/focus update.
    }
  }

  function computePendingProjection(
    serverId: string,
    prevPending: Record<number, SyncPendingMessage | undefined>,
    prevClientIds: Record<number, string | undefined>,
  ): {
    pendingByRoom: Record<number, SyncPendingMessage | undefined>;
    pendingClientIdByRoom: Record<number, string | undefined>;
  } {
    const optimistic = mirror.listOptimisticMessages(serverId);
    const liveKeys = new Set<string>();
    const latestByRoom = new Map<number, MirrorChatMsg & { roomId: number }>();
    for (const msg of optimistic) {
      const key = msg.clientId ?? `${msg.roomId}:${msg.id}`;
      liveKeys.add(key);
      latestByRoom.set(msg.roomId, msg);
    }
    for (const key of [...pendingAfterByClientId.keys()]) {
      if (!liveKeys.has(key)) pendingAfterByClientId.delete(key);
    }

    if (latestByRoom.size === 0) {
      return {
        pendingByRoom: Object.keys(prevPending).length === 0 ? prevPending : {},
        pendingClientIdByRoom: Object.keys(prevClientIds).length === 0 ? prevClientIds : {},
      };
    }

    const outboxByClientId = new Map<string, ReturnType<MirrorDb["listOutbox"]>[number]>();
    for (const item of mirror.listOutbox(serverId)) {
      if (item.kind === "send_message") {
        outboxByClientId.set(item.clientId, item);
      }
    }

    const nextPending: Record<number, SyncPendingMessage | undefined> = {};
    const nextClientIds: Record<number, string | undefined> = {};
    for (const [roomId, msg] of latestByRoom.entries()) {
      const clientId = msg.clientId ?? undefined;
      const cacheKey = msg.clientId ?? `${roomId}:${msg.id}`;
      const outboxItem = clientId ? outboxByClientId.get(clientId) : undefined;
      let isThread: boolean | undefined;
      if (outboxItem) {
        try {
          const parsed = JSON.parse(outboxItem.payloadJson) as { isThread?: unknown };
          if (typeof parsed.isThread === "boolean") isThread = parsed.isThread;
        } catch {
          isThread = undefined;
        }
      }

      const deviceOffline = isDeviceOffline();
      const slowConnection = !deviceOffline && isSlowConnection();
      let failed = false;
      let note: string | null = null;
      if (outboxItem?.status === "failed") {
        failed = true;
        note = deviceOffline
          ? "Waiting for internet…"
          : slowConnection
            ? "Slow connection · Retrying…"
            : outboxItem.lastError
              ? `Not sent: ${outboxItem.lastError}`
              : "Not sent · tap to send again";
      } else if (deviceOffline && outboxItem?.status === "pending") {
        failed = false;
        note = "Waiting for internet…";
      } else if (slowConnection && outboxItem?.status === "pending") {
        failed = false;
        note = "Slow connection · Retrying…";
      } else if (outboxItem?.status === "pending" && outboxItem.attempts > 0) {
        failed = false;
        note = outboxItem.lastError ? `Retrying… (${outboxItem.lastError})` : "Retrying…";
      }

      let after = pendingAfterByClientId.get(cacheKey);
      if (after === undefined) {
        after = Math.max(mirror.getRoom(serverId, roomId)?.newestLoadedMsgId ?? 0, chatStore?.getState().chats[roomId]?.at(-1)?.id ?? 0);
        pendingAfterByClientId.set(cacheKey, after);
      }

      const quotes = msg.quotes ? [...msg.quotes] : msg.reply ? [msg.reply] : [];
      const candidate: SyncPendingMessage = {
        text: msg.text,
        files: msg.files ? [...msg.files] : [],
        reply: msg.reply ?? quotes[0] ?? null,
        quotes,
        after,
        note,
        failed,
        ...(isThread !== undefined ? { isThread } : {}),
      };
      nextPending[roomId] =
        prevClientIds[roomId] === clientId && samePending(prevPending[roomId], candidate) ? prevPending[roomId] : candidate;
      nextClientIds[roomId] = clientId;
    }

    return {
      pendingByRoom: sameRecordValues(prevPending, nextPending) ? prevPending : nextPending,
      pendingClientIdByRoom: sameRecordValues(prevClientIds, nextClientIds) ? prevClientIds : nextClientIds,
    };
  }

  function computeOpsReportsProjection(serverId: string): Record<number, LocalOpsReportEntry | undefined> {
    const out: Record<number, LocalOpsReportEntry | undefined> = {};
    for (const item of mirror.listOutbox(serverId)) {
      if (item.kind !== "report_ops") continue;
      try {
        const payload = JSON.parse(item.payloadJson) as OpsReportOutboxPayload;
        if (typeof payload.messageId === "number" && payload.messageId > 0) {
          out[payload.messageId] = {
            clientId: item.clientId,
            status: item.status,
            lastError: item.lastError,
            payload,
          };
        }
      } catch {
        // Ignore malformed outbox entry.
      }
    }
    return out;
  }

  function refreshPendingFromMirror(serverId: string, opts?: { bumpRevision?: boolean }): void {
    if (serverId !== activeServerId) return;
    mirrorStore.setState((prev) => {
      const projected = computePendingProjection(serverId, prev.pendingByRoom, prev.pendingClientIdByRoom);
      const opsReportsByMessage = computeOpsReportsProjection(serverId);
      const opsChanged = !sameRecordValues(prev.opsReportsByMessage, opsReportsByMessage);
      if (!opsChanged && projected.pendingByRoom === prev.pendingByRoom && projected.pendingClientIdByRoom === prev.pendingClientIdByRoom) {
        return opts?.bumpRevision ? { revision: prev.revision + 1 } : prev;
      }
      return {
        pendingByRoom: projected.pendingByRoom,
        pendingClientIdByRoom: projected.pendingClientIdByRoom,
        ...(opsChanged ? { opsReportsByMessage } : {}),
        revision: prev.revision + 1,
      };
    });
  }

  function readCachedRoomChat(roomId: number, serverId: string | null = activeServerId): CachedRoomChat | undefined {
    if (!serverId || roomId <= 0) return undefined;
    const committed = sameMessageAtRest(mirror.listMessages(serverId, roomId, ACTIVE_ROOM_MESSAGE_LIMIT));
    const room = mirror.getRoom(serverId, roomId);
    if (committed.length > 0) {
      return { messages: committed, hasEarlier: room ? room.hasEarlier : false };
    }
    if (!room) return undefined;
    const roomHasKnownActivity =
      room.lastMessageId !== null || Boolean(room.lastMessageAt) || Boolean(room.lastMessagePreview?.trim()) || room.unreadCount > 0;
    if (roomHasKnownActivity) return undefined;
    const thread = mirror.getThread(serverId, roomId);
    if (
      thread !== null &&
      ((thread.summary.replies ?? 0) > 0 || Boolean(thread.summary.lastMessage?.trim()) || Boolean(thread.summary.lastAt))
    ) {
      return undefined;
    }
    if (room.hasEarlier === false) {
      return { messages: [], hasEarlier: false };
    }
    return undefined;
  }

  function hydrateRoom(roomId: number, serverId: string | null = activeServerId, preloaded?: CachedRoomChat): CachedRoomChat | undefined {
    const cached = preloaded ?? readCachedRoomChat(roomId, serverId);
    if (!cached) return undefined;
    const chat = chatStore?.getState();
    if (chat) {
      const known = chat.chats[roomId];
      if (known === undefined) {
        chat.hold(roomId, cached.messages);
      } else if (cached.messages.length > 0) {
        const knownIds = new Set(known.map((m) => m.id));
        if (cached.messages.some((m) => !knownIds.has(m.id))) {
          chat.hold(roomId, cached.messages);
        }
      }
    }
    return cached;
  }

  function getMirrorRoomRow(roomId: number, serverId: string | null = activeServerId): RoomRow | undefined {
    if (!serverId || roomId <= 0) return undefined;
    return mirror.getRoom(serverId, roomId)?.data;
  }

  function publishFromMirror(
    serverId: string,
    opts?: { refreshQueryCache?: boolean; targetRoomId?: number; updatedMessageRoomIds?: readonly number[]; reset?: boolean },
  ): void {
    const targetRoom = opts?.targetRoomId ?? activeRoomId;
    const hydrated = mirror.hydrateColdState(serverId, targetRoom, ACTIVE_ROOM_MESSAGE_LIMIT);
    mirrorStore.setState((prev) => {
      const projected = computePendingProjection(serverId, prev.pendingByRoom, prev.pendingClientIdByRoom);
      return {
        serverId,
        hydrated: true,
        lastSeq: hydrated.syncMeta?.lastSeq ?? 0,
        syncSupported: syncClient.isSupported(serverId),
        spaces: hydrated.spaces,
        rooms: hydrated.rooms,
        agents: hydrated.agents,
        roomMembersByRoom: hydrated.roomMembersByRoom,
        threads: hydrated.threads,
        pendingByRoom: projected.pendingByRoom,
        pendingClientIdByRoom: projected.pendingClientIdByRoom,
        opsReportsByMessage: computeOpsReportsProjection(serverId),
        revision: prev.revision + 1,
      };
    });

    hydrateRoom(targetRoom, serverId);

    const chat = chatStore?.getState();
    if (opts?.reset === true && chat) {
      const heldIds = Object.keys(chat.chats).map(Number);
      for (const heldId of heldIds) {
        if (!Number.isFinite(heldId) || heldId <= 0) continue;
        if (mirror.getRoom(serverId, heldId) === null && mirror.listMessages(serverId, heldId, 1).length === 0) {
          chat.forgetRoom(heldId);
        } else if (heldId !== targetRoom) {
          const committed = sameMessageAtRest(mirror.listMessages(serverId, heldId, ACTIVE_ROOM_MESSAGE_LIMIT));
          if (committed.length > 0) {
            chat.hold(heldId, committed);
          }
        }
      }
    }

    if (opts?.updatedMessageRoomIds && opts.updatedMessageRoomIds.length > 0) {
      const seenUpdated = new Set<number>();
      for (const updatedRoomId of opts.updatedMessageRoomIds) {
        if (!Number.isFinite(updatedRoomId) || updatedRoomId <= 0 || updatedRoomId === targetRoom || seenUpdated.has(updatedRoomId)) {
          continue;
        }
        seenUpdated.add(updatedRoomId);
        if (chat && chat.chats[updatedRoomId] === undefined) continue;
        if (chat) {
          const committed = sameMessageAtRest(mirror.listMessages(serverId, updatedRoomId, ACTIVE_ROOM_MESSAGE_LIMIT));
          if (committed.length > 0) {
            chat.hold(updatedRoomId, committed);
          }
        }
        if (opts?.refreshQueryCache !== false && queryBridge?.getRoomState(updatedRoomId) !== undefined) {
          const updatedState = projectOpenSecondState(
            mirror.hydrateColdState(serverId, updatedRoomId, ACTIVE_ROOM_MESSAGE_LIMIT),
            updatedRoomId,
          );
          if (updatedState) {
            if (opts?.reset === true) {
              queryBridge.setRoomState(updatedRoomId, updatedState);
            } else {
              queryBridge.setRoomState(updatedRoomId, (prev) => mergeMirrorStateWithLive(prev, updatedState));
            }
          }
        }
      }
    }

    if (opts?.refreshQueryCache !== false && queryBridge) {
      const projectedState = projectOpenSecondState(hydrated, targetRoom);
      if (projectedState) {
        if (opts?.reset === true) {
          queryBridge.setRoomState(targetRoom, projectedState);
        } else {
          queryBridge.setRoomState(targetRoom, (prev) => mergeMirrorStateWithLive(prev, projectedState));
        }
      }
      if (hydrated.spaces.length > 0) {
        queryBridge.setSpaces?.({
          spaces: hydrated.spaces.map((s) => s.data),
        });
      }
      if (hydrated.agents.length > 0) {
        queryBridge.setAgents?.(hydrated.agents.map(toAgentRow));
      }
      for (const agent of hydrated.agents) {
        const info = projectAgentInfo(hydrated, agent.id);
        if (info) {
          queryBridge.setAgentInfo?.(agent.id, info);
        }
      }
      for (const room of hydrated.rooms) {
        if (room.kind === "ongoing") {
          const groupInfo = projectGroupInfo(hydrated, room.id);
          if (groupInfo) {
            queryBridge.setGroupInfo?.(room.id, groupInfo);
          }
        }
      }
    }
  }

  function getPendingSeenWatermarks(serverId: string): Map<number, number | null> {
    const out = new Map<number, number | null>();
    for (const item of mirror.listOutbox(serverId, ["pending", "sending"])) {
      if (item.kind !== "seen") continue;
      try {
        const payload = JSON.parse(item.payloadJson) as Partial<SeenOutboxPayload>;
        const rid = typeof payload.roomId === "number" ? payload.roomId : item.roomId;
        if (rid == null || !Number.isFinite(rid) || rid <= 0) continue;
        const incoming =
          typeof payload.latestMessageId === "number" && Number.isFinite(payload.latestMessageId) && payload.latestMessageId > 0
            ? payload.latestMessageId
            : null;
        if (!out.has(rid)) {
          out.set(rid, incoming);
        } else {
          const prev = out.get(rid) ?? null;
          out.set(rid, prev !== null && incoming !== null ? Math.max(prev, incoming) : (incoming ?? prev));
        }
      } catch {
        // Ignore malformed outbox entry.
      }
    }
    return out;
  }

  function mergeSeenWatermarks(a: Map<number, number | null>, b: Map<number, number | null>): Map<number, number | null> {
    if (a.size === 0) return b;
    if (b.size === 0) return a;
    const merged = new Map(a);
    for (const [rid, val] of b.entries()) {
      if (!merged.has(rid)) {
        merged.set(rid, val);
      } else {
        const prev = merged.get(rid) ?? null;
        merged.set(rid, prev !== null && val !== null ? Math.max(prev, val) : (val ?? prev));
      }
    }
    return merged;
  }

  function hasStrictlyNewerNonUserMessage(
    serverId: string,
    roomId: number,
    seenLatestId: number | null,
    roomRow: RoomRow,
    incomingMessages?: readonly MirrorChatMsg[],
  ): boolean {
    if (incomingMessages?.some((m) => m.id > 0 && !m.mine && !m.event && (seenLatestId === null || m.id > seenLatestId))) {
      return true;
    }
    if (seenLatestId === null) {
      return false;
    }
    if (roomRow.lastId != null && roomRow.lastId > seenLatestId && roomRow.lastMine !== true) {
      return true;
    }
    return mirror.listMessages(serverId, roomId, 20).some((m) => m.id > seenLatestId && !m.mine && !m.event);
  }

  function protectRoomRowAgainstPendingSeen(
    serverId: string,
    row: RoomRow,
    pendingSeen: Map<number, number | null>,
    incomingMessages?: readonly MirrorChatMsg[],
  ): RoomRow {
    if ((row.unread ?? 0) <= 0 || !pendingSeen.has(row.id)) return row;
    const seenLatestId = pendingSeen.get(row.id) ?? null;
    if (hasStrictlyNewerNonUserMessage(serverId, row.id, seenLatestId, row, incomingMessages)) {
      return row;
    }
    return { ...row, unread: 0 };
  }

  function applyEntityEventToMirror(serverId: string, event: SyncSseEvent, appliedSeq: number | null): void {
    const ts = new Date(now()).toISOString();
    switch (event.kind) {
      case "chat_message": {
        const msg = event.message;
        const existingRoom = mirror.getRoom(serverId, event.roomId);
        const alreadyKnown =
          msg.id > 0 &&
          ((existingRoom?.lastMessageId != null && msg.id <= existingRoom.lastMessageId) ||
            mirror.listMessages(serverId, event.roomId, 50).some((m) => m.id === msg.id));
        mirror.upsertMessages(serverId, event.roomId, [msg]);
        if (msg.id > 0) {
          chatStore?.getState().hold(event.roomId, [msg]);
          if (
            !msg.mine &&
            !msg.event &&
            !alreadyKnown &&
            existingRoom !== null &&
            !existingRoom.archived &&
            !(foreground && focusedRoomId === event.roomId)
          ) {
            const pendingSeen = getPendingSeenWatermarks(serverId);
            const hasPending = pendingSeen.has(event.roomId);
            const seenLatestId = pendingSeen.get(event.roomId) ?? null;
            if (!hasPending || (seenLatestId !== null && msg.id > seenLatestId)) {
              mirror.updateRoomUnread(serverId, event.roomId, existingRoom.unreadCount + 1);
            }
          }
        }
        for (const listener of focusedMessageListeners) {
          listener(event);
        }
        break;
      }
      case "agent_updated": {
        if (event.deleted) {
          mirror.deleteAgent(serverId, event.agentId);
        } else if (event.agent) {
          mirror.upsertAgents(serverId, [event.agent]);
          if ("approvalsLimits" in event.agent) {
            mirror.upsertEntity(serverId, {
              kind: ENTITY_KINDS.AGENT_INFO,
              entityKey: event.agent.id,
              roomId: event.agent.dmRoomId ?? null,
              payload: event.agent,
              syncSeq: appliedSeq ?? 0,
            });
          }
        }
        break;
      }
      case "room_updated": {
        if (event.deleted) {
          mirror.deleteRoom(serverId, event.roomId);
          chatStore?.getState().forgetRoom(event.roomId);
          queryBridge?.removeRoomState?.(event.roomId);
        } else if (event.room) {
          const existing = mirror.getRoom(serverId, event.roomId)?.data;
          const row: RoomRow = "busy" in event.room ? event.room : roomPatchToRow(existing, event.room);
          const protectedRow = protectRoomRowAgainstPendingSeen(serverId, row, getPendingSeenWatermarks(serverId));
          mirror.upsertRooms(serverId, [protectedRow]);
        }
        break;
      }
      case "group_info_updated": {
        if (event.groupInfo) {
          const existing = mirror.getRoom(serverId, event.roomId)?.data;
          mirror.upsertRooms(serverId, [
            {
              ...(existing ?? {
                id: event.groupInfo.room,
                name: event.groupInfo.name,
                active: !event.groupInfo.archived,
                busy: false,
                needs: 0,
                project: null,
                unread: 0,
              }),
              id: event.groupInfo.room,
              name: event.groupInfo.name,
              kind: event.groupInfo.kind,
              visibility: event.groupInfo.visibility,
              space: event.groupInfo.spaceId,
              active: !event.groupInfo.archived,
              starred: event.groupInfo.starred,
              groupBrief: event.groupInfo.groupBrief ?? null,
              groupBriefVersion: event.groupInfo.groupBriefVersion ?? 0,
              groupBriefUpdatedBy: event.groupInfo.groupBriefUpdatedBy ?? null,
              leadAgentId: event.groupInfo.leadAgentId ?? null,
            },
          ]);
          mirror.replaceRoomMembers(serverId, event.roomId, event.groupInfo.members);
          mirror.upsertEntity(serverId, {
            kind: ENTITY_KINDS.GROUP_INFO,
            entityKey: String(event.roomId),
            roomId: event.roomId,
            payload: event.groupInfo,
            syncSeq: appliedSeq ?? 0,
          });
        } else if (event.members) {
          mirror.replaceRoomMembers(serverId, event.roomId, event.members);
        } else if (event.member) {
          mirror.upsertRoomMember(serverId, event.roomId, event.member);
        } else if (event.removedAgentId) {
          mirror.deleteRoomMember(serverId, event.roomId, event.removedAgentId);
        }
        break;
      }
      case "thread_updated": {
        if (event.deleted) {
          mirror.deleteThread(serverId, event.threadId);
        } else if (event.thread) {
          if ("title" in event.thread && "channelId" in event.thread) {
            mirror.upsertThreads(serverId, [event.thread]);
          } else {
            mirror.saveThreadDetail(serverId, event.threadId, event.thread, null, ts);
          }
        }
        queryBridge?.invalidateWorkItem?.(event.threadId);
        break;
      }
      case "approval_updated": {
        if (event.deleted) {
          mirror.deleteEntity(serverId, ENTITY_KINDS.APPROVALS, String(event.approvalId));
        } else if (event.approval) {
          mirror.upsertEntity(serverId, {
            kind: ENTITY_KINDS.APPROVALS,
            entityKey: String(event.approval.id),
            roomId: null,
            payload: event.approval,
            syncSeq: appliedSeq ?? 0,
          });
        }
        break;
      }
      case "space_updated": {
        if (event.deleted) {
          mirror.deleteSpace(serverId, event.spaceId);
        } else if (event.space) {
          const existing = mirror.listSpaces(serverId).map((s) => s.data);
          const idx = existing.findIndex((s) => s.id === event.space!.id);
          const next = idx >= 0 ? existing.map((s, i) => (i === idx ? event.space! : s)) : [...existing, event.space];
          mirror.upsertSpaces(serverId, next);
        }
        break;
      }
    }

    if (appliedSeq !== null) {
      const meta = mirror.getSyncMeta(serverId);
      if (!meta || appliedSeq > meta.lastSeq) {
        mirror.upsertSyncMeta(serverId, { lastSeq: appliedSeq, updatedAt: ts });
      }
    }
    publishFromMirror(serverId);
  }

  const gapTracker = createSseGapTracker<SyncSseEvent>({
    gapGraceMs,
    timers,
    onApply: (event, seq) => {
      if (!activeServerId) return;
      applyEntityEventToMirror(activeServerId, event, seq);
    },
    onGapDetected: () => {
      if (!activeServerId) return;
      syncNow(activeServerId, { triggerPrefetch: false }).catch(() => undefined);
    },
  });

  const outbox = createOutboxProcessor({
    mirror,
    canSend: canNetwork,
    isDeviceOffline,
    onNetworkFailure,
    baseBackoffMs: outboxBaseBackoffMs,
    maxBackoffMs: outboxMaxBackoffMs,
    now,
    randomBytes: resolvedRandomBytes,
    timers,
    onConflict: (conflict) => {
      mirrorStore.setState({ groupBriefConflict: conflict });
    },
    onReconciled: (serverId, roomId, _clientId, serverMsg) => {
      if (serverMsg.id > 0) {
        chatStore?.getState().hold(roomId, [serverMsg]);
      }
      publishFromMirror(serverId, { targetRoomId: roomId });
    },
    onSendEnqueued: (serverId, roomId) => {
      idlePrefetch.cancel();
      cancelStage2Bootstrap();
      draftStore?.clearDraft?.(serverId, roomId);
      if (serverId === activeServerId) {
        publishFromMirror(serverId, { targetRoomId: roomId });
        queryBridge?.updateAllRoomStates?.((prev) => applyOptimisticMarkReadToState(prev, roomId));
      }
    },
    onSendSettled: (_serverId, roomId, _clientId, outcome) => {
      if (outcome !== "reconciled" && !isRoomLiveFollowing(roomId)) {
        queryBridge?.invalidateRoomState?.(roomId);
      }
    },
    onChanged: (serverId) => {
      if (serverId === activeServerId) {
        refreshPendingFromMirror(serverId, { bumpRevision: true });
      }
    },
    onOpsReportSent: (serverId, roomId, messageId, response) => {
      patchOpsReportReceipt(serverId, roomId, messageId, response);
    },
    onOpsReportReview: () => {
      // Review announcements are emitted by the active chat UI watching `mirrorStore.opsReportsByMessage`.
    },
    refreshRoomOnConflict: async (serverId, roomId) => {
      const info = await api.scopes.groupInfo(roomId);
      ingestGroupInfo(serverId, info);
      return {
        groupBrief: info.groupBrief ?? null,
        groupBriefVersion: info.groupBriefVersion ?? 0,
        updatedBy: info.groupBriefUpdatedBy ?? null,
      };
    },
    execute: async (serverId, item): Promise<OutboxExecutionResult | void> => {
      const customHandler = dynamicOutboxHandlers.get(item.kind);
      if (customHandler) {
        return customHandler(serverId, item);
      }
      const kind = item.kind as OutboxKind;
      switch (kind) {
        case "send_message": {
          const payload = JSON.parse(item.payloadJson) as SendMessageOutboxPayload & { clientId?: string };
          const quoteWire = quotesToWire(payload.quotes ?? []);
          if (payload.isThread && typeof api.threads?.sendMessage === "function") {
            try {
              const clientId = payload.clientId ?? item.clientId;
              const reply = await api.threads.sendMessage(payload.roomId, {
                text: payload.text,
                files: payload.files,
                ...quoteWire,
                ...(clientId ? { clientId } : {}),
              });
              if (typeof reply.messageId !== "number") {
                if (reply.queued === true || !reply.started) {
                  return { discardOptimistic: true };
                }
                return;
              }
              const ts = new Date(now()).toISOString();
              return {
                serverMessage: {
                  id: reply.messageId,
                  text: payload.text,
                  mine: true,
                  at: ts,
                  time: "now",
                  files: payload.files,
                  quotes: payload.quotes?.length ? payload.quotes : undefined,
                  reply: payload.reply ?? payload.quotes?.[0] ?? null,
                  clientId,
                  ...(reply.queued ? { queued: true } : {}),
                },
              };
            } catch (error) {
              if (!isUnsupportedThreadRoute(error)) throw error;
            }
          }
          const talkRequest = {
            room: payload.roomId,
            text: payload.text,
            files: payload.files,
            ...quoteWire,
            clientId: payload.clientId ?? item.clientId,
          } as TalkRequest;
          const talk = await api.chat.talk(talkRequest);
          if (talk.queued != null || (!talk.started && typeof talk.id !== "number")) {
            return { discardOptimistic: true };
          }
          if (typeof talk.id === "number") {
            const ts = new Date(now()).toISOString();
            return {
              serverMessage: {
                id: talk.id,
                text: payload.text,
                mine: true,
                at: ts,
                time: "now",
                files: payload.files,
                quotes: payload.quotes?.length ? payload.quotes : undefined,
                reply: payload.reply ?? payload.quotes?.[0] ?? null,
                clientId: payload.clientId ?? item.clientId,
              },
            };
          }
          return;
        }
        case "seen": {
          const payload = JSON.parse(item.payloadJson) as SeenOutboxPayload;
          await api.chat.seen(payload.roomId);
          return;
        }
        case "patch_room": {
          const payload = JSON.parse(item.payloadJson) as PatchRoomOutboxPayload;
          const updated = await api.scopes.patchRoom(payload.roomId, payload.patch);
          const existing = mirror.getRoom(serverId, payload.roomId)?.data;
          mirror.upsertRooms(serverId, [roomPatchToRow(existing, updated)]);
          publishFromMirror(serverId, { targetRoomId: payload.roomId });
          return;
        }
        case "update_agent_info": {
          const payload = JSON.parse(item.payloadJson) as { agentId: string; request: AgentInfoUpdateRequest };
          const info = await api.agents.updateInfo(payload.agentId, payload.request);
          ingestAgentInfo(serverId, info);
          return;
        }
        case "update_group_member": {
          const payload = JSON.parse(item.payloadJson) as {
            roomId: number;
            agentId: string;
            request: UpdateGroupMemberRequest;
          };
          const res = await api.scopes.updateMember(payload.roomId, payload.agentId, payload.request);
          ingestGroupInfo(serverId, res.group);
          if (res.events?.length) mirror.upsertMessages(serverId, payload.roomId, res.events);
          return;
        }
        case "add_group_members": {
          const payload = JSON.parse(item.payloadJson) as { roomId: number; request: AddGroupMembersRequest };
          const res = await api.scopes.addMembers(payload.roomId, payload.request);
          ingestGroupInfo(serverId, res.group);
          if (res.events?.length) mirror.upsertMessages(serverId, payload.roomId, res.events);
          return;
        }
        case "remove_group_member": {
          const payload = JSON.parse(item.payloadJson) as { roomId: number; agentId: string };
          const res = await api.scopes.removeMember(payload.roomId, payload.agentId);
          ingestGroupInfo(serverId, res.group);
          if (res.events?.length) mirror.upsertMessages(serverId, payload.roomId, res.events);
          return;
        }
        case "patch_room_notifications": {
          if (!api.roomNotifications) {
            throw new ApiError(501, "Room notifications API is unavailable");
          }
          const payload = JSON.parse(item.payloadJson) as {
            roomId: number;
            patch: RoomNotificationPatch;
          };
          const page = await api.roomNotifications.patchRoomNotifications(payload.roomId, payload.patch);
          mirror.upsertEntity(serverId, {
            kind: ENTITY_KINDS.ROOM_NOTIFICATIONS,
            entityKey: String(payload.roomId),
            roomId: payload.roomId,
            payload: page,
          });
          publishFromMirror(serverId);
          return;
        }
        case "apply_settings": {
          if (!api.settings) {
            throw new ApiError(501, "Settings API is unavailable");
          }
          const payload = JSON.parse(item.payloadJson) as SettingsChange;
          await api.settings.apply(payload);
          return;
        }
        case "report_ops": {
          if (!api.ops) {
            throw new ApiError(501, "Ops reports API is unavailable");
          }
          const payload = JSON.parse(item.payloadJson) as OpsReportOutboxPayload;
          const res = await api.ops.createReport({
            messageId: payload.messageId,
            ...(payload.note ? { note: payload.note } : {}),
            includeContext: payload.includeContext,
            digestVersion: payload.digestVersion,
            previewDigest: payload.previewDigest,
            ...(payload.excerptDigest ? { excerptDigest: payload.excerptDigest } : {}),
            clientReportId: payload.clientReportId,
            clientReportedAt: payload.clientReportedAt,
            ...(payload.previousReportId != null ? { previousReportId: payload.previousReportId } : {}),
            ...(payload.telemetry ? { telemetry: payload.telemetry } : {}),
          });
          return { opsReportResponse: res };
        }
        case "create_note":
        case "create_task":
        case "diary_save":
        case "pin_message":
        case "decide_approval": {
          throw new ApiError(501, `Outbox mutation kind '${kind}' executor is unavailable`);
        }
      }
    },
  });

  const idlePrefetch = createIdlePrefetcher({
    mirror,
    api,
    imageLoader,
    isIdle: () => foreground && canNetwork() && !mirrorStore.getState().syncing,
    canNetwork: () => foreground && canNetwork(),
    isOffline: isDeviceOffline,
    isCellular,
    isSlowConnection,
    getRttMs: () => estimatedRttMs,
    hasActiveTurn,
    hasPendingSend: hasPendingSendMessage,
    idleDelayMs,
    now,
    timers,
    onDataUpdated: (serverId, updatedRoomIds) => {
      if (serverId === activeServerId) {
        publishFromMirror(serverId, { updatedMessageRoomIds: updatedRoomIds });
      }
    },
  });

  function ingestLegacyState(serverId: string, roomId: number, state: OpenSecondState, etag?: string | null): void {
    const ts = new Date(now()).toISOString();
    mirror.adapter.withTransactionSync(() => {
      if (state.rooms && state.rooms.length > 0) {
        const pendingSeen = getPendingSeenWatermarks(serverId);
        const sanitizedRooms =
          pendingSeen.size > 0
            ? state.rooms.map((r) =>
                protectRoomRowAgainstPendingSeen(serverId, r, pendingSeen, state.room === r.id ? state.chat : undefined),
              )
            : state.rooms;
        mirror.upsertRooms(serverId, sanitizedRooms);
        for (const room of sanitizedRooms) {
          if (room.agents && room.agents.length > 0) {
            mirror.replaceRoomMembers(
              serverId,
              room.id,
              room.agents.map((a) => scopeAgentToGroupMember(a, ts)),
            );
          }
        }
      }
      if (state.agents && state.agents.length > 0) {
        mirror.upsertAgents(serverId, state.agents);
      }
      if (state.chat && state.chat.length > 0) {
        mirror.upsertMessages(serverId, roomId, state.chat, {
          hasEarlier: state.earlier,
        });
      } else if (state.chat && state.chat.length === 0 && state.earlier === false) {
        mirror.updateRoomPagination(serverId, roomId, { hasEarlier: false });
      }
      if (state.approvals) {
        const existing = mirror.listEntitiesByKind(serverId, ENTITY_KINDS.APPROVALS);
        const keep = new Set(state.approvals.map((a) => String(a.id)));
        for (const old of existing) {
          if (!keep.has(old.entityKey)) mirror.deleteEntity(serverId, ENTITY_KINDS.APPROVALS, old.entityKey);
        }
        for (const approval of state.approvals) {
          mirror.upsertEntity(serverId, {
            kind: ENTITY_KINDS.APPROVALS,
            entityKey: String(approval.id),
            roomId: null,
            payload: approval,
          });
        }
      }
      if (state.roomNotifications) {
        mirror.upsertEntity(serverId, {
          kind: ENTITY_KINDS.ROOM_NOTIFICATIONS,
          entityKey: String(roomId),
          roomId,
          payload: state.roomNotifications,
        });
      }
      if (state.roomContext !== undefined) {
        mirror.upsertEntity(serverId, {
          kind: ENTITY_KINDS.ROOM_CONTEXT,
          entityKey: String(roomId),
          roomId,
          payload: state.roomContext,
        });
      }
      if (state.pinned) {
        mirror.upsertEntity(serverId, {
          kind: ENTITY_KINDS.PINNED_MESSAGES,
          entityKey: String(roomId),
          roomId,
          payload: state.pinned,
        });
      }
      mirror.upsertEntity(serverId, {
        kind: ENTITY_KINDS.STATE_ENVELOPE,
        entityKey: "workspace",
        roomId: null,
        payload: stripTransientState(state),
        etag: etag ?? null,
      });
      if (!mirror.getSyncMeta(serverId)) {
        mirror.upsertSyncMeta(serverId, { lastSeq: 0, bootstrapAt: ts, etag: etag ?? null, updatedAt: ts });
      }
    });
    if (serverId === activeServerId) {
      publishFromMirror(serverId, { refreshQueryCache: false, targetRoomId: roomId });
    }
  }

  function ingestSpaces(serverId: string, spaces: readonly SpaceView[]): void {
    mirror.upsertSpaces(serverId, spaces);
    if (serverId === activeServerId) {
      publishFromMirror(serverId, { refreshQueryCache: false });
    }
  }

  function ingestAgents(serverId: string, agents: readonly Agent[]): void {
    mirror.upsertAgents(serverId, agents);
    if (serverId === activeServerId) {
      publishFromMirror(serverId, { refreshQueryCache: false });
    }
  }

  function ingestAgentInfo(serverId: string, info: AgentInfoResponse, etag?: string | null): void {
    mirror.upsertAgents(serverId, [info], etag);
    mirror.upsertEntity(serverId, {
      kind: ENTITY_KINDS.AGENT_INFO,
      entityKey: info.id,
      roomId: info.dmRoomId ?? null,
      payload: info,
      etag: etag ?? null,
    });
    queryBridge?.setAgentInfo?.(info.id, info);
    if (serverId === activeServerId) {
      publishFromMirror(serverId, { refreshQueryCache: false });
    }
  }

  function ingestGroupInfo(serverId: string, info: GroupInfoResponse, etag?: string | null): void {
    const existing = mirror.getRoom(serverId, info.room)?.data;
    mirror.adapter.withTransactionSync(() => {
      mirror.upsertRooms(serverId, [
        {
          ...(existing ?? {
            id: info.room,
            name: info.name,
            active: !info.archived,
            busy: false,
            needs: 0,
            project: null,
            unread: 0,
          }),
          id: info.room,
          name: info.name,
          kind: info.kind,
          visibility: info.visibility,
          space: info.spaceId,
          active: !info.archived,
          starred: info.starred,
          groupBrief: info.groupBrief ?? null,
          groupBriefVersion: info.groupBriefVersion ?? 0,
          groupBriefUpdatedBy: info.groupBriefUpdatedBy ?? null,
          leadAgentId: info.leadAgentId ?? null,
        },
      ]);
      mirror.replaceRoomMembers(serverId, info.room, info.members);
      mirror.upsertEntity(serverId, {
        kind: ENTITY_KINDS.GROUP_INFO,
        entityKey: String(info.room),
        roomId: info.room,
        payload: info,
        etag: etag ?? null,
      });
    });
    queryBridge?.setGroupInfo?.(info.room, info);
    if (serverId === activeServerId) {
      publishFromMirror(serverId, { refreshQueryCache: false });
    }
  }

  function ingestThreads(serverId: string, threads: readonly ThreadSummary[]): void {
    mirror.upsertThreads(serverId, threads);
    if (serverId === activeServerId) {
      publishFromMirror(serverId, { refreshQueryCache: false });
    }
  }

  function ingestThreadDetail(serverId: string, detail: ThreadDetail, etag?: string | null): void {
    mirror.saveThreadDetail(serverId, detail.id, detail, etag);
  }

  async function syncLegacyFallback(serverId: string, targetRoom: number): Promise<void> {
    const state = await api.state.get({ room: targetRoom, looking: foreground });
    ingestLegacyState(serverId, targetRoom, state, api.state.tagOf(targetRoom));

    await Promise.all([
      api.spaces
        .list()
        .then((page) => {
          if (page?.spaces) ingestSpaces(serverId, page.spaces);
        })
        .catch(() => undefined),
      api.agents
        .list()
        .then((agents) => {
          if (agents) ingestAgents(serverId, agents);
        })
        .catch(() => undefined),
      (async () => {
        const roomMeta = mirror.getRoom(serverId, targetRoom);
        const after = roomMeta?.newestLoadedMsgId ?? 0;
        if (after > 0) {
          const page = await api.chat.history(targetRoom, { after }).catch(() => null);
          if (page && page.chat.length > 0) {
            mirror.upsertMessages(serverId, targetRoom, page.chat);
          }
        }
      })(),
    ]);
    publishFromMirror(serverId, { targetRoomId: targetRoom });
  }

  async function runStage2Bootstrap(serverId: string, targetRoom: number, excludeRoomIds?: ReadonlySet<number>): Promise<void> {
    if (stage2InFlight) return stage2InFlight;
    if (!foreground || !canNetwork() || isDeviceOffline() || hasPendingSendMessage()) return;
    if (syncClient.getCapability(serverId) !== "supported") return;

    const controller = new AbortController();
    stage2Controller = controller;
    const task = (async () => {
      const budget = resolveNetworkPrefetchBudget({
        isCellular: isCellular(),
        isSlowConnection: isSlowConnection(),
        rttMs: estimatedRttMs,
      });
      const maxRooms =
        budget.tier === "slow" ? STAGE2_MAX_ROOMS_SLOW : budget.tier === "cellular" ? STAGE2_MAX_ROOMS_CELLULAR : STAGE2_MAX_ROOMS_FAST;
      const rooms = mirror.listRooms(serverId);
      const hydratedRoomIds = new Set<number>();
      for (const room of rooms) {
        if (mirror.listMessages(serverId, room.id, 1).length > 0) {
          hydratedRoomIds.add(room.id);
        }
      }
      const batches = planStage2RoomBatches({
        rooms,
        threads: mirror.listThreads(serverId),
        hydratedRoomIds,
        excludeRoomIds,
        maxRooms,
        batchSize: STAGE2_BATCH_SIZE,
      });
      for (const batch of batches) {
        if (controller.signal.aborted || !foreground || !canNetwork() || isDeviceOffline() || hasPendingSendMessage()) return;
        try {
          const result = await fetchDeltaWithRtt(serverId, {
            since: 0,
            rooms: batch,
            roomsLimit: batch.length,
            messagesPerRoom: STAGE2_MESSAGES_PER_ROOM,
            signal: controller.signal,
          });
          if (controller.signal.aborted || result.kind !== "ok") continue;
          const messagesByRoom = result.envelope.messagesByRoom;
          if (!messagesByRoom) continue;
          const updatedMessageRoomIds = Object.entries(messagesByRoom)
            .filter(([, msgs]) => msgs.length > 0)
            .map(([key]) => Number(key))
            .filter((id) => Number.isFinite(id) && id > 0);
          if (updatedMessageRoomIds.length === 0) continue;
          await mirror.applySyncEnvelopeAsync(serverId, { seq: result.envelope.seq, messagesByRoom }, undefined, {
            isBootstrap: true,
            messagesPerRoom: STAGE2_MESSAGES_PER_ROOM,
            preserveCursor: true,
          });
          if (!controller.signal.aborted && serverId === activeServerId) {
            publishFromMirror(serverId, { targetRoomId: targetRoom, updatedMessageRoomIds });
          }
        } catch {
          if (controller.signal.aborted) return;
        }
      }
    })().finally(() => {
      if (stage2Controller === controller) stage2Controller = null;
      stage2InFlight = null;
    });
    stage2InFlight = task;
    return task;
  }

  function scheduleStage2Bootstrap(serverId: string, targetRoom: number, excludeRoomIds: ReadonlySet<number>): void {
    cancelStage2Bootstrap();
    stage2Timer = timers.setTimeout(() => {
      stage2Timer = undefined;
      if (!foreground || !canNetwork() || isDeviceOffline() || hasPendingSendMessage() || activeServerId !== serverId) return;
      runStage2Bootstrap(serverId, targetRoom, excludeRoomIds).catch(() => undefined);
    }, 0);
  }

  async function runSync(serverId: string, targetRoom: number, triggerPrefetch: boolean): Promise<void> {
    mirrorStore.setState({ syncing: true });
    let wasBootstrap = false;
    const stage1HydratedRoomIds = new Set<number>();
    try {
      const meta = mirror.getSyncMeta(serverId);
      let since = meta?.lastSeq ?? 0;
      let etag = meta?.etag ?? null;
      const rooms = pickTopRoomIds(mirror, serverId, targetRoom);
      let pages = 0;

      while (pages < MAX_DELTA_PAGES) {
        pages += 1;
        const isStage1 = since === 0;
        const stage1Limit = isStage1
          ? resolveNetworkPrefetchBudget({
              isCellular: isCellular(),
              isSlowConnection: isSlowConnection(),
              rttMs: estimatedRttMs,
            }).stage1RoomsLimit
          : STAGE1_ROOMS_LIMIT;
        const stage1Rooms = isStage1 ? (rooms.length > 0 ? rooms : targetRoom > 0 ? [targetRoom] : []).slice(0, stage1Limit) : rooms;
        const pendingSeenBefore = getPendingSeenWatermarks(serverId);
        const result = await fetchDeltaWithRtt(serverId, {
          since,
          rooms: stage1Rooms,
          ...(isStage1 ? { roomsLimit: stage1Limit, messagesPerRoom: STAGE1_MESSAGES_PER_ROOM } : {}),
          includeSummaries: true,
          etag: pages === 1 ? etag : null,
        });

        if (result.kind === "unsupported") {
          mirrorStore.setState({ syncSupported: false });
          await syncLegacyFallback(serverId, targetRoom);
          break;
        }

        mirrorStore.setState({ syncSupported: true });
        if (result.kind === "not_modified") {
          break;
        }

        const isBootstrap = since === 0 || result.envelope.reset === true;
        if (isBootstrap) wasBootstrap = true;
        const pendingSeen = mergeSeenWatermarks(pendingSeenBefore, getPendingSeenWatermarks(serverId));
        const envelopeToApply =
          pendingSeen.size > 0 && result.envelope.rooms && result.envelope.rooms.length > 0
            ? {
                ...result.envelope,
                rooms: result.envelope.rooms.map((r) =>
                  protectRoomRowAgainstPendingSeen(serverId, r, pendingSeen, result.envelope.messagesByRoom?.[String(r.id)]),
                ),
              }
            : result.envelope;
        const updatedMeta = await mirror.applySyncEnvelopeAsync(serverId, envelopeToApply, result.etag, {
          isBootstrap,
          ...(isStage1 ? { messagesPerRoom: STAGE1_MESSAGES_PER_ROOM } : {}),
        });
        const updatedMessageRoomIds = Object.entries(result.envelope.messagesByRoom ?? {})
          .filter(([, msgs]) => msgs.length > 0)
          .map(([key]) => Number(key))
          .filter((id) => Number.isFinite(id) && id > 0);
        if (isStage1) {
          for (const rid of updatedMessageRoomIds) stage1HydratedRoomIds.add(rid);
        }
        gapTracker.setAppliedSeq(updatedMeta.lastSeq);
        since = updatedMeta.lastSeq;
        etag = updatedMeta.etag;
        publishFromMirror(serverId, {
          targetRoomId: targetRoom,
          updatedMessageRoomIds,
          reset: result.envelope.reset === true,
        });

        if (result.envelope.hasMore !== true) {
          break;
        }
      }
    } finally {
      mirrorStore.setState({ syncing: false });
    }

    if (canNetwork()) {
      outbox.drain(serverId).catch(() => undefined);
    }
    if (wasBootstrap && triggerPrefetch && foreground && canNetwork() && syncClient.getCapability(serverId) === "supported") {
      scheduleStage2Bootstrap(serverId, targetRoom, stage1HydratedRoomIds);
    }
    if (triggerPrefetch && foreground && canNetwork() && !isDeviceOffline() && !hasPendingSendMessage()) {
      idlePrefetch.schedule(serverId, targetRoom);
    }
  }

  function syncNow(serverId: string, opts?: { activeRoomId?: number; triggerPrefetch?: boolean }): Promise<void> {
    const targetRoom = opts?.activeRoomId ?? activeRoomId;
    const triggerPrefetch = opts?.triggerPrefetch !== false;
    activeServerId = serverId;
    if (opts?.activeRoomId !== undefined) activeRoomId = opts.activeRoomId;

    const existing = syncInFlight.get(serverId);
    if (existing) {
      syncQueued.add(serverId);
      return existing;
    }

    const work = runSync(serverId, targetRoom, triggerPrefetch).finally(() => {
      syncInFlight.delete(serverId);
      if (syncQueued.has(serverId)) {
        syncQueued.delete(serverId);
        if (activeServerId === serverId && foreground && canNetwork()) {
          syncNow(serverId, { activeRoomId: targetRoom, triggerPrefetch: false }).catch(() => undefined);
        }
      }
    });
    syncInFlight.set(serverId, work);
    return work;
  }

  function prioritizeRooms(serverId: string, roomIds: readonly number[]): Promise<void> {
    if (!foreground || !canNetwork() || isDeviceOffline() || hasPendingSendMessage()) {
      return Promise.resolve();
    }
    return idlePrefetch.prioritizeRooms(serverId, roomIds);
  }

  function stopHomeStream(): void {
    activeHomeStreamId = null;
    if (homeController) {
      homeController.abort();
      homeController = null;
    }
    if (mirrorStore.getState().homeFollowing) {
      mirrorStore.setState({ homeFollowing: false });
    }
  }

  function startHomeStream(serverId: string): void {
    stopHomeStream();
    if (!foreground) return;
    activeServerId = serverId;
    const controller = new AbortController();
    homeController = controller;
    followHomeLive(api.http, {
      signal: controller.signal,
      decompressZstd: deps.decompressZstd,
      randomBytes: resolvedRandomBytes,
      getSince: () => Math.max(gapTracker.getAppliedSeq(), mirror.getSyncMeta(serverId)?.lastSeq ?? 0),
      getFocusRoom: () => focusedRoomId,
      onStreamReady: (streamId) => {
        if (activeServerId !== serverId || controller.signal.aborted) return;
        activeHomeStreamId = streamId;
        pushFocusToServer(streamId, focusedRoomId).catch(() => undefined);
      },
      onEvent: (event) => {
        if (activeServerId !== serverId || controller.signal.aborted) return;
        gapTracker.receive(event.seq, toSyncSseEvent(event));
      },
      onStreamEvent: (event, streamFocusRoom) => {
        if (activeServerId !== serverId || controller.signal.aborted) return;
        const roomId = focusedRoomId ?? streamFocusRoom;
        if (roomId === null || roomId <= 0) return;
        if (
          (event.kind === "snapshot" && event.payload.live !== null) ||
          (event.kind === "typing" && event.payload.state !== "idle") ||
          event.kind === "step" ||
          event.kind === "delta" ||
          event.kind === "think"
        ) {
          // Pause heavy metadata & thumbnail downloads during active turns while keeping lightweight text hydration running.
          idlePrefetch.cancelThumbnails();
        }
        for (const listener of focusedLiveListeners) {
          listener(roomId, event);
        }
      },
      onConnection: (connected) => {
        if (controller.signal.aborted) return;
        if (!connected) activeHomeStreamId = null;
        mirrorStore.setState({ homeFollowing: connected, homeSseSupported: true });
      },
      onUnsupported: () => {
        if (controller.signal.aborted) return;
        activeHomeStreamId = null;
        mirrorStore.setState({ homeFollowing: false, homeSseSupported: false });
      },
    }).catch(() => undefined);
  }

  function setFocusedRoom(roomId: number | null): void {
    focusedRoomId = roomId;
    if (roomId !== null && roomId > 0) {
      activeRoomId = roomId;
    }
    if (activeHomeStreamId !== null && mirrorStore.getState().homeFollowing && mirrorStore.getState().homeFocusSupported !== false) {
      pushFocusToServer(activeHomeStreamId, roomId).catch(() => undefined);
    }
  }

  function clearFocusedRoom(roomId: number): void {
    if (focusedRoomId === roomId) {
      setFocusedRoom(null);
    }
  }

  function subscribeFocusedLive(listener: (roomId: number, event: RoomStreamEvent) => void): () => void {
    focusedLiveListeners.add(listener);
    return () => {
      focusedLiveListeners.delete(listener);
    };
  }

  function subscribeFocusedMessage(listener: (event: Extract<SyncSseEvent, { kind: "chat_message" }>) => void): () => void {
    focusedMessageListeners.add(listener);
    return () => {
      focusedMessageListeners.delete(listener);
    };
  }

  function isDeltaSyncCapable(serverId: string | null = activeServerId): boolean {
    if (!serverId) return false;
    return syncClient.getCapability(serverId) !== "unsupported";
  }

  /**
   * Explicit delta room-message sync helper: syncs room metadata/messages via `/api/sync` + `/api/history`
   * and projects from the local SQLite mirror while preserving `baseEnvelope` workspace fields and cached
   * live fields. Does not replace `/api/state` for live/workspace fields until `/api/sync` carries them.
   */
  async function syncRoomState(serverId: string, roomId: number, opts?: { signal?: AbortSignal }): Promise<OpenSecondState | undefined> {
    await syncNow(serverId, { activeRoomId: roomId, triggerPrefetch: false });
    const capability = syncClient.getCapability(serverId);
    if (capability === "unsupported") {
      return undefined;
    }
    if (capability === "supported") {
      const cached = readCachedRoomChat(roomId, serverId);
      const roomRec = mirror.getRoom(serverId, roomId);
      if (!cached || isRoomChatStale(roomRec?.data, cached.messages)) {
        const after = cached && cached.messages.length > 0 ? (roomRec?.newestLoadedMsgId ?? cached.messages.at(-1)?.id ?? 0) : 0;
        const page = await api.chat.history(roomId, { after }, opts?.signal);
        if (page.chat.length > 0) {
          await mirror.upsertMessagesAsync(serverId, roomId, page.chat, {
            hasEarlier: after === 0 ? page.chat.length >= 60 : undefined,
          });
          chatStore?.getState().hold(roomId, page.chat);
        } else if (after === 0 && roomRec !== null) {
          mirror.updateRoomPagination(serverId, roomId, { hasEarlier: false });
        }
        publishFromMirror(serverId, { targetRoomId: roomId, refreshQueryCache: false });
      }
      const projected = projectOpenSecondState(mirror.hydrateColdState(serverId, roomId, ACTIVE_ROOM_MESSAGE_LIMIT), roomId);
      const prev = queryBridge?.getRoomState(roomId);
      if (projected) return mergeMirrorStateWithLive(prev, projected);
      return mergeMirrorStateWithLive(prev, {
        on: true,
        room: roomId,
        busy: false,
        live: null,
        unread: false,
        earlier: false,
        chat: [],
        rooms: [],
        agents: [],
        agentsNow: [],
        executions: [],
        queued: [],
        starred: [],
        thread: null,
        roomContext: null,
        pinned: [],
        pending: 0,
      });
    }
    return undefined;
  }

  async function migrateLegacySnapshotIfPresent(serverId: string, targetRoom: number): Promise<boolean> {
    if (!legacySnapshot || legacyMigrated) return false;
    legacyMigrated = true;
    const existingRooms = mirror.listRooms(serverId);
    if (existingRooms.length > 0) {
      await legacySnapshot.remove().catch(() => undefined);
      return false;
    }
    const raw = await legacySnapshot.read().catch(() => null);
    if (!raw) return false;
    try {
      const parsed = JSON.parse(raw) as {
        state?: OpenSecondState;
        etag?: string | null;
        rooms?: [number, { part?: { chat?: ChatMsg[] }; etag?: string | null }][];
      };
      if (parsed.state) {
        ingestLegacyState(serverId, parsed.state.room ?? targetRoom, parsed.state, parsed.etag ?? null);
        if (Array.isArray(parsed.rooms)) {
          for (const [roomId, entry] of parsed.rooms) {
            if (entry?.part?.chat && entry.part.chat.length > 0) {
              mirror.upsertMessages(serverId, roomId, entry.part.chat);
            }
          }
        }
        publishFromMirror(serverId, { targetRoomId: targetRoom });
        deps.onLegacyStateMigrated?.(serverId, targetRoom);
      }
    } finally {
      await legacySnapshot.remove().catch(() => undefined);
    }
    return true;
  }

  function drainPushPreHydrationNow(
    serverId: string | null = activeServerId,
    targetRoomId: number = activeRoomId,
  ): Promise<TPushResult | null> {
    if (!deps.drainPushPreHydration || !serverId) {
      return Promise.resolve(null);
    }
    if (pushPreHydrationInFlight) {
      return pushPreHydrationInFlight;
    }
    const drain = deps.drainPushPreHydration;
    const task = drain(serverId)
      .then((result) => {
        if (result && result.ingestedCount > 0 && serverId === activeServerId) {
          for (const roomId of result.updatedRoomIds) {
            hydrateRoom(roomId, serverId);
          }
          publishFromMirror(serverId, {
            targetRoomId,
            updatedMessageRoomIds: result.updatedRoomIds,
          });
        }
        return result;
      })
      .catch(() => null)
      .finally(() => {
        if (pushPreHydrationInFlight === task) {
          pushPreHydrationInFlight = null;
        }
      });
    pushPreHydrationInFlight = task;
    return task;
  }

  function hydrateSync(serverId: string, roomId: number): void {
    activeServerId = serverId;
    activeRoomId = roomId;
    const meta = mirror.getSyncMeta(serverId);
    gapTracker.reset(meta?.lastSeq ?? 0);
    draftStore?.hydrateServer(serverId);
    publishFromMirror(serverId, { refreshQueryCache: true, targetRoomId: roomId });
  }

  function start(serverId: string, roomId: number): void {
    hydrateSync(serverId, roomId);
    startHomeStream(serverId);
    syncNow(serverId, { activeRoomId: roomId, triggerPrefetch: true }).catch(() => undefined);
  }

  function setForeground(isNowForeground: boolean): void {
    foreground = isNowForeground;
    if (!isNowForeground) {
      idlePrefetch.cancel();
      cancelStage2Bootstrap();
      stopHomeStream();
      return;
    }
    if (activeServerId) {
      drainPushPreHydrationNow(activeServerId, activeRoomId).catch(() => undefined);
      startHomeStream(activeServerId);
      syncNow(activeServerId, { activeRoomId, triggerPrefetch: true }).catch(() => undefined);
    }
  }

  function onNetworkChanged(): void {
    if (!activeServerId || !foreground) return;
    refreshPendingFromMirror(activeServerId);
    startHomeStream(activeServerId);
    outbox.drain(activeServerId, { resetBackoff: true }).catch(() => undefined);
    syncNow(activeServerId, { activeRoomId, triggerPrefetch: false }).catch(() => undefined);
  }

  function onConnectivityChanged(): void {
    if (!activeServerId) return;
    refreshPendingFromMirror(activeServerId);
    if (!isDeviceOffline() && foreground && canNetwork()) {
      outbox.drain(activeServerId, { resetBackoff: true }).catch(() => undefined);
    }
  }

  function handleSseEntityEvent(serverId: string, event: SyncSseEvent): void {
    activeServerId = serverId;
    gapTracker.receive(event.seq, event);
  }

  const unsubscribeMessages = mirror.subscribeMessages((sid) => {
    if (sid === activeServerId) {
      refreshPendingFromMirror(sid);
    }
  });

  async function wipeServer(serverId: string): Promise<void> {
    if (activeServerId === serverId) {
      stopHomeStream();
      idlePrefetch.cancel();
      cancelStage2Bootstrap();
      gapTracker.reset(0);
      pendingAfterByClientId.clear();
      activeServerId = null;
      focusedRoomId = null;
      estimatedRttMs = null;
      mirrorStore.setState({
        serverId: null,
        hydrated: false,
        lastSeq: 0,
        syncing: false,
        homeFollowing: false,
        homeSseSupported: true,
        homeFocusSupported: null,
        spaces: [],
        rooms: [],
        agents: [],
        roomMembersByRoom: {},
        threads: [],
        pendingByRoom: {},
        pendingClientIdByRoom: {},
        opsReportsByMessage: {},
        groupBriefConflict: null,
        revision: 0,
      });
    }
    outbox.stop(serverId);
    syncClient.resetCapability(serverId);
    idlePrefetch.resetCooldown(serverId);
    draftStore?.clearServerDrafts(serverId);
    await mirror.wipeServer(serverId);
  }

  function seedState(roomId: number, serverId: string | null = activeServerId): { state: OpenSecondState; at: number } | undefined {
    if (!serverId) return undefined;
    const hydrated = mirror.hydrateColdState(serverId, roomId, ACTIVE_ROOM_MESSAGE_LIMIT);
    const projected = projectOpenSecondState(hydrated, roomId);
    if (!projected) return undefined;
    const cached = readCachedRoomChat(roomId, serverId);
    const roomRow = projected.rooms?.find((r) => r.id === roomId);
    if (!cached || isRoomChatStale(roomRow, cached.messages)) {
      return { state: projected, at: 0 };
    }
    const updatedAt = hydrated.syncMeta?.updatedAt ? Date.parse(hydrated.syncMeta.updatedAt) : now();
    return { state: projected, at: Number.isFinite(updatedAt) ? updatedAt : now() };
  }

  function aroundState(serverId: string | null = activeServerId): OpenSecondState | undefined {
    if (!serverId) return undefined;
    const state = seedState(activeRoomId, serverId)?.state;
    if (!state) return undefined;
    return { ...state, chat: [], busy: false, live: null, unread: false, queued: [], pinned: [] };
  }

  function seedSpaces(serverId: string | null = activeServerId): SpacesPage | undefined {
    if (!serverId) return undefined;
    const spaces = mirror.listSpaces(serverId);
    return spaces.length > 0 ? { spaces: spaces.map((s) => s.data) } : undefined;
  }

  function seedAgents(serverId: string | null = activeServerId): AgentRow[] | undefined {
    if (!serverId) return undefined;
    const agents = mirror.listAgents(serverId);
    return agents.length > 0 ? agents.map(toAgentRow) : undefined;
  }

  function seedAgentInfo(agentId: string, serverId: string | null = activeServerId): AgentInfoResponse | undefined {
    if (!serverId || !agentId) return undefined;
    const hydrated = mirror.hydrateColdState(serverId, activeRoomId, 0);
    return projectAgentInfo(hydrated, agentId);
  }

  function seedGroupInfo(roomId: number, serverId: string | null = activeServerId): GroupInfoResponse | undefined {
    if (!serverId || roomId <= 0) return undefined;
    const hydrated = mirror.hydrateColdState(serverId, roomId, 0);
    return projectGroupInfo(hydrated, roomId);
  }

  function seedThreads(serverId: string | null = activeServerId): ThreadSummary[] | undefined {
    if (!serverId) return undefined;
    const threads = mirror.listThreads(serverId);
    return threads.length > 0 ? threads.map((t) => t.summary) : undefined;
  }

  function seedThreadDetail(id: number, serverId: string | null = activeServerId): ThreadDetail | undefined {
    if (!serverId || id <= 0) return undefined;
    const row = mirror.getThread(serverId, id);
    if (!row?.detailJson) return undefined;
    try {
      return JSON.parse(row.detailJson) as ThreadDetail;
    } catch {
      return undefined;
    }
  }

  function recordGroupBriefConflict(conflict: GroupBriefConflict): void {
    mirrorStore.setState({ groupBriefConflict: conflict });
  }

  function clearGroupBriefConflict(): void {
    mirrorStore.setState({ groupBriefConflict: null });
  }

  function enqueueSeen(roomId: number, latestMessageId?: number | null): boolean {
    if (!activeServerId) return false;
    outbox.enqueueSeen(activeServerId, roomId, latestMessageId);
    publishFromMirror(activeServerId, { targetRoomId: roomId });
    queryBridge?.updateAllRoomStates?.((prev) => applyOptimisticMarkReadToState(prev, roomId));
    return true;
  }

  function patchOpsReportReceipt(serverId: string, roomId: number, messageId: number, response: CreateOpsReportResponse): void {
    const msgs = mirror.listMessages(serverId, roomId, 200);
    const target = msgs.find((m) => m.id === messageId);
    if (target) {
      const rest = (target.blocks ?? []).filter((b) => b.kind !== "ops_report_receipt");
      const updated: MirrorChatMsg = {
        ...target,
        blocks: [...rest, { kind: "ops_report_receipt", payload: response.receipt }],
      };
      mirror.upsertMessages(serverId, roomId, [updated]);
      chatStore?.getState().hold(roomId, [updated]);
    }
    queryBridge?.invalidateRoomState?.(roomId);
  }

  function recordOpsReportSent(roomId: number, messageId: number, response: CreateOpsReportResponse): void {
    if (!activeServerId) return;
    patchOpsReportReceipt(activeServerId, roomId, messageId, response);
  }

  function enqueueOpsReport(payload: OpsReportOutboxPayload): boolean {
    if (!activeServerId) return false;
    outbox.enqueueOpsReport(activeServerId, payload);
    return true;
  }

  function updateAndResendOpsReport(clientId: string, payload: OpsReportOutboxPayload): boolean {
    if (!activeServerId) return false;
    outbox.updateOpsReport(activeServerId, clientId, payload);
    return true;
  }

  function retryOpsReport(clientId: string): boolean {
    if (!activeServerId) return false;
    outbox.retryItem(activeServerId, clientId);
    return true;
  }

  function holdOpsReport(clientId: string, paused: boolean): void {
    outbox.setOutboxItemPaused(clientId, paused);
    if (!paused && activeServerId && canNetwork()) {
      outbox.drain(activeServerId).catch(() => undefined);
    }
  }

  function discardOpsReport(clientId: string): boolean {
    if (!activeServerId) return false;
    outbox.discardItem(activeServerId, clientId);
    return true;
  }

  function dispose(): void {
    unsubscribeMessages();
    stopHomeStream();
    idlePrefetch.cancel();
    cancelStage2Bootstrap();
    gapTracker.dispose();
    outbox.stop();
  }

  return {
    mirrorStore,
    outbox,
    idlePrefetch,
    syncClient,
    gapTracker,
    hydrateSync,
    start,
    syncNow,
    syncRoomState,
    prioritizeRooms,
    runStage2Bootstrap,
    startHomeStream,
    stopHomeStream,
    setFocusedRoom,
    clearFocusedRoom,
    subscribeFocusedLive,
    subscribeFocusedMessage,
    setForeground,
    onNetworkChanged,
    onConnectivityChanged,
    handleSseEntityEvent,
    migrateLegacySnapshotIfPresent,
    drainPushPreHydration: drainPushPreHydrationNow,
    wipeServer,
    isHomeFollowing: () => mirrorStore.getState().homeFollowing,
    isHomeSseSupported: () => mirrorStore.getState().homeSseSupported,
    isHomeFocusSupported: () => mirrorStore.getState().homeFocusSupported,
    isDeltaSyncCapable,
    getEstimatedRttMs: () => estimatedRttMs,
    getActiveServerId: () => activeServerId,
    setActiveRoomId: (roomId: number) => {
      activeRoomId = roomId;
    },
    ingestLegacyState,
    ingestSpaces,
    ingestAgents,
    ingestAgentInfo,
    ingestGroupInfo,
    ingestThreads,
    ingestThreadDetail,
    readCachedRoomChat,
    searchCachedMessages: (query: string, roomIds?: readonly number[]): Map<number, MirrorMessageSearchHit> => {
      if (!activeServerId) return new Map();
      return mirror.searchMessages(activeServerId, query, roomIds);
    },
    hydrateRoom,
    getMirrorRoomRow,
    seedState,
    aroundState,
    seedSpaces,
    seedAgents,
    seedAgentInfo,
    seedGroupInfo,
    seedThreads,
    seedThreadDetail,
    recordGroupBriefConflict,
    clearGroupBriefConflict,
    enqueueSeen,
    registerOutboxHandler,
    recordOpsReportSent,
    enqueueOpsReport,
    updateAndResendOpsReport,
    retryOpsReport,
    holdOpsReport,
    discardOpsReport,
    dispose,
  };
}

export type SyncEngine = ReturnType<typeof createSyncEngine>;
