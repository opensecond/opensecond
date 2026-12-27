import { zstdCompressSync, zstdDecompressSync } from "node:zlib";
import type { ChatFile } from "@opensecond/api-types";
import { describe, expect, it, vi } from "vitest";
import {
  AGENT_UPDATED_EVENT,
  APPROVAL_UPDATED_EVENT,
  ASSISTANT,
  CHUNK_UPLOAD_THRESHOLD_BYTES,
  CLIENT_API_VERSION,
  CONTRACT_TASK_KEY_PREFIX,
  GROUP_INFO_UPDATED_EVENT,
  HOME_ENTITY_SSE_EVENTS,
  LINK_SCHEME,
  LIVE_FOCUS_PATH,
  MIN_SERVER_API_VERSION,
  OWNER,
  PUSH_CHANNEL,
  ROOM_UPDATED_EVENT,
  SPACE_UPDATED_EVENT,
  SSE_EVENTS,
  THREAD_UPDATED_EVENT,
  ZSTD_SSE_EVENT,
  ApiError,
  OpenSecondHttp,
  TimeoutAbortError,
  buildUrl,
  checkCompatibility,
  createOpenSecondHttp,
  errorCodeOf,
  extractRoomId,
  failureKindOf,
  formatTaskKey,
  hasFeature,
  isMissingRouteError,
  isServerPath,
  isTimeoutAbort,
  isTimeoutApiError,
  isUnreachableError,
  markTimeoutAbort,
  memoryFileSliceSource,
  normalizeBaseUrl,
  normalizeWirePath,
  parseSse,
  parseSseSeq,
  readJson,
  reasonOf,
  setLiveFocus,
  taskKey,
  taskKeyPattern,
  taskKeyPrefixFrom,
  timeoutSignal,
  unwrapCompressedSseFrame,
  uploadFileChunked,
  type Feature,
  type FileSliceSource,
  type ServerHandshake,
  type SseMessage,
  type UploadFile,
} from "./index";

function jsonResponse(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(body === null ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

function makeBytes(size: number): Uint8Array {
  const out = new Uint8Array(size);
  for (let i = 0; i < size; i += 1) out[i] = (i * 31 + 7) & 0xff;
  return out;
}

async function collectSse(chunks: string[], signal?: AbortSignal, onChunk?: () => void): Promise<SseMessage[]> {
  const encoder = new TextEncoder();
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  });
  const out: SseMessage[] = [];
  for await (const msg of parseSse(body, { signal, onChunk })) out.push(msg);
  return out;
}

describe("errors", () => {
  it("exposes reachability, timeout, and offline flags plus cause", () => {
    const cause = new Error("root");
    const unreachable = new ApiError(0, "down", undefined, { failureKind: "transport", cause });
    expect(unreachable.unreachable).toBe(true);
    expect(unreachable.timedOut).toBe(false);
    expect(unreachable.homeOfflineConfirmed).toBe(false);
    expect(unreachable.cause).toBe(cause);
    expect(isUnreachableError(unreachable)).toBe(true);
    expect(isUnreachableError(new Error("boom"))).toBe(false);

    const timedOut = new ApiError(0, "slow", undefined, { failureKind: "timeout" });
    expect(timedOut.timedOut).toBe(true);
    expect(isTimeoutApiError(timedOut)).toBe(true);
    expect(isTimeoutApiError(new TimeoutAbortError())).toBe(true);
    expect(isTimeoutApiError(unreachable)).toBe(false);

    const offline = new ApiError(503, "offline", { code: "home_offline" }, { failureKind: "home_offline" });
    expect(offline.homeOfflineConfirmed).toBe(true);
    expect(offline.unreachable).toBe(false);
    expect(failureKindOf(offline)).toBe("home_offline");
    expect(failureKindOf(Object.assign(new Error("Relay closed"), { code: 4503 }))).toBe("home_offline");
    expect(failureKindOf(new Error("generic"))).toBe("transport");
  });

  it("extracts server error reason, machine code, and missing-route status", () => {
    expect(reasonOf({ error: "denied" })).toBe("denied");
    expect(reasonOf({ error: "" })).toBeUndefined();
    expect(reasonOf(null)).toBeUndefined();

    const conflict = new ApiError(409, "stale", { error: "stale", code: "stale_fence" });
    expect(errorCodeOf(conflict)).toBe("stale_fence");
    expect(errorCodeOf(new ApiError(400, "bad", { code: "" }))).toBeUndefined();
    expect(errorCodeOf(new Error("plain"))).toBeUndefined();

    expect(isMissingRouteError(new ApiError(404, "missing"))).toBe(true);
    expect(isMissingRouteError(new ApiError(405, "method"))).toBe(true);
    expect(isMissingRouteError(new ApiError(500, "err"))).toBe(false);
  });
});

