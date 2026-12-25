import { describe, expect, it } from "vitest";
import type { StateStorage } from "zustand/middleware";
import {
  connectionDiagnosis,
  createConnectionStore,
  isServerAsleep,
  isSlowConnecting,
  NO_INTERNET_MESSAGE,
  offlineReason,
  quietMs,
} from "@/state/connection";
import { clearPolledRoomLive, createLiveStore, isRoomWorking, liveLine, reconcilePolledState } from "@/state/live";
import { createPrefsStore } from "@/state/prefs";

describe("connection", () => {
  it("requires positive offline confirmation, sustained quietMs, and consecutive failures before saying Home is asleep", () => {
    const store = createConnectionStore();
    store.getState().setInternetProbe("online", 900);
    // Single transient timeout or unconfirmed stall stays online before quietMs + hysteresis.
    store.getState().noteFailure("Connection timed out", 1_000, { failureKind: "timeout" });
    expect(connectionDiagnosis(store.getState())).toBe("online");
    // Slow Home response succeeding within 4-8s clears cleanly without flapping.
    store.getState().noteSuccess();
    expect(store.getState().consecutiveFailures).toBe(0);
    expect(connectionDiagnosis(store.getState())).toBe("online");

    // Repeated timeouts with online cloud probe enter slow_connecting (never server_unreachable).
    store.getState().setInternetProbe("online", 2_000);
    store.getState().noteFailure("Connection timed out", 2_000, { failureKind: "timeout" });
    store.getState().noteFailure("Connection timed out", 2_000 + quietMs - 1, { failureKind: "timeout" });
    expect(connectionDiagnosis(store.getState())).toBe("online");
    expect(offlineReason(store.getState())).toBeNull();
    store.getState().noteFailure("Connection timed out", 2_000 + quietMs, { failureKind: "timeout" });
    expect(connectionDiagnosis(store.getState())).toBe("slow_connecting");
    expect(isSlowConnecting(store.getState())).toBe(true);
    expect(isServerAsleep(store.getState())).toBe(false);
    expect(offlineReason(store.getState())).toBeNull();

    // Positive offline confirmation transitions to server_unreachable.
    store.getState().noteFailure("Home computer is offline", 2_000 + quietMs + 1_000, { failureKind: "home_offline" });
    expect(connectionDiagnosis(store.getState())).toBe("server_unreachable");
    expect(isServerAsleep(store.getState())).toBe(true);
    expect(offlineReason(store.getState())).toBe("Home computer is offline");

    // Directory reporting the PC connected clears offline confirmation back to slow_connecting.
    store.getState().setHomeOfflineConfirmed(false);
    expect(connectionDiagnosis(store.getState())).toBe("slow_connecting");
    expect(isServerAsleep(store.getState())).toBe(false);

    store.getState().noteSuccess();
    expect(connectionDiagnosis(store.getState())).toBe("online");
    expect(offlineReason(store.getState())).toBeNull();
  });

  it("distinguishes OS offline, dead cellular link, slow connecting, confirmed home offline, and reconnect recovery", () => {
    const store = createConnectionStore();

    // 1. Device offline (OS says disconnected) -> offline_no_internet (never server_unreachable).
    store.getState().setOsOnline(false);
    store.getState().noteFailure("Can't reach OpenSecond", 1_000);
    store.getState().noteFailure("Can't reach OpenSecond", 1_000 + quietMs);
    expect(connectionDiagnosis(store.getState())).toBe("offline_no_internet");
    expect(offlineReason(store.getState())).toBe(NO_INTERNET_MESSAGE);

    // 4. Internet returns -> clears stale offline state automatically.
    store.getState().setOsOnline(true);
    expect(connectionDiagnosis(store.getState())).toBe("online");
    expect(offlineReason(store.getState())).toBeNull();

    // 2. OS says connected (dead cellular / tunnel), both Home and relay/cloud probe fail -> offline_no_internet.
    store.getState().noteFailure("Can't reach OpenSecond", 10_000);
    store.getState().setInternetProbe("offline", 10_500);
    expect(connectionDiagnosis(store.getState())).toBe("offline_no_internet");
    expect(offlineReason(store.getState())).toBe(NO_INTERNET_MESSAGE);

    // 3a. OS connected, probe reaches relay/cloud quickly while Home times out -> slow_connecting.
    store.getState().noteFailure("Connection timed out", 10_000 + quietMs, { failureKind: "timeout" });
    store.getState().setInternetProbe("online", 10_500 + quietMs);
    expect(connectionDiagnosis(store.getState())).toBe("slow_connecting");
    expect(offlineReason(store.getState())).toBeNull();

    // 3b. OS connected, probe reaches relay/cloud AND relay/directory confirms Home offline -> server_unreachable.
    store.getState().setHomeOfflineConfirmed(true);
    expect(connectionDiagnosis(store.getState())).toBe("server_unreachable");
    expect(offlineReason(store.getState())).toBe("Connection timed out");

    // Stale probe success while OS is offline is ignored.
    store.getState().setOsOnline(false);
    store.getState().setInternetProbe("online", 20_000);
    expect(store.getState().internetProbe).toBe("offline");
    expect(connectionDiagnosis(store.getState())).toBe("offline_no_internet");
  });
});

