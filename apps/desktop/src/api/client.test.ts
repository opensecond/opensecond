// @vitest-environment node
import { describe, expect, it, vi } from "vitest";
import { ApiError, OpenSecondApiClient, apiErrorCode, fileForSend } from "./client.ts";
import { FailoverController, isTransportFailure } from "./failover.ts";
import { LIVE_DELIVERY_BUFFERED, LIVE_DELIVERY_STREAMING } from "./wire.ts";
import { resolveRoomLiveDelivery } from "@/state/workspaceStore/sync.ts";

function urlString(input: RequestInfo | URL): string {
  if (typeof input === "string") return input;
  if (input instanceof URL) return input.toString();
  return input.url;
}

function parseJsonBody(body: RequestInit["body"]): unknown {
  return typeof body === "string" ? (JSON.parse(body) as unknown) : undefined;
}

function jsonResponse(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(body === null ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

describe("OpenSecondApiClient Phase 2 endpoints", () => {
  it("sends replyQuote, mode, and normalized files in POST /api/talk", async () => {
    const calls: Array<{ url: string; method: string; body: unknown; headers: Headers }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990/",
      accessToken: "tok-123",
      fetchImpl: (input, init) => {
        const reqHeaders = new Headers(init?.headers);
        calls.push({
          url: urlString(input),
          method: init?.method ?? "GET",
          body: parseJsonBody(init?.body),
          headers: reqHeaders,
        });
        return Promise.resolve(jsonResponse(200, { ok: true, started: true, id: 88 }));
      },
    });

    const res = await client.postTalk({
      room: 2,
      text: "Follow up on this excerpt",
      replyTo: 42,
      replyQuote: "Quoted snippet",
      mode: "interrupt",
      files: [{ name: "spec.md", url: "/uploads/spec.md", kind: "file" }],
    });

    expect(res.id).toBe(88);
    expect(calls[0]?.method).toBe("POST");
    expect(calls[0]?.url).toBe("http://127.0.0.1:18990/api/talk");
    expect(calls[0]?.headers.get("Authorization")).toBe("Bearer tok-123");
    expect(calls[0]?.body).toEqual({
      room: 2,
      text: "Follow up on this excerpt",
      replyTo: 42,
      replyQuote: "Quoted snippet",
      mode: "interrupt",
      files: [{ name: "spec.md", url: "/uploads/spec.md", kind: "file", path: "" }],
    });
    expect(fileForSend({ name: "a", url: "/u", kind: "image" })).toEqual({ name: "a", url: "/u", kind: "image", path: "" });
    expect(calls[0]?.headers.get("X-Ember-Lite-Token")).toBeNull();

    client.setLiteToken("lite-abc");
    await client.postTalk({ room: 2, text: "again", files: [] });
    expect(calls[1]?.headers.get("X-Ember-Lite-Token")).toBe("lite-abc");
    expect(calls[1]?.headers.get("Content-Type")).toBe("application/json");

    await client.putLiteToken(null);
    expect(calls[2]?.method).toBe("PUT");
    expect(calls[2]?.url).toBe("http://127.0.0.1:18990/api/account/lite-token");
    expect(calls[2]?.body).toEqual({ token: null });
  });

  it("reads and writes the built-in AI setting and Focus on/off", async () => {
    const calls: Array<{ url: string; method: string; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990/",
      accessToken: "tok-123",
      fetchImpl: (input, init) => {
        calls.push({ url: urlString(input), method: init?.method ?? "GET", body: parseJsonBody(init?.body) });
        return Promise.resolve(jsonResponse(200, {}));
      },
    });

    await client.getBuiltinAi();
    await client.setBuiltinAi({ mode: "custom", customUrl: "https://models.example/v1", customKey: "k" });
    await client.testBuiltinAi();
    await client.testBuiltinAi({ mode: "local" });
    await client.setFocusConfig({ enabled: false });
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://127.0.0.1:18990", "")}`)).toEqual([
      "GET /api/settings/builtin-ai",
      "PUT /api/settings/builtin-ai",
      "POST /api/settings/builtin-ai/test",
      "POST /api/settings/builtin-ai/test",
      "PUT /api/plugins/focus/config",
    ]);
    expect(calls[1]?.body).toEqual({ mode: "custom", customUrl: "https://models.example/v1", customKey: "k" });
    expect(calls[3]?.body).toEqual({ mode: "local" });
    expect(calls[4]?.body).toEqual({ enabled: false });
  });

  it("lists providers and patches one by device and id", async () => {
    const calls: Array<{ url: string; method: string; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990/",
      accessToken: "tok-123",
      fetchImpl: (input, init) => {
        calls.push({ url: urlString(input), method: init?.method ?? "GET", body: parseJsonBody(init?.body) });
        return Promise.resolve(jsonResponse(200, { descriptors: [], instances: [] }));
      },
    });

    await client.getProviders();
    await client.patchProvider("Home (PC)", "team/max", { enabled: false, accent: "" });
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://127.0.0.1:18990", "")}`)).toEqual([
      "GET /api/providers",
      "PATCH /api/providers/Home%20(PC)/team%2Fmax",
    ]);
    expect(calls[1]?.body).toEqual({ enabled: false, accent: "" });
  });

  it("serializes multi-quote arrays alongside legacy reply fields in postTalk and steerThread", async () => {
    const calls: Array<{ url: string; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990/",
      accessToken: "tok-123",
      fetchImpl: (input, init) => {
        calls.push({ url: urlString(input), body: parseJsonBody(init?.body) });
        return Promise.resolve(jsonResponse(200, { ok: true, started: true, room: 7, task: 3, message: 99, to: "assistant" }));
      },
    });

    const quotes = [{ messageId: 10, excerpt: "first excerpt" }, { messageId: 10, excerpt: "second excerpt" }, { messageId: 12 }];

    await client.postTalk({
      room: 1,
      text: "Check all three",
      files: [],
      replyTo: 10,
      replyQuote: "first excerpt",
      quotes,
    });

    await client.steerThread(7, {
      text: "Steer with quotes",
      files: [],
      replyTo: 10,
      replyQuote: "first excerpt",
      quotes,
    });

    expect(calls[0]?.body).toEqual({
      room: 1,
      text: "Check all three",
      files: [],
      replyTo: 10,
      replyQuote: "first excerpt",
      quotes,
    });
    expect(calls[1]?.url).toBe("http://127.0.0.1:18990/api/rooms/7/steer");
    expect(calls[1]?.body).toEqual({
      text: "Steer with quotes",
      files: [],
      replyTo: 10,
      replyQuote: "first excerpt",
      quotes,
    });
  });

  it("pins and unpins messages and parses pinned list", async () => {
    const entry = {
      id: 42,
      mine: true,
      at: "2026-12-03T06:00:00Z",
      pinnedAt: "2026-12-03T06:01:00Z",
      text: "Checklist summary",
      file: null,
    };
    const seen: string[] = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        const key = `${init?.method ?? "GET"} ${new URL(urlString(input)).pathname}`;
        seen.push(key);
        if (key === "POST /api/messages/42/pin") return Promise.resolve(jsonResponse(200, { ok: true, room: 1, pinned: [entry] }));
        if (key === "DELETE /api/messages/42/pin") return Promise.resolve(jsonResponse(200, { ok: true, room: 1, pinned: [] }));
        return Promise.resolve(jsonResponse(404, { error: "not found" }));
      },
    });

    const pinned = await client.pinMessage(42);
    expect(pinned.pinned).toHaveLength(1);
    expect(pinned.pinned?.[0]?.id).toBe(42);

    const unpinned = await client.unpinMessage(42);
    expect(unpinned.pinned).toHaveLength(0);
    expect(seen).toEqual(["POST /api/messages/42/pin", "DELETE /api/messages/42/pin"]);
  });

  it("handles queueCancel, queueRunNow, busySendMode settings and ETag 304 caching", async () => {
    const requests: Array<{ path: string; headers: Headers; body: unknown }> = [];
    let stateCalls = 0;
    const sampleState = {
      on: true,
      busy: true,
      unread: false,
      pending: 0,
      chat: [],
      earlier: false,
      room: 1,
      busySendMode: "queue",
      queued: [{ id: 55, text: "Next check", at: "2026-12-03T06:05:00Z" }],
    };

    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        const u = new URL(urlString(input));
        const headers = new Headers(init?.headers);
        const body = parseJsonBody(init?.body);
        requests.push({ path: `${u.pathname}${u.search}`, headers, body });

        if (u.pathname === "/api/state") {
          stateCalls += 1;
          if (stateCalls === 1) {
            return Promise.resolve(jsonResponse(200, sampleState, { ETag: '"etag-v1"' }));
          }
          expect(headers.get("If-None-Match")).toBe('"etag-v1"');
          expect(headers.get("X-OpenSecond-Looking")).toBe("1");
          return Promise.resolve(new Response(null, { status: 304, headers: { ETag: '"etag-v1"' } }));
        }
        if (u.pathname === "/api/settings") {
          return Promise.resolve(jsonResponse(200, { ok: true, ...sampleState, busySendMode: "interrupt" }));
        }
        if (u.pathname === "/api/history") {
          return Promise.resolve(jsonResponse(200, { chat: [] }));
        }
        return Promise.resolve(jsonResponse(400, { error: "Unexpected call" }));
      },
    });

    const first = await client.getStateCached(1, true);
    expect(first.queued).toHaveLength(1);
    const second = await client.getStateCached(1, true);
    expect(second).toBe(first);

    await client.applySettings({ busySendMode: "interrupt" });
    await client.applySettings({ showContextIndicator: false });
    await client.applySettings({ queueCancel: { room: 1, message: 55 } });
    await client.applySettings({ queueRunNow: { room: 1, message: 56 } });
    await client.history(1, { before: 100 });

    expect(requests.map((r) => r.body).filter(Boolean)).toEqual([
      { busySendMode: "interrupt" },
      { showContextIndicator: false },
      { queueCancel: { room: 1, message: 55 } },
      { queueRunNow: { room: 1, message: 56 } },
    ]);
    expect(requests.some((r) => r.path === "/api/history?room=1&before=100")).toBe(true);
  });

  it("throws typed ApiError with server message", async () => {
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: () => Promise.resolve(jsonResponse(400, { error: "Message too long" })),
    });
    await expect(client.postTalk({ room: 1, text: "hi", files: [] })).rejects.toMatchObject({
      name: "ApiError",
      status: 400,
      message: "Message too long",
    } satisfies Partial<ApiError>);
  });
});

