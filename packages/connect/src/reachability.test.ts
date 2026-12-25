import { describe, expect, it, vi } from "vitest";
import {
  buildReachabilityProbeTargets,
  classifyServerFailure,
  createInternetProbeController,
  diagnoseConnectivity,
  isConfirmedHomeOfflineError,
  isLoopbackUrl,
  isTimeoutError,
  probeInternetReachability,
  relayPingUrlFromUrl,
} from "./reachability";

const MACHINE_ID = "abcdefghijklmnopqrstuvwxyz234567";

describe("reachability helpers", () => {
  it("detects loopback URLs strictly", () => {
    expect(isLoopbackUrl("http://127.0.0.1:18990")).toBe(true);
    expect(isLoopbackUrl("https://localhost:8443/api/state")).toBe(true);
    expect(isLoopbackUrl("http://[::1]:18990")).toBe(true);
    expect(isLoopbackUrl("http://192.168.1.10:18990")).toBe(false);
    expect(isLoopbackUrl("http://100.64.0.5:18990")).toBe(false);
    expect(isLoopbackUrl("https://home.example.com")).toBe(false);
    expect(isLoopbackUrl("opensecond-home://home")).toBe(false);
    expect(isLoopbackUrl("not-a-url")).toBe(false);
    expect(isLoopbackUrl(null)).toBe(false);
  });

  it("derives relay /ping URLs and deduplicates probe targets in priority order", () => {
    expect(relayPingUrlFromUrl(`wss://eu-central.relay.example.com/v1/sealed/${MACHINE_ID}`)).toBe(
      "https://eu-central.relay.example.com/ping",
    );
    expect(relayPingUrlFromUrl("https://relay.example.com/v1")).toBe("https://relay.example.com/ping");
    expect(relayPingUrlFromUrl("http://insecure.example.com")).toBeNull();

    const targets = buildReachabilityProbeTargets({
      relayUrls: [`wss://eu.relay.example.com/v1/sealed/${MACHINE_ID}`, `wss://eu.relay.example.com/v1/sealed/${MACHINE_ID}`],
      directoryUrl: "https://relay.example.com",
      fallbackRelayOrigin: "https://relay.example.com",
      liteUrl: "https://lite.example.com/v1/chat/completions",
    });

    expect(targets).toEqual([
      { url: "https://eu.relay.example.com/ping", mode: "relay_ping" },
      { url: "https://relay.example.com/ping", mode: "relay_ping" },
      { url: "https://lite.example.com/v1/chat/completions", mode: "http_origin" },
    ]);
  });
});

describe("diagnoseConnectivity", () => {
  it("classifies OS disconnected as offline_no_internet (never server_unreachable)", () => {
    expect(
      diagnoseConnectivity({
        osOnline: false,
        serverUnreachable: true,
        internetProbe: "online",
      }),
    ).toBe("offline_no_internet");
    expect(
      diagnoseConnectivity({
        osOnline: false,
        serverUnreachable: false,
        internetProbe: "unknown",
      }),
    ).toBe("offline_no_internet");
  });

  it("classifies dead cellular link (OS connected, both Home and relay unreachable) as offline_no_internet", () => {
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: true,
        serverFailing: true,
        internetProbe: "offline",
      }),
    ).toBe("offline_no_internet");
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: false,
        serverFailing: true,
        internetProbe: "offline",
      }),
    ).toBe("offline_no_internet");
    // Fail-closed while probe has not proved internet reachability.
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: true,
        internetProbe: "unknown",
      }),
    ).toBe("offline_no_internet");
  });

  it("classifies slow cellular link (cloud responds 200 quickly while Home times out) as slow_connecting, never server_unreachable", () => {
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: true,
        internetProbe: "online",
        failureKind: "timeout",
        homeOfflineConfirmed: false,
      }),
    ).toBe("slow_connecting");

    // Even an unconfirmed transport failure with positive internet probe stays slow_connecting.
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: true,
        internetProbe: "online",
      }),
    ).toBe("slow_connecting");

    // Timeout while probe is still unknown also classifies as slow_connecting.
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: true,
        internetProbe: "unknown",
        failureKind: "timeout",
      }),
    ).toBe("slow_connecting");
  });

  it("classifies Home unreachable with positive offline confirmation and internet proof as server_unreachable", () => {
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: true,
        internetProbe: "online",
        homeOfflineConfirmed: true,
      }),
    ).toBe("server_unreachable");
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: true,
        internetProbe: "online",
        failureKind: "home_offline",
      }),
    ).toBe("server_unreachable");

    // Stale offline confirmation never overrides dead internet or OS offline.
    expect(
      diagnoseConnectivity({
        osOnline: false,
        serverUnreachable: true,
        internetProbe: "online",
        homeOfflineConfirmed: true,
      }),
    ).toBe("offline_no_internet");
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: true,
        internetProbe: "offline",
        homeOfflineConfirmed: true,
      }),
    ).toBe("offline_no_internet");
  });

  it("returns online when internet recovers and Home is reachable", () => {
    expect(
      diagnoseConnectivity({
        osOnline: true,
        serverUnreachable: false,
        serverFailing: false,
        internetProbe: "unknown",
      }),
    ).toBe("online");
  });

  it("keeps loopback targets immune to OS offline status", () => {
    expect(
      diagnoseConnectivity({
        isLoopback: true,
        osOnline: false,
        serverUnreachable: false,
        internetProbe: "offline",
      }),
    ).toBe("online");
    expect(
      diagnoseConnectivity({
        isLoopback: true,
        osOnline: false,
        serverUnreachable: true,
        internetProbe: "offline",
      }),
    ).toBe("server_unreachable");
    expect(
      diagnoseConnectivity({
        isLoopback: true,
        osOnline: true,
        serverUnreachable: true,
        internetProbe: "offline",
        failureKind: "timeout",
      }),
    ).toBe("slow_connecting");
  });
});