describe("live", () => {
  it("prefers the stream's line while connected, the poll's otherwise", () => {
    const store = createLiveStore();
    const polled = { text: "", doing: "From the poll" };
    expect(liveLine(store.getState(), 1, polled)).toBe(polled);
    store.getState().setFollowing(1, true);
    expect(liveLine(store.getState(), 1, polled)).toBeNull();
    store.getState().set(1, { text: "", doing: "Streamed" });
    expect(liveLine(store.getState(), 1, polled)).toEqual({ text: "", doing: "Streamed" });
    store.getState().setFollowing(1, false);
    expect(store.getState().byRoom[1]).toBeNull();
  });

  it("keeps the same state for the same line", () => {
    const store = createLiveStore();
    store.getState().set(2, { text: "", doing: "A" });
    const before = store.getState();
    store.getState().set(2, { text: "", doing: "A" });
    expect(store.getState()).toBe(before);
  });

  it("updates when steps or thinking change and supports v2 delta/handoff", () => {
    const store = createLiveStore();
    const stepA = { id: "s1", kind: "tool", label: "Reading main.rs", status: "running" };
    const stepADone = { id: "s1", kind: "tool", label: "Reading main.rs", status: "done" };
    store.getState().set(3, { text: "", doing: "Working", steps: [stepA] });
    const first = store.getState();
    store.getState().set(3, { text: "", doing: "Working", steps: [stepADone] });
    expect(store.getState()).not.toBe(first);

    store.getState().setFollowing(3, true);
    store.getState().applySnapshot(3, { seq: 1, live: null });
    store.getState().applyStep(3, {
      turn: 9,
      seq: 2,
      doing: "Editing",
      steps: [stepA],
      groups: [{ id: "g1", kind: "read", summary: "Read 2 files", status: "done", count: 2 }],
    });
    store.getState().applyPlan(3, {
      turn: 9,
      seq: 3,
      source: "acp_steps",
      items: [{ id: "1", title: "Inspect", status: "done" }],
    });
    store.getState().applySubagent(3, {
      turn: 9,
      seq: 4,
      subagents: [{ id: "sub-1", role: "Researcher", status: "running", toolCount: 2 }],
    });
    store.getState().applyThink(3, { turn: 9, seq: 5, start: true, text: "Inspecting...", heading: "Planning" });
    store.getState().applySnapshot(3, {
      seq: 6,
      live: { text: "", doing: "Editing", steps: [stepA], turn: 9 },
    });
    expect(store.getState().byRoom[3]?.plan).toHaveLength(1);
    expect(store.getState().byRoom[3]?.groups).toHaveLength(1);
    expect(store.getState().byRoom[3]?.subagents).toHaveLength(1);
    expect(store.getState().thinkingHeading[3]).toBe("Planning");

    store.getState().applyDelta(3, { turn: 9, seq: 7, start: true, text: "Hello " });
    store.getState().applyDelta(3, { turn: 9, seq: 8, text: "world!" });
    expect(store.getState().byRoom[3]?.text).toBe("Hello world!");
    expect(store.getState().byRoom[3]?.thinking).toBe("Inspecting...");
    expect(store.getState().thinkingHeading[3]).toBe("Planning");
    expect(store.getState().doingSeq[3]).toBeGreaterThan(1);

    store.getState().handOff(3, null, 403);
    expect(store.getState().byRoom[3]?.text).toBe("Hello world!");
    expect(store.getState().handedOffId[3]).toBeUndefined();

    store.getState().handOff(3, 9, 404);
    expect(store.getState().byRoom[3]).toBeNull();
    expect(store.getState().handedOffId[3]).toBe(404);
    expect(store.getState().lastEndedTurn[3]).toBe(9);
  });

  it("clears working state immediately on handoff and ignores stale ended-turn polls", () => {
    const store = createLiveStore();
    const stalePoll = { text: "Hello world!", doing: "Replying", turn: 9 };

    store.getState().setFollowing(4, true);
    store.getState().applyDelta(4, { turn: 9, seq: 1, start: true, text: "Hello world!" });
    expect(isRoomWorking(store.getState(), 4, { here: true, live: stalePoll, busy: true })).toBe(true);

    const handedOff = store.getState().handOff(4, 9, 501);
    expect(handedOff).toBe(true);
    expect(store.getState().byRoom[4]).toBeNull();
    expect(store.getState().lastEndedTurn[4]).toBe(9);
    expect(liveLine(store.getState(), 4, stalePoll)).toBeNull();
    expect(isRoomWorking(store.getState(), 4, { here: true, live: stalePoll, busy: true })).toBe(false);
    expect(isRoomWorking(store.getState(), 4, { here: true, live: stalePoll, busy: true, threadRunning: true })).toBe(true);

    const cachedCleared = clearPolledRoomLive(4, { room: 4, busy: true, live: stalePoll, thread: null });
    expect(cachedCleared).toEqual({ room: 4, busy: false, live: null, thread: null });

    const threadKept = clearPolledRoomLive(4, {
      room: 4,
      busy: true,
      live: stalePoll,
      thread: { running: true },
    });
    expect(threadKept).toEqual({ room: 4, busy: true, live: null, thread: { running: true } });

    // Even after SSE disconnects, stale ended-turn polls do not resurrect turn 9.
    store.getState().setFollowing(4, false);
    expect(liveLine(store.getState(), 4, stalePoll)).toBeNull();
    expect(isRoomWorking(store.getState(), 4, { here: true, live: stalePoll, busy: true })).toBe(false);
    expect(reconcilePolledState(store.getState(), 4, { room: 4, busy: true, live: stalePoll })).toEqual({
      room: 4,
      busy: false,
      live: null,
    });

    // A newer turn (> lastEndedTurn) still works via poll fallback when disconnected.
    const nextPoll = { text: "Next reply", doing: "Working", turn: 10 };
    expect(liveLine(store.getState(), 4, nextPoll)).toEqual(nextPoll);
    expect(isRoomWorking(store.getState(), 4, { here: true, live: nextPoll, busy: true })).toBe(true);
    expect(reconcilePolledState(store.getState(), 4, { room: 4, busy: true, live: nextPoll })).toEqual({
      room: 4,
      busy: true,
      live: nextPoll,
    });

    // Stale endTurn for an older turn does not clear a newer active turn.
    store.getState().setFollowing(4, true);
    store.getState().applyDelta(4, { turn: 11, seq: 2, start: true, text: "Turn 11" });
    store.getState().endTurn(4, 10);
    expect(store.getState().byRoom[4]?.text).toBe("Turn 11");
    expect(store.getState().lastEndedTurn[4]).toBe(10);
    store.getState().endTurn(4, 11);
    expect(store.getState().byRoom[4]).toBeNull();
    expect(store.getState().lastEndedTurn[4]).toBe(11);
  });

  it("preserves and compares live context snapshots", () => {
    const store = createLiveStore();
    const ctx1 = {
      usedTokens: 12_000,
      maxTokens: 200_000,
      percent: 6,
      estimated: false,
      updatedAt: "2026-12-03T12:00:00.000Z",
    };
    const ctx2 = {
      usedTokens: 30_000,
      maxTokens: 200_000,
      percent: 15,
      estimated: false,
      updatedAt: "2026-12-03T12:01:00.000Z",
    };
    store.getState().applySnapshot(5, { seq: 1, live: { text: "Hi", doing: "Thinking", turn: 1, context: ctx1 } });
    const afterFirst = store.getState();
    store.getState().applySnapshot(5, { seq: 2, live: { text: "Hi", doing: "Thinking", turn: 1 } });
    expect(store.getState().byRoom[5]?.context).toEqual(ctx1);
    expect(store.getState()).toBe(afterFirst);

    store.getState().applySnapshot(5, { seq: 3, live: { text: "Hi", doing: "Thinking", turn: 1, context: ctx2 } });
    expect(store.getState()).not.toBe(afterFirst);
    expect(store.getState().byRoom[5]?.context).toEqual(ctx2);
  });
});