describe("FailoverController", () => {
  it("switches to fallback after repeated primary failures and only returns on explicit tryPrimary()", async () => {
    let primaryUp = false;
    let fallbackUp = true;
    const onChange = vi.fn();

    const ctrl = new FailoverController({
      primary: { baseUrl: "http://primary.local:18990" },
      fallback: { baseUrl: "http://fallback.local:18990" },
      failureThreshold: 2,
      onChange,
      fetchImpl: (input) => {
        const url = urlString(input);
        if (url.startsWith("http://primary.local:18990")) {
          return primaryUp ? Promise.resolve(jsonResponse(200, { ok: true })) : Promise.reject(new Error("ECONNREFUSED"));
        }
        return fallbackUp ? Promise.resolve(jsonResponse(200, { ok: true })) : Promise.reject(new Error("ECONNREFUSED"));
      },
    });

    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("primary");
    expect(ctrl.getSnapshot().health).toBe("degraded");

    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("fallback");
    expect(ctrl.getSnapshot().health).toBe("healthy");

    // Primary recovers in background: must stay on fallback automatically until user asks.
    primaryUp = true;
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("fallback");

    // Explicit tryPrimary switches back cleanly.
    const manual = await ctrl.tryPrimary();
    expect(manual.switched).toBe(true);
    expect(manual.snapshot.role).toBe("primary");
    expect(onChange).toHaveBeenCalled();
    fallbackUp = false;
    ctrl.stop();
  });

  it("separates no_internet from primary server failure and skips fallback without internet", async () => {
    let osOnline = false;
    let internetReachable = false;
    let primaryUp = false;
    let fallbackChecks = 0;

    const ctrl = new FailoverController({
      primary: { baseUrl: "https://home.example.com" },
      fallback: { baseUrl: "https://backup.example.com" },
      failureThreshold: 1,
      isOsOnline: () => osOnline,
      probeInternet: () => Promise.resolve(internetReachable),
      fetchImpl: (input) => {
        const url = urlString(input);
        if (url.startsWith("https://home.example.com")) {
          return primaryUp ? Promise.resolve(jsonResponse(200, { ok: true })) : Promise.reject(new TypeError("Failed to fetch"));
        }
        fallbackChecks += 1;
        return Promise.resolve(jsonResponse(200, { ok: true }));
      },
    });

    // 1. OS offline -> no_internet, never falls over.
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("no_internet");
    expect(ctrl.getSnapshot().role).toBe("primary");
    expect(fallbackChecks).toBe(0);

    // 2. OS connected, both Home and internet probe fail -> no_internet, never falls over.
    osOnline = true;
    internetReachable = false;
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("no_internet");
    expect(ctrl.getSnapshot().role).toBe("primary");
    expect(fallbackChecks).toBe(0);

    // 3. OS connected, internet probe succeeds while Home fails -> switches to fallback.
    internetReachable = true;
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("fallback");
    expect(ctrl.getSnapshot().health).toBe("healthy");
    expect(fallbackChecks).toBe(1);

    // 4. Reconnect via setOsOnline(true) restores healthy state once primary answers.
    const recoverCtrl = new FailoverController({
      primary: { baseUrl: "https://home.example.com" },
      isOsOnline: () => osOnline,
      probeInternet: () => Promise.resolve(internetReachable),
      fetchImpl: () => (primaryUp ? Promise.resolve(jsonResponse(200, { ok: true })) : Promise.reject(new TypeError("offline"))),
    });
    osOnline = false;
    recoverCtrl.setOsOnline(false);
    expect(recoverCtrl.getSnapshot().health).toBe("no_internet");
    osOnline = true;
    primaryUp = true;
    recoverCtrl.setOsOnline(true);
    await vi.waitFor(() => {
      expect(recoverCtrl.getSnapshot().health).toBe("healthy");
    });

    // Loopback servers ignore OS offline state.
    const localCtrl = new FailoverController({
      primary: { baseUrl: "http://127.0.0.1:18990" },
      isOsOnline: () => false,
      probeInternet: () => Promise.resolve(false),
      fetchImpl: () => Promise.resolve(jsonResponse(200, { ok: true })),
    });
    await localCtrl.checkOnce();
    expect(localCtrl.getSnapshot().health).toBe("healthy");

    ctrl.stop();
    recoverCtrl.stop();
    localCtrl.stop();
  });

  it("preserves consecutiveFailures budget while offline so the first post-reconnect blip only degrades", async () => {
    let osOnline = false;
    let internetReachable = false;
    let fallbackChecks = 0;

    const ctrl = new FailoverController({
      primary: { baseUrl: "https://home.example.com" },
      fallback: { baseUrl: "https://backup.example.com" },
      failureThreshold: 3,
      isOsOnline: () => osOnline,
      probeInternet: () => Promise.resolve(internetReachable),
      fetchImpl: (input) => {
        const url = urlString(input);
        if (url.startsWith("https://home.example.com")) {
          return Promise.reject(new TypeError("Failed to fetch"));
        }
        fallbackChecks += 1;
        return Promise.resolve(jsonResponse(200, { ok: true }));
      },
    });

    // 1. OS offline check keeps consecutiveFailures at 0.
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("no_internet");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(0);

    // 2. Two more checks with OS online but internet probe failing keep consecutiveFailures at 0.
    osOnline = true;
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("no_internet");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(0);
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("no_internet");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(0);

    // 3. First failure after internet probe succeeds only moves to degraded (1/3) and skips fallback.
    internetReachable = true;
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("degraded");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(1);
    expect(ctrl.getSnapshot().role).toBe("primary");
    expect(fallbackChecks).toBe(0);

    ctrl.stop();
  });

  it("keeps slow_connecting (never offline or fallback) when internet probe succeeds while primary times out", async () => {
    let primaryMode: "timeout" | "504" | "home_offline" | "ok" = "timeout";
    let fallbackChecks = 0;

    const ctrl = new FailoverController({
      primary: { baseUrl: "https://home.example.com" },
      fallback: { baseUrl: "https://backup.example.com" },
      failureThreshold: 1,
      isOsOnline: () => true,
      probeInternet: () => Promise.resolve(true),
      fetchImpl: (input) => {
        const url = urlString(input);
        if (url.startsWith("https://home.example.com")) {
          if (primaryMode === "timeout") {
            const err = new Error("Request timed out");
            err.name = "TimeoutAbortError";
            return Promise.reject(err);
          }
          if (primaryMode === "504") {
            return Promise.resolve(jsonResponse(504, { error: "Gateway Timeout" }));
          }
          if (primaryMode === "home_offline") {
            return Promise.resolve(jsonResponse(503, { error: "Home computer is offline.", code: "home_offline" }));
          }
          return Promise.resolve(jsonResponse(200, { ok: true }));
        }
        fallbackChecks += 1;
        return Promise.resolve(jsonResponse(200, { ok: true }));
      },
    });

    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("slow_connecting");
    expect(ctrl.getSnapshot().failureKind).toBe("timeout");
    expect(ctrl.getSnapshot().role).toBe("primary");
    expect(fallbackChecks).toBe(0);

    primaryMode = "504";
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("slow_connecting");
    expect(ctrl.getSnapshot().failureKind).toBe("timeout");
    expect(fallbackChecks).toBe(0);

    primaryMode = "home_offline";
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("fallback");
    expect(ctrl.getSnapshot().health).toBe("healthy");
    expect(fallbackChecks).toBe(1);

    // Without a fallback, explicit home_offline reports offline while slow recovery stays healthy.
    const soloCtrl = new FailoverController({
      primary: { baseUrl: "https://home.example.com" },
      failureThreshold: 1,
      isOsOnline: () => true,
      probeInternet: () => Promise.resolve(true),
      fetchImpl: () => {
        if (primaryMode === "home_offline") {
          return Promise.resolve(jsonResponse(503, { error: "Home computer is offline.", code: "home_offline" }));
        }
        return Promise.resolve(jsonResponse(200, { ok: true }));
      },
    });
    await soloCtrl.checkOnce();
    expect(soloCtrl.getSnapshot().health).toBe("offline");
    expect(soloCtrl.getSnapshot().failureKind).toBe("home_offline");

    primaryMode = "ok";
    await soloCtrl.checkOnce();
    expect(soloCtrl.getSnapshot().health).toBe("healthy");
    expect(soloCtrl.getSnapshot().failureKind).toBeNull();

    ctrl.stop();
    soloCtrl.stop();
  });

  it("recovers automatically to primary when fallback also fails repeatedly and primary answers", async () => {
    let primaryUp = false;
    let fallbackUp = false;
    const ctrl = new FailoverController({
      primary: { baseUrl: "http://primary.local:18990" },
      fallback: { baseUrl: "http://fallback.local:18990" },
      failureThreshold: 2,
      initialRole: "fallback",
      fetchImpl: (input) => {
        const url = urlString(input);
        if (url.startsWith("http://primary.local:18990")) {
          return primaryUp ? Promise.resolve(jsonResponse(200, { ok: true })) : Promise.reject(new Error("primary down"));
        }
        return fallbackUp ? Promise.resolve(jsonResponse(200, { ok: true })) : Promise.reject(new Error("fallback down"));
      },
    });

    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("fallback");
    expect(ctrl.getSnapshot().health).toBe("degraded");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(1);

    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("fallback");
    expect(ctrl.getSnapshot().health).toBe("offline");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(2);

    primaryUp = true;
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("primary");
    expect(ctrl.getSnapshot().health).toBe("healthy");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(0);
    expect(ctrl.getActiveClient().getBaseUrl()).toBe("http://primary.local:18990");
    fallbackUp = true;
    ctrl.stop();
  });

  it("stays on primary offline when fallback health probe also fails, then switches once fallback answers", async () => {
    let fallbackUp = false;
    const ctrl = new FailoverController({
      primary: { baseUrl: "http://primary.local:18990" },
      fallback: { baseUrl: "http://fallback.local:18990" },
      failureThreshold: 2,
      fetchImpl: (input) => {
        const url = urlString(input);
        if (url.startsWith("http://primary.local:18990")) {
          return Promise.reject(new Error("primary down"));
        }
        return fallbackUp ? Promise.resolve(jsonResponse(200, { ok: true })) : Promise.reject(new Error("fallback unreachable"));
      },
    });

    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("primary");
    expect(ctrl.getSnapshot().health).toBe("degraded");

    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("primary");
    expect(ctrl.getSnapshot().health).toBe("offline");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(2);
    expect(ctrl.getSnapshot().lastError).toContain("fallback unreachable");

    fallbackUp = true;
    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().role).toBe("fallback");
    expect(ctrl.getSnapshot().health).toBe("healthy");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(0);
    ctrl.stop();
  });

  it("reports slow_connecting for non-loopback solo transport errors at threshold", async () => {
    const ctrl = new FailoverController({
      primary: { baseUrl: "https://home.example.com" },
      failureThreshold: 2,
      isOsOnline: () => true,
      probeInternet: () => Promise.resolve(true),
      fetchImpl: () => Promise.reject(new TypeError("Failed to fetch")),
    });

    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("degraded");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(1);

    await ctrl.checkOnce();
    expect(ctrl.getSnapshot().health).toBe("slow_connecting");
    expect(ctrl.getSnapshot().consecutiveFailures).toBe(2);
    expect(ctrl.getSnapshot().failureKind).toBe("transport");
    ctrl.stop();
  });

  it("preserves exact FailoverSnapshot keys, keeps fallback healthy on failed tryPrimary, and wraps ApiError in isTransportFailure", async () => {
    const ctrl = new FailoverController({
      primary: { baseUrl: "http://primary.local:18990" },
      fallback: { baseUrl: "http://fallback.local:18990" },
      initialRole: "fallback",
      fetchImpl: () => Promise.reject(new ApiError(503, "Primary offline", { code: "home_offline" }, "home_offline")),
    });

    const snap = ctrl.getSnapshot();
    expect(Object.keys(snap).sort()).toEqual([
      "activeUrl",
      "checkedAt",
      "consecutiveFailures",
      "failureKind",
      "fallbackUrl",
      "health",
      "lastError",
      "primaryUrl",
      "role",
    ]);

    const manual = await ctrl.tryPrimary();
    expect(manual.switched).toBe(false);
    expect(manual.snapshot.role).toBe("fallback");
    expect(manual.snapshot.health).toBe("healthy");
    expect(manual.snapshot.consecutiveFailures).toBe(0);
    expect(manual.snapshot.failureKind).toBe("home_offline");
    expect(manual.snapshot.lastError).toBe("Primary offline");

    expect(isTransportFailure(new TypeError("Failed to fetch"))).toBe(true);
    expect(isTransportFailure(new ApiError(0, "network"))).toBe(true);
    expect(isTransportFailure(new ApiError(408, "timeout"))).toBe(true);
    expect(isTransportFailure(new ApiError(502, "bad gateway"))).toBe(true);
    expect(isTransportFailure(new ApiError(503, "unavailable"))).toBe(true);
    expect(isTransportFailure(new ApiError(504, "gateway timeout"))).toBe(true);
    expect(isTransportFailure(new ApiError(500, "request timed out"))).toBe(true);
    expect(isTransportFailure(new ApiError(400, "bad request"))).toBe(false);
    expect(isTransportFailure(new ApiError(401, "unauthorized"))).toBe(false);
    expect(isTransportFailure(new ApiError(404, "not found"))).toBe(false);
    expect(isTransportFailure(new ApiError(500, "server bug"))).toBe(false);
    ctrl.stop();
  });
});

