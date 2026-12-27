import type { ChatMsg, Live, QueuedMessage, RoomContextUsage } from "@opensecond/api-types";
import { describe, expect, it, vi } from "vitest";
import {
  OWN_LIVE_KEY,
  activeAgentIds,
  applyRoomStreamEvent,
  clearPolledRoomLive,
  createLiveStore,
  isRoomWorking,
  isStalePolledLive,
  isTurnTyping,
  liveAgentKey,
  liveLine,
  liveTurns,
  reconcilePolledState,
  sameLive,
  shouldUsePerRoomSse,
} from "./liveStore";

function lane(agentId: string, agentName: string, turn: number, doing = "Thinking"): Live {
  return { text: "", doing, turn, agentId, agentName, startedAt: "2026-12-16T09:00:00Z" };
}

function busyChannel(room = 5) {
  const store = createLiveStore();
  store.getState().setFollowing(room, true);
  store.getState().applySnapshot(room, {
    seq: 1,
    live: { text: "", doing: "Thinking", turn: 3, agentId: "main", agentName: "Main" },
    lanes: [lane("analyst", "Research Analyst", 4), lane("release-ops", "Release Ops", 5)],
  });
  return store;
}

describe("liveStore — core lifecycle & handoff", () => {
  it("accumulates live deltas/steps/plan/subagents/think and clears atomically on handoff", () => {
    const store = createLiveStore();
    store.getState().setFollowing(1, true);
    store.getState().applySnapshot(1, { seq: 1, live: null });
    store.getState().applyStep(1, {
      turn: 9,
      seq: 2,
      doing: "Reading config",
      steps: [{ id: "s1", kind: "tool", label: "Reading config.toml", status: "running" }],
      groups: [{ id: "g1", kind: "read", summary: "Read 2 files", status: "done", count: 2 }],
    });
    store.getState().applyPlan(1, {
      turn: 9,
      seq: 3,
      source: "acp_steps",
      items: [{ id: "p1", title: "Audit", status: "in_progress" }],
    });
    store.getState().applySubagent(1, {
      turn: 9,
      seq: 4,
      subagents: [{ id: "sub-1", role: "Researcher", status: "running", toolCount: 2 }],
    });
    store.getState().applyThink(1, { turn: 9, seq: 5, start: true, text: "Inspecting...", heading: "Planning" });
    store.getState().applySnapshot(1, {
      seq: 6,
      live: { text: "", doing: "Reading config", steps: [], turn: 9 },
    });
    store.getState().applyDelta(1, { turn: 9, seq: 7, start: true, text: "Hello " });
    store.getState().applyDelta(1, { turn: 9, seq: 8, text: "world" });

    expect(store.getState().byRoom[1]?.text).toBe("Hello world");
    expect(store.getState().byRoom[1]?.plan).toHaveLength(1);
    expect(store.getState().byRoom[1]?.groups).toHaveLength(1);
    expect(store.getState().byRoom[1]?.subagents).toHaveLength(1);
    expect(store.getState().byRoom[1]?.thinking).toBe("Inspecting...");
    expect(store.getState().thinkingHeading[1]).toBe("Planning");
    expect(store.getState().doingSeq[1]).toBeGreaterThan(1);
    expect(isRoomWorking(store.getState(), 1, { here: true })).toBe(true);

    expect(store.getState().handOff(1, null, 554)).toBe(false);
    expect(store.getState().byRoom[1]?.text).toBe("Hello world");
    expect(store.getState().handedOffId[1]).toBeUndefined();

    expect(store.getState().handOff(1, 9, 555)).toBe(true);
    expect(store.getState().byRoom[1]).toBeNull();
    expect(store.getState().thinkingHeading[1]).toBeNull();
    expect(store.getState().handedOffId[1]).toBe(555);
    expect(store.getState().lastEndedTurn[1]).toBe(9);
    expect(isRoomWorking(store.getState(), 1, { here: true, busy: true, live: { text: "stale", doing: "Reading", turn: 9 } })).toBe(false);
  });

  it("prefers the stream's line while connected and falls back to non-stale polls otherwise", () => {
    const store = createLiveStore();
    const polled: Live = { text: "", doing: "From the poll", turn: 9 };
    expect(liveLine(store.getState(), 1, polled)).toBe(polled);
    expect(isRoomWorking(store.getState(), 1, { here: false, live: polled, busy: true })).toBe(false);
    expect(isRoomWorking(store.getState(), 1, { here: false, live: null, busy: false, threadRunning: true })).toBe(true);

    store.getState().setFollowing(1, true);
    expect(liveLine(store.getState(), 1, polled)).toBeNull();
    expect(isRoomWorking(store.getState(), 1, { here: true, live: polled, busy: true })).toBe(false);
    store.getState().set(1, { text: "", doing: "Streamed", turn: 9 });
    expect(liveLine(store.getState(), 1, polled)).toEqual({ text: "", doing: "Streamed", turn: 9 });
    store.getState().setFollowing(1, false);
    expect(store.getState().byRoom[1]).toBeNull();
  });

  it("strips stale polled live and busy flags after turn handoff while preserving threadRunning", () => {
    const store = createLiveStore();
    const stalePoll: Live = { text: "Done", doing: "Finishing", turn: 12 };
    store.getState().setFollowing(1, true);
    store.getState().applyDelta(1, { turn: 12, seq: 1, text: "Done" });
    store.getState().handOff(1, 12, 800);

    expect(isStalePolledLive(store.getState(), 1, stalePoll)).toBe(true);
    expect(clearPolledRoomLive(1, { room: 1, busy: true, live: stalePoll, thread: null })).toEqual({
      room: 1,
      busy: false,
      live: null,
      thread: null,
    });
    expect(clearPolledRoomLive(1, { room: 1, busy: true, live: stalePoll, thread: { running: true } })).toEqual({
      room: 1,
      busy: true,
      live: null,
      thread: { running: true },
    });
    // Ignores mismatched room id.
    const otherRoom = { room: 2, busy: true, live: stalePoll };
    expect(clearPolledRoomLive(1, otherRoom)).toBe(otherRoom);

    store.getState().setFollowing(1, false);
    expect(reconcilePolledState(store.getState(), 1, { room: 1, busy: true, live: stalePoll })).toEqual({
      room: 1,
      busy: false,
      live: null,
    });
    const nextPoll: Live = { text: "Next", doing: "Working", turn: 13 };
    expect(reconcilePolledState(store.getState(), 1, { room: 1, busy: true, live: nextPoll })).toEqual({
      room: 1,
      busy: true,
      live: nextPoll,
    });
  });

  it("ignores older turn_end events when a newer turn is already active", () => {
    const store = createLiveStore();
    store.getState().applyDelta(1, { turn: 15, seq: 1, text: "Next turn" });
    store.getState().endTurn(1, 14);
    expect(store.getState().byRoom[1]?.turn).toBe(15);
    expect(store.getState().lastEndedTurn[1]).toBe(14);
    store.getState().endTurn(1, 15);
    expect(store.getState().byRoom[1]).toBeNull();
    expect(store.getState().lastEndedTurn[1]).toBe(15);
  });

  it("preserves and compares live context, step files, and subagent metadata", () => {
    const ctx1: RoomContextUsage = {
      usedTokens: 12_000,
      maxTokens: 200_000,
      percent: 6,
      estimated: false,
      updatedAt: "2026-12-03T12:00:00.000Z",
    };
    const ctx2: RoomContextUsage = { ...ctx1, usedTokens: 30_000, percent: 15, updatedAt: "2026-12-03T12:01:00.000Z" };

    const store = createLiveStore();
    store.getState().applySnapshot(5, { seq: 1, live: { text: "Hi", doing: "Thinking", turn: 1, context: ctx1 } });
    const afterFirst = store.getState();
    store.getState().applySnapshot(5, { seq: 2, live: { text: "Hi", doing: "Thinking", turn: 1 } });
    expect(store.getState().byRoom[5]?.context).toEqual(ctx1);
    expect(store.getState()).toBe(afterFirst);

    store.getState().applySnapshot(5, { seq: 3, live: { text: "Hi", doing: "Thinking", turn: 1, context: ctx2 } });
    expect(store.getState()).not.toBe(afterFirst);
    expect(store.getState().byRoom[5]?.context).toEqual(ctx2);

    const base: Live = {
      text: "",
      doing: "Working",
      steps: [{ id: "s1", kind: "tool", label: "Read", status: "done", detail: { files: [{ path: "a.ts", edited: false }] } }],
      subagents: [{ id: "sub1", role: "Worker", status: "running", conversationId: "c1", model: "m1", recentSteps: ["step1"] }],
    };
    expect(sameLive(base, { ...base, steps: [{ id: "s1", kind: "tool", label: "Read", status: "done", detail: { files: [] } }] })).toBe(
      false,
    );
    expect(sameLive(base, { ...base, subagents: [{ ...base.subagents![0]!, conversationId: "c2" }] })).toBe(false);
    expect(sameLive(base, { ...base, subagents: [{ ...base.subagents![0]!, model: "m2" }] })).toBe(false);
    expect(sameLive(base, { ...base, subagents: [{ ...base.subagents![0]!, recentSteps: [] }] })).toBe(false);
    expect(sameLive({ text: "", doing: undefined }, { text: "", doing: null })).toBe(true);
  });
});

