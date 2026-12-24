import { describe, expect, it } from "vitest";
import type { Live } from "@/api";
import { OWN_LIVE_KEY, activeAgentIds, createLiveStore, isTurnTyping, liveAgentKey, liveTurns } from "@/state/live";

const ROOM = 7;

function lane(agentId: string, agentName: string, turn: number, doing = "Thinking"): Live {
  return { text: "", doing, turn, agentId, agentName, startedAt: "2026-12-16T09:00:00Z" };
}

/** A Channel whose own assistant works while two other Agents work beside it. */
function busyChannel() {
  const store = createLiveStore();
  store.getState().setFollowing(ROOM, true);
  store.getState().applySnapshot(ROOM, {
    seq: 1,
    live: { text: "", doing: "Thinking", turn: 3, agentId: "main", agentName: "Main" },
    lanes: [lane("analyst", "Research Analyst", 4), lane("release-ops", "Release Ops", 5)],
  });
  return store;
}

describe("live lanes", () => {
  it("keeps two Agents streaming at once apart, and apart from the Channel's own turn", () => {
    const store = busyChannel();
    const s = store.getState();
    s.applyStep(ROOM, { turn: 4, seq: 2, doing: "Reading files", agentId: "analyst" });
    s.applyStep(ROOM, { turn: 5, seq: 3, doing: "Verifying build", agentId: "release-ops" });
    s.applyDelta(ROOM, { turn: 4, seq: 4, start: true, text: "Three risks", agentId: "analyst" });
    s.applyThink(ROOM, { turn: 5, seq: 5, start: true, text: "Checking the pipeline", agentId: "release-ops" });
    s.applyDelta(ROOM, { turn: 3, seq: 6, start: true, text: "Hello", agentId: "main" });

    const now = store.getState();
    expect(now.lanes[ROOM]?.analyst).toMatchObject({ doing: "Reading files", text: "Three risks", turn: 4 });
    expect(now.lanes[ROOM]?.analyst?.thinking ?? null).toBeNull();
    expect(now.lanes[ROOM]?.["release-ops"]).toMatchObject({ doing: "Verifying build", text: "", thinking: "Checking the pipeline" });
    // The own turn (named `main`) stays the own turn, never a lane, and no lane's words leak into it.
    expect(now.byRoom[ROOM]).toMatchObject({ text: "Hello", doing: "Thinking", turn: 3, agentId: "main" });

    expect(liveTurns(now, ROOM).map(liveAgentKey)).toEqual(["main", "analyst", "release-ops"]);
    expect([...activeAgentIds(now, ROOM)]).toEqual(["main", "analyst", "release-ops"]);
  });

  it("ends only the lane a turn_end names, and leaves the own turn and its ended mark alone", () => {
    const store = busyChannel();
    store.getState().endTurn(ROOM, 99, "analyst");
    expect(Object.keys(store.getState().lanes[ROOM] ?? {})).toEqual(["analyst", "release-ops"]);
    store.getState().endTurn(ROOM, 4, "analyst");
    const s = store.getState();
    expect(Object.keys(s.lanes[ROOM] ?? {})).toEqual(["release-ops"]);
    expect(s.byRoom[ROOM]?.turn).toBe(3);
    expect(s.lastEndedTurn[ROOM]).toBeUndefined();
  });

  it("hands a lane's reply off by its turn, leaving the others running", () => {
    const store = busyChannel();
    expect(store.getState().handOff(ROOM, 5, 501, "release-ops")).toBe(true);
    const s = store.getState();
    expect(s.lanes[ROOM]?.["release-ops"]).toBeUndefined();
    expect(s.lanes[ROOM]?.analyst).toBeDefined();
    expect(s.byRoom[ROOM]).not.toBeNull();
    expect(s.handedOffId[ROOM]).toBe(501);
  });

  it("takes a snapshot as the Channel whole: the lanes it names and none other", () => {
    const store = busyChannel();
    store.getState().applyDelta(ROOM, { turn: 4, seq: 2, start: true, text: "Three risks so far", agentId: "analyst" });
    store.getState().applySnapshot(ROOM, { seq: 3, live: null, lanes: [lane("analyst", "Research Analyst", 4, "Comparing notes")] });
    const s = store.getState();
    expect(s.byRoom[ROOM]).toBeNull();
    expect(Object.keys(s.lanes[ROOM] ?? {})).toEqual(["analyst"]);
    // The same turn keeps the longer text it already streamed.
    expect(s.lanes[ROOM]?.analyst).toMatchObject({ doing: "Comparing notes", text: "Three risks so far" });
    expect(liveTurns(s, ROOM).map(liveAgentKey)).toEqual(["analyst"]);
  });

  it("reads an older server's events, with no Agent, as the own turn exactly as before", () => {
    const store = createLiveStore();
    store.getState().setFollowing(ROOM, true);
    store.getState().applySnapshot(ROOM, { seq: 1, live: { text: "", doing: "Thinking", turn: 2 } });
    store.getState().applyDelta(ROOM, { turn: 2, seq: 2, start: true, text: "Hi" });
    store.getState().applyStep(ROOM, { turn: 2, seq: 3, doing: "Reading files" });
    const s = store.getState();
    expect(s.lanes[ROOM] ?? {}).toEqual({});
    expect(s.byRoom[ROOM]).toMatchObject({ text: "Hi", doing: "Reading files" });
    expect([...activeAgentIds(s, ROOM)]).toEqual([OWN_LIVE_KEY]);
    store.getState().endTurn(ROOM, 2);
    expect(store.getState().byRoom[ROOM]).toBeNull();
    expect(store.getState().lastEndedTurn[ROOM]).toBe(2);
  });

  it("routes an event naming an Agent with no lane to the own turn", () => {
    const store = createLiveStore();
    store.getState().setFollowing(ROOM, true);
    store.getState().applyStep(ROOM, { turn: 8, seq: 1, doing: "Reading files", agentId: "scribe" });
    expect(store.getState().byRoom[ROOM]?.doing).toBe("Reading files");
    expect(store.getState().lanes[ROOM] ?? {}).toEqual({});
  });

  it("drops the lanes when the stream goes away, and shows none from a poll", () => {
    const store = busyChannel();
    store.getState().setFollowing(ROOM, false);
    const s = store.getState();
    expect(s.lanes[ROOM]).toEqual({});
    expect(liveTurns(s, ROOM, { text: "", doing: "Thinking", turn: 9 }).map(liveAgentKey)).toEqual([OWN_LIVE_KEY]);
  });

  it("handles v5 typing heartbeats without needless state updates and supports multi-agent lanes", () => {
    const store = createLiveStore();
    store.getState().setFollowing(ROOM, true);
    store.getState().applyTyping(ROOM, {
      turn: 10,
      seq: 1,
      agentId: "main",
      agentName: "Main",
      state: "thinking",
      hint: null,
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState().byRoom[ROOM]).toMatchObject({ turn: 10, agentId: "main", doing: "Thinking" });

    // Repeating identical heartbeat keeps referential equality (zero needless rerender).
    const before = store.getState();
    store.getState().applyTyping(ROOM, {
      turn: 10,
      seq: 2,
      agentId: "main",
      agentName: "Main",
      state: "thinking",
      hint: null,
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState()).toBe(before);

    // Concurrent agent typing opens its own lane without overwriting the own turn.
    store.getState().applyTyping(ROOM, {
      turn: 11,
      seq: 3,
      agentId: "designer",
      agentName: "Designer",
      state: "tooling",
      hint: "Checking layout",
      startedAt: "2026-12-24T10:00:02Z",
    });
    expect(store.getState().byRoom[ROOM]?.agentId).toBe("main");
    expect(store.getState().lanes[ROOM]?.designer).toMatchObject({ turn: 11, doing: "Checking layout" });

    // Idle typing clears only the matching agent.
    store.getState().applyTyping(ROOM, {
      turn: 11,
      seq: 4,
      agentId: "designer",
      agentName: "Designer",
      state: "idle",
      startedAt: "2026-12-24T10:00:02Z",
    });
    expect(store.getState().lanes[ROOM]?.designer).toBeUndefined();
    expect(store.getState().byRoom[ROOM]?.agentId).toBe("main");
  });

  it("tracks server thinkingSteps across typing updates, omits on heartbeat, plans, and clears on idle", () => {
    const store = createLiveStore();
    store.getState().setFollowing(ROOM, true);
    const steps = [
      { id: "s1", label: "Reviewed launch brief", state: "done" as const },
      { id: "s2", label: "Comparing venue options", state: "doing" as const },
    ];
    store.getState().applyTyping(ROOM, {
      turn: 20,
      seq: 1,
      agentId: "main",
      agentName: "Main",
      state: "thinking",
      startedAt: "2026-12-24T10:00:00Z",
      thinkingSteps: steps,
    });
    expect(store.getState().byRoom[ROOM]?.thinkingSteps).toEqual(steps);

    // Repeating identical heartbeat without thinkingSteps preserves prior steps & referential identity.
    const beforeHeartbeat = store.getState();
    store.getState().applyTyping(ROOM, {
      turn: 20,
      seq: 2,
      agentId: "main",
      agentName: "Main",
      state: "thinking",
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState()).toBe(beforeHeartbeat);
    expect(store.getState().byRoom[ROOM]?.thinkingSteps).toEqual(steps);

    // Plan events carrying updated thinkingSteps refresh the sheet feed.
    const updated = [{ id: "s1", label: "Reviewed launch brief", state: "done" as const }];
    store.getState().applyPlan(ROOM, {
      turn: 20,
      seq: 3,
      items: [{ id: "s1", title: "Reviewed launch brief", status: "done" }],
      thinkingSteps: updated,
    });
    expect(store.getState().byRoom[ROOM]?.thinkingSteps).toEqual(updated);

    // Idle typing clears the active turn and its thinkingSteps.
    store.getState().applyTyping(ROOM, {
      turn: 20,
      seq: 4,
      agentId: "main",
      agentName: "Main",
      state: "idle",
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState().byRoom[ROOM]).toBeNull();
    expect(store.getState().typingStateByRoom[ROOM]?.main).toBeUndefined();
  });

  it("tracks typingStateByRoom across thinking -> tooling -> composing -> idle, deltas, handoff, and endTurn", () => {
    const store = createLiveStore();
    store.getState().setFollowing(ROOM, true);
    store.getState().applyTyping(ROOM, {
      turn: 30,
      seq: 1,
      agentId: "main",
      agentName: "Maya",
      state: "thinking",
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState().typingStateByRoom[ROOM]?.main).toBe("thinking");
    expect(isTurnTyping(store.getState().byRoom[ROOM]!, store.getState().typingStateByRoom[ROOM]?.main)).toBe(false);

    // Duplicate heartbeat keeps referential equality.
    const sameRef = store.getState();
    store.getState().applyTyping(ROOM, {
      turn: 30,
      seq: 2,
      agentId: "main",
      agentName: "Maya",
      state: "thinking",
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState()).toBe(sameRef);

    // Phase change from thinking -> composing updates state even with identical Live fields.
    store.getState().applyTyping(ROOM, {
      turn: 30,
      seq: 3,
      agentId: "main",
      agentName: "Maya",
      state: "composing",
      hint: "Thinking",
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState().typingStateByRoom[ROOM]?.main).toBe("composing");
    expect(isTurnTyping(store.getState().byRoom[ROOM]!, store.getState().typingStateByRoom[ROOM]?.main)).toBe(true);

    // Concurrent lane stays isolated and promotes on delta.
    store.getState().applyTyping(ROOM, {
      turn: 31,
      seq: 4,
      agentId: "coder",
      agentName: "Theo",
      state: "tooling",
      startedAt: "2026-12-24T10:00:01Z",
    });
    expect(store.getState().typingStateByRoom[ROOM]?.coder).toBe("tooling");
    store.getState().applyDelta(ROOM, { turn: 31, seq: 5, start: true, text: "Draft", agentId: "coder" });
    expect(store.getState().typingStateByRoom[ROOM]?.coder).toBe("composing");

    expect(store.getState().handOff(ROOM, 30, 902, "main")).toBe(true);
    expect(store.getState().typingStateByRoom[ROOM]?.main).toBeUndefined();
    expect(store.getState().typingStateByRoom[ROOM]?.coder).toBe("composing");

    store.getState().endTurn(ROOM, 31, "coder");
    expect(store.getState().typingStateByRoom[ROOM]?.coder).toBeUndefined();
  });
});
