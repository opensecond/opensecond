import { ApiError, reasonOf, type OpenSecondHttp } from "@opensecond/client-api";
import type { SyncEnvelope } from "./syncTypes";

export type SyncCapability = "unknown" | "supported" | "unsupported";

export type SyncHttp = Pick<OpenSecondHttp, "send" | "readBody">;

export interface SyncFetchOptions {
  since: number;
  rooms?: readonly number[];
  limit?: number;
  roomsLimit?: number;
  messagesPerRoom?: number;
  includeSummaries?: boolean;
  etag?: string | null;
  signal?: AbortSignal;
}

export interface SyncClientOptions {
  supportsZstdDictV1?: () => boolean;
}

export type SyncFetchResult =
  { kind: "ok"; envelope: SyncEnvelope; etag: string | null } | { kind: "not_modified"; etag: string | null } | { kind: "unsupported" };

/**
 * Thin client for `GET /api/sync?since=&rooms=&limit=` with weak ETag conditional requests.
 * Remembers `404`/`405` per `serverId` so pre-delta servers never get spammed on every cycle.
 */
export function createSyncClient(http: SyncHttp, clientOptions?: SyncClientOptions) {
  const capability = new Map<string, SyncCapability>();

  return {
    getCapability(serverId: string): SyncCapability {
      return capability.get(serverId) ?? "unknown";
    },

    isSupported(serverId: string): boolean {
      return capability.get(serverId) !== "unsupported";
    },

    resetCapability(serverId?: string): void {
      if (serverId === undefined) capability.clear();
      else capability.delete(serverId);
    },

    async fetchDelta(serverId: string, options: SyncFetchOptions): Promise<SyncFetchResult> {
      if (capability.get(serverId) === "unsupported") {
        return { kind: "unsupported" };
      }

      const headers: Record<string, string> = {};
      if (options.etag) {
        headers["If-None-Match"] = options.etag;
      }
      if (clientOptions?.supportsZstdDictV1?.() === true) {
        headers["X-OpenSecond-Zstd-Dict"] = "v1";
      }

      const query: Record<string, string | number | boolean | undefined> = {
        since: options.since,
        ...(options.rooms && options.rooms.length > 0 ? { rooms: options.rooms.join(",") } : {}),
        ...(options.limit !== undefined ? { limit: options.limit } : {}),
        ...(options.roomsLimit !== undefined ? { roomsLimit: options.roomsLimit } : {}),
        ...(options.messagesPerRoom !== undefined ? { messagesPerRoom: options.messagesPerRoom } : {}),
        ...(options.includeSummaries === true ? { includeSummaries: true } : {}),
      };

      const response = await http.send("/api/sync", {
        query,
        headers,
        timeoutMs: 30_000,
        signal: options.signal,
      });

      if (response.status === 404 || response.status === 405) {
        capability.set(serverId, "unsupported");
        return { kind: "unsupported" };
      }

      if (response.status === 304) {
        capability.set(serverId, "supported");
        return { kind: "not_modified", etag: response.headers.get("ETag") ?? options.etag ?? null };
      }

      const body = await http.readBody(response);
      if (!response.ok || typeof body !== "object" || body === null) {
        throw new ApiError(response.status, reasonOf(body) ?? `HTTP ${response.status}`, body);
      }

      const envelope = body as SyncEnvelope;
      if (typeof envelope.seq !== "number" || !Number.isFinite(envelope.seq)) {
        throw new ApiError(response.status, "Malformed sync response: missing seq", body);
      }

      capability.set(serverId, "supported");
      return {
        kind: "ok",
        envelope,
        etag: response.headers.get("ETag"),
      };
    },
  };
}

export type SyncClient = ReturnType<typeof createSyncClient>;