describe("fetch helpers", () => {
  it("validates server paths and builds filtered URLs", () => {
    expect(isServerPath("/api/state")).toBe(true);
    expect(isServerPath("/uploads/a.png")).toBe(true);
    for (const bad of ["//evil.example/a", "/\\evil.example/a", "/\t/evil.example", "https://evil.example/a", "api/state"]) {
      expect(isServerPath(bad), bad).toBe(false);
      expect(() => buildUrl("https://home.example", bad), bad).toThrow(/Not a path on OpenSecond's server/);
    }
    expect(buildUrl("https://home.example", "/api/state", { room: 7, full: true, skipNull: null, skipUndef: undefined })).toBe(
      "https://home.example/api/state?room=7&full=true",
    );
  });

  it("distinguishes timeout aborts from caller aborts", async () => {
    const timed = new AbortController();
    markTimeoutAbort(timed, "too slow");
    expect(isTimeoutAbort(timed.signal)).toBe(true);

    const manual = new AbortController();
    manual.abort(new Error("cancelled"));
    expect(isTimeoutAbort(manual.signal)).toBe(false);
    expect(isTimeoutAbort(undefined)).toBe(false);

    const { signal, done } = timeoutSignal(15);
    await new Promise<void>((resolve) => {
      signal.addEventListener("abort", () => resolve(), { once: true });
    });
    expect(isTimeoutAbort(signal)).toBe(true);
    done();

    const outer = new AbortController();
    const child = timeoutSignal(5_000, outer.signal);
    outer.abort(new Error("user cancel"));
    expect(child.signal.aborted).toBe(true);
    expect(isTimeoutAbort(child.signal)).toBe(false);
    child.done();
  });

  it("parses JSON safely via readJson", async () => {
    expect(await readJson(new Response(""))).toBeUndefined();
    expect(await readJson(new Response("not-json"))).toBeUndefined();
    expect(await readJson(jsonResponse(200, { ok: true }))).toEqual({ ok: true });
  });
});

describe("wire constants and normalization", () => {
  it("exports shared constants and validates task-key prefixes", () => {
    expect(PUSH_CHANNEL).toBe("opensecond");
    expect(OWNER).toBe("owner");
    expect(ASSISTANT).toBe("assistant");
    expect(LINK_SCHEME).toBe("opensecond://");
    expect(SSE_EVENTS.CHAT_MESSAGE).toBe("chat_message");

    expect(taskKeyPrefixFrom(undefined)).toBe(CONTRACT_TASK_KEY_PREFIX);
    expect(taskKeyPrefixFrom("   ")).toBe(CONTRACT_TASK_KEY_PREFIX);
    expect(taskKeyPrefixFrom("WK-")).toBe("WK-");
    expect(() => taskKeyPrefixFrom("bad_prefix")).toThrow(/task-key prefix/);

    expect(taskKey(42)).toBe(`${CONTRACT_TASK_KEY_PREFIX}42`);
    expect(formatTaskKey(7, "WK-")).toBe("WK-7");
    expect(new RegExp(taskKeyPattern("WK-")).exec("see WK-19")?.at(1)).toBe("19");
    expect(normalizeBaseUrl(" https://home.example/// ")).toBe("https://home.example");
    expect(normalizeWirePath("api/state")).toBe("/api/state");
    expect(normalizeWirePath("")).toBe("/");
  });

  it("exports SSE v5 entity constants and parses monotonic seq and room IDs", () => {
    expect(AGENT_UPDATED_EVENT).toBe("agent_updated");
    expect(ROOM_UPDATED_EVENT).toBe("room_updated");
    expect(GROUP_INFO_UPDATED_EVENT).toBe("group_info_updated");
    expect(THREAD_UPDATED_EVENT).toBe("thread_updated");
    expect(APPROVAL_UPDATED_EVENT).toBe("approval_updated");
    expect(SPACE_UPDATED_EVENT).toBe("space_updated");
    expect(HOME_ENTITY_SSE_EVENTS).toEqual({
      CHAT_MESSAGE: SSE_EVENTS.CHAT_MESSAGE,
      AGENT_UPDATED: AGENT_UPDATED_EVENT,
      ROOM_UPDATED: ROOM_UPDATED_EVENT,
      GROUP_INFO_UPDATED: GROUP_INFO_UPDATED_EVENT,
      THREAD_UPDATED: THREAD_UPDATED_EVENT,
      APPROVAL_UPDATED: APPROVAL_UPDATED_EVENT,
      SPACE_UPDATED: SPACE_UPDATED_EVENT,
    });

    expect(parseSseSeq("12", 15)).toBe(15);
    expect(parseSseSeq(" 12 ", 0)).toBe(12);
    expect(parseSseSeq("12", -3)).toBe(12);
    expect(parseSseSeq("12", 1.5)).toBe(12);
    expect(parseSseSeq("12", Number.NaN)).toBe(12);
    expect(parseSseSeq("12", Number.POSITIVE_INFINITY)).toBe(12);
    expect(parseSseSeq("12", "15")).toBe(12);
    expect(parseSseSeq("0")).toBeNull();
    expect(parseSseSeq("-4")).toBeNull();
    expect(parseSseSeq("2.5")).toBeNull();
    expect(parseSseSeq("abc")).toBeNull();
    expect(parseSseSeq("   ")).toBeNull();
    expect(parseSseSeq(null, undefined)).toBeNull();
    expect(parseSseSeq(undefined, null)).toBeNull();

    expect(extractRoomId({ roomId: 4, room: 9 }, 2)).toBe(4);
    expect(extractRoomId({ roomId: 0, room: 9 }, 2)).toBe(0);
    expect(extractRoomId({ roomId: Number.NaN, room: 9 }, 2)).toBe(9);
    expect(extractRoomId({ roomId: "4", room: Number.POSITIVE_INFINITY }, 2)).toBe(2);
    expect(extractRoomId({}, 0)).toBe(0);
    expect(extractRoomId({}, Number.NaN)).toBeNull();
    expect(extractRoomId({})).toBeNull();
  });
});

describe("parseSse", () => {
  it("parses event names, multi-line data, comments, ids, and arbitrary chunk splits", async () => {
    const text = 'data: {"ok":true}\n\n: ping\n\nevent: state\nid: 9\ndata: line 1\ndata: line 2\n\ndata: next\n\n';
    const expected: SseMessage[] = [
      { event: "message", data: '{"ok":true}' },
      { event: "state", data: "line 1\nline 2", id: "9" },
      { event: "message", data: "next", id: "9" },
    ];
    let chunksSeen = 0;
    expect(await collectSse([text], undefined, () => (chunksSeen += 1))).toEqual(expected);
    expect(chunksSeen).toBe(1);

    for (const size of [1, 2, 3, 7]) {
      const parts = text.match(new RegExp(`[\\s\\S]{1,${size}}`, "g")) ?? [];
      expect(await collectSse(parts)).toEqual(expected);
    }
  });

  it("handles CRLF/CR split boundaries and strips only a single leading space", async () => {
    expect(await collectSse(["data:  indented\r", "\n\r", "\ndata:b\r\r"])).toEqual([
      { event: "message", data: " indented" },
      { event: "message", data: "b" },
    ]);
  });

  it("stops promptly when aborted", async () => {
    const controller = new AbortController();
    const encoder = new TextEncoder();
    const body = new ReadableStream<Uint8Array>({
      start(stream) {
        stream.enqueue(encoder.encode("data: first\n\n"));
      },
      cancel() {
        return undefined;
      },
    });
    const received: SseMessage[] = [];
    for await (const msg of parseSse(body, { signal: controller.signal })) {
      received.push(msg);
      controller.abort();
    }
    expect(received).toEqual([{ event: "message", data: "first" }]);
  });
});

describe("OpenSecondHttp", () => {
  it("injects bearer auth, supports verb helpers, file URLs, and 401 notification", async () => {
    const seen: { method: string; url: string; auth: string | null; ifNoneMatch: string | null; body: string | null }[] = [];
    const notes: { status: number; body: unknown }[] = [];
    let token: string | null = "tok-1";

    const http = createOpenSecondHttp({
      baseUrl: () => "https://home.example",
      auth: {
        accessToken: () => Promise.resolve(token),
        currentAccess: () => token,
        noteResponse: (status, body) => notes.push({ status, body }),
      },
      fetch: (url, init) => {
        const headers = new Headers(init.headers);
        seen.push({
          method: init.method ?? "GET",
          url,
          auth: headers.get("Authorization"),
          ifNoneMatch: headers.get("If-None-Match"),
          body: typeof init.body === "string" ? init.body : null,
        });
        if (url.includes("/api/auth-fail")) return Promise.resolve(jsonResponse(401, { error: "expired" }));
        if (url.includes("/api/refused")) return Promise.resolve(jsonResponse(200, { ok: false, error: "nope" }));
        return Promise.resolve(jsonResponse(200, { ok: true, method: init.method }));
      },
    });

    expect(await http.get("/api/a", { q: 1 })).toEqual({ ok: true, method: "GET" });
    expect(await http.post("/api/b", { hello: "world" })).toEqual({ ok: true, method: "POST" });
    expect(await http.put("/api/c", { x: 2 })).toEqual({ ok: true, method: "PUT" });
    expect(await http.patch("/api/d", { y: 3 })).toEqual({ ok: true, method: "PATCH" });
    expect(await http.delete("/api/e")).toEqual({ ok: true, method: "DELETE" });
    expect(http.fileUrl("/api/files/1")).toBe("https://home.example/api/files/1?token=tok-1");
    expect(http.fileSource("/uploads/1.png")).toEqual({
      uri: "https://home.example/uploads/1.png",
      headers: { Authorization: "Bearer tok-1" },
    });

    await expect(http.get("/api/refused")).rejects.toMatchObject({ status: 200, message: "nope" });
    await expect(http.get("/api/auth-fail")).rejects.toMatchObject({ status: 401, message: "expired" });
    expect(notes.at(-1)).toEqual({ status: 401, body: { error: "expired" } });
    expect(seen.every((entry) => entry.auth === "Bearer tok-1")).toBe(true);

    token = null;
    expect(http.fileSource("/uploads/1.png")).toEqual({ uri: "https://home.example/uploads/1.png", headers: {} });
  });

  it("supports ETag revalidation with getWithEtag and ifNoneMatch", async () => {
    const sentIfNoneMatch: (string | null)[] = [];
    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example",
      fetch: (_url, init) => {
        const tag = new Headers(init.headers).get("If-None-Match");
        sentIfNoneMatch.push(tag);
        if (tag === '"v1"') return Promise.resolve(new Response(null, { status: 304, headers: { ETag: '"v1"' } }));
        return Promise.resolve(jsonResponse(200, { items: [1, 2] }, { ETag: '"v1"' }));
      },
    });

    const first = await http.getWithEtag<{ items: number[] }>("/api/state", { room: 1 });
    expect(first).toEqual({ status: 200, etag: '"v1"', data: { items: [1, 2] } });

    const second = await http.getWithEtag<{ items: number[] }>("/api/state", { room: 1 }, { ifNoneMatch: '"v1"' });
    expect(second).toEqual({ status: 304, etag: '"v1"' });
    expect(sentIfNoneMatch).toEqual([null, '"v1"']);
  });

  it("maps timeouts, relay 4503 home_offline, caller aborts, and uploadFile injection", async () => {
    const timeoutHttp = new OpenSecondHttp({
      baseUrl: () => "https://home.example",
      fetch: (_url, init) =>
        new Promise((_resolve, reject) => {
          init.signal?.addEventListener("abort", () => reject(new Error("Aborted")), { once: true });
        }),
    });
    await expect(timeoutHttp.send("/api/slow", { timeoutMs: 15 })).rejects.toMatchObject({
      status: 0,
      failureKind: "timeout",
      timedOut: true,
    });

    const offlineHttp = new OpenSecondHttp({
      baseUrl: () => "https://home.example",
      fetch: () => Promise.reject(Object.assign(new Error("Relay closed"), { code: 4503 })),
    });
    await expect(offlineHttp.send("/api/offline")).rejects.toMatchObject({
      status: 503,
      failureKind: "home_offline",
      homeOfflineConfirmed: true,
    });

    const callerAbort = new AbortController();
    const cancelErr = new Error("caller cancelled");
    const abortHttp = new OpenSecondHttp({
      baseUrl: () => "https://home.example",
      fetch: () => {
        callerAbort.abort(cancelErr);
        return Promise.reject(cancelErr);
      },
    });
    await expect(abortHttp.send("/api/cancel", { signal: callerAbort.signal })).rejects.toBe(cancelErr);

    await expect(offlineHttp.send("/api/uploads", { file: "file:///a.jpg" })).rejects.toThrow(/no uploadFile/);

    const uploadFile: UploadFile = vi.fn(() => Promise.resolve(jsonResponse(200, { ok: true })));
    const uploadHttp = new OpenSecondHttp({ baseUrl: () => "https://home.example", uploadFile });
    const res = await uploadHttp.send("/api/uploads", { file: "file:///a.jpg", contentType: "image/jpeg", skipChunked: true });
    expect(res.status).toBe(200);
    expect(uploadFile).toHaveBeenCalledTimes(1);
  });
});

