import { createJSONStorage, persist, type StateStorage } from "zustand/middleware";
import { createStore, type StoreApi } from "zustand/vanilla";
import { ApiError, type NoteSave } from "@/api";
import type { DiaryBook as Book } from "@opensecond/ext-diary/model";
import { inBackground } from "@/log";
import type { MirrorDb } from "@/mirror";
import {
  createOutboxProcessor,
  type CreateNoteMutationPayload,
  type DurableMutationEntry,
  type OutboxKind,
  type OutboxProcessor,
} from "@opensecond/client-sync/outbox";
import { CREATE_TASK_OUTBOX_KIND, type CreateTaskMutationPayload } from "@/sync/outbox";

export type QueuedItemKind = "note" | "task";
export type QueuedItemStatus = "pending" | "syncing" | "failed";

export const SYNC_QUEUE_STORAGE_KEY = "opensecond.syncQueue";
export const LOCAL_UNPAIRED_SERVER_ID = "__local_unpaired__";
export const MOBILE_QUEUE_PARTITION_PREFIX = "mobile-queue:";

const CAPTURE_OUTBOX_KINDS: readonly OutboxKind[] = ["create_note", CREATE_TASK_OUTBOX_KIND];

/**
 * Resolves the SQLite `outbox` partition key for mobile local-queue mutations.
 * Keeps capture and diary rows isolated from `syncEngine.outbox`'s active server partition
 * (which does not execute those kinds) and preserves pre-pairing captures under `"__local_unpaired__"`.
 */
export function mobileQueueServerId(serverId: string | null | undefined): string {
  const trimmed = serverId?.trim();
  return trimmed ? `${MOBILE_QUEUE_PARTITION_PREFIX}${trimmed}` : LOCAL_UNPAIRED_SERVER_ID;
}

/** A captured note or task held durably on this phone until Home is reachable. */
export interface QueuedCaptureItem {
  id: string;
  kind: QueuedItemKind;
  text: string;
  createdAt: string;
  status: QueuedItemStatus;
  attempts: number;
  lastError?: string;
}

export interface FlushResult {
  synced: number;
  failed: number;
  remaining: number;
}

export interface LastSyncedBatch {
  count: number;
  at: number;
}

export interface SyncQueueDurableOutbox {
  /** Underlying SQLite MirrorDb storing the unified `outbox` table. */
  mirror: MirrorDb;
  /** Optional passive OutboxProcessor backed by `mirror` (created automatically when omitted). */
  outbox?: Pick<
    OutboxProcessor,
    "enqueueMutation" | "listPendingMutations" | "countPendingMutations" | "removeMutation" | "retryFailedMutations"
  >;
  /** Resolves the active partition key (`null`/`undefined`/blank falls back to `unpairedServerId`). */
  getServerId: () => string | null | undefined;
  /** Stable fallback partition key for pre-pairing captures (defaults to `"__local_unpaired__"`). */
  unpairedServerId?: string;
}

export interface SyncQueuePersistApi {
  rehydrate: () => Promise<void> | void;
  hasHydrated: () => boolean;
  onFinishHydration: (fn: (state: SyncQueueState) => void) => () => void;
}

export interface SyncQueueDeps {
  storage: StateStorage;
  newId: () => string;
  now?: () => Date;
  canFlush: () => boolean;
  sendTask: (title: string) => Promise<unknown>;
  sendNote: (note: NoteSave) => Promise<unknown>;
  onSynced?: (kind: QueuedItemKind, item: QueuedCaptureItem) => void;
  retryMs?: number;
  setTimer?: (run: () => void, ms: number) => unknown;
  clearTimer?: (handle: unknown) => void;
  durableOutbox?: SyncQueueDurableOutbox;
}

export interface SyncQueueState {
  items: QueuedCaptureItem[];
  flushing: boolean;
  lastSynced: LastSyncedBatch | null;
  enqueue: (kind: QueuedItemKind, text: string) => QueuedCaptureItem | null;
  remove: (id: string) => void;
  flush: () => Promise<FlushResult>;
  retryFailed: () => Promise<FlushResult>;
  clearLastSynced: () => void;
  refresh: () => void;
}

