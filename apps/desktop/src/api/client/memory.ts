import { createSettingsClient } from "@opensecond/client-api/endpoints/settings";
import type { MemoryClient } from "@opensecond/ext-memory/api";
import type { FactsPage } from "../types.ts";
import { toHostHttp, toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";

export function createMemoryEndpoints(t: ApiTransport) {
  const settings = createSettingsClient(toOpenSecondHttp(t));
  let memoryClientPromise: Promise<MemoryClient> | null = null;
  const load = (): Promise<MemoryClient> =>
    (memoryClientPromise ??= import("@opensecond/ext-memory/api").then(({ createMemoryClient }) => createMemoryClient(toHostHttp(t))));
  const call =
    <K extends keyof MemoryClient>(key: K) =>
    async (...args: Parameters<MemoryClient[K]>): Promise<Awaited<ReturnType<MemoryClient[K]>>> => {
      const client = await load();
      return (client[key] as (...a: unknown[]) => unknown)(...args) as Awaited<ReturnType<MemoryClient[K]>>;
    };

  return {
    getMemorySummary: call("getSummary"),
    getMemoryProfile: call("getProfile"),
    updateMemoryConfig: call("updateConfig"),
    searchMemoryRecall: call("searchRecall"),
    mutateMemoryCue: call("mutateCue"),
    getMemoryObservations: call("getObservations"),
    getMemoryGrounding: call("getGrounding"),
    getMemoryRevisions: call("getRevisions"),
    resolveMemoryConflict: call("resolveConflict"),
    getMemoryGraph: call("getGraph"),
    upsertMemoryGraphLink: call("upsertGraphLink"),
    getMemoryRetention: call("getRetention"),
    reviewMemoryRetention: call("reviewRetention"),

    getFacts(queryOrSignal?: { spaceId?: number } | AbortSignal, maybeSignal?: AbortSignal): Promise<FactsPage> {
      const signal = queryOrSignal && "aborted" in queryOrSignal ? queryOrSignal : maybeSignal;
      const query = queryOrSignal && !("aborted" in queryOrSignal) ? queryOrSignal : undefined;
      return settings.getFacts(query, signal);
    },

    getFactForgetPreview: settings.getFactForgetPreview,

    async exportMemory(signal?: AbortSignal): Promise<ArrayBuffer> {
      return t.fetchBytes("/api/memory/export", signal);
    },
  };
}

export type MemoryEndpoints = ReturnType<typeof createMemoryEndpoints>;
