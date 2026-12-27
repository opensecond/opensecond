import { describe, expect, it, vi } from "vitest";
import {
  DEFAULT_FAILURE_THRESHOLD,
  NO_INTERNET_ERROR,
  SLOW_CONNECTION_ERROR,
  createFailoverMachine,
  isTransportFailure,
} from "./failoverMachine";

const PRIMARY = "https://home.example.com";
const FALLBACK = "https://backup.example.com";

describe("isTransportFailure", () => {
  it("treats network errors without status and transient/offline statuses as transport failures", () => {
    expect(isTransportFailure(new TypeError("Failed to fetch"))).toBe(true);
    expect(isTransportFailure("ECONNREFUSED")).toBe(true);
    expect(isTransportFailure(null)).toBe(true);

    expect(isTransportFailure({ status: 0, message: "offline" })).toBe(true);
    expect(isTransportFailure({ status: 408, message: "Request Timeout" })).toBe(true);
    expect(isTransportFailure({ status: 502, message: "Bad Gateway" })).toBe(true);
    expect(isTransportFailure({ status: 503, message: "Service Unavailable" })).toBe(true);
    expect(isTransportFailure({ status: 504, message: "Gateway Timeout" })).toBe(true);

    expect(isTransportFailure(new Error("Request failed"), 0)).toBe(true);
    expect(isTransportFailure(new Error("Request failed"), 408)).toBe(true);
    expect(isTransportFailure(new Error("Request failed"), 502)).toBe(true);
    expect(isTransportFailure(new Error("Request failed"), 503)).toBe(true);
    expect(isTransportFailure(new Error("Request failed"), 504)).toBe(true);
  });

  it("integrates classifyServerFailure for home_offline and timeout errors", () => {
    expect(isTransportFailure({ status: 500, body: { code: "home_offline" } })).toBe(true);
    expect(isTransportFailure({ body: { code: "machine_offline" } }, 500)).toBe(true);

    const timeoutAbort = new Error("Request timed out");
    timeoutAbort.name = "TimeoutAbortError";
    expect(isTransportFailure(timeoutAbort, 500)).toBe(true);

    const abortErr = new Error("Aborted");
    abortErr.name = "AbortError";
    expect(isTransportFailure(abortErr, 499)).toBe(true);

    expect(isTransportFailure({ code: "ETIMEDOUT", message: "connect ETIMEDOUT" }, 500)).toBe(true);
    expect(isTransportFailure(new Error("fetch failed", { cause: { code: "ETIMEDOUT" } }), 500)).toBe(true);
    expect(isTransportFailure(new Error("Upstream timed out waiting for response"), 500)).toBe(true);
  });

  it("returns false for non-transport HTTP statuses", () => {
    for (const status of [200, 400, 401, 403, 404, 422, 429, 500]) {
      expect(isTransportFailure({ status, message: `HTTP ${status}` })).toBe(false);
      expect(isTransportFailure(new Error(`HTTP ${status}`), status)).toBe(false);
    }
  });
});