describe("liveStore — multi-agent lanes", () => {
  it("keeps parallel Agents apart and apart from the room's own turn", () => {
    const store = busyChannel(5);
    const s = store.getState();
    s.applyStep(5, { turn: 4, seq: 2, doing: "Reading files", agentId: "analyst", agentName: "Research Analyst" });
    s.applyStep(5, { turn: 5, seq: 3, doing: "Verifying build", agentId: "release-ops", agentName: "Release Ops" });
    s.applyDelta(5, { turn: 4, seq: 4, start: true, text: "Three risks", agentId: "analyst" });
    s.applyThink(5, { turn: 5, seq: 5, start: true, text: "CI is green", heading: "Checking CI", agentId: "release-ops" });
    s.applyStep(5, { turn: 3, seq: 6, doing: "Writing", agentId: "main" });

    const now = store.getState();
    expect(now.lanes[5]?.analyst).toMatchObject({ doing: "Reading files", text: "Three risks" });
    expect(now.lanes[5]?.analyst?.thinking ?? null).toBeNull();
    expect(now.lanes[5]?.["release-ops"]).toMatchObject({ doing: "Verifying build", text: "", thinking: "CI is green" });
    expect(now.byRoom[5]).toMatchObject({ doing: "Writing", text: "", agentId: "main" });
    expect(liveTurns(now, 5).map(liveAgentKey)).toEqual(["main", "analyst", "release-ops"]);
    expect([...activeAgentIds(now, 5)]).toEqual(["main", "analyst", "release-ops"]);
  });

  it("hands off and ends only the targeted Agent lane", () => {
    const store = busyChannel(5);
    expect(store.getState().handOff(5, 4, 901, "analyst")).toBe(true);
    expect(store.getState().lanes[5]?.analyst).toBeUndefined();
    expect(store.getState().byRoom[5]?.turn).toBe(3);
    expect(store.getState().lastEndedTurn[5]).toBeUndefined();

    // Stale end for another turn id leaves the lane running.
    store.getState().endTurn(5, 99, "release-ops");
    expect(store.getState().lanes[5]?.["release-ops"]).toBeDefined();
    store.getState().endTurn(5, 5, "release-ops");
    expect(store.getState().lanes[5]).toEqual({});
    expect(store.getState().byRoom[5]?.doing).toBe("Thinking");

    store.getState().endTurn(5, 3, "main");
    expect(store.getState().byRoom[5]).toBeNull();
    expect(liveTurns(store.getState(), 5)).toEqual([]);
  });

  it("treats a snapshot as the whole room while preserving longer streamed text", () => {
    const store = busyChannel(5);
    store.getState().applyDelta(5, { turn: 4, seq: 2, start: true, text: "Three risks found", agentId: "analyst" });
    store.getState().applySnapshot(5, {
      seq: 3,
      live: null,
      lanes: [{ text: "Three", doing: "Comparing notes", turn: 4, agentId: "analyst", agentName: "Research Analyst" }],
    });
    const now = store.getState();
    expect(now.byRoom[5]).toBeNull();
    expect(Object.keys(now.lanes[5] ?? {})).toEqual(["analyst"]);
    expect(now.lanes[5]?.analyst).toMatchObject({ text: "Three risks found", doing: "Comparing notes" });
    expect(liveTurns(now, 5).map(liveAgentKey)).toEqual(["analyst"]);
  });

  it("routes unattributed older-server events and unknown agents to the own turn and drops lanes on disconnect", () => {
    const store = createLiveStore();
    store.getState().setFollowing(1, true);
    store.getState().applySnapshot(1, { seq: 1, live: { text: "", doing: "Thinking", turn: 2 } });
    store.getState().applyDelta(1, { turn: 2, seq: 2, start: true, text: "Hi" });
    expect(store.getState().byRoom[1]?.text).toBe("Hi");
    expect(store.getState().lanes[1] ?? {}).toEqual({});
    expect([...activeAgentIds(store.getState(), 1)]).toEqual([OWN_LIVE_KEY]);
    store.getState().applyStep(1, { turn: 2, seq: 3, doing: "Reading", agentId: "scribe" });
    expect(store.getState().byRoom[1]?.doing).toBe("Reading");

    const busy = busyChannel(7);
    busy.getState().setFollowing(7, false);
    expect(busy.getState().lanes[7]).toEqual({});
    expect(liveTurns(busy.getState(), 7, { text: "", doing: "Thinking", turn: 9 }).map(liveAgentKey)).toEqual([OWN_LIVE_KEY]);
  });
});