export type SyncQueueStore = StoreApi<SyncQueueState> & { persist: SyncQueuePersistApi };

const DEFAULT_RETRY_MS = 30_000;

function isPermanentRefusal(cause: unknown): boolean {
  if (!(cause instanceof ApiError)) return false;
  const { status } = cause;
  if (status === 0 || status === 401 || status === 404 || status === 408 || status === 429 || status >= 500) return false;
  return (status >= 400 && status < 500) || (status >= 200 && status < 300);
}

function errorText(cause: unknown): string {
  if (cause instanceof Error && cause.message.trim() !== "") return cause.message.trim();
  return "Sync failed";
}

function entryToCaptureItem(entry: DurableMutationEntry, fallbackNowIso: string): QueuedCaptureItem | null {
  if (entry.kind !== "create_note" && entry.kind !== "create_task") return null;
  const payload = entry.payload && typeof entry.payload === "object" ? (entry.payload as Record<string, unknown>) : null;
  if (!payload) return null;
  const rawText = entry.kind === "create_task" ? payload.title : payload.text;
  const text = typeof rawText === "string" ? rawText.trim() : "";
  if (text === "") return null;
  const createdAt =
    typeof payload.createdAt === "string" && payload.createdAt.trim() !== ""
      ? payload.createdAt
      : entry.createdAt > 0
        ? new Date(entry.createdAt).toISOString()
        : fallbackNowIso;
  const status: QueuedItemStatus = entry.status === "sending" ? "syncing" : entry.status === "failed" ? "failed" : "pending";
  return {
    id: entry.clientId,
    kind: entry.kind === "create_task" ? "task" : "note",
    text,
    createdAt,
    status,
    attempts: entry.attempts,
    ...(entry.lastError ? { lastError: entry.lastError } : {}),
  };
}

function extractLegacyItems(raw: string): unknown[] {
  const parsed = JSON.parse(raw) as unknown;
  if (Array.isArray(parsed)) return parsed;
  if (typeof parsed !== "object" || parsed === null) return [];
  const obj = parsed as { state?: { items?: unknown }; items?: unknown };
  if (Array.isArray(obj.state?.items)) return obj.state.items;
  if (Array.isArray(obj.items)) return obj.items;
  return [];
}

function toLegacyCaptureItem(raw: unknown, fallbackNowIso: string): QueuedCaptureItem | null {
  if (typeof raw !== "object" || raw === null) return null;
  const obj = raw as Record<string, unknown>;
  const id = typeof obj.id === "string" ? obj.id.trim() : "";
  const kind = obj.kind;
  const text = typeof obj.text === "string" ? obj.text.trim() : "";
  if (id === "" || (kind !== "note" && kind !== "task") || text === "") return null;
  const createdAt = typeof obj.createdAt === "string" && obj.createdAt.trim() !== "" ? obj.createdAt : fallbackNowIso;
  const status: QueuedItemStatus = obj.status === "failed" ? "failed" : "pending";
  const attempts = typeof obj.attempts === "number" && Number.isFinite(obj.attempts) && obj.attempts >= 0 ? Math.floor(obj.attempts) : 0;
  const lastError = typeof obj.lastError === "string" && obj.lastError.trim() !== "" ? obj.lastError.trim() : undefined;
  return {
    id,
    kind,
    text,
    createdAt,
    status,
    attempts,
    ...(lastError ? { lastError } : {}),
  };
}

/** Total queued captures waiting on-device across both the capture queue and the diary outbox. */
export function pendingSyncCount(items: readonly QueuedCaptureItem[], diaryBook?: Pick<Book, "outbox">): number {
  const queuePending = items.filter((item) => item.status !== "failed").length;
  const diaryPending = diaryBook ? Object.keys(diaryBook.outbox).length : 0;
  return queuePending + diaryPending;
}