describe("classifyServerFailure", () => {
  it("distinguishes confirmed home offline, client/gateway timeout, and transport errors", () => {
    expect(classifyServerFailure({ code: 4503, message: "Relay closed (4503): reason=offline" })).toBe("home_offline");
    expect(classifyServerFailure({ status: 502, message: "Bad Gateway" })).toBe("home_offline");
    expect(classifyServerFailure({ status: 503, message: "Service Unavailable" })).toBe("home_offline");
    expect(classifyServerFailure({ status: 500, body: { code: "home_offline" } })).toBe("home_offline");
    expect(isConfirmedHomeOfflineError({ code: "machine_offline" })).toBe(true);

    const abortErr = new Error("Aborted");
    abortErr.name = "AbortError";
    expect(classifyServerFailure(abortErr)).toBe("timeout");
    const timeoutAbortErr = new Error("Request timed out");
    timeoutAbortErr.name = "TimeoutAbortError";
    expect(classifyServerFailure(timeoutAbortErr)).toBe("timeout");
    expect(classifyServerFailure({ code: "ETIMEDOUT", message: "connect ETIMEDOUT" })).toBe("timeout");
    expect(classifyServerFailure({ code: 4410, message: "handshake timeout" })).toBe("timeout");
    expect(classifyServerFailure({ code: 4411, message: "idle timeout" })).toBe("timeout");
    expect(classifyServerFailure({ status: 504, message: "Gateway Timeout" })).toBe("timeout");
    expect(classifyServerFailure(new Error("fetch failed", { cause: { code: "ETIMEDOUT" } }))).toBe("timeout");
    expect(isTimeoutError(timeoutAbortErr)).toBe(true);

    expect(classifyServerFailure({ status: 502, body: { code: "transport_error" } })).toBe("transport");
    expect(classifyServerFailure({ status: 503, body: { code: "unavailable" } })).toBe("transport");
    expect(classifyServerFailure(new TypeError("Failed to fetch"))).toBe("transport");
    expect(classifyServerFailure({ status: 0, message: "Can't reach OpenSecond" })).toBe("transport");
  });
});