describe("OpenSecondApiClient per-room notifications & SSE live sync", () => {
  it("fetches and patches /api/rooms/{id}/notifications preserving null clears and omitting undefined keys", async () => {
    const calls: Array<{ url: string; method: string; body: unknown; auth: string | null }> = [];
    const samplePage = {
      room: 2,
      notifications: {
        mode: "important",
        priority: "time_sensitive",
        sound: "chime",
        preview: "room_only",
        customTitle: "Production Ops",
        icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
      },
      effectiveMode: "important",
      updatedAt: "2026-12-03T11:30:00.000Z",
    };

    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "tok-room",
      fetchImpl: (input, init) => {
        const headers = new Headers(init?.headers);
        const method = init?.method ?? "GET";
        const body = typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
        calls.push({ url: urlString(input), method, body, auth: headers.get("Authorization") });
        if (method === "GET") {
          return Promise.resolve(jsonResponse(200, samplePage));
        }
        return Promise.resolve(
          jsonResponse(200, {
            room: 2,
            notifications: {
              mode: "muted",
              mutedUntil: 1800003600,
              priority: "normal",
              sound: "default",
              preview: "full",
              icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
            },
            effectiveMode: "muted",
            updatedAt: "2026-12-03T11:35:00.000Z",
          }),
        );
      },
    });

    const fetched = await client.getRoomNotifications(2);
    expect(fetched.effectiveMode).toBe("important");
    expect(fetched.notifications.customTitle).toBe("Production Ops");

    const patched = await client.patchRoomNotifications(2, {
      mode: "muted",
      mutedUntil: 1800003600,
      customTitle: null,
      icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
    });
    expect(patched.effectiveMode).toBe("muted");
    expect(patched.notifications.mutedUntil).toBe(1800003600);

    expect(calls[0]).toEqual({
      url: "http://127.0.0.1:18990/api/rooms/2/notifications",
      method: "GET",
      body: undefined,
      auth: "Bearer tok-room",
    });
    expect(calls[1]).toEqual({
      url: "http://127.0.0.1:18990/api/rooms/2/notifications",
      method: "PATCH",
      body: {
        mode: "muted",
        mutedUntil: 1800003600,
        customTitle: null,
        icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
      },
      auth: "Bearer tok-room",
    });
  });

  it("delivers room_notifications SSE frames to onRoomNotifications and ignores malformed frames", async () => {
    const controller = new AbortController();
    const events: unknown[] = [];
    const encoder = new TextEncoder();

    const validPayload = JSON.stringify({
      room: 5,
      notifications: {
        mode: "muted",
        mutedUntil: 1800003600,
        priority: "passive",
        sound: "silent",
        preview: "hidden",
        icon: { kind: "image", path: "avatars/ops.png" },
      },
      effectiveMode: "muted",
      updatedAt: "2026-12-03T11:35:00.000Z",
    });

    const stream = new ReadableStream<Uint8Array>({
      start(ctrl) {
        ctrl.enqueue(encoder.encode(`event: room_notifications\ndata: {bad-json\n\n`));
        ctrl.enqueue(encoder.encode(`event: room_notifications\ndata: ${validPayload}\n\n`));
        ctrl.close();
      },
    });

    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: () => Promise.resolve(new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } })),
    });

    await client.followRoomLive({
      room: 5,
      signal: controller.signal,
      retryMs: 5,
      onRoomNotifications: (evt) => {
        events.push(evt);
        controller.abort();
      },
    });

    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({
      room: 5,
      effectiveMode: "muted",
      notifications: {
        mode: "muted",
        sound: "silent",
        preview: "hidden",
        icon: { kind: "image", path: "avatars/ops.png" },
      },
    });
  });

  it("delivers room_context SSE frames to onRoomContext and ignores malformed frames", async () => {
    const controller = new AbortController();
    const events: unknown[] = [];
    const encoder = new TextEncoder();

    const updatePayload = JSON.stringify({
      room: 2,
      context: {
        usedTokens: 14_388,
        maxTokens: 1_000_000,
        percent: 1,
        model: "gemini-pro-orchestrator-neon",
        estimated: false,
        updatedAt: "2026-12-03T11:40:00.000Z",
      },
    });
    const resetPayload = JSON.stringify({ room: 2, context: null });

    const stream = new ReadableStream<Uint8Array>({
      start(ctrl) {
        ctrl.enqueue(encoder.encode(`event: room_context\ndata: {bad-json\n\n`));
        ctrl.enqueue(encoder.encode(`event: room_context\ndata: ${updatePayload}\n\n`));
        ctrl.enqueue(encoder.encode(`event: room_context\ndata: ${resetPayload}\n\n`));
        ctrl.close();
      },
    });

    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: () => Promise.resolve(new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } })),
    });

    await client.followRoomLive({
      room: 2,
      signal: controller.signal,
      retryMs: 5,
      onRoomContext: (evt) => {
        events.push(evt);
        if (events.length >= 2) controller.abort();
      },
    });

    expect(events).toEqual([
      {
        room: 2,
        context: {
          usedTokens: 14_388,
          maxTokens: 1_000_000,
          percent: 1,
          model: "gemini-pro-orchestrator-neon",
          estimated: false,
          updatedAt: "2026-12-03T11:40:00.000Z",
        },
      },
      { room: 2, context: null },
    ]);
  });
});