/** A storage kept in memory, as the device's is across launches. */
function memoryStorage(saved = new Map<string, string>()): StateStorage {
  return {
    getItem: (k) => saved.get(k) ?? null,
    setItem: (k, v) => void saved.set(k, v),
    removeItem: (k) => void saved.delete(k),
  };
}

describe("prefs", () => {
  it("keeps the theme, room and Needs you grouping across launches", async () => {
    const storage = memoryStorage();
    const first = createPrefsStore(storage);
    first.getState().setTheme("dark");
    first.getState().setRoom(4);
    first.getState().setNeedsGrouping("when");
    first.getState().setSessionFilter({ workers: ["lead", "helper"], machines: ["machine-b"] });
    const second = createPrefsStore(storage);
    await second.persist.rehydrate();
    expect(second.getState()).toMatchObject({
      theme: "dark",
      room: 4,
      needsGrouping: "when",
      sessionFilter: { workers: ["lead", "helper"], machines: ["machine-b"] },
    });
  });

  it("shows the agents, below the rooms, when an older save has neither", async () => {
    const saved = new Map([["opensecond.prefs", JSON.stringify({ state: { theme: "light", room: 2 }, version: 1 })]]);
    const store = createPrefsStore(memoryStorage(saved));
    await store.persist.rehydrate();
    expect(store.getState()).toMatchObject({ theme: "light", room: 2, showAgents: true, agentsPlace: "below" });
  });

  it("keeps whether the server keeps task plans across launches, off on an older save", async () => {
    const saved = new Map([["opensecond.prefs", JSON.stringify({ state: { theme: "light", room: 2 }, version: 1 })]]);
    const older = createPrefsStore(memoryStorage(saved));
    await older.persist.rehydrate();
    expect(older.getState().taskPlans).toBe(false);
    const storage = memoryStorage();
    createPrefsStore(storage).getState().setTaskPlans(true);
    const again = createPrefsStore(storage);
    await again.persist.rehydrate();
    expect(again.getState().taskPlans).toBe(true);
  });

  it("keeps hidden agents and where they sit across launches", async () => {
    const storage = memoryStorage();
    const first = createPrefsStore(storage);
    first.getState().setShowAgents(false);
    first.getState().setAgentsPlace("above");
    const second = createPrefsStore(storage);
    await second.persist.rehydrate();
    expect(second.getState()).toMatchObject({ showAgents: false, agentsPlace: "above" });
  });
});