describe("probeInternetReachability", () => {
  it("accepts relay /ping 200 JSON and rejects captive-portal redirects and HTML", async () => {
    const htmlRes = new Response("<html>Sign in</html>", {
      status: 200,
      headers: { "Content-Type": "text/html; charset=utf-8" },
    });
    const redirectRes = new Response(null, { status: 302, headers: { Location: "https://portal.example" } });
    const relayOk = new Response(JSON.stringify({ ok: true }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });

    const rejected = await probeInternetReachability({
      targets: [
        { url: "https://relay.example.com/ping", mode: "relay_ping" },
        { url: "https://lite.example.com/v1/chat/completions", mode: "http_origin" },
      ],
      fetchImpl: (url) => Promise.resolve(url.includes("relay") ? htmlRes.clone() : redirectRes.clone()),
    });
    expect(rejected).toEqual({ reachable: false, respondedUrl: null, status: null });

    const accepted = await probeInternetReachability({
      targets: [{ url: "https://relay.example.com/ping", mode: "relay_ping" }],
      fetchImpl: () => Promise.resolve(relayOk),
    });
    expect(accepted).toEqual({ reachable: true, respondedUrl: "https://relay.example.com/ping", status: 200 });
  });

  it("returns reachable false when all probes fail with network errors", async () => {
    const res = await probeInternetReachability({
      targets: [
        { url: "https://relay.example.com/ping", mode: "relay_ping" },
        { url: "https://lite.example.com/v1/chat/completions", mode: "http_origin" },
      ],
      fetchImpl: () => Promise.reject(new TypeError("Network request failed")),
    });
    expect(res).toEqual({ reachable: false, respondedUrl: null, status: null });
  });

  it("uses CORS-safelisted simple requests without custom headers for both probe modes", async () => {
    const calls: { url: string; init: RequestInit | undefined }[] = [];
    const res = await probeInternetReachability({
      targets: [
        { url: "https://relay.example.com/ping", mode: "relay_ping" },
        { url: "https://lite.example.com/v1/chat/completions", mode: "http_origin" },
      ],
      fetchImpl: (url, init) => {
        calls.push({ url, init });
        return Promise.resolve(new Response(null, { status: 503 }));
      },
    });
    expect(res.reachable).toBe(false);
    expect(calls).toHaveLength(2);
    const relayCall = calls.find((c) => c.url.includes("relay"));
    const originCall = calls.find((c) => c.url.includes("lite"));
    expect(relayCall?.init).toMatchObject({
      method: "GET",
      cache: "no-store",
      credentials: "omit",
      redirect: "manual",
    });
    expect(relayCall?.init?.headers).toBeUndefined();
    expect(originCall?.init).toMatchObject({
      method: "HEAD",
      cache: "no-store",
      credentials: "omit",
      redirect: "manual",
    });
    expect(originCall?.init?.headers).toBeUndefined();
  });

  it("accepts non-HTML 401/403/405 for http_origin HEAD probes and rejects 5xx", async () => {
    const headOk = await probeInternetReachability({
      targets: [{ url: "https://lite.example.com/v1/chat/completions", mode: "http_origin" }],
      fetchImpl: (_url, init) => {
        expect(init?.method).toBe("HEAD");
        return Promise.resolve(new Response(null, { status: 405 }));
      },
    });
    expect(headOk.reachable).toBe(true);

    const head502 = await probeInternetReachability({
      targets: [{ url: "https://lite.example.com/v1/chat/completions", mode: "http_origin" }],
      fetchImpl: () => Promise.resolve(new Response(null, { status: 502 })),
    });
    expect(head502.reachable).toBe(false);
  });

  it("deduplicates concurrent probes, honors cooldown, and overrides with force", async () => {
    let clock = 1_000;
    let calls = 0;
    let resolveFetch: ((r: Response) => void) | null = null;
    const onStart = vi.fn();
    const onResult = vi.fn();

    const ctrl = createInternetProbeController({
      getTargets: () => [{ url: "https://relay.example.com/ping", mode: "relay_ping" }],
      minIntervalMs: 4_000,
      now: () => clock,
      onStart,
      onResult,
      fetchImpl: () => {
        calls += 1;
        return new Promise<Response>((resolve) => {
          resolveFetch = resolve;
        });
      },
    });

    const p1 = ctrl.probe();
    const p2 = ctrl.probe();
    expect(calls).toBe(1);
    expect(onStart).toHaveBeenCalledTimes(1);
    resolveFetch!(new Response('{"ok":true}', { status: 200, headers: { "Content-Type": "application/json" } }));
    const [r1, r2] = await Promise.all([p1, p2]);
    expect(r1).toBe(true);
    expect(r2).toBe(true);
    expect(onResult).toHaveBeenCalledTimes(1);

    // Within cooldown: returns cached result without issuing a fetch.
    clock += 2_000;
    expect(await ctrl.probe()).toBe(true);
    expect(calls).toBe(1);

    // Force bypasses cooldown.
    const p3 = ctrl.probe({ force: true });
    expect(calls).toBe(2);
    resolveFetch!(new Response('{"ok":true}', { status: 200, headers: { "Content-Type": "application/json" } }));
    expect(await p3).toBe(true);

    // Reset clears cooldown.
    ctrl.reset();
    clock += 100;
    const p4 = ctrl.probe();
    expect(calls).toBe(3);
    resolveFetch!(new Response(null, { status: 503 }));
    expect(await p4).toBe(false);
  });
});
