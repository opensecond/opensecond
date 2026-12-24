import { describe, expect, it } from "vitest";
import {
  activeAgentIds,
  createLiveStore,
  isRoomWorking,
  isTurnTyping,
  liveAgentKey,
  liveTurns,
  reconcilePolledState,
} from "./liveStore.ts";

describe("Authoritative SSE v3 LiveTurn handoff", () => {
  it("accumulates live deltas/steps/plan and clears streaming bubble atomically on handoff", () => {
    const store = createLiveStore();
    store.getState().setFollowing(1, true);
    store.getState().applyStep(1, { turn: 9, seq: 1, doing: "Reading config", steps: [] });
    store.getState().applyDelta(1, { turn: 9, seq: 2, start: true, text: "Hello " });
    store.getState().applyDelta(1, { turn: 9, seq: 3, text: "world" });
    store.getState().applyPlan(1, {
      turn: 9,
      seq: 4,
      items: [{ id: "s1", title: "Audit", status: "in_progress" }],
    });

    expect(store.getState().byRoom[1]?.text).toBe("Hello world");
    expect(store.getState().byRoom[1]?.plan).toHaveLength(1);
    expect(isRoomWorking(store.getState(), 1, { here: true })).toBe(true);

    const handedOff = store.getState().handOff(1, 9, 555);
    expect(handedOff).toBe(true);
    expect(store.getState().byRoom[1]).toBeNull();
    expect(store.getState().handedOffId[1]).toBe(555);
    expect(store.getState().lastEndedTurn[1]).toBe(9);
    expect(isRoomWorking(store.getState(), 1, { here: true, busy: true, live: { text: "stale", doing: "Reading", turn: 9 } })).toBe(false);
  });

  it("strips stale polled live and busy flags after turn handoff", () => {
    const store = createLiveStore();
    store.getState().setFollowing(1, true);
    store.getState().applyDelta(1, { turn: 12, seq: 1, text: "Done" });
    store.getState().handOff(1, 12, 800);

    const polled = reconcilePolledState(store.getState(), 1, {
      room: 1,
      busy: true,
      live: { text: "Done", doing: "Finishing", turn: 12 },
    });
    expect(polled.live).toBeNull();
    expect(polled.busy).toBe(false);
  });

  it("ignores older turn_end events when a newer turn is already active", () => {
    const store = createLiveStore();
    store.getState().applyDelta(1, { turn: 15, seq: 1, text: "Next turn" });
    store.getState().endTurn(1, 14);
    expect(store.getState().byRoom[1]?.turn).toBe(15);
    expect(store.getState().lastEndedTurn[1]).toBe(14);
  });
});

