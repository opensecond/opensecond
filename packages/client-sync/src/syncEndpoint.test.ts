import { describe, expect, it, vi } from "vitest";
import { ApiError, type RequestOptions } from "@opensecond/client-api";
import { createSyncClient, type SyncHttp } from "./syncEndpoint";

interface MockCall {
  path: string;
  options: RequestOptions | undefined;
}

function makeHttp(handler: (path: string, options?: RequestOptions) => Response | Promise<Response>) {
  const calls: MockCall[] = [];
  const http: SyncHttp = {
    send: vi.fn((path: string, options?: RequestOptions) => {
      calls.push({ path, options });
      return Promise.resolve(handler(path, options));
    }),
    readBody: (response: Response) => response.json().catch(() => undefined) as Promise<unknown>,
  };
  return { http, calls };
}

function jsonResponse(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

describe("createSyncClient", () => {
  it("serializes query parameters and optional ETag and zstd dictionary headers on 200 ok", async () => {
    const controller = new AbortController();
    const { http, calls } = makeHttp(() => jsonResponse(200, { seq: 12, hasMore: false }, { ETag: 'W/"12"' }));
    const client = createSyncClient(http, { supportsZstdDictV1: () => true });

    expect(client.getCapability("s1")).toBe("unknown");
    expect(client.isSupported("s1")).toBe(true);

    const result = await client.fetchDelta("s1", {
      since: 5,
      rooms: [1, 2, 3],
      limit: 100,
      roomsLimit: 20,
      messagesPerRoom: 30,
      includeSummaries: true,
      etag: 'W/"5"',
      signal: controller.signal,
    });

    expect(result).toEqual({ kind: "ok", envelope: { seq: 12, hasMore: false }, etag: 'W/"12"' });
    expect(client.getCapability("s1")).toBe("supported");
    expect(calls).toHaveLength(1);
    expect(calls[0]?.path).toBe("/api/sync");
    expect(calls[0]?.options).toEqual({
      query: {
        since: 5,
        rooms: "1,2,3",
        limit: 100,
        roomsLimit: 20,
        messagesPerRoom: 30,
        includeSummaries: true,
      },
      headers: {
        "If-None-Match": 'W/"5"',
        "X-OpenSecond-Zstd-Dict": "v1",
      },
      timeoutMs: 30_000,
      signal: controller.signal,
    });
  });

  it("handles 304 not_modified and falls back to the request ETag when response omits ETag", async () => {
    const { http } = makeHttp(() => new Response(null, { status: 304 }));
    const client = createSyncClient(http);

    const result = await client.fetchDelta("s1", { since: 10, etag: 'W/"10"' });
    expect(result).toEqual({ kind: "not_modified", etag: 'W/"10"' });
    expect(client.getCapability("s1")).toBe("supported");
  });

  it("caches 404/405 capability per serverId and supports resetCapability", async () => {
    const { http, calls } = makeHttp(() => jsonResponse(404, { error: "not found" }));
    const client = createSyncClient(http);

    expect(await client.fetchDelta("old", { since: 0 })).toEqual({ kind: "unsupported" });
    expect(client.getCapability("old")).toBe("unsupported");
    expect(client.isSupported("old")).toBe(false);
    expect(client.getCapability("other")).toBe("unknown");

    // Second fetch for cached unsupported server does not hit http.send again.
    expect(await client.fetchDelta("old", { since: 0 })).toEqual({ kind: "unsupported" });
    expect(calls).toHaveLength(1);

    client.resetCapability("old");
    expect(client.getCapability("old")).toBe("unknown");
    expect(client.isSupported("old")).toBe(true);

    expect(await client.fetchDelta("old", { since: 0 })).toEqual({ kind: "unsupported" });
    expect(calls).toHaveLength(2);

    client.resetCapability();
    expect(client.getCapability("old")).toBe("unknown");
  });

  it("throws ApiError on non-ok HTTP responses and malformed envelopes missing seq", async () => {
    const failing = makeHttp(() => jsonResponse(503, { error: "sync unavailable" }));
    const failingClient = createSyncClient(failing.http);
    await expect(failingClient.fetchDelta("s1", { since: 0 })).rejects.toMatchObject({
      status: 503,
      message: "sync unavailable",
    });

    const malformed = makeHttp(() => jsonResponse(200, { hasMore: false }));
    const malformedClient = createSyncClient(malformed.http);
    await expect(malformedClient.fetchDelta("s1", { since: 0 })).rejects.toBeInstanceOf(ApiError);
    await expect(malformedClient.fetchDelta("s1", { since: 0 })).rejects.toThrow("Malformed sync response: missing seq");
  });
});