describe("createFailoverMachine", () => {
  it("normalizes endpoints, applies defaults, and respects initialRole", () => {
    const machine = createFailoverMachine({
      primaryUrl: `  ${PRIMARY}///  `,
      fallbackUrl: `  ${FALLBACK}/  `,
      initialRole: "fallback",
      failureThreshold: 0,
    });

    expect(DEFAULT_FAILURE_THRESHOLD).toBe(3);
    expect(machine.getSnapshot()).toEqual({
      role: "fallback",
      health: "healthy",
      activeUrl: FALLBACK,
      primaryUrl: PRIMARY,
      fallbackUrl: FALLBACK,
      consecutiveFailures: 0,
      failureKind: null,
      lastError: null,
      checkedAt: null,
      generation: 0,
    });
    expect(Object.isFrozen(machine.getSnapshot())).toBe(true);

    const noFallback = createFailoverMachine({
      primaryUrl: `${PRIMARY}/`,
      fallbackUrl: "   ",
      initialRole: "fallback",
    });
    expect(noFallback.getSnapshot().role).toBe("primary");
    expect(noFallback.getSnapshot().activeUrl).toBe(PRIMARY);
    expect(noFallback.getSnapshot().fallbackUrl).toBeNull();
  });

  it("transitions healthy -> degraded -> offline without fallback and recovers via recordSuccess", () => {
    let clock = 1_000;
    const machine = createFailoverMachine({
      primaryUrl: PRIMARY,
      now: () => clock,
    });

    expect(machine.getSnapshot().health).toBe("healthy");

    clock = 2_000;
    const f1 = machine.recordFailure({ error: new TypeError("Failed to fetch") });
    expect(f1).toMatchObject({
      role: "primary",
      health: "degraded",
      consecutiveFailures: 1,
      failureKind: "transport",
      lastError: "Failed to fetch",
      checkedAt: 2_000,
      generation: 0,
    });

    clock = 3_000;
    const f2 = machine.recordFailure({ error: { status: 503, body: { code: "home_offline" }, message: "Home offline" } });
    expect(f2).toMatchObject({
      role: "primary",
      health: "degraded",
      consecutiveFailures: 2,
      failureKind: "home_offline",
      lastError: "Home offline",
      checkedAt: 3_000,
      generation: 0,
    });

    const f3 = machine.recordFailure({ error: { message: "Down" }, status: 503, at: 4_000 });
    expect(f3).toMatchObject({
      role: "primary",
      health: "offline",
      consecutiveFailures: 3,
      failureKind: "home_offline",
      lastError: "Down",
      checkedAt: 4_000,
      generation: 0,
    });

    const ok = machine.recordSuccess(5_000);
    expect(ok).toMatchObject({
      role: "primary",
      health: "healthy",
      consecutiveFailures: 0,
      failureKind: null,
      lastError: null,
      checkedAt: 5_000,
      generation: 0,
    });
  });

  it("classifies timeouts as slow_connecting without marking offline or auto-failing over", () => {
    const machine = createFailoverMachine({
      primaryUrl: PRIMARY,
      fallbackUrl: FALLBACK,
      failureThreshold: 2,
    });

    const timeoutErr = new Error("Request timed out");
    timeoutErr.name = "TimeoutAbortError";

    const t1 = machine.recordFailure({ error: timeoutErr, at: 100 });
    expect(t1).toMatchObject({
      role: "primary",
      activeUrl: PRIMARY,
      health: "slow_connecting",
      consecutiveFailures: 1,
      failureKind: "timeout",
      lastError: SLOW_CONNECTION_ERROR,
      checkedAt: 100,
      generation: 0,
    });

    // Explicit 504 and 408 keep slow_connecting and never fail over on timeout alone.
    const t2 = machine.recordFailure({ error: new Error("Gateway Timeout"), status: 504, at: 200 });
    expect(t2).toMatchObject({
      role: "primary",
      activeUrl: PRIMARY,
      health: "slow_connecting",
      consecutiveFailures: 2,
      failureKind: "timeout",
      lastError: SLOW_CONNECTION_ERROR,
      checkedAt: 200,
      generation: 0,
    });

    const t3 = machine.recordFailure({ error: new Error("Request Timeout"), status: 408, at: 300 });
    expect(t3).toMatchObject({
      role: "primary",
      health: "slow_connecting",
      consecutiveFailures: 3,
      failureKind: "timeout",
      generation: 0,
    });

    // Because consecutiveFailures advanced past threshold, a following non-timeout failure fails over.
    const switched = machine.recordFailure({ error: new Error("offline"), status: 503, at: 400 });
    expect(switched).toMatchObject({
      role: "fallback",
      activeUrl: FALLBACK,
      health: "healthy",
      consecutiveFailures: 0,
      failureKind: null,
      lastError: null,
      checkedAt: 400,
      generation: 1,
    });
  });

  it("handles no_internet without consuming failure budget or switching to fallback, and ignores non-transport errors", () => {
    const machine = createFailoverMachine({
      primaryUrl: PRIMARY,
      fallbackUrl: FALLBACK,
      failureThreshold: 2,
    });

    // Non-transport 401 with internetReachable: false does not falsely report no_internet.
    const authFail = machine.recordFailure({
      error: new Error("Unauthorized"),
      status: 401,
      internetReachable: false,
      at: 100,
    });
    expect(authFail).toMatchObject({
      health: "degraded",
      consecutiveFailures: 1,
      failureKind: "transport",
      lastError: "Unauthorized",
      checkedAt: 100,
    });

    // Transport failure with internetReachable: false moves to no_internet and resets budget to 0.
    const offline = machine.recordFailure({
      error: new TypeError("Network request failed"),
      internetReachable: false,
      at: 200,
    });
    expect(offline).toMatchObject({
      role: "primary",
      health: "no_internet",
      consecutiveFailures: 0,
      failureKind: null,
      lastError: NO_INTERNET_ERROR,
      checkedAt: 200,
      generation: 0,
    });

    // Recovery via recordSuccess restores healthy and clears offline state.
    const recoveredBySuccess = machine.recordSuccess(250);
    expect(recoveredBySuccess).toMatchObject({
      health: "healthy",
      consecutiveFailures: 0,
      failureKind: null,
      lastError: null,
      checkedAt: 250,
    });

    // OS offline via setOsOnline(false) blocks failover and preserves consecutiveFailures at 0.
    machine.setOsOnline(false, 300);
    expect(machine.getSnapshot()).toMatchObject({
      role: "primary",
      health: "no_internet",
      consecutiveFailures: 0,
      lastError: NO_INTERNET_ERROR,
      checkedAt: 300,
    });
    machine.recordFailure({ error: new TypeError("Failed to fetch"), at: 350 });
    expect(machine.getSnapshot()).toMatchObject({
      role: "primary",
      health: "no_internet",
      consecutiveFailures: 0,
      generation: 0,
    });

    // setOsOnline(true) restores healthy, so the first post-reconnect failure only degrades (1/2).
    machine.setOsOnline(true, 400);
    expect(machine.getSnapshot()).toMatchObject({
      health: "healthy",
      consecutiveFailures: 0,
      lastError: null,
      checkedAt: 400,
    });
    const postReconnectBlip = machine.recordFailure({ error: new TypeError("Failed to fetch"), at: 450 });
    expect(postReconnectBlip).toMatchObject({
      role: "primary",
      health: "degraded",
      consecutiveFailures: 1,
      generation: 0,
    });
  });

  it("enforces sticky fallback until explicit commitPrimaryRecovery()", () => {
    const machine = createFailoverMachine({
      primaryUrl: PRIMARY,
      fallbackUrl: FALLBACK,
      failureThreshold: 2,
    });

    machine.recordFailure({ error: new Error("ECONNREFUSED"), at: 100 });
    expect(machine.getSnapshot().health).toBe("degraded");
    expect(machine.getSnapshot().role).toBe("primary");
    expect(machine.getSnapshot().generation).toBe(0);

    const autoSwitched = machine.recordFailure({ error: new Error("ECONNREFUSED"), at: 200 });
    expect(autoSwitched).toMatchObject({
      role: "fallback",
      activeUrl: FALLBACK,
      health: "healthy",
      consecutiveFailures: 0,
      failureKind: null,
      lastError: null,
      checkedAt: 200,
      generation: 1,
    });

    // Success on fallback NEVER silently reverts to primary.
    const afterSuccess = machine.recordSuccess(300);
    expect(afterSuccess).toMatchObject({
      role: "fallback",
      activeUrl: FALLBACK,
      health: "healthy",
      generation: 1,
    });

    // Repeated failures on fallback transition degraded -> offline without silently reverting to primary.
    machine.recordFailure({ error: new Error("Fallback blip"), at: 400 });
    expect(machine.getSnapshot()).toMatchObject({ role: "fallback", health: "degraded", consecutiveFailures: 1, generation: 1 });
    machine.recordFailure({ error: new Error("Fallback down"), at: 500 });
    expect(machine.getSnapshot()).toMatchObject({ role: "fallback", health: "offline", consecutiveFailures: 2, generation: 1 });

    // Explicit recovery switches back to primary, bumps generation, and resets health and failure count.
    const recovered = machine.commitPrimaryRecovery(600);
    expect(recovered).toMatchObject({
      role: "primary",
      activeUrl: PRIMARY,
      health: "healthy",
      consecutiveFailures: 0,
      failureKind: null,
      lastError: null,
      checkedAt: 600,
      generation: 2,
    });

    // When already on primary but unhealthy, commitPrimaryRecovery restores health without bumping generation.
    machine.recordFailure({ error: new Error("Primary blip"), at: 700 });
    const primaryHealed = machine.commitPrimaryRecovery(800);
    expect(primaryHealed).toMatchObject({
      role: "primary",
      health: "healthy",
      consecutiveFailures: 0,
      checkedAt: 800,
      generation: 2,
    });
  });

  it("supports explicit switchToFallback() and fences generation on no-ops", () => {
    const solo = createFailoverMachine({ primaryUrl: PRIMARY });
    const soloSnap = solo.getSnapshot();
    expect(solo.switchToFallback(100)).toBe(soloSnap);
    expect(solo.getSnapshot().generation).toBe(0);

    const machine = createFailoverMachine({ primaryUrl: PRIMARY, fallbackUrl: FALLBACK });
    const switched = machine.switchToFallback(100);
    expect(switched).toMatchObject({
      role: "fallback",
      activeUrl: FALLBACK,
      health: "healthy",
      consecutiveFailures: 0,
      checkedAt: 100,
      generation: 1,
    });
    expect(machine.switchToFallback(200)).toBe(switched);

    // Switching to non-loopback fallback while OS offline marks no_internet.
    machine.commitPrimaryRecovery(250);
    machine.setOsOnline(false, 260);
    const offlineFallback = machine.switchToFallback(270);
    expect(offlineFallback).toMatchObject({
      role: "fallback",
      activeUrl: FALLBACK,
      health: "no_internet",
      lastError: NO_INTERNET_ERROR,
      generation: 3,
    });
  });

  it("ignores OS offline and internetReachable: false for loopback active URLs", () => {
    for (const loopbackUrl of ["http://127.0.0.1:18990", "http://localhost:18990", "http://[::1]:18990"]) {
      const listener = vi.fn();
      const machine = createFailoverMachine({ primaryUrl: loopbackUrl });
      machine.subscribe(listener);
      const before = machine.getSnapshot();

      expect(machine.setOsOnline(false, 100)).toBe(before);
      expect(listener).not.toHaveBeenCalled();

      const failed = machine.recordFailure({
        error: new TypeError("Failed to fetch"),
        internetReachable: false,
        at: 200,
      });
      expect(failed).toMatchObject({
        health: "degraded",
        consecutiveFailures: 1,
        failureKind: "transport",
        checkedAt: 200,
      });
    }

    // Checked against the active URL when fallback is loopback.
    const mixed = createFailoverMachine({
      primaryUrl: PRIMARY,
      fallbackUrl: "http://127.0.0.1:18990",
    });
    mixed.setOsOnline(false, 100);
    expect(mixed.getSnapshot().health).toBe("no_internet");
    const onLoopbackFallback = mixed.switchToFallback(200);
    expect(onLoopbackFallback.health).toBe("healthy");
    expect(mixed.setOsOnline(false, 300)).toBe(onLoopbackFallback);
  });

  it("bumps generation on active endpoint or role changes only", () => {
    const listener = vi.fn();
    const machine = createFailoverMachine({ primaryUrl: PRIMARY, fallbackUrl: FALLBACK });
    machine.subscribe(listener);

    // Identical normalized endpoints are a no-op.
    const initial = machine.getSnapshot();
    expect(machine.updateEndpoints({ primaryUrl: ` ${PRIMARY}/ `, fallbackUrl: `${FALLBACK}/` })).toBe(initial);
    expect(listener).not.toHaveBeenCalled();

    // Changing only inactive fallbackUrl does not bump generation or clear health.
    machine.recordFailure({ error: new Error("blip"), at: 100 });
    listener.mockClear();
    const updatedInactive = machine.updateEndpoints({ primaryUrl: PRIMARY, fallbackUrl: "https://backup-2.example.com" });
    expect(updatedInactive).toMatchObject({
      role: "primary",
      activeUrl: PRIMARY,
      fallbackUrl: "https://backup-2.example.com",
      health: "degraded",
      consecutiveFailures: 1,
      generation: 0,
    });
    expect(listener).toHaveBeenCalledTimes(1);

    // Changing active primaryUrl bumps generation and resets health/failures.
    const updatedPrimary = machine.updateEndpoints({
      primaryUrl: "https://home-2.example.com",
      fallbackUrl: "https://backup-2.example.com",
    });
    expect(updatedPrimary).toMatchObject({
      role: "primary",
      activeUrl: "https://home-2.example.com",
      health: "healthy",
      consecutiveFailures: 0,
      failureKind: null,
      lastError: null,
      generation: 1,
    });

    // Updating inactive primaryUrl while on fallback keeps generation unchanged.
    machine.switchToFallback(200);
    expect(machine.getSnapshot().generation).toBe(2);
    const updatedPrimaryOnFallback = machine.updateEndpoints({
      primaryUrl: "https://home-3.example.com",
      fallbackUrl: "https://backup-2.example.com",
    });
    expect(updatedPrimaryOnFallback).toMatchObject({
      role: "fallback",
      activeUrl: "https://backup-2.example.com",
      primaryUrl: "https://home-3.example.com",
      generation: 2,
    });

    // Removing fallbackUrl while on fallback forces return to primary and bumps generation.
    const fallbackRemoved = machine.updateEndpoints({ primaryUrl: "https://home-3.example.com", fallbackUrl: null });
    expect(fallbackRemoved).toMatchObject({
      role: "primary",
      activeUrl: "https://home-3.example.com",
      fallbackUrl: null,
      generation: 3,
    });

    // resetRole: true returns to primary and bumps generation.
    machine.updateEndpoints({ primaryUrl: "https://home-3.example.com", fallbackUrl: FALLBACK });
    machine.switchToFallback(300);
    expect(machine.getSnapshot().generation).toBe(4);
    const reset = machine.updateEndpoints({ primaryUrl: "https://home-3.example.com", fallbackUrl: FALLBACK, resetRole: true });
    expect(reset).toMatchObject({
      role: "primary",
      activeUrl: "https://home-3.example.com",
      health: "healthy",
      generation: 5,
    });
  });

  it("suppresses redundant subscriber notifications and handles unsubscribe safely during dispatch", () => {
    const machine = createFailoverMachine({ primaryUrl: PRIMARY, fallbackUrl: FALLBACK });
    const seen: number[] = [];
    const redundant = vi.fn();

    let unsubscribeA: (() => void) | null = null;
    unsubscribeA = machine.subscribe((snap) => {
      seen.push(snap.generation);
      if (snap.checkedAt === 100) {
        unsubscribeA?.();
      }
    });
    const unsubscribeB = machine.subscribe(redundant);

    const s1 = machine.recordSuccess(100);
    expect(redundant).toHaveBeenCalledTimes(1);
    expect(seen).toEqual([0]);

    // Exact same snapshot fields emit no notification.
    expect(machine.recordSuccess(100)).toBe(s1);
    expect(machine.setOsOnline(true, 100)).toBe(s1);
    expect(machine.commitPrimaryRecovery(100)).toBe(s1);
    expect(redundant).toHaveBeenCalledTimes(1);

    // Redundant setOsOnline(false) emits once.
    const offlineSnap = machine.setOsOnline(false, 200);
    expect(machine.setOsOnline(false, 300)).toBe(offlineSnap);
    expect(redundant).toHaveBeenCalledTimes(2);
    // Unsubscribed listener A did not run again.
    expect(seen).toEqual([0]);

    unsubscribeB();
    machine.setOsOnline(true, 400);
    expect(redundant).toHaveBeenCalledTimes(2);
  });
});
