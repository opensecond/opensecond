import { describe, expect, it, vi } from "vitest";
import { AuthSession, createApi, OpenSecondHttp, type ChatFile, type Fetch, type UploadFile } from "@/api";
import { json, memoryStorage, tokens } from "@/test/fakes";
import { CHUNK_UPLOAD_THRESHOLD_BYTES, memoryFileSliceSource, uploadFileChunked } from "./chunkedUpload";

function createTestServer() {
  const sent: { url: URL; method: string; headers: Record<string, string>; body: unknown }[] = [];
  const routes: {
    method: string;
    path: string;
    handle: (req: { url: URL; method: string; headers: Record<string, string>; body: unknown }) => Response | Promise<Response>;
  }[] = [];
  const fetch: Fetch = async (url, init) => {
    const headers = Object.fromEntries(new Headers(init.headers).entries());
    const request = { url: new URL(url), method: init.method ?? "GET", headers, body: init.body };
    sent.push(request);
    if (init.signal?.aborted) throw new DOMException("aborted", "AbortError");
    const route = routes.find((r) => r.method === request.method && r.path === request.url.pathname);
    if (!route) return json(404, { error: "not found" });
    return route.handle(request);
  };
  return {
    fetch,
    on(
      method: string,
      path: string,
      handle: (req: { url: URL; method: string; headers: Record<string, string>; body: unknown }) => Response | Promise<Response>,
    ) {
      routes.unshift({ method, path, handle });
    },
    to: (path: string) => sent.filter((r) => r.url.pathname === path),
  };
}

function makePayload(size: number): Uint8Array {
  const out = new Uint8Array(size);
  for (let i = 0; i < size; i += 1) out[i] = (i * 31 + 7) & 0xff;
  return out;
}

function concat(parts: readonly Uint8Array[]): Uint8Array {
  const total = parts.reduce((sum, p) => sum + p.byteLength, 0);
  const out = new Uint8Array(total);
  let off = 0;
  for (const part of parts) {
    out.set(part, off);
    off += part.byteLength;
  }
  return out;
}