describe("OpenSecondApiClient P4 pools & provider preferences", () => {
  it("calls pools CRUD, failover history with query params, and preferences routes", async () => {
    const calls: Array<{ url: string; method: string; body?: string }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990/",
      accessToken: "tok-123",
      fetchImpl: (input, init) => {
        const url = urlString(input);
        const method = init?.method ?? "GET";
        calls.push({ url, method, ...(typeof init?.body === "string" ? { body: init.body } : {}) });
        if (url.includes("/api/pools/failover-history")) {
          return Promise.resolve(jsonResponse(200, { events: [], hasMore: false }));
        }
        if (url.includes("/api/providers/preferences")) {
          return Promise.resolve(jsonResponse(200, { favorites: [] }));
        }
        if (method === "DELETE") {
          return Promise.resolve(new Response(null, { status: 204 }));
        }
        if (url.endsWith("/api/pools") && method === "GET") {
          return Promise.resolve(jsonResponse(200, { pools: [] }));
        }
        return Promise.resolve(
          jsonResponse(200, {
            id: "claude-home",
            label: "Claude Home",
            continuationFamily: "claude",
            driver: "claude",
            enabled: true,
            defaultCooldownSecs: 3600,
            relinkOnFailover: true,
            members: [],
            updatedAt: "2026-12-11T00:00:00Z",
          }),
        );
      },
    });

    await client.getPools();
    await client.getPool("claude-home");
    const write = {
      label: "Claude Home",
      continuationFamily: "claude",
      driver: "claude",
      enabled: true,
      members: [{ instanceId: "primary", device: "Home (PC)", order: 0, enabled: true }],
    };
    await client.createPool(write);
    await client.updatePool("claude-home", write);
    await client.deletePool("claude-home");
    await client.getFailoverHistory({ pool: "claude-home", device: "Home (PC)", limit: 25, before: 99 });
    await client.getProviderPreferences();
    await client.saveProviderPreferences({ favorites: [{ instanceId: "primary", model: "claude-opus-5-5" }] });

    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET http://127.0.0.1:18990/api/pools",
      "GET http://127.0.0.1:18990/api/pools/claude-home",
      "POST http://127.0.0.1:18990/api/pools",
      "PUT http://127.0.0.1:18990/api/pools/claude-home",
      "DELETE http://127.0.0.1:18990/api/pools/claude-home",
      "GET http://127.0.0.1:18990/api/pools/failover-history?pool=claude-home&device=Home+%28PC%29&limit=25&before=99",
      "GET http://127.0.0.1:18990/api/providers/preferences",
      "PUT http://127.0.0.1:18990/api/providers/preferences",
    ]);
  });

  it("calls Spaces, Connections, Catalog, Suggestions, Requests, Inbound MCP, Chrome discovery, Engine Setup, and Onboarding routes", async () => {
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "tok-wave1",
      fetchImpl: (input, init) => {
        const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const method = (init?.method ?? "GET").toUpperCase();
        const body: unknown = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        calls.push({ method, url, body });
        if (url.endsWith("/api/connections/mcp") && method === "POST") {
          const isOauth = (body as { name?: string } | undefined)?.name === "linear";
          if (isOauth) {
            return Promise.resolve(
              new Response(
                JSON.stringify({
                  flowId: "fl-1",
                  connectionId: "mcp:linear",
                  authorizeUrl: "https://mcp.linear.app/auth",
                  state: "pending",
                  startedAt: "2026-12-20T10:00:00Z",
                  expiresAt: "2026-12-20T10:10:00Z",
                }),
                { status: 202, headers: { "Content-Type": "application/json" } },
              ),
            );
          }
          return Promise.resolve(
            new Response(
              JSON.stringify({
                id: "mcp:acme",
                kind: "mcp",
                connector: "mcp",
                label: "Acme",
                spaces: [1],
                state: "connected",
                auth: "connected",
                groups: [],
                actionsThisWeek: 0,
              }),
              { status: 201, headers: { "Content-Type": "application/json" } },
            ),
          );
        }
        if (method === "DELETE") {
          return Promise.resolve(new Response(null, { status: 204 }));
        }
        return Promise.resolve(
          new Response(JSON.stringify({ ok: true }), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      },
    });

    await client.listSpaces();
    await client.listConnections({ space: 2, kind: "app" });
    await client.getConnection("gmail:work");
    await client.patchConnection("gmail:work", { paused: true, groups: { read: "allow" } });
    await client.deleteConnection("gmail:work");
    await client.getConnectionActivity("gmail:work", { before: 42 });
    await client.getConnectionDependencies("gmail:work");
    await client.reauthConnection("gmail:work");
    await client.startOAuthConnection({ connector: "gmail", label: "Work", spaces: [2], send: true });
    await client.getConnectionFlow("fl-1");
    await client.probeMcpServer({ url: "https://mcp.acme.dev/mcp" });
    const ready = await client.addMcpConnection({ url: "https://mcp.acme.dev/mcp", name: "acme", apiKey: "secret-k" });
    const oauth = await client.addMcpConnection({ url: "https://mcp.linear.app/mcp", name: "linear" });
    await client.connectImap({ preset: "fastmail", username: "me@example.com", appPassword: "pw", spaces: [1] });
    await client.getConnectionsCatalog({ category: "mail_calendar", q: "inbox", space: 2 });
    await client.getConnectionsSuggestions({ space: 2 });
    await client.listConnectorRequests();
    await client.createConnectorRequest({ name: "Todoist", url: "https://todoist.com" });
    await client.deleteConnectorRequest(7);
    await client.listInboundClients();
    await client.createInboundClient({ name: "Desk AI", spaces: [1], scopes: ["mcp:read"] });
    await client.revokeInboundClient(3);
    await client.getInboundMemoryConfig();
    await client.updateInboundMemoryConfig({ externalMemoryEnabled: true, allowedSpaces: [2] });
    await client.listDiscoveredChromeProfiles();
    await client.startEngineSetup("laptop", { engine: "codex", spaces: [2] });
    await client.getOnboarding();
    await client.seedOnboarding();
    await client.openOnboardingStep("connect_apps");
    await client.applyOnboardingStepAction("memory", "ack");
    await client.dismissOnboarding();

    expect(ready).toMatchObject({ kind: "ready", connection: { id: "mcp:acme" } });
    expect(oauth).toMatchObject({ kind: "sign_in", flow: { flowId: "fl-1", connectionId: "mcp:linear" } });
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET http://127.0.0.1:18990/api/spaces",
      "GET http://127.0.0.1:18990/api/connections?space=2&kind=app",
      "GET http://127.0.0.1:18990/api/connections/gmail%3Awork",
      "PATCH http://127.0.0.1:18990/api/connections/gmail%3Awork",
      "DELETE http://127.0.0.1:18990/api/connections/gmail%3Awork",
      "GET http://127.0.0.1:18990/api/connections/gmail%3Awork/activity?before=42",
      "GET http://127.0.0.1:18990/api/connections/gmail%3Awork/dependencies",
      "POST http://127.0.0.1:18990/api/connections/gmail%3Awork/reauth",
      "POST http://127.0.0.1:18990/api/connections/oauth/start",
      "GET http://127.0.0.1:18990/api/connections/flows/fl-1",
      "POST http://127.0.0.1:18990/api/connections/mcp/probe",
      "POST http://127.0.0.1:18990/api/connections/mcp",
      "POST http://127.0.0.1:18990/api/connections/mcp",
      "POST http://127.0.0.1:18990/api/connections/imap",
      "GET http://127.0.0.1:18990/api/connections/catalog?category=mail_calendar&q=inbox&space=2",
      "GET http://127.0.0.1:18990/api/connections/suggestions?space=2",
      "GET http://127.0.0.1:18990/api/connections/requests",
      "POST http://127.0.0.1:18990/api/connections/requests",
      "DELETE http://127.0.0.1:18990/api/connections/requests/7",
      "GET http://127.0.0.1:18990/api/connections/inbound",
      "POST http://127.0.0.1:18990/api/connections/inbound",
      "DELETE http://127.0.0.1:18990/api/connections/inbound/3",
      "GET http://127.0.0.1:18990/api/connections/inbound/memory",
      "PUT http://127.0.0.1:18990/api/connections/inbound/memory",
      "GET http://127.0.0.1:18990/api/chrome/discovered",
      "POST http://127.0.0.1:18990/api/runners/laptop/setup-engine",
      "GET http://127.0.0.1:18990/api/onboarding",
      "POST http://127.0.0.1:18990/api/onboarding/seed",
      "POST http://127.0.0.1:18990/api/onboarding/steps/connect_apps/open",
      "POST http://127.0.0.1:18990/api/onboarding/steps/memory",
      "POST http://127.0.0.1:18990/api/onboarding/dismiss",
    ]);
    expect(calls[23]?.body).toEqual({ externalMemoryEnabled: true, allowedSpaces: [2] });
    expect(calls[25]?.body).toEqual({ engine: "codex", spaces: [2] });
  });

  it("delivers onboarding_changed SSE frames to onOnboardingChanged", async () => {
    const controller = new AbortController();
    const events: unknown[] = [];
    const encoder = new TextEncoder();
    const payload = JSON.stringify({
      stage: "new",
      doneCount: 2,
      totalCount: 9,
      requiredDoneCount: 2,
      requiredTotalCount: 7,
      nextStepId: "first_task",
      dismissed: false,
      completed: false,
      changedSteps: ["connect_apps"],
      emittedAt: "2026-12-20T12:00:00Z",
    });
    const stream = new ReadableStream<Uint8Array>({
      start(ctrl) {
        ctrl.enqueue(encoder.encode(`event: onboarding_changed\ndata: ${payload}\n\n`));
        ctrl.close();
      },
    });
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: () => Promise.resolve(new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } })),
    });
    await client.followRoomLive({
      room: 1,
      signal: controller.signal,
      retryMs: 5,
      onOnboardingChanged: (evt) => {
        events.push(evt);
        controller.abort();
      },
    });
    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ doneCount: 2, nextStepId: "first_task", changedSteps: ["connect_apps"] });
  });

  it("wires Wave 2 spaces, scoped channels/agents, tasks, goals compass, and compute endpoints", async () => {
    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        const body: unknown = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        calls.push({ method: init?.method ?? "GET", url: `${u.pathname}${u.search}`, body });
        const reply =
          u.pathname === "/api/tasks" && (!init?.method || init.method === "GET")
            ? { tasks: [] }
            : u.pathname === "/api/agents"
              ? { agents: [] }
              : u.pathname === "/api/goals/compass"
                ? { goals: [], nudges: [], weekStart: "2026-12-14T00:00:00Z" }
                : u.pathname.endsWith("/links")
                  ? { goalId: 1, links: [] }
                  : u.pathname === "/api/compute/policies"
                    ? { policies: [] }
                    : {};
        return Promise.resolve(new Response(JSON.stringify(reply), { status: 200, headers: { "Content-Type": "application/json" } }));
      },
    });

    await client.createChannel({ name: "ops", spaceId: 2, visibility: "private", agents: [{ agent: "main", mode: "active" }] });
    await client.setRoomRoster(12, { agents: [{ agent: "main", mode: "listen" }] });
    await client.listAgents({ space: 2, includeGuests: false });
    await client.listTasks({ owner: "owner", spaceId: 2, channelId: 12 });
    await client.createTask({ title: "Wire Wave 2", spaceId: 2, channelId: 12 });
    await client.patchTask(77, { title: "Updated", spaceId: 2, channelId: 12 });
    await client.getGoalsCompass();
    await client.patchGoal(1, { title: "Ship Desktop", deadline: "2026-12-31" });
    await client.getGoalLinks(1);
    await client.addGoalLink(1, { targetKind: "space", targetId: "2" });
    await client.putGoalLinks(1, [{ targetKind: "channel", targetId: "12" }]);
    await client.deleteGoalLink(1, { targetKind: "space", targetId: "2" });
    await client.snoozeGoalNudge(1, { until: "2026-12-27" });
    await client.listComputePolicies();
    await client.previewCompute({ spaceId: 2, actor: { kind: "task_worker", profile: "coding", taskId: 77 } });
    await client.getSpaceCompute(2);
    await client.putSpaceCompute(2, { grants: [{ device: "server", instanceId: "acc1" }] });
    await client.getAgentBrain("main");
    await client.putAgentBrain("main", { policyId: "default" });

    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "POST /api/channels",
      "PUT /api/rooms/12/roster",
      "GET /api/agents?space=2&includeGuests=false",
      "GET /api/tasks?q=&owner=owner&spaceId=2&channelId=12",
      "POST /api/tasks",
      "PATCH /api/tasks/77",
      "GET /api/goals/compass",
      "PATCH /api/goals/1",
      "GET /api/goals/1/links",
      "POST /api/goals/1/links",
      "PUT /api/goals/1/links",
      "DELETE /api/goals/1/links?targetKind=space&targetId=2",
      "POST /api/goals/1/nudge/snooze",
      "GET /api/compute/policies",
      "POST /api/compute/preview",
      "GET /api/spaces/2/compute",
      "PUT /api/spaces/2/compute",
      "GET /api/agents/main/brain",
      "PUT /api/agents/main/brain",
    ]);
    expect(calls[0]?.body).toMatchObject({ name: "ops", spaceId: 2 });
    expect(calls[4]?.body).toMatchObject({ title: "Wire Wave 2", spaceId: 2, channelId: 12 });
    expect(calls[5]?.body).toMatchObject({ spaceId: 2, channelId: 12 });
  });

  it("migrates task renames and title-only patches onto canonical PATCH /api/threads/{id} with legacy fallback", async () => {
    const makeDetail = (title: string) => ({
      id: 42,
      handle: "thread-42",
      title,
      spaceId: 1,
      channelId: 2,
      status: "active",
      activity: "idle",
      threadGroup: "idle",
      threadState: "ready",
      surface: "home_direct",
      statusLabel: "Ready",
      statusSummary: "Ready",
      createdAt: "2026-12-22T10:00:00Z",
      updatedAt: "2026-12-22T10:05:00Z",
      messages: [],
      earlier: false,
      work: {
        taskId: 77,
        key: "E-77",
        owner: "assistant",
        taskStatus: "todo",
        priority: 0,
        today: false,
      },
    });

    const calls: Array<{ method: string; url: string; body?: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        const body: unknown = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
        calls.push({ method: init?.method ?? "GET", url: `${u.pathname}${u.search}`, body });
        return Promise.resolve(
          new Response(JSON.stringify(makeDetail((body as { title?: string } | undefined)?.title ?? "")), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
        );
      },
    });

    await expect(client.renameTask(77, "Renamed")).resolves.toMatchObject({ id: 77, title: "Renamed", threadRoom: 42 });
    await expect(client.renameTask(77, "Room rename", 42)).resolves.toMatchObject({ id: 77, title: "Room rename", threadRoom: 42 });
    await expect(client.patchTask(77, { title: "Title only" })).resolves.toMatchObject({ id: 77, title: "Title only", threadRoom: 42 });
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "PATCH /api/threads/task%3A77",
      "PATCH /api/threads/42",
      "PATCH /api/threads/task%3A77",
    ]);

    for (const status of [404, 405, 501]) {
      const fallbackCalls: string[] = [];
      const older = new OpenSecondApiClient({
        baseUrl: "http://127.0.0.1:18990",
        fetchImpl: (input, init) => {
          const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
          fallbackCalls.push(`${init?.method ?? "GET"} ${u.pathname}`);
          if (u.pathname.startsWith("/api/threads/")) {
            return Promise.resolve(
              new Response(JSON.stringify({ error: "unsupported" }), { status, headers: { "Content-Type": "application/json" } }),
            );
          }
          return Promise.resolve(
            new Response(
              JSON.stringify({
                id: 77,
                key: "E-77",
                title: "Fallback",
                owner: "assistant",
                status: "todo",
                priority: 0,
                today: false,
                updated: "",
              }),
              {
                status: 200,
                headers: { "Content-Type": "application/json" },
              },
            ),
          );
        },
      });
      await expect(older.renameTask(77, "Fallback")).resolves.toMatchObject({ id: 77, title: "Fallback" });
      expect(fallbackCalls).toEqual(["PATCH /api/threads/task%3A77", "PATCH /api/tasks/77"]);
    }

    const badCalls: string[] = [];
    const strict = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        badCalls.push(`${init?.method ?? "GET"} ${u.pathname}`);
        return Promise.resolve(
          new Response(JSON.stringify({ error: "invalid title" }), { status: 400, headers: { "Content-Type": "application/json" } }),
        );
      },
    });
    await expect(strict.renameTask(77, "")).rejects.toMatchObject({ status: 400 });
    expect(badCalls).toEqual(["PATCH /api/threads/task%3A77"]);
  });

  it("delivers goals SSE frames to onGoals", async () => {
    const controller = new AbortController();
    const events: unknown[] = [];
    const encoder = new TextEncoder();
    const stream = new ReadableStream<Uint8Array>({
      start(ctrl) {
        ctrl.enqueue(encoder.encode(`event: goals\ndata: ${JSON.stringify({ goalId: 7, change: "links" })}\n\n`));
        ctrl.close();
      },
    });
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: () => Promise.resolve(new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } })),
    });
    await client.followRoomLive({
      room: 1,
      signal: controller.signal,
      retryMs: 5,
      onGoals: (evt) => {
        events.push(evt);
        controller.abort();
      },
    });
    expect(events).toEqual([{ goalId: 7, change: "links" }]);
  });

  it("extracts ApiError.code and calls Wave 3 guest, facts, memory, perceive, and wake endpoints", async () => {
    const calls: string[] = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        calls.push(`${init?.method ?? "GET"} ${u.pathname}${u.search}`);
        if (u.pathname === "/api/compute/policies/busy" && init?.method === "DELETE") {
          return Promise.resolve(
            new Response(JSON.stringify({ error: "Policy in use", code: "policy_in_use" }), {
              status: 409,
              headers: { "Content-Type": "application/json" },
            }),
          );
        }
        return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "Content-Type": "application/json" } }));
      },
    });

    await expect(client.deleteComputePolicy("busy")).rejects.toSatisfy(
      (err: unknown) => err instanceof ApiError && err.status === 409 && apiErrorCode(err) === "policy_in_use",
    );
    await client.inviteRoomGuest(20, { agent: "northwind-liaison", mode: "mention" });
    await client.getFacts({ spaceId: 2 });
    await client.listAgents({ space: 2, principalKind: "external_principal", includeGuests: true, includeDisabled: true });
    await client.getMemoryProfile({ project: "core", spaceId: 2, persistSnapshot: false });
    await client.searchMemoryRecall({ query: "raft", spaceId: 2, limit: 5 });
    await client.mutateMemoryCue({ action: "upsert", title: "Note", content: "Body", spaceId: 2, shared: false });
    await client.getMemoryObservations({ kind: "turn_observed", limit: 10 });
    await client.getMemoryGrounding({ factId: "prefs/editor", status: "grounded", limit: 20 });
    await client.getMemoryRevisions({ outcome: "superseded", limit: 20 });
    await client.resolveMemoryConflict({ conflictId: "cf-1", winningClaimId: "cl-1" });
    await client.getMemoryGraph({ spaceId: 2, conceptId: "systems/raft", maxHops: 2 });
    await client.upsertMemoryGraphLink({ fromConceptId: "a", toConceptId: "b", kind: "requires", spaceId: 2 });
    await client.getMemoryRetention({ spaceId: 2, belowThreshold: true, health: "due", limit: 20 });
    await client.reviewMemoryRetention("fact:prefs/editor", { outcome: "good", spaceId: 2 });
    await client.probePerceivePlugin();
    await client.reloadPerceiveCalibration({ resetOnlinePlatt: true });
    await client.getPerceiveDecisions({ roomId: 1, limit: 10 });
    await client.analyzePerceive({ roomId: 1, text: "hello" });
    await client.submitPerceiveFeedback({ roomId: 1, decisionId: "dec:1", wasCorrect: true });
    await client.getPerceiveGrammar();
    await client.getWakeSummary({ days: 7 });
    await client.getWakeReceipts({ days: 7, limit: 50 });
    await client.getWakeFit({ days: 7 });
    await client.applyWakeFit({ days: 7, minSamples: 20 });
    await client.updateWakeConfig({ mode: "active", baseCost: 1.5 });
    await client.deleteRoom(12);

    expect(calls).toEqual([
      "DELETE /api/compute/policies/busy",
      "POST /api/rooms/20/guests",
      "GET /api/facts?spaceId=2",
      "GET /api/agents?space=2&principalKind=external_principal&includeGuests=true&includeDisabled=true",
      "GET /api/plugins/memory/profile?project=core&spaceId=2&persistSnapshot=false",
      "POST /api/plugins/memory/search",
      "POST /api/plugins/memory/cues",
      "GET /api/plugins/memory/observations?kind=turn_observed&limit=10",
      "GET /api/plugins/memory/grounding?factId=prefs%2Feditor&status=grounded&limit=20",
      "GET /api/plugins/memory/revisions?outcome=superseded&limit=20",
      "POST /api/plugins/memory/conflicts/resolve",
      "GET /api/plugins/memory/graph?spaceId=2&conceptId=systems%2Fraft&maxHops=2",
      "POST /api/plugins/memory/graph/links",
      "GET /api/plugins/memory/retention?spaceId=2&belowThreshold=true&health=due&limit=20",
      "POST /api/plugins/memory/retention/fact%3Aprefs%2Feditor/review",
      "GET /api/plugins/perceive/probe",
      "POST /api/plugins/perceive/calibration/reload",
      "GET /api/plugins/perceive/decisions?roomId=1&limit=10",
      "POST /api/plugins/perceive/analyze",
      "POST /api/plugins/perceive/feedback",
      "GET /api/plugins/perceive/grammar",
      "GET /api/plugins/wake/summary?days=7",
      "GET /api/plugins/wake/receipts?days=7&limit=50",
      "GET /api/plugins/wake/fit?days=7",
      "POST /api/plugins/wake/fit/apply",
      "POST /api/plugins/wake/config",
      "DELETE /api/rooms/12",
    ]);
  });

  it("handles Wave 4 workspace transfer, restore headers, handover, and migration SSE streams", async () => {
    const encoder = new TextEncoder();
    const seen: { method: string; path: string; headers: Headers }[] = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "dev-tok",
      fetchImpl: (input, init) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        const method = init?.method ?? "GET";
        const headers = new Headers(init?.headers);
        seen.push({ method, path: u.pathname, headers });
        if (u.pathname === "/api/workspace/export") {
          return Promise.resolve(
            new Response(new Uint8Array([1, 2, 3, 4]), {
              status: 200,
              headers: {
                "Content-Type": "application/octet-stream",
                "x-workspace-fingerprint": "0123456789abcdef",
              },
            }),
          );
        }
        if (u.pathname === "/api/workspace/restore") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                restored: true,
                machineKeyRestored: true,
                restartRequired: true,
                manifest: {
                  formatVersion: 1,
                  createdAt: "2026-12-20T12:00:00Z",
                  includesMachineKey: true,
                  entries: [{ path: "opensecond.db", size: 4, sha256: "aaaa" }],
                  totalBytes: 4,
                  sha256: "bbbb",
                },
              }),
              { status: 200, headers: { "Content-Type": "application/json" } },
            ),
          );
        }
        if (u.pathname === "/api/workspace/migrations/mig_1/events") {
          const stream = new ReadableStream<Uint8Array>({
            start(ctrl) {
              ctrl.enqueue(
                encoder.encode(
                  `event: migration\ndata: ${JSON.stringify({
                    id: "mig_1",
                    seq: 1,
                    phase: "preparing",
                    bytesTransferred: 0,
                    message: "Preparing",
                    timestamp: "2026-12-20T12:00:00Z",
                  })}\n\n`,
                ),
              );
              ctrl.enqueue(
                encoder.encode(
                  `event: migration\ndata: ${JSON.stringify({
                    id: "mig_1",
                    seq: 1,
                    phase: "preparing",
                    bytesTransferred: 0,
                    message: "Duplicate",
                    timestamp: "2026-12-20T12:00:00Z",
                  })}\n\n`,
                ),
              );
              ctrl.enqueue(
                encoder.encode(
                  `event: migration\ndata: ${JSON.stringify({
                    id: "mig_1",
                    seq: 2,
                    phase: "completed",
                    bytesTransferred: 4096,
                    totalBytes: 4096,
                    message: "Done",
                    timestamp: "2026-12-20T12:00:02Z",
                  })}\n\n`,
                ),
              );
              ctrl.close();
            },
          });
          return Promise.resolve(new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } }));
        }
        return Promise.resolve(
          new Response(JSON.stringify({ id: "mig_1" }), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      },
    });

    await client.createWorkspaceTransferCode({ ttlSeconds: 600, includeMachineKey: true });
    const exported = await client.exportWorkspaceBundle({ transferKey: "key-b64url" });
    expect(exported.fingerprint).toBe("0123456789abcdef");
    expect(exported.blob.size).toBe(4);

    const restored = await client.restoreWorkspaceBundle(new Uint8Array([1, 2, 3, 4]), {
      transferKey: "key-b64url",
      restoreMachineKey: true,
    });
    expect(restored.restored).toBe(true);
    const restoreCall = seen.find((c) => c.path === "/api/workspace/restore");
    expect(restoreCall?.headers.get("x-workspace-transfer-key")).toBe("key-b64url");
    expect(restoreCall?.headers.get("x-workspace-restore-machine-key")).toBe("true");

    await client.workspaceHandover({
      action: "sign",
      token: "tok-handover",
      targetPublicKey: "pk-target",
      time: 1700000000000,
    });
    await client.startWorkspaceMigration({ code: "oswt_demo_1234", sourceUrl: "https://src.example.com", promotePrimary: true });
    await client.getWorkspaceMigration("mig_1");

    const phases: string[] = [];
    const ctrl = new AbortController();
    await client.followWorkspaceMigration("mig_1", {
      signal: ctrl.signal,
      retryMs: 5,
      onEvent: (ev) => phases.push(ev.phase),
    });
    expect(phases).toEqual(["preparing", "completed"]);
    expect(seen.map((c) => `${c.method} ${c.path}`)).toEqual([
      "POST /api/workspace/transfer-code",
      "POST /api/workspace/export",
      "POST /api/workspace/restore",
      "POST /api/workspace/handover",
      "POST /api/workspace/migrations",
      "GET /api/workspace/migrations/mig_1",
      "GET /api/workspace/migrations/mig_1/events",
    ]);
  });

  it("handles Wave 4 cloud provisioner CRUD, token header, provision SSE stream, and /api/live provision frames", async () => {
    const encoder = new TextEncoder();
    const seen: { method: string; path: string; headers: Headers }[] = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "dev-tok",
      fetchImpl: (input, init) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        seen.push({ method: init?.method ?? "GET", path: u.pathname, headers: new Headers(init?.headers) });
        if (u.pathname === "/api/provisioning/runs/prov_1/events" || u.pathname === "/api/live") {
          const stream = new ReadableStream<Uint8Array>({
            start(ctrl) {
              ctrl.enqueue(
                encoder.encode(
                  `event: provision\ndata: ${JSON.stringify({
                    runId: "prov_1",
                    sequence: 0,
                    stage: "creating_server",
                    elapsedMs: 100,
                    event: { kind: "entered" },
                    timestamp: "2026-12-20T12:00:00Z",
                  })}\n\n`,
                ),
              );
              ctrl.enqueue(
                encoder.encode(
                  `event: provision\ndata: ${JSON.stringify({
                    runId: "prov_1",
                    sequence: 1,
                    stage: "ready",
                    elapsedMs: 5000,
                    serverId: "42",
                    ipv4: "198.51.100.10",
                    event: { kind: "entered" },
                    timestamp: "2026-12-20T12:00:05Z",
                  })}\n\n`,
                ),
              );
              ctrl.close();
            },
          });
          return Promise.resolve(new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } }));
        }
        return Promise.resolve(
          new Response(JSON.stringify({ id: "prov_1", deleted: true }), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      },
    });

    await client.getProvisionProviders();
    await client.renderProvisionTemplate({ provider: "generic_linux", joinPrimary: true });
    await client.startProvisionRun({
      provider: "hetzner",
      apiToken: "tok-test-hetzner",
      region: "ash",
      size: "cpx21",
      hostname: "os-1",
      sshPublicKeys: ["ssh-ed25519 AAAA user@host"],
    });
    await client.listProvisionRuns();
    await client.getProvisionRun("prov_1");
    await client.destroyProvisionRun("prov_1", { apiToken: "tok-test-hetzner" });
    await client.deleteProvisionRun("prov_1", { apiToken: "tok-test-hetzner" });
    expect(seen.find((c) => c.method === "DELETE")?.headers.get("x-provider-api-token")).toBe("tok-test-hetzner");

    const stages: string[] = [];
    const ctrl = new AbortController();
    await client.followProvisionRun("prov_1", {
      signal: ctrl.signal,
      retryMs: 5,
      onEvent: (ev) => stages.push(ev.stage),
    });
    expect(stages).toEqual(["creating_server", "ready"]);

    const liveStages: string[] = [];
    const liveCtrl = new AbortController();
    await client.followRoomLive({
      room: 1,
      signal: liveCtrl.signal,
      retryMs: 5,
      onProvision: (ev) => {
        liveStages.push(ev.stage);
        if (ev.stage === "ready") liveCtrl.abort();
      },
    });
    expect(liveStages).toEqual(["creating_server", "ready"]);
  });

  it("reads, replaces, and patches per-connector multi-account routing rules", async () => {
    const calls: Array<{ method: string; path: string; body: unknown }> = [];
    const baseView = {
      connector: "gmail",
      priorityOrder: ["gmail:personal", "gmail:work"],
      replyUsesOriginal: true,
      projectDefaults: { kitchen: "gmail:work" },
      whenUnsure: "ask",
      updatedAt: "2026-12-20T12:00:00Z",
    };
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        const method = init?.method ?? "GET";
        const path = new URL(urlString(input)).pathname;
        const body = parseJsonBody(init?.body);
        calls.push({ method, path, body });
        if (method === "GET") return Promise.resolve(jsonResponse(200, baseView));
        if (method === "PUT") return Promise.resolve(jsonResponse(200, { ...baseView, ...(body as object) }));
        if (method === "PATCH") {
          return Promise.resolve(
            jsonResponse(200, {
              ...baseView,
              projectDefaults: { kitchen: "gmail:personal" },
            }),
          );
        }
        return Promise.resolve(jsonResponse(404, { error: "not found" }));
      },
    });

    const got = await client.getConnectorRouting("gmail");
    expect(got.priorityOrder).toEqual(["gmail:personal", "gmail:work"]);

    const put = await client.putConnectorRouting("gmail", {
      priorityOrder: ["gmail:work", "gmail:personal"],
      replyUsesOriginal: false,
      projectDefaults: { lisbon: "gmail:personal" },
      whenUnsure: "default",
    });
    expect(put.priorityOrder).toEqual(["gmail:work", "gmail:personal"]);

    const patched = await client.patchConnectorRouting("gmail", {
      setProjectDefaults: { kitchen: "gmail:personal" },
    });
    expect(patched.projectDefaults?.kitchen).toBe("gmail:personal");

    expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
      "GET /api/connections/connectors/gmail/routing",
      "PUT /api/connections/connectors/gmail/routing",
      "PATCH /api/connections/connectors/gmail/routing",
    ]);
  });

  it("sends delivery=streaming for direct chats and defaults to delivery=buffered on followRoomLive", async () => {
    const requestedUrls: URL[] = [];
    const encoder = new TextEncoder();
    const makeStream = () =>
      new ReadableStream<Uint8Array>({
        start(ctrl) {
          ctrl.enqueue(encoder.encode(`event: snapshot\ndata: {"seq":1,"live":null,"lanes":[]}\n\n`));
          ctrl.close();
        },
      });
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input) => {
        requestedUrls.push(new URL(urlString(input)));
        return Promise.resolve(new Response(makeStream(), { status: 200, headers: { "Content-Type": "text/event-stream" } }));
      },
    });

    const directCtrl = new AbortController();
    await client.followRoomLive({
      room: 1,
      delivery: LIVE_DELIVERY_STREAMING,
      signal: directCtrl.signal,
      retryMs: 5,
      onStreamEvent: () => directCtrl.abort(),
    });

    const groupCtrl = new AbortController();
    await client.followRoomLive({
      room: 5,
      signal: groupCtrl.signal,
      retryMs: 5,
      onStreamEvent: () => groupCtrl.abort(),
    });

    expect(requestedUrls[0]?.searchParams.get("v")).toBe("5");
    expect(requestedUrls[0]?.searchParams.get("delivery")).toBe(LIVE_DELIVERY_STREAMING);
    expect(requestedUrls[1]?.searchParams.get("v")).toBe("5");
    expect(requestedUrls[1]?.searchParams.get("delivery")).toBe(LIVE_DELIVERY_BUFFERED);

    const mockState = {
      rooms: [
        { id: 1, name: "Main", kind: "direct" },
        { id: 4, name: "Architect", kind: "direct" },
        { id: 9, name: "Engineering", kind: "ongoing" },
      ],
      agents: [{ id: "architect", name: "Architect", dmRoomId: 4, room: 4 }],
    } as never;
    expect(resolveRoomLiveDelivery(1, mockState)).toBe(LIVE_DELIVERY_STREAMING);
    expect(resolveRoomLiveDelivery(4, mockState)).toBe(LIVE_DELIVERY_STREAMING);
    expect(resolveRoomLiveDelivery(9, mockState)).toBe(LIVE_DELIVERY_BUFFERED);
    expect(resolveRoomLiveDelivery(1, null)).toBe(LIVE_DELIVERY_STREAMING);
    expect(resolveRoomLiveDelivery(9, null)).toBe(LIVE_DELIVERY_BUFFERED);
  });
});