describe("uploadFileChunked", () => {
  const stored: ChatFile = { name: "photo.jpg", url: "/uploads/photo.jpg", kind: "image", width: 640, height: 480 };

  it("streams chunks with progress and closes the source", async () => {
    const payload = makeBytes(CHUNK_UPLOAD_THRESHOLD_BYTES + 12_345);
    const closed = vi.fn();
    const rawSource = memoryFileSliceSource(payload);
    const source: FileSliceSource = { ...rawSource, close: closed };
    const progress: number[] = [];
    const receivedChunks: Uint8Array[] = [];

    const outcome = await uploadFileChunked({
      source,
      name: "photo.jpg",
      chunkBytes: 64 * 1024,
      onProgress: (p) => progress.push(p),
      sendChunk: ({ offset, complete, body }) => {
        expect(offset).toBe(receivedChunks.reduce((sum, c) => sum + c.byteLength, 0));
        receivedChunks.push(body);
        const total = receivedChunks.reduce((sum, c) => sum + c.byteLength, 0);
        return Promise.resolve(
          jsonResponse(200, { ok: true, uploadId: "u-1", receivedBytes: total, ...(complete ? { file: stored } : {}) }),
        );
      },
      getStatus: () => Promise.resolve(jsonResponse(200, { uploadId: "u-1", receivedBytes: 0 })),
    });

    expect(outcome.kind).toBe("uploaded");
    if (outcome.kind === "uploaded") expect(outcome.file).toEqual(stored);
    expect(progress.at(-1)).toBe(1);
    expect(closed).toHaveBeenCalledTimes(1);
  });

  it("reconciles 409 conflicts and enforces conflict retry limit", async () => {
    const payload = makeBytes(CHUNK_UPLOAD_THRESHOLD_BYTES * 2);
    let sentConflict = false;
    const offsets: number[] = [];

    const outcome = await uploadFileChunked({
      source: memoryFileSliceSource(payload),
      name: "conflict.jpg",
      chunkBytes: 128 * 1024,
      sendChunk: ({ offset, body, complete }) => {
        offsets.push(offset);
        if (offset === 0 && !sentConflict) {
          sentConflict = true;
          return Promise.resolve(jsonResponse(409, { ok: false, error: "offset mismatch", uploadId: "u-c", receivedBytes: 128 * 1024 }));
        }
        return Promise.resolve(
          jsonResponse(200, { ok: true, uploadId: "u-c", receivedBytes: offset + body.byteLength, ...(complete ? { file: stored } : {}) }),
        );
      },
      getStatus: () => Promise.resolve(jsonResponse(404, { error: "unused" })),
    });

    expect(outcome.kind).toBe("uploaded");
    expect(offsets).toEqual([0, 128 * 1024]);

    await expect(
      uploadFileChunked({
        source: memoryFileSliceSource(payload),
        name: "stuck.jpg",
        maxConflicts: 1,
        sendChunk: () => Promise.resolve(jsonResponse(409, { ok: false, error: "still mismatch", uploadId: "u-x", receivedBytes: 0 })),
        getStatus: () => Promise.resolve(jsonResponse(404, { error: "unused" })),
      }),
    ).rejects.toMatchObject({ status: 409, message: "still mismatch" });
  });

  it("resumes on transient failures via status check and restarts on expired 404 staging", async () => {
    const payload = makeBytes(192 * 1024);
    let serverBytes = 0;
    let dropped = false;
    let statusChecks = 0;

    const resumed = await uploadFileChunked({
      source: memoryFileSliceSource(payload),
      name: "resume.jpg",
      chunkBytes: 64 * 1024,
      retryDelayMs: () => 0,
      sendChunk: ({ offset, body, complete }) => {
        if (offset === 64 * 1024 && !dropped) {
          dropped = true;
          serverBytes = 128 * 1024;
          return Promise.reject(new Error("socket reset"));
        }
        serverBytes += body.byteLength;
        return Promise.resolve(
          jsonResponse(200, { ok: true, uploadId: "u-r", receivedBytes: serverBytes, ...(complete ? { file: stored } : {}) }),
        );
      },
      getStatus: (id) => {
        statusChecks += 1;
        return Promise.resolve(jsonResponse(200, { uploadId: id, receivedBytes: serverBytes }));
      },
    });
    expect(resumed.kind).toBe("uploaded");
    expect(statusChecks).toBe(1);

    let failedOnce = false;
    const offsets: number[] = [];
    const restarted = await uploadFileChunked({
      source: memoryFileSliceSource(payload),
      name: "expired.jpg",
      chunkBytes: 128 * 1024,
      retryDelayMs: () => 0,
      sendChunk: ({ offset, body, complete }) => {
        offsets.push(offset);
        if (offset === 128 * 1024 && !failedOnce) {
          failedOnce = true;
          return Promise.resolve(jsonResponse(503, { error: "restarting" }));
        }
        return Promise.resolve(
          jsonResponse(200, {
            ok: true,
            uploadId: failedOnce ? "u-new" : "u-old",
            receivedBytes: offset + body.byteLength,
            ...(complete ? { file: stored } : {}),
          }),
        );
      },
      getStatus: () => Promise.resolve(jsonResponse(404, { error: "expired" })),
    });
    expect(restarted.kind).toBe("uploaded");
    expect(offsets).toEqual([0, 128 * 1024, 0, 128 * 1024]);
  });

  it("returns unsupported on initial 404/405 and honors AbortSignal", async () => {
    const payload = makeBytes(CHUNK_UPLOAD_THRESHOLD_BYTES + 1);
    for (const status of [404, 405] as const) {
      const outcome = await uploadFileChunked({
        source: memoryFileSliceSource(payload),
        name: "legacy.jpg",
        sendChunk: () => Promise.resolve(jsonResponse(status, { error: "missing" })),
        getStatus: () => Promise.resolve(jsonResponse(404, {})),
      });
      expect(outcome).toEqual({ kind: "unsupported", status });
    }

    const controller = new AbortController();
    controller.abort(new Error("stop upload"));
    await expect(
      uploadFileChunked({
        source: memoryFileSliceSource(payload),
        name: "abort.jpg",
        signal: controller.signal,
        sendChunk: () => Promise.resolve(jsonResponse(200, {})),
        getStatus: () => Promise.resolve(jsonResponse(404, {})),
      }),
    ).rejects.toThrow("stop upload");
  });
});

