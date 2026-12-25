import { describe, expect, it } from "vitest";
import { isUnreachable, resolveConnectionStatus, type ConnectionStatusInput } from "./connectionStatus";

function baseInput(overrides: Partial<ConnectionStatusInput> = {}): ConnectionStatusInput {
  return {
    hasServer: true,
    mobileFirstLite: false,
    offline: null,
    onFallback: false,
    fallbackChecking: false,
    fallbackStillDown: false,
    homeName: "Workstation",
    queuedCount: 0,
    flushing: false,
    lastSynced: 0,
    ...overrides,
  };
}

describe("resolveConnectionStatus", () => {
  it("returns null when healthy with no queued or recently synced captures", () => {
    expect(resolveConnectionStatus(baseInput())).toBeNull();
  });

  it("shows phone-first Ember Lite status with link-computer and download actions when unpaired", () => {
    const status = resolveConnectionStatus(
      baseInput({
        hasServer: false,
        mobileFirstLite: true,
        offline: "Reaching Home…",
        queuedCount: 3,
      }),
    );
    expect(status?.kind).toBe("mobileFirstLite");
    expect(status?.tone).toBe("accent");
    expect(status?.pillText).toBe("Ember Lite · 3 queued");
    expect(status?.actions).toMatchObject({
      showLinkComputer: true,
      showDownloadLink: true,
      showOpenDevices: true,
    });
  });

  it("shows no-internet pill without asleep or Ember Lite wording even when unpaired or on fallback", () => {
    const status = resolveConnectionStatus(
      baseInput({
        diagnosis: "offline_no_internet",
        offline: "No internet connection",
        homeName: "Studio Mac",
        queuedCount: 2,
      }),
    );
    expect(status?.kind).toBe("noInternet");
    expect(status?.tone).toBe("warning");
    expect(status?.pillText).toBe("No internet connection · 2 queued");
    expect(status?.pillText).not.toContain("asleep");
    expect(status?.pillText).not.toContain("Ember Lite");
    expect(status?.title).toBe("No internet connection");
    expect(status?.detail).not.toContain("Ember Lite");
    expect(status?.actions).toEqual({ showRetry: true });
    expect(isUnreachable(status)).toBe(true);

    const unpairedOffline = resolveConnectionStatus(
      baseInput({
        hasServer: false,
        mobileFirstLite: true,
        diagnosis: "offline_no_internet",
      }),
    );
    expect(unpairedOffline?.kind).toBe("noInternet");
    expect(unpairedOffline?.pillText).toBe("No internet connection");

    const fallbackOffline = resolveConnectionStatus(
      baseInput({
        onFallback: true,
        diagnosis: "offline_no_internet",
      }),
    );
    expect(fallbackOffline?.kind).toBe("noInternet");
  });

  it("shows calm slow-connection pill without asleep or Ember Lite wording on slow cellular links", () => {
    const status = resolveConnectionStatus(
      baseInput({
        diagnosis: "slow_connecting",
        homeName: "Linux PC",
        queuedCount: 1,
      }),
    );
    expect(status?.kind).toBe("slowConnecting");
    expect(status?.tone).toBe("warning");
    expect(status?.pillText).toBe("Slow connection · Reconnecting… · 1 queued");
    expect(status?.pillText).not.toContain("asleep");
    expect(status?.pillText).not.toContain("Ember Lite");
    expect(status?.title).toBe("Slow connection to Linux PC");
    expect(status?.detail).not.toContain("Ember Lite");
    expect(status?.detail).not.toContain("asleep");
    expect(status?.actions).toEqual({ showRetry: true });
    expect(isUnreachable(status)).toBe(true);
  });

  it("shows calm Home-asleep Ember Lite status only when server is confirmed unreachable with internet", () => {
    const status = resolveConnectionStatus(
      baseInput({
        diagnosis: "server_unreachable",
        offline: "Reaching Ember…",
        homeName: "Studio Mac",
        queuedCount: 2,
      }),
    );
    expect(status?.kind).toBe("homeAsleepLite");
    expect(status?.tone).toBe("warning");
    expect(status?.pillText).toBe("Studio Mac is asleep · Ember Lite · 2 queued");
    expect(status?.tip).toContain("always-on computer in Devices");
    expect(status?.actions).toMatchObject({
      showRetry: true,
      showOpenDevices: true,
    });
  });

  it("shows backup device state when running on fallback server", () => {
    const idle = resolveConnectionStatus(
      baseInput({
        onFallback: true,
        homeName: "Desk",
        serverHost: "desk.local",
        fallbackHost: "mini.local",
        fallbackStillDown: true,
      }),
    );
    expect(idle?.kind).toBe("fallback");
    expect(idle?.pillText).toBe("Using backup device");
    expect(idle?.detail).toContain("mini.local");
    expect(idle?.actions.showTryPrimary).toBe(true);

    const checking = resolveConnectionStatus(
      baseInput({
        onFallback: true,
        homeName: "Desk",
        fallbackChecking: true,
      }),
    );
    expect(checking?.pillText).toBe("Checking Desk…");
  });

  it("shows pinned target offline state when Home is online but a pinned execution device is offline", () => {
    const status = resolveConnectionStatus(
      baseInput({
        targetOfflineName: "Build Box",
        targetWaiting: true,
      }),
    );
    expect(status?.kind).toBe("targetOffline");
    expect(status?.pillText).toBe("Waiting for Build Box");
    expect(status?.actions).toMatchObject({
      showServerOnce: true,
      showChangeTarget: true,
      showOpenDevices: true,
    });
  });

  it("prioritizes syncing when online with queued captures, then transitions to dismissible synced confirmation", () => {
    const flushing = resolveConnectionStatus(
      baseInput({
        queuedCount: 4,
        flushing: true,
        homeName: "Desk",
      }),
    );
    expect(flushing?.kind).toBe("syncing");
    expect(flushing?.pillText).toBe("Syncing 4 to Desk…");
    expect(flushing?.actions.showFlushNow).toBe(false);

    const ready = resolveConnectionStatus(
      baseInput({
        queuedCount: 1,
        flushing: false,
        homeName: "Desk",
      }),
    );
    expect(ready?.kind).toBe("syncing");
    expect(ready?.actions.showFlushNow).toBe(true);

    const synced = resolveConnectionStatus(
      baseInput({
        lastSynced: 2,
        homeName: "Desk",
      }),
    );
    expect(synced?.kind).toBe("synced");
    expect(synced?.tone).toBe("done");
    expect(synced?.pillText).toBe("Synced 2 to Desk");
    expect(synced?.actions.showDismissSynced).toBe(true);
  });
});

describe("the pill in the chat", () => {
  const shown = (overrides: Partial<ConnectionStatusInput>) => isUnreachable(resolveConnectionStatus(baseInput(overrides)));

  it("shows only while a computer it needs can't be reached", () => {
    expect(shown({ targetOfflineName: "Laptop" })).toBe(true);
    expect(shown({ offline: "It didn't answer" })).toBe(true);
    expect(shown({ offline: "It didn't answer", onFallback: true })).toBe(true);
    expect(shown({ hasServer: false })).toBe(true);
  });

  it("leaves the chat clean while all is well, syncing or synced", () => {
    expect(shown({})).toBe(false);
    expect(shown({ queuedCount: 2 })).toBe(false);
    expect(shown({ queuedCount: 2, flushing: true })).toBe(false);
    expect(shown({ lastSynced: 2 })).toBe(false);
  });
});