/**
 * Durable on-device sync queue for notes and tasks captured while Home is asleep or before a computer is linked.
 * When `durableOutbox` is provided, persists into `@opensecond/client-sync`'s unified SQLite `outbox` table with
 * one-time idempotent AsyncStorage migration and unpaired-to-paired draining; otherwise uses AsyncStorage directly.
 */
export function createSyncQueueStore(deps: SyncQueueDeps): SyncQueueStore {
  const now = deps.now ?? (() => new Date());
  const retryMs = deps.retryMs ?? DEFAULT_RETRY_MS;
  const setTimer = deps.setTimer ?? ((run: () => void, ms: number) => setTimeout(run, ms));
  const clearTimer = deps.clearTimer ?? ((handle: unknown) => clearTimeout(handle as ReturnType<typeof setTimeout>));

  let inFlight: Promise<FlushResult> | null = null;
  let again = false;
  let timer: unknown = null;

  if (!deps.durableOutbox) {
    const store = createStore<SyncQueueState>()(
      persist(
        (set, get) => {
          const schedule = () => {
            if (timer !== null) {
              clearTimer(timer);
              timer = null;
            }
            if (get().items.some((item) => item.status === "pending")) {
              timer = setTimer(() => {
                timer = null;
                if (deps.canFlush()) inBackground(get().flush(), "syncQueue: retry");
                else schedule();
              }, retryMs);
            }
          };

          const runPass = async (): Promise<FlushResult> => {
            let synced = 0;
            let failed = 0;
            if (!deps.canFlush()) {
              return { synced: 0, failed: 0, remaining: get().items.length };
            }
            set({ flushing: true });
            try {
              const ids = get()
                .items.filter((item) => item.status === "pending")
                .map((item) => item.id);
              for (const id of ids) {
                if (!deps.canFlush()) break;
                const current = get().items.find((item) => item.id === id);
                if (!current || current.status !== "pending") continue;
                set((s) => ({
                  items: s.items.map((item) => (item.id === id ? { ...item, status: "syncing" } : item)),
                }));
                try {
                  if (current.kind === "task") {
                    await deps.sendTask(current.text);
                  } else {
                    await deps.sendNote({ uid: current.id, text: current.text, at: current.createdAt });
                  }
                  synced += 1;
                  set((s) => ({
                    items: s.items.filter((item) => item.id !== id),
                  }));
                  deps.onSynced?.(current.kind, current);
                } catch (cause) {
                  const reason = errorText(cause);
                  if (isPermanentRefusal(cause)) {
                    failed += 1;
                    set((s) => ({
                      items: s.items.map((item) =>
                        item.id === id ? { ...item, status: "failed", attempts: item.attempts + 1, lastError: reason } : item,
                      ),
                    }));
                  } else {
                    set((s) => ({
                      items: s.items.map((item) =>
                        item.id === id ? { ...item, status: "pending", attempts: item.attempts + 1, lastError: reason } : item,
                      ),
                    }));
                    break;
                  }
                }
              }
              if (synced > 0) {
                set({ lastSynced: { count: synced, at: now().getTime() } });
              }
              return { synced, failed, remaining: get().items.length };
            } finally {
              set({ flushing: false });
            }
          };

          return {
            items: [],
            flushing: false,
            lastSynced: null,

            enqueue(kind, rawText) {
              const text = rawText.trim();
              if (text === "") return null;
              const item: QueuedCaptureItem = {
                id: deps.newId(),
                kind,
                text,
                createdAt: now().toISOString(),
                status: "pending",
                attempts: 0,
              };
              set((s) => ({ items: [...s.items, item] }));
              if (deps.canFlush()) inBackground(get().flush(), "syncQueue: enqueue flush");
              else schedule();
              return item;
            },

            remove(id) {
              set((s) => ({ items: s.items.filter((item) => item.id !== id) }));
              schedule();
            },

            async flush() {
              if (inFlight) {
                again = true;
                return inFlight;
              }
              const work = async (): Promise<FlushResult> => {
                let totalSynced = 0;
                let totalFailed = 0;
                try {
                  do {
                    again = false;
                    const res = await runPass();
                    totalSynced += res.synced;
                    totalFailed += res.failed;
                    if (!deps.canFlush()) break;
                  } while (again && get().items.some((item) => item.status === "pending"));
                  return { synced: totalSynced, failed: totalFailed, remaining: get().items.length };
                } finally {
                  inFlight = null;
                  schedule();
                }
              };
              inFlight = work();
              return inFlight;
            },

            async retryFailed() {
              set((s) => ({
                items: s.items.map((item) => (item.status === "failed" ? { ...item, status: "pending", lastError: undefined } : item)),
              }));
              return get().flush();
            },

            clearLastSynced() {
              set({ lastSynced: null });
            },

            refresh() {
              // No-op in AsyncStorage mode.
            },
          };
        },
        {
          name: SYNC_QUEUE_STORAGE_KEY,
          version: 1,
          storage: createJSONStorage(() => deps.storage),
          partialize: ({ items }) => ({ items }),
          merge: (persisted, current) => {
            const raw = (persisted as { items?: unknown } | undefined)?.items;
            const items = Array.isArray(raw)
              ? (raw as QueuedCaptureItem[]).map((item) => (item.status === "syncing" ? { ...item, status: "pending" as const } : item))
              : [];
            return { ...current, items };
          },
        },
      ),
    );
    return store;
  }

  const durable = deps.durableOutbox;
  const { mirror } = durable;
  const unpairedId = durable.unpairedServerId?.trim() || LOCAL_UNPAIRED_SERVER_ID;
  const outbox =
    durable.outbox ??
    createOutboxProcessor({
      mirror,
      canSend: () => false,
      execute: () => Promise.resolve(),
      now: () => now().getTime(),
    });

  const resolveActivePartition = (): string => durable.getServerId()?.trim() || unpairedId;
  const activePartitions = (): string[] => {
    const active = resolveActivePartition();
    return active === unpairedId ? [unpairedId] : [unpairedId, active];
  };

  const resetStaleSending = (partitions: readonly string[]): void => {
    const ts = now().toISOString();
    for (const partition of partitions) {
      mirror.adapter.runSync(
        `UPDATE outbox SET status = 'pending', updated_at = ?
         WHERE server_id = ? AND kind IN ('create_note', 'create_task') AND status = 'sending'`,
        [ts, partition],
      );
    }
  };

  const partitionById = new Map<string, string>();

  const readItemsFromSqlite = (): QueuedCaptureItem[] => {
    const fallbackNowIso = now().toISOString();
    const seenIds = new Set<string>();
    const nextPartitionById = new Map<string, string>();
    const loaded: QueuedCaptureItem[] = [];
    for (const partition of activePartitions()) {
      for (const entry of outbox.listPendingMutations(partition, CAPTURE_OUTBOX_KINDS)) {
        if (seenIds.has(entry.clientId)) continue;
        const item = entryToCaptureItem(entry, fallbackNowIso);
        if (!item) continue;
        seenIds.add(entry.clientId);
        nextPartitionById.set(item.id, partition);
        loaded.push(item);
      }
    }
    loaded.sort((a, b) => {
      const aMs = Date.parse(a.createdAt);
      const bMs = Date.parse(b.createdAt);
      if (Number.isFinite(aMs) && Number.isFinite(bMs) && aMs !== bMs) return aMs - bMs;
      return a.createdAt.localeCompare(b.createdAt);
    });
    partitionById.clear();
    for (const [id, partition] of nextPartitionById) {
      partitionById.set(id, partition);
    }
    return loaded;
  };

  resetStaleSending(activePartitions());
  const initialItems = readItemsFromSqlite();

  let hydrated = false;
  let migrationPromise: Promise<void> | null = null;
  const finishHydrationListeners = new Set<(state: SyncQueueState) => void>();

  const store = createStore<SyncQueueState>()((set, get) => {
    const refresh = () => {
      set({ items: readItemsFromSqlite() });
    };

    const schedule = () => {
      if (timer !== null) {
        clearTimer(timer);
        timer = null;
      }
      if (get().items.some((item) => item.status === "pending")) {
        timer = setTimer(() => {
          timer = null;
          if (deps.canFlush()) inBackground(get().flush(), "syncQueue: retry");
          else schedule();
        }, retryMs);
      }
    };

    const runPass = async (): Promise<FlushResult> => {
      refresh();
      let synced = 0;
      let failed = 0;
      if (!deps.canFlush()) {
        return { synced: 0, failed: 0, remaining: get().items.length };
      }
      set({ flushing: true });
      try {
        const ids = get()
          .items.filter((item) => item.status === "pending")
          .map((item) => item.id);
        for (const id of ids) {
          if (!deps.canFlush()) break;
          const current = get().items.find((item) => item.id === id);
          if (!current || current.status !== "pending") continue;
          const itemPartition = partitionById.get(id) ?? resolveActivePartition();
          mirror.markOutboxSending(itemPartition, id, now().toISOString());
          set((s) => ({
            items: s.items.map((item) => (item.id === id ? { ...item, status: "syncing" } : item)),
          }));
          try {
            if (current.kind === "task") {
              await deps.sendTask(current.text);
            } else {
              await deps.sendNote({ uid: current.id, text: current.text, at: current.createdAt });
            }
            synced += 1;
            outbox.removeMutation(itemPartition, id);
            if (itemPartition !== unpairedId) {
              outbox.removeMutation(unpairedId, id);
            }
            partitionById.delete(id);
            set((s) => ({
              items: s.items.filter((item) => item.id !== id),
            }));
            deps.onSynced?.(current.kind, current);
          } catch (cause) {
            const reason = errorText(cause);
            if (isPermanentRefusal(cause)) {
              failed += 1;
              mirror.markOutboxRetry(itemPartition, id, { error: reason, nextRetryAt: null, failed: true });
              set((s) => ({
                items: s.items.map((item) =>
                  item.id === id ? { ...item, status: "failed", attempts: item.attempts + 1, lastError: reason } : item,
                ),
              }));
            } else {
              mirror.markOutboxRetry(itemPartition, id, { error: reason, nextRetryAt: null, failed: false });
              set((s) => ({
                items: s.items.map((item) =>
                  item.id === id ? { ...item, status: "pending", attempts: item.attempts + 1, lastError: reason } : item,
                ),
              }));
              break;
            }
          }
        }
        if (synced > 0) {
          set({ lastSynced: { count: synced, at: now().getTime() } });
        }
        return { synced, failed, remaining: get().items.length };
      } finally {
        set({ flushing: false });
      }
    };

    return {
      items: initialItems,
      flushing: false,
      lastSynced: null,

      enqueue(kind, rawText) {
        const text = rawText.trim();
        if (text === "") return null;
        const createdAt = now().toISOString();
        const item: QueuedCaptureItem = {
          id: deps.newId(),
          kind,
          text,
          createdAt,
          status: "pending",
          attempts: 0,
        };
        const partition = resolveActivePartition();
        const outboxKind: OutboxKind = kind === "task" ? "create_task" : "create_note";
        const payload: CreateTaskMutationPayload | CreateNoteMutationPayload =
          kind === "task" ? { title: text, createdAt } : { text, createdAt };
        outbox.enqueueMutation(partition, outboxKind, payload, { clientId: item.id });
        partitionById.set(item.id, partition);
        refresh();
        if (deps.canFlush()) inBackground(get().flush(), "syncQueue: enqueue flush");
        else schedule();
        return item;
      },

      remove(id) {
        const targets = new Set<string>(activePartitions());
        const tracked = partitionById.get(id);
        if (tracked) targets.add(tracked);
        for (const partition of targets) {
          outbox.removeMutation(partition, id);
        }
        partitionById.delete(id);
        refresh();
        schedule();
      },

      async flush() {
        if (inFlight) {
          again = true;
          return inFlight;
        }
        const work = async (): Promise<FlushResult> => {
          let totalSynced = 0;
          let totalFailed = 0;
          try {
            do {
              again = false;
              const res = await runPass();
              totalSynced += res.synced;
              totalFailed += res.failed;
              if (!deps.canFlush()) break;
            } while (again && get().items.some((item) => item.status === "pending"));
            return { synced: totalSynced, failed: totalFailed, remaining: get().items.length };
          } finally {
            inFlight = null;
            schedule();
          }
        };
        inFlight = work();
        return inFlight;
      },

      async retryFailed() {
        for (const partition of activePartitions()) {
          await outbox.retryFailedMutations(partition, CAPTURE_OUTBOX_KINDS);
        }
        refresh();
        return get().flush();
      },

      clearLastSynced() {
        set({ lastSynced: null });
      },

      refresh,
    };
  });

  const migrateLegacyAsyncStorage = async (): Promise<void> => {
    const raw = await Promise.resolve(deps.storage.getItem(SYNC_QUEUE_STORAGE_KEY)).catch(() => null);
    if (raw !== null) {
      try {
        const legacyItems = extractLegacyItems(raw);
        if (legacyItems.length > 0) {
          const fallbackNowIso = now().toISOString();
          const targetPartition = resolveActivePartition();
          const existingIds = new Set<string>();
          for (const partition of activePartitions()) {
            for (const entry of outbox.listPendingMutations(partition, CAPTURE_OUTBOX_KINDS)) {
              existingIds.add(entry.clientId);
            }
          }
          mirror.adapter.withTransactionSync(() => {
            for (const rawItem of legacyItems) {
              const item = toLegacyCaptureItem(rawItem, fallbackNowIso);
              if (!item || existingIds.has(item.id)) continue;
              existingIds.add(item.id);
              const outboxKind: OutboxKind = item.kind === "task" ? "create_task" : "create_note";
              const payload: CreateTaskMutationPayload | CreateNoteMutationPayload =
                item.kind === "task" ? { title: item.text, createdAt: item.createdAt } : { text: item.text, createdAt: item.createdAt };
              mirror.enqueueOutbox(targetPartition, {
                clientId: item.id,
                kind: outboxKind,
                payload,
                status: item.status === "failed" ? "failed" : "pending",
                createdAt: item.createdAt,
              });
              if (item.status === "failed" || item.attempts > 0 || item.lastError) {
                mirror.adapter.runSync(
                  `UPDATE outbox SET status = ?, attempts = ?, last_error = ?
                   WHERE server_id = ? AND client_id = ?`,
                  [item.status === "failed" ? "failed" : "pending", item.attempts, item.lastError ?? null, targetPartition, item.id],
                );
              }
            }
          });
        }
      } catch {
        // Ignore malformed legacy AsyncStorage payloads while still clearing the retired key.
      }
      await Promise.resolve(deps.storage.removeItem(SYNC_QUEUE_STORAGE_KEY)).catch(() => undefined);
    }
    resetStaleSending(activePartitions());
    store.getState().refresh();
    hydrated = true;
    const listeners = [...finishHydrationListeners];
    finishHydrationListeners.clear();
    const state = store.getState();
    for (const listener of listeners) {
      listener(state);
    }
  };

  const triggerMigration = (): Promise<void> => {
    const run = (migrationPromise ?? Promise.resolve()).then(() => migrateLegacyAsyncStorage());
    migrationPromise = run;
    return run;
  };

  const persistApi: SyncQueuePersistApi = {
    rehydrate: () => triggerMigration(),
    hasHydrated: () => hydrated,
    onFinishHydration: (fn) => {
      finishHydrationListeners.add(fn);
      return () => {
        finishHydrationListeners.delete(fn);
      };
    },
  };

  inBackground(triggerMigration(), "syncQueue: migrate legacy AsyncStorage");

  return Object.assign(store, { persist: persistApi });
}