describe("setLiveFocus", () => {
  it("parses fullEphemeral strictly as boolean true and forwards null room", async () => {
    let responseBody: unknown = { ok: true, room: 10 };
    let seenUrl = "";
    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example",
      fetch: (url) => {
        seenUrl = url;
        return Promise.resolve(jsonResponse(200, responseBody));
      },
    });

    expect(await setLiveFocus(http, { streamId: "s1", room: 10 })).toEqual({ ok: true, room: 10, fullEphemeral: false });
    expect(seenUrl).toBe(`https://home.example${LIVE_FOCUS_PATH}`);

    responseBody = { ok: true, room: 10, fullEphemeral: false };
    expect(await setLiveFocus(http, { streamId: "s1", room: 10 })).toEqual({ ok: true, room: 10, fullEphemeral: false });

    responseBody = { ok: true, room: 10, fullEphemeral: "true" };
    expect(await setLiveFocus(http, { streamId: "s1", room: 10 })).toEqual({ ok: true, room: 10, fullEphemeral: false });

    responseBody = { ok: true, room: 10, fullEphemeral: true };
    expect(await setLiveFocus(http, { streamId: "s1", room: 10 })).toEqual({ ok: true, room: 10, fullEphemeral: true });

    responseBody = { ok: true, room: null, fullEphemeral: true };
    expect(await setLiveFocus(http, { streamId: "s1", room: null })).toEqual({ ok: true, room: null, fullEphemeral: true });
  });

  it("distinguishes stream-not-found 404, legacy 404/405, and 500 responses", async () => {
    let status = 404;
    let body: unknown = { error: "Active live stream not found." };
    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example",
      fetch: () => Promise.resolve(jsonResponse(status, body)),
    });

    expect(await setLiveFocus(http, { streamId: "s1", room: 2 })).toEqual({
      ok: false,
      unsupported: false,
      streamNotFound: true,
      status: 404,
    });

    body = { error: "Not found" };
    expect(await setLiveFocus(http, { streamId: "s1", room: 2 })).toEqual({
      ok: false,
      unsupported: true,
      streamNotFound: false,
      status: 404,
    });

    status = 405;
    body = { error: "Method not allowed" };
    expect(await setLiveFocus(http, { streamId: "s1", room: 2 })).toEqual({
      ok: false,
      unsupported: true,
      streamNotFound: false,
      status: 405,
    });

    status = 500;
    body = { error: "boom" };
    expect(await setLiveFocus(http, { streamId: "s1", room: 2 })).toEqual({
      ok: false,
      unsupported: false,
      streamNotFound: false,
      status: 500,
    });
  });
});

