import { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StateStorage } from "zustand/middleware";
import { METADATA_CACHE_STORAGE_KEY, createMetadataCache, isCachedMetadataKey } from "./metadataCache";

function createMemoryStorage() {
  const map = new Map<string, string>();
  const storage: StateStorage = {
    getItem: (k) => Promise.resolve(map.get(k) ?? null),
    setItem: (k, v) => {
      map.set(k, v);
      return Promise.resolve();
    },
    removeItem: (k) => {
      map.delete(k);
      return Promise.resolve();
    },
  };
  return { storage, map };
}

describe("metadataCache", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("matches only Agent Info, Group Info, Agents, Spaces, and Facts keys", () => {
    expect(isCachedMetadataKey(["agents"])).toBe(true);
    expect(isCachedMetadataKey(["agents", "main", "info"])).toBe(true);
    expect(isCachedMetadataKey(["rooms", 7, "info"])).toBe(true);
    expect(isCachedMetadataKey(["spaces"])).toBe(true);
    expect(isCachedMetadataKey(["facts"])).toBe(true);
    expect(isCachedMetadataKey(["state", 1])).toBe(false);
    expect(isCachedMetadataKey(["agents", "main", "brain"])).toBe(false);
    expect(isCachedMetadataKey(["rooms", 7, "mentionCandidates", ""])).toBe(false);
  });

  it("persists updates from QueryClient and hydrates them on cold launch without overwriting newer data", async () => {
    const { storage, map } = createMemoryStorage();
    const writerClient = new QueryClient();
    const cache = createMetadataCache({ storage, writeAfterMs: 100, now: () => 5_000 });
    const detach = cache.attach(writerClient, () => "server A");

    writerClient.setQueryData(["agents"], [{ id: "main", name: "Lead" }]);
    writerClient.setQueryData(["agents", "main", "info"], { agentId: "main", displayName: "Lead" });
    writerClient.setQueryData(["rooms", 4, "info"], { room: 4, name: "Launch" });
    writerClient.setQueryData(["spaces"], { spaces: [{ id: 1, name: "Personal" }] });
    writerClient.setQueryData(["facts"], { facts: [{ id: 1, text: "Likes coffee" }] });
    // Non-metadata query must be ignored.
    writerClient.setQueryData(["state", 1], { room: 1 });

    await vi.advanceTimersByTimeAsync(100);
    await cache.flush();
    detach();
    expect(map.has(METADATA_CACHE_STORAGE_KEY)).toBe(true);

    const readerClient = new QueryClient();
    readerClient.setQueryData(["agents"], [{ id: "main", name: "Fresh" }]);
    const hydratedCache = createMetadataCache({ storage, now: () => 6_000 });
    hydratedCache.preload();
    const count = await hydratedCache.hydrate("server A", readerClient);
    expect(count).toBe(4);
    expect(readerClient.getQueryData(["agents"])).toEqual([{ id: "main", name: "Fresh" }]);
    expect(readerClient.getQueryData(["agents", "main", "info"])).toEqual({ agentId: "main", displayName: "Lead" });
    expect(readerClient.getQueryData(["rooms", 4, "info"])).toEqual({ room: 4, name: "Launch" });
    expect(readerClient.getQueryData(["spaces"])).toEqual({ spaces: [{ id: 1, name: "Personal" }] });
    expect(readerClient.getQueryData(["facts"])).toEqual({ facts: [{ id: 1, text: "Likes coffee" }] });
    expect(readerClient.getQueryData(["state", 1])).toBeUndefined();
  });

  it("drops cached metadata when server key changes or cache is cleared", async () => {
    const { storage, map } = createMemoryStorage();
    const writer = new QueryClient();
    const cache = createMetadataCache({ storage, writeAfterMs: 10 });
    cache.attach(writer, () => "server A");
    writer.setQueryData(["spaces"], { spaces: [{ id: 1, name: "A" }] });
    await cache.flush();
    expect(map.has(METADATA_CACHE_STORAGE_KEY)).toBe(true);

    const otherClient = new QueryClient();
    const nextCache = createMetadataCache({ storage });
    expect(await nextCache.hydrate("server B", otherClient)).toBe(0);
    expect(otherClient.getQueryData(["spaces"])).toBeUndefined();
    expect(map.has(METADATA_CACHE_STORAGE_KEY)).toBe(false);

    await cache.clear();
    expect(map.has(METADATA_CACHE_STORAGE_KEY)).toBe(false);
  });

  it("enforces maxEntries bound by evicting oldest entries", async () => {
    const { storage, map } = createMemoryStorage();
    const client = new QueryClient();
    const cache = createMetadataCache({ storage, writeAfterMs: 10, maxEntries: 2 });
    cache.attach(client, () => "server A");
    client.setQueryData(["rooms", 1, "info"], { room: 1 });
    client.setQueryData(["rooms", 2, "info"], { room: 2 });
    client.setQueryData(["rooms", 3, "info"], { room: 3 });
    await cache.flush();

    const parsed = JSON.parse(map.get(METADATA_CACHE_STORAGE_KEY)!) as { entries: [string, { key: unknown[] }][] };
    expect(parsed.entries).toHaveLength(2);
    expect(parsed.entries.map(([, e]) => e.key)).toEqual([
      ["rooms", 2, "info"],
      ["rooms", 3, "info"],
    ]);
  });
});