describe("liveStore — v5 typing & turn outcomes", () => {
  it("tracks typingStateByRoom across thinking -> tooling -> composing -> idle with heartbeat referential equality", () => {
    const store = createLiveStore();
    store.getState().setFollowing(2, true);
    const steps = [
      { id: "s1", label: "Reviewed launch brief", state: "done" as const },
      { id: "s2", label: "Comparing venue hold windows", state: "doing" as const },
    ];
    store.getState().applyTyping(2, {
      turn: 30,
      seq: 1,
      agentId: "main",
      agentName: "Maya",
      state: "thinking",
      startedAt: "2026-12-24T10:00:00Z",
      thinkingSteps: steps,
    });
    expect(store.getState().typingStateByRoom[2]?.main).toBe("thinking");
    expect(store.getState().byRoom[2]?.thinkingSteps).toEqual(steps);
    expect(isTurnTyping(store.getState().byRoom[2]!, store.getState().typingStateByRoom[2]?.main)).toBe(false);

    // Identical heartbeat omitting thinkingSteps preserves steps and reference equality.
    const sameRef = store.getState();
    store.getState().applyTyping(2, {
      turn: 30,
      seq: 2,
      agentId: "main",
      agentName: "Maya",
      state: "thinking",
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState()).toBe(sameRef);

    // Phase change thinking -> composing emits a new state even with identical Live fields.
    store.getState().applyTyping(2, {
      turn: 30,
      seq: 3,
      agentId: "main",
      agentName: "Maya",
      state: "composing",
      hint: "Thinking",
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState().typingStateByRoom[2]?.main).toBe("composing");
    expect(isTurnTyping(store.getState().byRoom[2]!, store.getState().typingStateByRoom[2]?.main)).toBe(true);

    // Concurrent agent typing stays isolated and promotes on delta.
    store.getState().applyTyping(2, {
      turn: 31,
      seq: 4,
      agentId: "coder",
      agentName: "Theo",
      state: "tooling",
      startedAt: "2026-12-24T10:00:01Z",
    });
    expect(store.getState().typingStateByRoom[2]?.coder).toBe("tooling");
    store.getState().applyDelta(2, { turn: 31, seq: 5, start: true, text: "Draft reply", agentId: "coder" });
    expect(store.getState().typingStateByRoom[2]?.coder).toBe("composing");

    expect(store.getState().handOff(2, 30, 901, "main")).toBe(true);
    expect(store.getState().typingStateByRoom[2]?.main).toBeUndefined();
    expect(store.getState().typingStateByRoom[2]?.coder).toBe("composing");

    store.getState().applyTyping(2, {
      turn: 31,
      seq: 6,
      agentId: "coder",
      agentName: "Theo",
      state: "idle",
      startedAt: "2026-12-24T10:00:01Z",
    });
    expect(store.getState().lanes[2]?.coder).toBeUndefined();
    expect(store.getState().typingStateByRoom[2]?.coder).toBeUndefined();
  });

  it("records stopped/failed outcomes and clears stale outcomes on new activity across all entry points", () => {
    const store = createLiveStore();
    store.getState().set(1, {
      turn: 7,
      agentId: "maya",
      agentName: "Maya",
      doing: "Drafting",
      text: "Here are two quiet New York lofts under $4,500 USD.",
    });
    store.getState().endTurn(1, 7, "maya", "stopped");
    expect(store.getState().lastOutcomeByRoom[1]).toMatchObject({
      kind: "stopped",
      turn: 7,
      agentId: "maya",
      agentName: "Maya",
      partialText: "Here are two quiet New York lofts under $4,500 USD.",
      detail: null,
    });

    // Idle snapshot with live: null preserves the outcome.
    store.getState().applySnapshot(1, { seq: 1, live: null, lanes: [] });
    expect(store.getState().lastOutcomeByRoom[1]?.kind).toBe("stopped");

    // Active snapshot clears the outcome even when live is identical to prior (null -> active).
    store.getState().applySnapshot(1, { seq: 2, live: { text: "", doing: "Thinking", turn: 8, agentId: "maya" } });
    expect(store.getState().lastOutcomeByRoom[1]).toBeNull();

    // Timeout outcome on lane, cleared by applyDelta.
    store.getState().applySnapshot(1, {
      seq: 3,
      live: { text: "", doing: "Thinking", turn: 8, agentId: "maya" },
      lanes: [lane("designer", "Designer", 9, "Working")],
    });
    store.getState().endTurn(1, 9, "designer", "timeout");
    expect(store.getState().lastOutcomeByRoom[1]).toMatchObject({
      kind: "failed",
      turn: 9,
      agentId: "designer",
      detail: "request timed out",
    });
    store.getState().applyDelta(1, { turn: 8, seq: 4, start: true, text: "Hello", agentId: "maya" });
    expect(store.getState().lastOutcomeByRoom[1]).toBeNull();

    // Error outcome cleared by applyStep.
    store.getState().endTurn(1, 8, "maya", "error");
    expect(store.getState().lastOutcomeByRoom[1]).toMatchObject({ kind: "failed", detail: "something went wrong" });
    store.getState().applyStep(1, { turn: 10, seq: 5, doing: "Checking" });
    expect(store.getState().lastOutcomeByRoom[1]).toBeNull();

    // Cancelled outcome cleared by applyTyping.
    store.getState().endTurn(1, 10, null, "cancelled");
    expect(store.getState().lastOutcomeByRoom[1]?.kind).toBe("stopped");
    store
      .getState()
      .applyTyping(1, { turn: 11, seq: 6, agentId: "maya", agentName: "Maya", state: "thinking", startedAt: "2026-12-25T00:00:00Z" });
    expect(store.getState().lastOutcomeByRoom[1]).toBeNull();

    // Manual clearOutcome.
    store.getState().endTurn(1, 11, "maya", "failed");
    expect(store.getState().lastOutcomeByRoom[1]?.kind).toBe("failed");
    store.getState().clearOutcome(1);
    expect(store.getState().lastOutcomeByRoom[1]).toBeNull();
  });
});

describe("liveStore — SSE routing & applyRoomStreamEvent", () => {
  it("selects per-room SSE only when Home SSE is unsupported or focus reports unsupported", () => {
    expect(shouldUsePerRoomSse({ homeSseSupported: true, homeFocusSupported: true })).toBe(false);
    expect(shouldUsePerRoomSse({ homeSseSupported: true, homeFocusSupported: null })).toBe(false);
    expect(shouldUsePerRoomSse({ homeSseSupported: true, homeFocusSupported: false })).toBe(true);
    expect(shouldUsePerRoomSse({ homeSseSupported: false, homeFocusSupported: true })).toBe(true);
  });

  it("applies all 10 RoomStreamEvent kinds and invokes callbacks accurately", () => {
    const liveStore = createLiveStore();
    liveStore.getState().setFollowing(10, true);
    const onUpdateContext = vi.fn();
    const onClearCachedLive = vi.fn();
    const onChatMessage = vi.fn();
    const onQueue = vi.fn();
    const onRefreshNeeded = vi.fn();
    const existingIds = new Set<number>();
    const hasMessage = (_room: number, id: number) => existingIds.has(id);

    const ctx: RoomContextUsage = {
      usedTokens: 500,
      maxTokens: 1000,
      percent: 50,
      estimated: false,
      updatedAt: "2026-12-27T00:00:00Z",
    };

    const dispatch = (event: Parameters<typeof applyRoomStreamEvent>[0]["event"]) =>
      applyRoomStreamEvent({
        room: 10,
        event,
        liveStore,
        onUpdateContext,
        onClearCachedLive,
        onChatMessage,
        onQueue,
        onRefreshNeeded,
        hasMessage,
      });

    dispatch({
      kind: "snapshot",
      payload: { seq: 1, live: { text: "Draft", doing: "Thinking", steps: [], turn: 7, context: ctx }, lanes: [] },
    });
    expect(onUpdateContext).toHaveBeenCalledWith(10, ctx);

    dispatch({ kind: "think", payload: { turn: 7, seq: 2, start: true, text: "Checking notes" } });
    dispatch({ kind: "delta", payload: { turn: 7, seq: 3, start: true, text: "Live answer" } });
    dispatch({ kind: "step", payload: { turn: 7, seq: 4, doing: "Searching", steps: [] } });
    dispatch({ kind: "plan", payload: { turn: 7, seq: 5, items: [{ id: "p1", title: "Step 1", status: "done" }] } });
    dispatch({ kind: "subagent", payload: { turn: 7, seq: 6, subagents: [{ id: "s1", role: "Helper", status: "running" }] } });
    dispatch({
      kind: "typing",
      payload: { turn: 7, seq: 7, agentId: "main", agentName: "Core", state: "composing", startedAt: "2026-12-25T10:00:00Z" },
    });

    const msg = { id: 99, text: "Done", mine: false, at: "2026-12-27T00:00:01Z", time: "00:00" } as ChatMsg;
    dispatch({ kind: "chat_message", payload: { message: msg, turn: 7, agentId: "main" } });
    expect(onChatMessage).toHaveBeenCalledWith(10, msg, { turn: 7, agentId: "main" });

    const queued: QueuedMessage[] = [{ id: 1, text: "Follow-up", at: "2026-12-27T00:00:02Z" }];
    dispatch({ kind: "queue", payload: { queued } });
    expect(onQueue).toHaveBeenCalledWith(10, queued);

    // Snapshot changing turn triggers refresh.
    dispatch({ kind: "snapshot", payload: { seq: 8, live: { text: "", doing: "New", steps: [], turn: 8 }, lanes: [] } });
    expect(onRefreshNeeded).toHaveBeenCalledTimes(1);

    // Snapshot becoming null clears cached live and requests refresh since before !== null.
    dispatch({ kind: "snapshot", payload: { seq: 9, live: null, lanes: [] } });
    expect(onClearCachedLive).toHaveBeenCalledTimes(1);
    expect(onRefreshNeeded).toHaveBeenCalledTimes(2);

    // turn_end with missing messageId triggers refresh; present messageId does not.
    dispatch({ kind: "step", payload: { turn: 10, seq: 10, doing: "Working" } });
    dispatch({ kind: "turn_end", payload: { turn: 10, seq: 11, reason: "replied", messageId: 123 } });
    expect(onClearCachedLive).toHaveBeenCalledTimes(2);
    expect(onRefreshNeeded).toHaveBeenCalledTimes(3);

    existingIds.add(124);
    dispatch({ kind: "turn_end", payload: { turn: 11, seq: 12, reason: "replied", messageId: 124 } });
    expect(onRefreshNeeded).toHaveBeenCalledTimes(3);
  });
});