describe("compat", () => {
  it("checks version floors and treats unstated or malformed versions as 1", () => {
    expect(MIN_SERVER_API_VERSION).toBeLessThanOrEqual(CLIENT_API_VERSION);
    for (const handshake of [undefined, null, {}, { apiVersion: null, minApiVersion: null, features: null }] as (
      ServerHandshake | null | undefined
    )[]) {
      expect(checkCompatibility(handshake)).toBe("ok");
    }
    expect(checkCompatibility({ apiVersion: "bad", minApiVersion: 1.5 } as unknown as ServerHandshake)).toBe("ok");
    expect(checkCompatibility({ apiVersion: 9, minApiVersion: 4 }, { apiVersion: 3, minServerApiVersion: 2 })).toBe("client_too_old");
    expect(checkCompatibility({ apiVersion: 1, minApiVersion: 1 }, { apiVersion: 3, minServerApiVersion: 2 })).toBe("server_too_old");
    expect(checkCompatibility({ apiVersion: 3, minApiVersion: 2 }, { apiVersion: 3, minServerApiVersion: 2 })).toBe("ok");
  });

  it("checks named server features cleanly", () => {
    const server: ServerHandshake = { features: ["scope_rosters", "canonical_threads"] };
    const present: Feature = "scope_rosters";
    expect(hasFeature(server, present)).toBe(true);
    expect(hasFeature(server, "cloud_vm")).toBe(false);
    expect(hasFeature(null, "scope_rosters")).toBe(false);
    expect(hasFeature(undefined, "scope_rosters")).toBe(false);
  });
});