describe("chunkedUpload", () => {
  it("streams chunks with real incremental progress and preserves width, height, and thumbhash", async () => {
    const payload = makePayload(320 * 1024);
    const received: Uint8Array[] = [];
    const offsets: number[] = [];
    const progress: number[] = [];
    const closed = vi.fn();

    const stored: ChatFile = {
      name: "panorama.jpg",
      url: "/uploads/abc-panorama.jpg",
      kind: "image",
      path: "/srv/abc-panorama.jpg",
      width: 1920,
      height: 1080,
      thumbhash: "1QcSHQRnh493V4dIh4eXh1h4kJUI",
    };

    const outcome = await uploadFileChunked({
      source: {
        ...memoryFileSliceSource(payload),
        close: closed,
      },
      name: "panorama.jpg",
      chunkBytes: 128 * 1024,
      onProgress: (f) => progress.push(Number(f.toFixed(2))),
      sendChunk: async ({ uploadId, offset, complete, body }) => {
        offsets.push(offset);
        if (offset === 0) expect(uploadId).toBeUndefined();
        else expect(uploadId).toBe("sess-1");
        received.push(body);
        const total = concat(received).byteLength;
        return json(200, {
          ok: true,
          uploadId: "sess-1",
          receivedBytes: total,
          ...(complete ? { file: stored } : {}),
        });
      },
      getStatus: async () => json(404, { error: "unused" }),
    });

    expect(outcome.kind).toBe("uploaded");
    if (outcome.kind === "uploaded") {
      expect(outcome.file).toEqual(stored);
      expect(await outcome.response.json()).toEqual({ ok: true, file: stored });
    }
    expect(offsets).toEqual([0, 131072, 262144]);
    expect(progress).toEqual([0.4, 0.8, 1]);
    expect(concat(received)).toEqual(payload);
    expect(closed).toHaveBeenCalledTimes(1);
  });

  it("resumes cleanly from authoritative receivedBytes on 409 Conflict (including finalize-only)", async () => {
    const payload = makePayload(256 * 1024);
    const serverBuf = new Uint8Array(payload);
    let serverReceived = 192 * 1024;
    let calls = 0;

    const stored: ChatFile = { name: "photo.jpg", url: "/uploads/p.jpg", kind: "image", width: 1600, height: 1200, thumbhash: "th" };
    const outcome = await uploadFileChunked({
      source: memoryFileSliceSource(payload),
      name: "photo.jpg",
      chunkBytes: 64 * 1024,
      retryDelayMs: () => 0,
      sendChunk: async ({ offset, complete, body }) => {
        calls += 1;
        if (offset !== serverReceived) {
          return json(409, {
            ok: false,
            error: "offset mismatch",
            uploadId: "sess-409",
            receivedBytes: serverReceived,
          });
        }
        expect(body).toEqual(serverBuf.subarray(offset, offset + body.byteLength));
        serverReceived += body.byteLength;
        return json(200, {
          ok: true,
          uploadId: "sess-409",
          receivedBytes: serverReceived,
          ...(complete ? { file: stored } : {}),
        });
      },
      getStatus: async () => json(200, { uploadId: "sess-409", receivedBytes: serverReceived }),
    });

    expect(outcome.kind).toBe("uploaded");
    expect(calls).toBe(2);
    if (outcome.kind === "uploaded") expect(outcome.file).toEqual(stored);

    // Finalize-only when server already has 100% of bytes.
    let finalBodyLen = -1;
    const finalized = await uploadFileChunked({
      source: memoryFileSliceSource(payload),
      name: "photo.jpg",
      chunkBytes: 64 * 1024,
      sendChunk: async ({ offset, complete, body }) => {
        if (offset === 0) {
          return json(409, { ok: false, error: "already complete", uploadId: "sess-done", receivedBytes: payload.byteLength });
        }
        finalBodyLen = body.byteLength;
        expect(complete).toBe(true);
        return json(200, { ok: true, uploadId: "sess-done", receivedBytes: payload.byteLength, file: stored });
      },
      getStatus: async () => json(200, { uploadId: "sess-done", receivedBytes: payload.byteLength }),
    });
    expect(finalized.kind).toBe("uploaded");
    expect(finalBodyLen).toBe(0);
  });

  it("queries GET /api/uploads/chunks/{upload_id} after a transient drop and resets if session expired", async () => {
    const payload = makePayload(192 * 1024);
    let serverBytes = 0;
    let droppedOnce = false;
    let statusChecks = 0;
    const stored: ChatFile = { name: "drop.jpg", url: "/uploads/drop.jpg", kind: "image", thumbhash: "abc" };

    const outcome = await uploadFileChunked({
      source: memoryFileSliceSource(payload),
      name: "drop.jpg",
      chunkBytes: 64 * 1024,
      retryDelayMs: () => 0,
      sendChunk: async ({ offset, complete, body }) => {
        if (offset === 64 * 1024 && !droppedOnce) {
          droppedOnce = true;
          // Server persisted chunk 2 before the socket dropped.
          serverBytes = 128 * 1024;
          throw new Error("socket reset");
        }
        expect(offset).toBe(serverBytes);
        serverBytes += body.byteLength;
        return json(200, {
          ok: true,
          uploadId: "sess-drop",
          receivedBytes: serverBytes,
          ...(complete ? { file: stored } : {}),
        });
      },
      getStatus: async (id) => {
        statusChecks += 1;
        expect(id).toBe("sess-drop");
        return json(200, { uploadId: id, receivedBytes: serverBytes });
      },
    });

    expect(outcome.kind).toBe("uploaded");
    expect(statusChecks).toBe(1);
    expect(serverBytes).toBe(payload.byteLength);

    // Expired staging session (404 on GET) restarts cleanly from offset 0.
    let resetAttempted = false;
    const restartOffsets: number[] = [];
    const restarted = await uploadFileChunked({
      source: memoryFileSliceSource(payload),
      name: "drop.jpg",
      chunkBytes: 128 * 1024,
      retryDelayMs: () => 0,
      sendChunk: async ({ offset, complete }) => {
        restartOffsets.push(offset);
        if (offset === 128 * 1024 && !resetAttempted) {
          resetAttempted = true;
          return json(503, { error: "restarting" });
        }
        return json(200, {
          ok: true,
          uploadId: resetAttempted ? "sess-new" : "sess-old",
          receivedBytes: offset + (complete ? 64 * 1024 : 128 * 1024),
          ...(complete ? { file: stored } : {}),
        });
      },
      getStatus: async () => json(404, { error: "expired" }),
    });
    expect(restarted.kind).toBe("uploaded");
    expect(restartOffsets).toEqual([0, 128 * 1024, 0, 128 * 1024]);
  });

  it("falls back to legacy POST /api/uploads on 404/405 and caches unsupported origins in fileEndpoints", async () => {
    const server = createTestServer();
    const storage = memoryStorage({ "opensecond.refresh": "refresh-0", "opensecond.install": "i" });
    const baseUrl = "http://legacy.test:18990";
    const payload = makePayload(CHUNK_UPLOAD_THRESHOLD_BYTES + 4096);
    const stored: ChatFile = { name: "big.jpg", url: "/uploads/big.jpg", kind: "image", width: 800, height: 600 };

    server.on("POST", "/api/auth/refresh", () => json(200, tokens(1, Date.now())));
    server.on("POST", "/api/uploads/chunks", () => json(404, { error: "not found" }));
    server.on("POST", "/api/uploads", () => json(200, { ok: true, file: stored }));

    const uploadFile: UploadFile = (fileUri, url, { headers, signal, onProgress, skipChunked }) => {
      expect(skipChunked).toBe(true);
      onProgress?.(1);
      return server.fetch(url, { method: "POST", headers, body: fileUri, signal });
    };

    const auth = new AuthSession({ baseUrl: () => baseUrl, fetch: server.fetch, storage, newId: () => "id-1" });
    const http = new OpenSecondHttp({
      baseUrl: () => baseUrl,
      fetch: server.fetch,
      auth,
      uploadFile,
      openFileSlice: async () => memoryFileSliceSource(payload),
    });
    const api = createApi(http);

    const first = await api.files.upload("file:///big.jpg", "big.jpg");
    expect(first).toEqual(stored);
    expect(server.to("/api/uploads/chunks")).toHaveLength(1);
    expect(server.to("/api/uploads")).toHaveLength(1);

    // Second upload skips the /api/uploads/chunks probe because the origin was cached as unsupported.
    const second = await api.files.upload("file:///big.jpg", "big.jpg");
    expect(second).toEqual(stored);
    expect(server.to("/api/uploads/chunks")).toHaveLength(1);
    expect(server.to("/api/uploads")).toHaveLength(2);
  });

  it("uses single-shot POST /api/uploads directly for files at or below 128 KB", async () => {
    const server = createTestServer();
    const storage = memoryStorage({ "opensecond.refresh": "refresh-0", "opensecond.install": "i" });
    const baseUrl = "http://modern.test:18990";
    const stored: ChatFile = { name: "small.jpg", url: "/uploads/small.jpg", kind: "image" };

    server.on("POST", "/api/auth/refresh", () => json(200, tokens(1, Date.now())));
    server.on("POST", "/api/uploads", () => json(200, { ok: true, file: stored }));

    const auth = new AuthSession({ baseUrl: () => baseUrl, fetch: server.fetch, storage, newId: () => "id-2" });
    const http = new OpenSecondHttp({
      baseUrl: () => baseUrl,
      fetch: server.fetch,
      auth,
      uploadFile: (fileUri, url, { headers, signal, onProgress }) => {
        onProgress?.(1);
        return server.fetch(url, { method: "POST", headers, body: fileUri, signal });
      },
      openFileSlice: async () => memoryFileSliceSource(makePayload(CHUNK_UPLOAD_THRESHOLD_BYTES)),
    });
    const api = createApi(http);
    expect(await api.files.upload("file:///small.jpg", "small.jpg")).toEqual(stored);
    expect(server.to("/api/uploads/chunks")).toHaveLength(0);
    expect(server.to("/api/uploads")).toHaveLength(1);
  });
});