describe("Agent-attributed live turns", () => {
  const analyst = { agentId: "analyst", agentName: "Research Analyst" };
  const ops = { agentId: "release-ops", agentName: "Release Ops" };

  function twoLanes() {
    const store = createLiveStore();
    store.getState().setFollowing(5, true);
    store.getState().applySnapshot(5, {
      seq: 1,
      live: { text: "", doing: "Thinking", turn: 3, agentId: "main", agentName: "Main" },
      lanes: [
        { text: "", doing: "Thinking", turn: 4, ...analyst },
        { text: "", doing: "Thinking", turn: 5, ...ops },
      ],
    });
    return store;
  }

  it("keeps two Agents streaming at once in one channel apart", () => {
    const store = twoLanes();
    const s = store.getState();
    s.applyStep(5, { turn: 4, seq: 2, doing: "Reading files", ...analyst });
    s.applyStep(5, { turn: 5, seq: 3, doing: "Verifying build", ...ops });
    s.applyDelta(5, { turn: 4, seq: 4, start: true, text: "Three risks", ...analyst });
    s.applyThink(5, { turn: 5, seq: 5, start: true, text: "CI is green", heading: "Checking CI", ...ops });
    s.applyStep(5, { turn: 3, seq: 6, doing: "Writing", agentId: "main" });

    const now = store.getState();
    expect(now.lanes[5]?.analyst).toMatchObject({ doing: "Reading files", text: "Three risks" });
    expect(now.lanes[5]?.analyst?.thinking ?? null).toBeNull();
    expect(now.lanes[5]?.["release-ops"]).toMatchObject({ doing: "Verifying build", text: "", thinking: "CI is green" });
    expect(now.byRoom[5]).toMatchObject({ doing: "Writing", text: "", agentId: "main" });
    expect(liveTurns(now, 5).map(liveAgentKey)).toEqual(["main", "analyst", "release-ops"]);
    expect([...activeAgentIds(now, 5)]).toEqual(["main", "analyst", "release-ops"]);
  });

  it("ends and hands off only the Agent whose turn it was", () => {
    const store = twoLanes();
    expect(store.getState().handOff(5, 4, 901, "analyst")).toBe(true);
    expect(store.getState().lanes[5]?.analyst).toBeUndefined();
    expect(store.getState().byRoom[5]?.turn).toBe(3);
    expect(store.getState().lastEndedTurn[5]).toBeUndefined();

    // A stale end for another turn id leaves the lane running.
    store.getState().endTurn(5, 99, "release-ops");
    expect(store.getState().lanes[5]?.["release-ops"]).toBeDefined();
    store.getState().endTurn(5, 5, "release-ops");
    expect(store.getState().lanes[5]).toEqual({});
    expect(store.getState().byRoom[5]?.doing).toBe("Thinking");

    store.getState().endTurn(5, 3, "main");
    expect(store.getState().byRoom[5]).toBeNull();
    expect(liveTurns(store.getState(), 5)).toEqual([]);
  });

  it("takes a snapshot as the room whole and keeps a lane's streamed text", () => {
    const store = twoLanes();
    store.getState().applyDelta(5, { turn: 4, seq: 2, start: true, text: "Three risks found", ...analyst });
    store.getState().applySnapshot(5, {
      seq: 3,
      live: null,
      lanes: [{ text: "Three", doing: "Comparing notes", turn: 4, ...analyst }],
    });
    const now = store.getState();
    expect(now.byRoom[5]).toBeNull();
    expect(Object.keys(now.lanes[5] ?? {})).toEqual(["analyst"]);
    expect(now.lanes[5]?.analyst).toMatchObject({ text: "Three risks found", doing: "Comparing notes" });
  });

  it("reads an older server's unattributed events as the room's own turn", () => {
    const store = createLiveStore();
    store.getState().setFollowing(1, true);
    store.getState().applySnapshot(1, { seq: 1, live: { text: "", doing: "Thinking", turn: 2 } });
    store.getState().applyDelta(1, { turn: 2, seq: 2, start: true, text: "Hi" });
    expect(store.getState().byRoom[1]?.text).toBe("Hi");
    expect(store.getState().lanes[1] ?? {}).toEqual({});
    expect([...activeAgentIds(store.getState(), 1)]).toEqual(["assistant"]);
    // An event naming an Agent with no lane here stays the room's own.
    store.getState().applyStep(1, { turn: 2, seq: 3, doing: "Reading", agentId: "main" });
    expect(store.getState().byRoom[1]?.doing).toBe("Reading");
  });

  it("drops lanes when the stream stops following", () => {
    const store = twoLanes();
    store.getState().setFollowing(5, false);
    expect(store.getState().lanes[5]).toEqual({});
    expect(liveTurns(store.getState(), 5)).toEqual([]);
  });

  it("handles v5 typing events, thinkingSteps updates, heartbeat preservation, and idle clearing", () => {
    const store = createLiveStore();
    store.getState().setFollowing(1, true);
    const steps = [
      { id: "s1", label: "Reviewed launch brief", state: "done" as const },
      { id: "s2", label: "Comparing venue hold windows", state: "doing" as const },
    ];
    store.getState().applyTyping(1, {
      turn: 10,
      seq: 1,
      agentId: "main",
      agentName: "Maya",
      state: "thinking",
      hint: null,
      startedAt: "2026-12-24T10:00:00Z",
      thinkingSteps: steps,
    });
    expect(store.getState().byRoom[1]).toMatchObject({ turn: 10, agentId: "main", doing: "Thinking", thinkingSteps: steps });

    // Identical heartbeat omitting thinkingSteps keeps prior steps and referential identity.
    const before = store.getState();
    store.getState().applyTyping(1, {
      turn: 10,
      seq: 2,
      agentId: "main",
      agentName: "Maya",
      state: "thinking",
      hint: null,
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState()).toBe(before);
    expect(store.getState().byRoom[1]?.thinkingSteps).toEqual(steps);

    // Concurrent agent typing opens a lane without overwriting the own turn.
    store.getState().applyTyping(1, {
      turn: 11,
      seq: 3,
      agentId: "designer",
      agentName: "Theo",
      state: "tooling",
      hint: "Checking layout",
      startedAt: "2026-12-24T10:00:02Z",
      thinkingSteps: [{ id: "d1", label: "Checking layout", state: "doing" }],
    });
    expect(store.getState().lanes[1]?.designer?.thinkingSteps).toEqual([{ id: "d1", label: "Checking layout", state: "doing" }]);

    store.getState().applyTyping(1, {
      turn: 11,
      seq: 4,
      agentId: "designer",
      agentName: "Theo",
      state: "idle",
      startedAt: "2026-12-24T10:00:02Z",
    });
    expect(store.getState().lanes[1]?.designer).toBeUndefined();
    expect(store.getState().typingStateByRoom[1]?.designer).toBeUndefined();
    expect(store.getState().byRoom[1]?.agentId).toBe("main");
  });

  it("tracks typingStateByRoom across thinking -> tooling -> composing -> idle, deltas, handoff, and endTurn", () => {
    const store = createLiveStore();
    store.getState().setFollowing(2, true);
    store.getState().applyTyping(2, {
      turn: 30,
      seq: 1,
      agentId: "main",
      agentName: "Maya",
      state: "thinking",
      startedAt: "2026-12-24T10:00:00Z",
    });
    expect(store.getState().typingStateByRoom[2]?.main).toBe("thinking");
    expect(isTurnTyping(store.getState().byRoom[2]!, store.getState().typingStateByRoom[2]?.main)).toBe(false);

    // Duplicate heartbeat keeps referential equality.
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

    // Phase change from thinking -> composing emits a new state even when Live fields match.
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

    // Concurrent lane typing state stays isolated.
    store.getState().applyTyping(2, {
      turn: 31,
      seq: 4,
      agentId: "coder",
      agentName: "Theo",
      state: "tooling",
      startedAt: "2026-12-24T10:00:01Z",
    });
    expect(store.getState().typingStateByRoom[2]?.coder).toBe("tooling");
    expect(store.getState().typingStateByRoom[2]?.main).toBe("composing");

    // Non-empty delta promotes lane to composing.
    store.getState().applyDelta(2, { turn: 31, seq: 5, start: true, text: "Draft reply", agentId: "coder" });
    expect(store.getState().typingStateByRoom[2]?.coder).toBe("composing");

    // Handoff and endTurn clear only the matching key.
    expect(store.getState().handOff(2, 30, 901, "main")).toBe(true);
    expect(store.getState().typingStateByRoom[2]?.main).toBeUndefined();
    expect(store.getState().typingStateByRoom[2]?.coder).toBe("composing");

    store.getState().endTurn(2, 31, "coder");
    expect(store.getState().typingStateByRoom[2]?.coder).toBeUndefined();
  });
});
