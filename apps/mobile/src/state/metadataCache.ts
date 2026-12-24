import type { QueryClient, QueryKey } from "@tanstack/react-query";
import type { StateStorage } from "zustand/middleware";

export const METADATA_CACHE_STORAGE_KEY = "opensecond.metadataCache.v1";
export const METADATA_GC_TIME_MS = 24 * 60 * 60_000;
export const METADATA_STALE_TIME_MS = 30_000;
const METADATA_CACHE_VERSION = 1;

interface CachedEntry {
  key: QueryKey;
  data: unknown;
  updatedAt: number;
}

interface PersistedMetadataCache {
  version: number;
  server: string;
  entries: [string, CachedEntry][];
}

export interface MetadataCacheOptions {
  storage: StateStorage;
  writeAfterMs?: number;
  maxEntries?: number;
  maxChars?: number;
  now?: () => number;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
}

/** Whether `queryKey` belongs to the lightweight metadata cache (Agent Info, Group Info, Agents, Spaces, Facts). */
export function isCachedMetadataKey(queryKey: readonly unknown[]): boolean {
  const [head, second, third] = queryKey;
  if (queryKey.length === 1 && (head === "agents" || head === "spaces" || head === "facts")) {
    return true;
  }
  if (queryKey.length === 3 && head === "agents" && typeof second === "string" && second !== "" && third === "info") {
    return true;
  }
  if (queryKey.length === 3 && head === "rooms" && typeof second === "number" && second > 0 && third === "info") {
    return true;
  }
  return false;
}

function stableKeyId(queryKey: readonly unknown[]): string {
  return JSON.stringify(queryKey);
}

/**
 * Lightweight persisted metadata cache backed by AsyncStorage and scoped by `serverKey`.
 * Hydrates Agent Info, Group Info, Agents, Spaces, and Facts straight into React Query on launch so navigation is
 * instant while a full SQLite mirror arrives later.
 */
export function createMetadataCache(options: MetadataCacheOptions) {
  const { storage, writeAfterMs = 1_500, maxEntries = 64, maxChars = 1_000_000, now = Date.now, timers = globalThis } = options;
  let server: string | null = null;
  const entries = new Map<string, CachedEntry>();
  let preloaded: Promise<string | null> | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let dirty = false;
  let disk: Promise<void> = Promise.resolve();

  const onDisk = (work: () => unknown): Promise<void> => {
    disk = disk
      .then(() => work())
      .then(
        () => undefined,
        () => undefined,
      );
    return disk;
  };

  const resetMemory = () => {
    if (timer !== undefined) timers.clearTimeout(timer);
    timer = undefined;
    dirty = false;
    server = null;
    entries.clear();
  };

  const serialize = (): string | null => {
    if (server === null || entries.size === 0) return null;
    const list = [...entries.entries()];
    while (list.length > 0) {
      const payload: PersistedMetadataCache = {
        version: METADATA_CACHE_VERSION,
        server,
        entries: list,
      };
      const text = JSON.stringify(payload);
      if (text.length <= maxChars) return text;
      list.splice(0, Math.max(1, Math.ceil(list.length / 4)));
    }
    return null;
  };

  const flush = (): Promise<void> => {
    if (timer !== undefined) timers.clearTimeout(timer);
    timer = undefined;
    if (!dirty) return disk;
    dirty = false;
    const text = serialize();
    return onDisk(() =>
      text === null ? storage.removeItem(METADATA_CACHE_STORAGE_KEY) : storage.setItem(METADATA_CACHE_STORAGE_KEY, text),
    );
  };

  const scheduleFlush = () => {
    dirty = true;
    timer ??= timers.setTimeout(() => {
      flush().catch(() => {});
    }, writeAfterMs);
  };

  return {
    /** Starts reading persisted metadata early in parallel with Keychain hydration. */
    preload(): void {
      if (preloaded !== null) return;
      preloaded = Promise.resolve(storage.getItem(METADATA_CACHE_STORAGE_KEY)).catch(() => null);
    },

    /** Hydrates cached entries for `askedServer` into `client` without overwriting fresher in-memory entries. */
    async hydrate(askedServer: string | null, client: QueryClient): Promise<number> {
      try {
        const readPromise = preloaded ?? Promise.resolve(storage.getItem(METADATA_CACHE_STORAGE_KEY));
        preloaded = null;
        const raw = await readPromise;
        if (raw === null) return 0;
        const parsed = JSON.parse(raw) as PersistedMetadataCache;
        if (parsed.version !== METADATA_CACHE_VERSION || parsed.server !== askedServer || !Array.isArray(parsed.entries)) {
          await onDisk(() => storage.removeItem(METADATA_CACHE_STORAGE_KEY));
          return 0;
        }
        server = askedServer;
        let hydrated = 0;
        for (const [id, entry] of parsed.entries) {
          if (!entry || !Array.isArray(entry.key) || !isCachedMetadataKey(entry.key) || entry.data === undefined) continue;
          entries.set(id, entry);
          if (client.getQueryData(entry.key) === undefined) {
            client.setQueryData(entry.key, entry.data, { updatedAt: typeof entry.updatedAt === "number" ? entry.updatedAt : now() });
            hydrated += 1;
          }
        }
        return hydrated;
      } catch {
        resetMemory();
        await onDisk(() => storage.removeItem(METADATA_CACHE_STORAGE_KEY));
        return 0;
      }
    },

    /** Subscribes to React Query cache updates and persists matching metadata queries for the active server. */
    attach(client: QueryClient, getServerKey: () => string | null): () => void {
      return client.getQueryCache().subscribe((event) => {
        if (event.type !== "updated" || event.action.type !== "success") return;
        const key = event.query.queryKey;
        if (!isCachedMetadataKey(key)) return;
        const activeServer = getServerKey();
        if (activeServer === null) return;
        const data = event.query.state.data;
        if (data === undefined) return;
        if (server !== activeServer) {
          resetMemory();
          server = activeServer;
        }
        const id = stableKeyId(key);
        entries.delete(id);
        entries.set(id, { key, data, updatedAt: event.query.state.dataUpdatedAt || now() });
        while (entries.size > maxEntries) {
          const oldest = entries.keys().next().value;
          if (oldest === undefined) break;
          entries.delete(oldest);
        }
        scheduleFlush();
      });
    },

    flush,

    clear(): Promise<void> {
      preloaded = null;
      resetMemory();
      return onDisk(() => storage.removeItem(METADATA_CACHE_STORAGE_KEY));
    },
  };
}

export type MetadataCache = ReturnType<typeof createMetadataCache>;