describe("unwrapCompressedSseFrame", () => {
  const decompress = (data: Uint8Array) => new Uint8Array(zstdDecompressSync(data));

  it("passes non-zstd frames through unchanged and decompresses valid event: zstd frames preserving id", () => {
    expect(SSE_EVENTS.ZSTD).toBe(ZSTD_SSE_EVENT);
    const plain: SseMessage = { id: "7", event: "chat_message", data: '{"ok":true}' };
    expect(unwrapCompressedSseFrame(plain)).toBe(plain);

    const innerJson = JSON.stringify({ roomId: 4, message: { id: 9, text: "Hello UTF-8 \u2603 \u{1F680}" } });
    const b64 = Buffer.from(zstdCompressSync(Buffer.from(innerJson, "utf8"))).toString("base64");
    const wrapped: SseMessage = {
      id: "42",
      event: "zstd",
      data: JSON.stringify({ event: "chat_message", encoding: "zstd", data: b64 }),
    };
    expect(unwrapCompressedSseFrame(wrapped, decompress)).toEqual({
      id: "42",
      event: "chat_message",
      data: innerJson,
    });
  });

  it("returns null safely on missing decompressor, malformed envelope, bad base64, corrupt zstd, or throwing decoder", () => {
    const validInner = Buffer.from(zstdCompressSync(Buffer.from('{"a":1}', "utf8"))).toString("base64");
    const validFrame: SseMessage = {
      id: "1",
      event: "zstd",
      data: JSON.stringify({ event: "chat_message", encoding: "zstd", data: validInner }),
    };
    expect(unwrapCompressedSseFrame(validFrame)).toBeNull();
    expect(unwrapCompressedSseFrame({ event: "zstd", data: "not-json" }, decompress)).toBeNull();
    expect(
      unwrapCompressedSseFrame(
        { event: "zstd", data: JSON.stringify({ event: "chat_message", encoding: "gzip", data: validInner }) },
        decompress,
      ),
    ).toBeNull();
    expect(
      unwrapCompressedSseFrame({ event: "zstd", data: JSON.stringify({ event: "zstd", encoding: "zstd", data: validInner }) }, decompress),
    ).toBeNull();
    expect(
      unwrapCompressedSseFrame(
        { event: "zstd", data: JSON.stringify({ event: "chat_message", encoding: "zstd", data: "%%%bad%%%" }) },
        decompress,
      ),
    ).toBeNull();
    expect(
      unwrapCompressedSseFrame(
        {
          event: "zstd",
          data: JSON.stringify({ event: "chat_message", encoding: "zstd", data: Buffer.from("not-zstd").toString("base64") }),
        },
        decompress,
      ),
    ).toBeNull();
    expect(
      unwrapCompressedSseFrame(validFrame, () => {
        throw new Error("boom");
      }),
    ).toBeNull();
  });
});