describe("OpenSecondApiClient shared endpoint delegation (Wave 3C)", () => {
  it("delegates ops endpoints with query encoding and AbortSignal forwarding", async () => {
    const calls: Array<{ method: string; url: string; body: unknown; aborted: boolean; hasSignal: boolean }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "tok-3c",
      fetchImpl: (input, init) => {
        calls.push({
          method: init?.method ?? "GET",
          url: urlString(input),
          body: parseJsonBody(init?.body),
          hasSignal: init?.signal != null,
          aborted: Boolean(init?.signal?.aborted),
        });
        return Promise.resolve(jsonResponse(200, { ok: true }));
      },
    });
    const ctrl = new AbortController();

    await client.opsConfig(ctrl.signal);
    await client.setOpsConfig({ targetRoomId: 9 });
    await client.opsReportPreview(42, ctrl.signal);
    await client.listOpsReports();
    await client.listOpsReports({ limit: 20, messageId: 42 }, ctrl.signal);
    await client.reportMessageToOps({ messageId: 42, note: "Timeout", includeContext: true, previewDigest: "cd".repeat(32) });
    await client.updateOpsReportStatus(11, { status: "investigating", pickedUpBy: "ops" });

    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      "GET http://127.0.0.1:18990/api/plugins/ops/config",
      "PUT http://127.0.0.1:18990/api/plugins/ops/config",
      "GET http://127.0.0.1:18990/api/plugins/ops/preview/42",
      "GET http://127.0.0.1:18990/api/plugins/ops/reports",
      "GET http://127.0.0.1:18990/api/plugins/ops/reports?limit=20&messageId=42",
      "POST http://127.0.0.1:18990/api/plugins/ops/reports",
      "PATCH http://127.0.0.1:18990/api/plugins/ops/reports/11",
    ]);
    expect(calls[1]?.body).toEqual({ targetRoomId: 9 });
    expect(calls[5]?.body).toEqual({ messageId: 42, note: "Timeout", includeContext: true, previewDigest: "cd".repeat(32) });
    expect(calls[6]?.body).toEqual({ status: "investigating", pickedUpBy: "ops" });
    expect(calls.every((c) => c.hasSignal && !c.aborted)).toBe(true);
  });

  it("delegates issues endpoints with default body, AbortSignal, and 30s mutation timeouts", async () => {
    const calls: Array<{ method: string; url: string; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        calls.push({ method: init?.method ?? "GET", url: urlString(input), body: parseJsonBody(init?.body) });
        return Promise.resolve(jsonResponse(200, { ok: true }));
      },
    });
    const ctrl = new AbortController();

    await client.ensureIssuesChannel();
    await client.ensureIssuesChannel({ spaceId: 2 });
    await client.checkIssueDuplicate({ text: "Login fails", spaceId: 2 }, ctrl.signal);
    await client.trackIssue({ messageId: 88, text: "Login fails", spaceId: 2, forceNew: false });
    await client.resolveIssueDuplicate({ messageId: 88, action: "merge" });

    expect(calls).toEqual([
      { method: "POST", url: "http://127.0.0.1:18990/api/issues/channel", body: {} },
      { method: "POST", url: "http://127.0.0.1:18990/api/issues/channel", body: { spaceId: 2 } },
      { method: "POST", url: "http://127.0.0.1:18990/api/issues/check-duplicate", body: { text: "Login fails", spaceId: 2 } },
      {
        method: "POST",
        url: "http://127.0.0.1:18990/api/issues/track",
        body: { messageId: 88, text: "Login fails", spaceId: 2, forceNew: false },
      },
      { method: "POST", url: "http://127.0.0.1:18990/api/issues/resolve-duplicate", body: { messageId: 88, action: "merge" } },
    ]);

    vi.useFakeTimers();
    try {
      const slowClient = new OpenSecondApiClient({
        baseUrl: "http://127.0.0.1:18990",
        fetchImpl: (_input, init) =>
          new Promise<Response>((_resolve, reject) => {
            init?.signal?.addEventListener("abort", () => reject(new Error(String(init.signal?.reason ?? "aborted"))), { once: true });
          }),
      });

      let trackSettled = false;
      const trackPromise = slowClient.trackIssue({ messageId: 88, text: "Login fails", spaceId: 2, forceNew: false }).then(
        () => {
          trackSettled = true;
        },
        (err: unknown) => {
          trackSettled = true;
          throw err;
        },
      );
      const trackExpect = expect(trackPromise).rejects.toMatchObject({ name: "TimeoutAbortError" });
      await vi.advanceTimersByTimeAsync(25_000);
      expect(trackSettled).toBe(false);
      await vi.advanceTimersByTimeAsync(5_000);
      await trackExpect;

      let resolveSettled = false;
      const resolvePromise = slowClient.resolveIssueDuplicate({ messageId: 88, action: "merge" }).then(
        () => {
          resolveSettled = true;
        },
        (err: unknown) => {
          resolveSettled = true;
          throw err;
        },
      );
      const resolveExpect = expect(resolvePromise).rejects.toMatchObject({ name: "TimeoutAbortError" });
      await vi.advanceTimersByTimeAsync(25_000);
      expect(resolveSettled).toBe(false);
      await vi.advanceTimersByTimeAsync(5_000);
      await resolveExpect;
    } finally {
      vi.useRealTimers();
    }
  });

  it("delegates approvals endpoints and unwraps envelopes with optional reason handling", async () => {
    const approval = {
      id: 7,
      agent: "client-a",
      agentName: "Example helper",
      kind: "post",
      target: "blog",
      summary: "Post",
      text: "Body",
      payloadHash: "ab".repeat(32),
      approver: "owner",
      waitsOnOwner: true,
      state: "pending",
      createdAt: "2026-12-27T10:00:00.000Z",
    };
    const calls: Array<{ method: string; url: string; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        const url = urlString(input);
        calls.push({ method: init?.method ?? "GET", url, body: parseJsonBody(init?.body) });
        if (url.startsWith("http://127.0.0.1:18990/api/approvals?") || url === "http://127.0.0.1:18990/api/approvals") {
          return Promise.resolve(jsonResponse(200, { approvals: [approval] }));
        }
        return Promise.resolve(jsonResponse(200, { approval }));
      },
    });
    const ctrl = new AbortController();
    const hash = "ab".repeat(32);

    expect(await client.listApprovals({ state: "pending", agent: "client-a" }, ctrl.signal)).toEqual([approval]);
    expect(await client.getApproval(7, ctrl.signal)).toEqual(approval);
    expect(await client.decideApproval(7, "approve", hash)).toEqual(approval);
    expect(await client.decideApproval(7, "reject", hash, "")).toEqual(approval);
    expect(await client.decideApproval(7, "reject", hash, "Not now")).toEqual(approval);
    expect(await client.withdrawApproval(7)).toEqual(approval);
    expect(await client.withdrawApproval(7, "Asked twice")).toEqual(approval);

    expect(calls).toEqual([
      { method: "GET", url: "http://127.0.0.1:18990/api/approvals?state=pending&agent=client-a", body: undefined },
      { method: "GET", url: "http://127.0.0.1:18990/api/approvals/7", body: undefined },
      { method: "POST", url: "http://127.0.0.1:18990/api/approvals/7/decision", body: { decision: "approve", payloadHash: hash } },
      { method: "POST", url: "http://127.0.0.1:18990/api/approvals/7/decision", body: { decision: "reject", payloadHash: hash } },
      {
        method: "POST",
        url: "http://127.0.0.1:18990/api/approvals/7/decision",
        body: { decision: "reject", payloadHash: hash, reason: "Not now" },
      },
      { method: "POST", url: "http://127.0.0.1:18990/api/approvals/7/withdraw", body: {} },
      { method: "POST", url: "http://127.0.0.1:18990/api/approvals/7/withdraw", body: { reason: "Asked twice" } },
    ]);
  });

  it("delegates spaces endpoints and preserves Desktop ApiError codes and AbortSignal cancellation", async () => {
    const calls: Array<{ method: string; url: string; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (input, init) => {
        const url = urlString(input);
        const method = init?.method ?? "GET";
        calls.push({ method, url, body: parseJsonBody(init?.body) });
        if (method === "DELETE") {
          return Promise.resolve(new Response(null, { status: 204 }));
        }
        if (method === "PUT" && url.endsWith("/api/spaces/2/compute")) {
          return Promise.resolve(jsonResponse(403, { error: "Denied", code: "space_compute_denied" }));
        }
        return Promise.resolve(jsonResponse(200, { ok: true }));
      },
    });

    await client.listSpaces();
    await client.createSpace({ name: "Work", slug: "work" });
    await client.patchSpace(2, { name: "Engineering", description: "" });
    expect(await client.deleteSpace(2)).toBeUndefined();
    await client.getSpaceCompute(2);

    await expect(client.putSpaceCompute(2, { grants: [{ device: "server", instanceId: "acc1" }] })).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof ApiError && err.status === 403 && err.message === "Denied" && apiErrorCode(err) === "space_compute_denied",
    );

    const abortCtrl = new AbortController();
    const abortErr = new Error("caller aborted");
    const abortingClient = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (_input, init) =>
        new Promise<Response>((_resolve, reject) => {
          init?.signal?.addEventListener(
            "abort",
            () => reject(init.signal?.reason instanceof Error ? init.signal.reason : new Error("aborted")),
            { once: true },
          );
          abortCtrl.abort(abortErr);
        }),
    });
    await expect(abortingClient.opsConfig(abortCtrl.signal)).rejects.toBe(abortErr);

    expect(calls.slice(0, 6)).toEqual([
      { method: "GET", url: "http://127.0.0.1:18990/api/spaces", body: undefined },
      { method: "POST", url: "http://127.0.0.1:18990/api/spaces", body: { name: "Work", slug: "work" } },
      { method: "PATCH", url: "http://127.0.0.1:18990/api/spaces/2", body: { name: "Engineering", description: "" } },
      { method: "DELETE", url: "http://127.0.0.1:18990/api/spaces/2", body: undefined },
      { method: "GET", url: "http://127.0.0.1:18990/api/spaces/2/compute", body: undefined },
      {
        method: "PUT",
        url: "http://127.0.0.1:18990/api/spaces/2/compute",
        body: { grants: [{ device: "server", instanceId: "acc1" }] },
      },
    ]);
  });

  it("delegates Core 5 chat, threads, agents, providers, and sessions clients without changing Desktop signatures", async () => {
    const calls: Array<{ method: string; url: string; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "tok-2b",
      fetchImpl: (input, init) => {
        const url = urlString(input);
        const method = init?.method ?? "GET";
        calls.push({ method, url, body: parseJsonBody(init?.body) });
        const reply =
          url.includes("/api/agents?") || url.endsWith("/api/agents")
            ? { agents: [] }
            : url.includes("/api/runner/sessions") && method === "GET"
              ? { sessions: [] }
              : { ok: true };
        return Promise.resolve(jsonResponse(200, reply));
      },
    });
    const ctrl = new AbortController();

    await client.markSeen(3);
    await client.createThread({ title: "New thread", spaceId: 1 });
    await client.sendThreadMessage(9, { text: "hello", files: [] });
    await client.assignThread(9, { assigneeKind: "human" });
    await client.listThreadDelegations(9, ctrl.signal);
    await client.listAgents(ctrl.signal);
    await client.listAgents({ space: 2, includeGuests: false }, ctrl.signal);
    await client.getAcpRegistry({ q: "claude", device: "Home (PC)", limit: 5, refresh: true }, ctrl.signal);
    await client.installRegistryProvider("Home (PC)", { id: "claude" } as Parameters<typeof client.installRegistryProvider>[1]);
    await client.updateRegistryProvider("Home (PC)", "inst-1", { version: "1.0.0" });
    await client.listSessions({ room: 3, direct: true });
    await client.sessionTranscript("sess/1", { after: 10, limit: 20, agent: "main" });
    await client.sendToSession("sess/1", "ping", [{ name: "a.txt", url: "/u/a.txt", kind: "file" }]);
    await client.trackSession("sess/1", { title: "Track" });
    await client.listFolders("mac-1", "/tmp");
    await client.listBranches("mac-1", "/repo");

    expect(calls.map((c) => `${c.method} ${c.url.replace("http://127.0.0.1:18990", "")}`)).toEqual([
      "POST /api/seen",
      "POST /api/threads",
      "POST /api/threads/9/messages",
      "POST /api/threads/9/assign",
      "GET /api/threads/9/delegations",
      "GET /api/agents",
      "GET /api/agents?space=2&includeGuests=false",
      "GET /api/acp-registry?q=claude&device=Home+%28PC%29&limit=5&refresh=true",
      "POST /api/providers/Home%20(PC)/registry",
      "POST /api/providers/Home%20(PC)/inst-1/update",
      "GET /api/runner/sessions?room=3&direct=1",
      "GET /api/runner/sessions/sess%2F1/transcript?after=10&limit=20&agent=main",
      "POST /api/runner/sessions/sess%2F1/send",
      "POST /api/runner/sessions/sess%2F1/track",
      "GET /api/runner/folders?machine=mac-1&path=%2Ftmp",
      "GET /api/runner/branches?machine=mac-1&cwd=%2Frepo",
    ]);
    expect(calls[12]?.body).toEqual({ text: "ping", files: [{ name: "a.txt", url: "/u/a.txt", kind: "file", path: "" }] });
  });

  it("delegates auth and theme endpoints with exact paths, bodies, and AbortSignal forwarding", async () => {
    const calls: Array<{ method: string; url: string; body: unknown; signal?: AbortSignal | null }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "tok-auth",
      fetchImpl: (input, init) => {
        calls.push({
          method: init?.method ?? "GET",
          url: urlString(input),
          body: parseJsonBody(init?.body),
          signal: init?.signal,
        });
        return Promise.resolve(jsonResponse(200, { ok: true }));
      },
    });
    const ctrl = new AbortController();

    await client.health(ctrl.signal);
    await client.linkStatement({ account: "acct-1", relayDomain: "relay.example" });
    await client.authStatus();
    await client.pair({ code: "ABCD-EFGH" });
    await client.mintPairingCode();
    await client.getSetup(ctrl.signal);
    await client.getTheme(ctrl.signal);
    await client.postTheme({ appearance: "dark" }, ctrl.signal);

    expect(calls.map((c) => `${c.method} ${c.url.replace("http://127.0.0.1:18990", "")}`)).toEqual([
      "GET /health",
      "POST /api/connect/link-statement",
      "GET /api/auth/status",
      "POST /api/auth/pair",
      "POST /api/auth/pair/new",
      "GET /api/setup",
      "GET /api/theme",
      "POST /api/theme",
    ]);
    expect(calls[1]?.body).toEqual({ account: "acct-1", relayDomain: "relay.example" });
    expect(calls[3]?.body).toEqual({ code: "ABCD-EFGH" });
    expect(calls[4]?.body).toEqual({});
    expect(calls[7]?.body).toEqual({ appearance: "dark" });

    const abortErr = new Error("caller aborted");
    const abortCtrl = new AbortController();
    const abortingClient = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: (_input, init) =>
        new Promise<Response>((_resolve, reject) => {
          init?.signal?.addEventListener(
            "abort",
            () => reject(init.signal?.reason instanceof Error ? init.signal.reason : new Error("aborted")),
            { once: true },
          );
          abortCtrl.abort(abortErr);
        }),
    });
    await expect(abortingClient.health(abortCtrl.signal)).rejects.toBe(abortErr);
  });

  it("delegates settings, notes, tasks, devices, memory, plugins, sessions, and providers endpoints cleanly", async () => {
    const calls: Array<{ method: string; url: string; body: unknown }> = [];
    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      accessToken: "tok-rest",
      fetchImpl: (input, init) => {
        const url = urlString(input);
        const method = init?.method ?? "GET";
        calls.push({ method, url, body: parseJsonBody(init?.body) });
        const reply = url.includes("/api/machines")
          ? { machines: [{ name: "mac-1" }] }
          : url.includes("/api/tasks?")
            ? { tasks: [] }
            : { ok: true };
        return Promise.resolve(jsonResponse(200, reply));
      },
    });
    const ctrl = new AbortController();

    await client.applySettings({ busySendMode: "queue" });
    await client.getEmberName(ctrl.signal);
    await client.renameEmber("Ember");
    await client.getRoomTarget(3, ctrl.signal);
    await client.setRoomTarget(3, { target: "auto" });
    await client.getSwitches(ctrl.signal);
    await client.setSwitch({ kind: "mcp", name: "linear", on: true });
    await client.getEnvironments(ctrl.signal);
    await client.checkEnvironment("claude", "check");
    await client.getMacStatus(ctrl.signal);
    await client.lockMac();
    await client.joinWaitlist("sharing");
    await client.getLoopReport(ctrl.signal);
    await client.listScheduled(ctrl.signal);
    await client.listNotes(ctrl.signal);
    await client.saveNote({ uid: "n-1", text: "Hello" });
    await client.getOnboarding(ctrl.signal);
    await client.seedOnboarding();
    await client.openOnboardingStep("connect_apps");
    await client.applyOnboardingStepAction("memory", "ack");
    await client.dismissOnboarding();
    await client.getFacts(ctrl.signal);
    await client.getFacts({ spaceId: 2 }, ctrl.signal);
    await client.getFactForgetPreview("f-1", ctrl.signal);
    await client.getPlugins(ctrl.signal);
    await client.getExternalPlugins(ctrl.signal);
    await client.installExternalPlugin({ endpointUrl: "http://127.0.0.1:4100" });
    await client.approveExternalPlugin("ext-1", { enable: true });
    await client.updateExternalPlugin("ext-1", { enabled: false });
    await client.probeExternalPlugin("ext-1");
    await client.deleteExternalPlugin("ext-1");
    await client.proxyExternalPlugin("ext-1", { path: "/status" });
    await client.getIntakePrivacy(ctrl.signal);
    await client.setIntakePrivacy({ localOnlyChats: ["chat-1"] });
    await client.getBuiltinAi();
    await client.setBuiltinAi({ mode: "local" });
    await client.testBuiltinAi({ mode: "local" });
    await client.putLiteToken("lite-1");
    await client.startEngineSetup("laptop", { engine: "codex" });
    await client.getEngineSetup("laptop", "job-9", ctrl.signal);
    const machines = await client.listMachines(ctrl.signal, { history: false });
    await client.listJobs(ctrl.signal, { fresh: true });
    await client.stopJob({ id: "j-1" });
    await client.listRunners(ctrl.signal);
    await client.createRunnerCode("https://hut.example");
    await client.createRunnerCode(null);
    await client.getTask(77, ctrl.signal);
    await client.messageTask(77, { text: "go", files: [{ name: "a.txt", url: "/u/a.txt", kind: "file" }] });
    await client.resetRoomSession(3);
    await client.getAgentBrain("main", ctrl.signal);
    await client.putAgentBrain("main", { policyId: "default" });

    expect(machines.machines[0]?.history).toEqual([]);
    expect(calls.map((c) => `${c.method} ${c.url.replace("http://127.0.0.1:18990", "")}`)).toEqual([
      "POST /api/settings",
      "GET /api/ember/name",
      "POST /api/ember/name",
      "GET /api/rooms/3/target",
      "POST /api/rooms/3/target",
      "GET /api/switches",
      "POST /api/switches",
      "GET /api/environments",
      "POST /api/environments/check",
      "GET /api/mac",
      "POST /api/mac/lock",
      "PUT /api/waitlist/sharing",
      "GET /api/loop",
      "GET /api/scheduled",
      "GET /api/notes",
      "POST /api/notes",
      "GET /api/onboarding",
      "POST /api/onboarding/seed",
      "POST /api/onboarding/steps/connect_apps/open",
      "POST /api/onboarding/steps/memory",
      "POST /api/onboarding/dismiss",
      "GET /api/facts",
      "GET /api/facts?spaceId=2",
      "GET /api/facts/forget?id=f-1",
      "GET /api/plugins",
      "GET /api/plugins/external",
      "POST /api/plugins/external/install",
      "POST /api/plugins/external/ext-1/approve",
      "PATCH /api/plugins/external/ext-1",
      "POST /api/plugins/external/ext-1/probe",
      "DELETE /api/plugins/external/ext-1",
      "POST /api/plugins/external/ext-1/proxy",
      "GET /api/privacy/intake",
      "PUT /api/privacy/intake",
      "GET /api/settings/builtin-ai",
      "PUT /api/settings/builtin-ai",
      "POST /api/settings/builtin-ai/test",
      "PUT /api/account/lite-token",
      "POST /api/runners/laptop/setup-engine",
      "GET /api/runners/laptop/setup-engine/job-9",
      "GET /api/machines?history=0",
      "GET /api/jobs?fresh=1",
      "POST /api/jobs/stop",
      "GET /api/runners",
      "POST /api/runners/codes",
      "POST /api/runners/codes",
      "GET /api/tasks/77",
      "POST /api/tasks/77/message",
      "POST /api/rooms/3/session/reset",
      "GET /api/agents/main/brain",
      "PUT /api/agents/main/brain",
    ]);
    expect(calls[8]?.body).toEqual({ id: "claude", kind: "check" });
    expect(calls[10]?.body).toEqual({});
    expect(calls[11]?.body).toEqual({});
    expect(calls[15]?.body).toEqual({ uid: "n-1", text: "Hello" });
    expect(calls[17]?.body).toEqual({});
    expect(calls[18]?.body).toEqual({});
    expect(calls[19]?.body).toEqual({ action: "ack" });
    expect(calls[20]?.body).toEqual({});
    expect(calls[29]?.body).toEqual({});
    expect(calls[31]?.body).toEqual({ path: "/status" });
    expect(calls[42]?.body).toEqual({ id: "j-1" });
    expect(calls[44]?.body).toEqual({ server: "https://hut.example" });
    expect(calls[45]?.body).toEqual({});
    expect(calls[47]?.body).toEqual({ text: "go", files: [{ name: "a.txt", url: "/u/a.txt", kind: "file", path: "" }] });
    expect(calls[48]?.body).toEqual({});
    expect(calls[50]?.body).toEqual({ policyId: "default" });
  });
});
