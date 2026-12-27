import type {
  Live,
  LiveActivityGroup,
  LiveDelta,
  LivePlanEvent,
  LivePlanItem,
  LiveSnapshot,
  LiveStep,
  LiveStepEvent,
  LiveSubagent,
  LiveSubagentEvent,
  LiveThink,
  LiveTypingEvent,
  LiveTypingState,
  RoomContextUsage,
  RoomStreamEvent,
  ThinkingStep,
} from "@opensecond/api-types";
import { createStore } from "zustand/vanilla";

/** The key a live turn is kept under in its room: its Agent, or `assistant` when the server does not name one. */
export const OWN_LIVE_KEY = "assistant";

export interface TurnOutcome {
  kind: "stopped" | "failed";
  turn: number;
  agentId: string | null;
  agentName: string | null;
  partialText: string;
  detail: string | null;
  at: string;
}

export interface LiveState {
  /** Each room's live line from its stream (its own Agent's turn); null when OpenSecond isn't working there. */
  byRoom: Record<number, Live | null>;
  /** Other Agents' live turns running beside the room's own, by Agent id (`?v=4` streams only). */
  lanes: Record<number, Record<string, Live>>;
  /** The room's stream is connected: its line is current, not the last poll's. */
  following: Record<number, boolean>;
  /** Monotonically bumped per room when `doing` changes text (keys crossfade transitions). */
  doingSeq: Record<number, number>;
  /** Optional current thinking section heading per room. */
  thinkingHeading: Record<number, string | null>;
  /** Message id most recently handed off atomically from a live turn to persisted chat. */
  handedOffId: Record<number, number | null>;
  /** Highest server turn id known to have ended per room. */
  lastEndedTurn: Record<number, number>;
  lastOutcomeByRoom: Record<number, TurnOutcome | null>;
  /** Latest server typing phase per room and live agent key (`"thinking"`, `"tooling"`, `"composing"`). */
  typingStateByRoom: Record<number, Record<string, LiveTypingState>>;
  set: (room: number, live: Live | null) => void;
  setFollowing: (room: number, following: boolean) => void;
  clearOutcome: (room: number) => void;
  applySnapshot: (room: number, snapshot: LiveSnapshot) => void;
  applyDelta: (room: number, delta: LiveDelta) => void;
  applyThink: (room: number, think: LiveThink) => void;
  applyStep: (room: number, step: LiveStepEvent) => void;
  applyPlan: (room: number, plan: LivePlanEvent) => void;
  applySubagent: (room: number, event: LiveSubagentEvent) => void;
  applyTyping: (room: number, event: LiveTypingEvent) => void;
  handOff: (room: number, turn: number | null | undefined, messageId: number, agentId?: string | null) => boolean;
  endTurn: (room: number, turn: number, agentId?: string | null, reason?: string | null) => void;
}

/** The key `live` is kept under in its room: its Agent's id, or `assistant` when unnamed. */
export function liveAgentKey(live: Pick<Live, "agentId"> | null | undefined): string {
  return live?.agentId?.trim() || OWN_LIVE_KEY;
}

/** The lane an event names, when that Agent has one running in the room. */
function laneFor(s: LiveState, room: number, agentId: string | null | undefined): Live | null {
  if (!agentId) return null;
  return s.lanes[room]?.[agentId] ?? null;
}

function withLane(s: LiveState, room: number, agentId: string, live: Live | null): Pick<LiveState, "lanes"> {
  const current = { ...(s.lanes[room] ?? {}) };
  if (live === null) delete current[agentId];
  else current[agentId] = live;
  return { lanes: { ...s.lanes, [room]: current } };
}

function withTypingState(
  s: LiveState,
  room: number,
  agentKey: string,
  state: LiveTypingState | null,
): Pick<LiveState, "typingStateByRoom"> {
  const prev = s.typingStateByRoom[room];
  const currentVal = prev?.[agentKey] ?? null;
  if (currentVal === state) return { typingStateByRoom: s.typingStateByRoom };
  const next = { ...(prev ?? {}) };
  if (state === null) delete next[agentKey];
  else next[agentKey] = state;
  return { typingStateByRoom: { ...s.typingStateByRoom, [room]: next } };
}

function sameTypingStates(a: Record<string, LiveTypingState> | undefined, b: Record<string, LiveTypingState>): boolean {
  const ka = Object.keys(a ?? {});
  const kb = Object.keys(b);
  return ka.length === kb.length && kb.every((k) => a?.[k] === b[k]);
}

/** True once a turn is composing its reply (v5 `typing.state === "composing"` or buffered reply text present). */
export function isTurnTyping(live: Pick<Live, "text">, typingState?: LiveTypingState | null): boolean {
  return typingState === "composing" || live.text.trim().length > 0;
}

/** A snapshot's value of a turn merged over what the stream already showed of the same turn. */
function mergeSnapshotLive(prev: Live | null, raw: Live, heading: string | null): Live {
  if (!prev || !(raw.turn == null || prev.turn == null || prev.turn === raw.turn)) return raw;
  return {
    ...raw,
    text: raw.text.length >= prev.text.length ? raw.text : prev.text,
    thinking:
      (raw.thinking?.length ?? 0) >= (prev.thinking?.length ?? 0) ? (raw.thinking ?? prev.thinking ?? null) : (prev.thinking ?? null),
    thinkingHeading: raw.thinkingHeading ?? prev.thinkingHeading ?? heading,
    startedAt: raw.startedAt ?? prev.startedAt,
    plan: raw.plan && raw.plan.length > 0 ? raw.plan : (prev.plan ?? []),
    thinkingSteps: raw.thinkingSteps && raw.thinkingSteps.length > 0 ? raw.thinkingSteps : (prev.thinkingSteps ?? []),
    groups: raw.groups && raw.groups.length > 0 ? raw.groups : (prev.groups ?? []),
    subagents: raw.subagents && raw.subagents.length > 0 ? raw.subagents : (prev.subagents ?? []),
    context: raw.context !== undefined ? raw.context : (prev.context ?? null),
  };
}

function sameLanes(a: Record<string, Live> | undefined, b: Record<string, Live>): boolean {
  const ka = Object.keys(a ?? {});
  const kb = Object.keys(b);
  return ka.length === kb.length && kb.every((k) => sameLive(a?.[k] ?? null, b[k] ?? null));
}

function emptyLive(turn: number): Live {
  return {
    text: "",
    doing: null,
    steps: [],
    thinking: null,
    thinkingHeading: null,
    plan: [],
    thinkingSteps: [],
    groups: [],
    subagents: [],
    startedAt: new Date().toISOString(),
    turn,
  };
}

function mergeTurnBase(prev: Live | null | undefined, turn: number): Live {
  return prev && (prev.turn === undefined || prev.turn === null || prev.turn === turn) ? prev : emptyLive(turn);
}

/** Authoritative SSE v3/v4/v5 live-turn state store preventing duplicate bubbles and stale polled work lines. */
export function createLiveStore() {
  return createStore<LiveState>()((set) => ({
    byRoom: {},
    lanes: {},
    following: {},
    doingSeq: {},
    thinkingHeading: {},
    handedOffId: {},
    lastEndedTurn: {},
    lastOutcomeByRoom: {},
    typingStateByRoom: {},

    clearOutcome: (room) => set((s) => (s.lastOutcomeByRoom[room] ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: null } } : s)),

    set: (room, live) =>
      set((s) => {
        const prev = s.byRoom[room] ?? null;
        if (sameLive(prev, live)) return s;
        const seq = s.doingSeq[room] ?? 1;
        const doingChanged = (prev?.doing ?? null) !== (live?.doing ?? null);
        const nextHeading =
          live === null ? null : live.thinkingHeading !== undefined ? (live.thinkingHeading ?? null) : (s.thinkingHeading[room] ?? null);
        const typingPatch = live === null ? withTypingState(s, room, liveAgentKey(prev), null) : {};
        return {
          byRoom: { ...s.byRoom, [room]: live },
          doingSeq: doingChanged ? { ...s.doingSeq, [room]: seq + 1 } : s.doingSeq,
          thinkingHeading: { ...s.thinkingHeading, [room]: nextHeading },
          ...typingPatch,
          ...(live && s.lastOutcomeByRoom[room] ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: null } } : {}),
        };
      }),

    setFollowing: (room, following) =>
      set((s) => ({
        following: { ...s.following, [room]: following },
        byRoom: following ? s.byRoom : { ...s.byRoom, [room]: null },
        lanes: following || !s.lanes[room] ? s.lanes : { ...s.lanes, [room]: {} },
        typingStateByRoom: following || !s.typingStateByRoom[room] ? s.typingStateByRoom : { ...s.typingStateByRoom, [room]: {} },
        thinkingHeading: following ? s.thinkingHeading : { ...s.thinkingHeading, [room]: null },
      })),

    applySnapshot: (room, snapshot) =>
      set((s) => {
        const prev = s.byRoom[room] ?? null;
        const raw = snapshot.live;
        const next: Live | null = raw === null ? null : mergeSnapshotLive(prev, raw, s.thinkingHeading[room] ?? null);
        // A snapshot is the room whole: the lanes it names, and none other.
        const prevLanes = s.lanes[room];
        const nextLanes: Record<string, Live> = {};
        for (const lane of snapshot.lanes ?? []) {
          const key = liveAgentKey(lane);
          nextLanes[key] = mergeSnapshotLive(prevLanes?.[key] ?? null, lane, null);
        }
        const prevTyping = s.typingStateByRoom[room];
        const nextTyping: Record<string, LiveTypingState> = {};
        if (next !== null) {
          const key = liveAgentKey(next);
          if (next.text.trim().length > 0) nextTyping[key] = "composing";
          else if (prev?.turn === next.turn && prevTyping?.[key]) nextTyping[key] = prevTyping[key];
        }
        for (const [key, lane] of Object.entries(nextLanes)) {
          if (lane.text.trim().length > 0) nextTyping[key] = "composing";
          else if (prevLanes?.[key]?.turn === lane.turn && prevTyping?.[key]) nextTyping[key] = prevTyping[key];
        }
        const lanesChanged = !sameLanes(prevLanes, nextLanes);
        const typingChanged = !sameTypingStates(prevTyping, nextTyping);
        const ownChanged = !sameLive(prev, next);
        const clearOut = Boolean((next || Object.keys(nextLanes).length > 0) && s.lastOutcomeByRoom[room]);
        if (!ownChanged && !lanesChanged && !typingChanged && !clearOut) return s;
        const lanes = lanesChanged ? { lanes: { ...s.lanes, [room]: nextLanes } } : {};
        const typingPatch = typingChanged ? { typingStateByRoom: { ...s.typingStateByRoom, [room]: nextTyping } } : {};
        const outcomePatch = clearOut ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: null } } : {};
        if (!ownChanged) return { ...lanes, ...typingPatch, ...outcomePatch };
        const seq = s.doingSeq[room] ?? 1;
        const doingChanged = (prev?.doing ?? null) !== (next?.doing ?? null);
        const nextHeading =
          next === null ? null : next.thinkingHeading !== undefined ? (next.thinkingHeading ?? null) : (s.thinkingHeading[room] ?? null);
        return {
          ...lanes,
          ...typingPatch,
          ...outcomePatch,
          byRoom: { ...s.byRoom, [room]: next },
          doingSeq: doingChanged ? { ...s.doingSeq, [room]: seq + 1 } : s.doingSeq,
          thinkingHeading: { ...s.thinkingHeading, [room]: nextHeading },
        };
      }),

    applyDelta: (room, delta) =>
      set((s) => {
        const clearOut = s.lastOutcomeByRoom[room] ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: null } } : {};
        const lane = laneFor(s, room, delta.agentId);
        if (lane) {
          const base = mergeTurnBase(lane, delta.turn);
          const text = delta.start ? delta.text : `${base.text}${delta.text}`;
          const key = liveAgentKey(lane);
          const typingPatch = text.trim().length > 0 ? withTypingState(s, room, key, "composing") : {};
          return { ...withLane(s, room, key, { ...base, turn: delta.turn, text }), ...typingPatch, ...clearOut };
        }
        const base = mergeTurnBase(s.byRoom[room], delta.turn);
        const text = delta.start ? delta.text : `${base.text}${delta.text}`;
        const next: Live = { ...base, turn: delta.turn, text };
        const typingPatch = text.trim().length > 0 ? withTypingState(s, room, liveAgentKey(base), "composing") : {};
        return { byRoom: { ...s.byRoom, [room]: next }, ...typingPatch, ...clearOut };
      }),

    applyThink: (room, think) =>
      set((s) => {
        const lane = laneFor(s, room, think.agentId);
        if (lane) {
          const base = mergeTurnBase(lane, think.turn);
          const thinking = think.start ? think.text : `${base.thinking ?? ""}${think.text}`;
          const thinkingHeading = think.start ? (think.heading ?? null) : (think.heading ?? base.thinkingHeading ?? null);
          return withLane(s, room, liveAgentKey(lane), { ...base, turn: think.turn, thinking, thinkingHeading });
        }
        const base = mergeTurnBase(s.byRoom[room], think.turn);
        const thinking = think.start ? think.text : `${base.thinking ?? ""}${think.text}`;
        const nextHeading = think.start ? (think.heading ?? null) : (think.heading ?? s.thinkingHeading[room] ?? null);
        const next: Live = { ...base, turn: think.turn, thinking, thinkingHeading: nextHeading };
        return {
          byRoom: { ...s.byRoom, [room]: next },
          thinkingHeading: { ...s.thinkingHeading, [room]: nextHeading },
        };
      }),

    applyStep: (room, step) =>
      set((s) => {
        const clearOut = s.lastOutcomeByRoom[room] ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: null } } : {};
        const lane = laneFor(s, room, step.agentId);
        if (lane) {
          const base = mergeTurnBase(lane, step.turn);
          return {
            ...withLane(s, room, liveAgentKey(lane), {
              ...base,
              turn: step.turn,
              doing: step.doing ?? null,
              steps: step.steps ?? [],
              groups: step.groups ?? base.groups ?? [],
            }),
            ...clearOut,
          };
        }
        const base = mergeTurnBase(s.byRoom[room], step.turn);
        const nextDoing = step.doing ?? null;
        const doingChanged = (base.doing ?? null) !== nextDoing;
        const seq = s.doingSeq[room] ?? 1;
        const next: Live = {
          ...base,
          turn: step.turn,
          doing: nextDoing,
          steps: step.steps ?? [],
          groups: step.groups ?? base.groups ?? [],
        };
        return {
          ...clearOut,
          byRoom: { ...s.byRoom, [room]: next },
          doingSeq: doingChanged ? { ...s.doingSeq, [room]: seq + 1 } : s.doingSeq,
        };
      }),

    applyPlan: (room, plan) =>
      set((s) => {
        const lane = laneFor(s, room, plan.agentId);
        if (lane) {
          const base = mergeTurnBase(lane, plan.turn);
          const thinkingSteps = Array.isArray(plan.thinkingSteps) ? plan.thinkingSteps : (base.thinkingSteps ?? []);
          return withLane(s, room, liveAgentKey(lane), { ...base, turn: plan.turn, plan: plan.items, thinkingSteps });
        }
        const base = mergeTurnBase(s.byRoom[room], plan.turn);
        const thinkingSteps = Array.isArray(plan.thinkingSteps) ? plan.thinkingSteps : (base.thinkingSteps ?? []);
        const next: Live = { ...base, turn: plan.turn, plan: plan.items, thinkingSteps };
        return { byRoom: { ...s.byRoom, [room]: next } };
      }),

    applySubagent: (room, event) =>
      set((s) => {
        const lane = laneFor(s, room, event.agentId);
        if (lane) {
          const base = mergeTurnBase(lane, event.turn);
          return withLane(s, room, liveAgentKey(lane), { ...base, turn: event.turn, subagents: event.subagents });
        }
        const base = mergeTurnBase(s.byRoom[room], event.turn);
        const next: Live = { ...base, turn: event.turn, subagents: event.subagents };
        return { byRoom: { ...s.byRoom, [room]: next } };
      }),

    applyTyping: (room, typing) =>
      set((s) => {
        const typingKey = typing.agentId.trim() || OWN_LIVE_KEY;
        const own = s.byRoom[room] ?? null;
        const existingLane = laneFor(s, room, typing.agentId);
        const matchesOwn =
          own !== null && ((own.agentId != null && liveAgentKey(own) === typingKey) || (own.agentId == null && own.turn === typing.turn));
        if (typing.state === "idle") {
          if (existingLane && (existingLane.turn == null || existingLane.turn === typing.turn)) {
            const key = liveAgentKey(existingLane);
            return { ...withLane(s, room, key, null), ...withTypingState(s, room, key, null) };
          }
          if (matchesOwn && (own.turn == null || own.turn === typing.turn)) {
            return {
              byRoom: { ...s.byRoom, [room]: null },
              thinkingHeading: { ...s.thinkingHeading, [room]: null },
              ...withTypingState(s, room, liveAgentKey(own), null),
            };
          }
          return s;
        }

        const hint = typing.hint?.trim() || null;
        const fallbackDoing = typing.state === "thinking" ? "Thinking" : typing.state === "tooling" ? "Working" : null;
        const nextDoing = hint ?? fallbackDoing;

        const applyToTurn = (prev: Live | null | undefined): Live => {
          const base = mergeTurnBase(prev, typing.turn);
          const thinkingSteps = Array.isArray(typing.thinkingSteps) ? typing.thinkingSteps : (base.thinkingSteps ?? []);
          return {
            ...base,
            turn: typing.turn,
            agentId: typing.agentId,
            agentName: typing.agentName,
            doing: nextDoing,
            thinkingSteps,
            startedAt: typing.startedAt || base.startedAt,
          };
        };

        const prevTypingState = s.typingStateByRoom[room]?.[typingKey] ?? null;

        if (existingLane || (own !== null && !matchesOwn)) {
          const prevLane = existingLane ?? null;
          const nextLane = applyToTurn(prevLane);
          if (sameLive(prevLane, nextLane) && prevTypingState === typing.state) return s;
          return {
            ...withLane(s, room, typingKey, nextLane),
            ...withTypingState(s, room, typingKey, typing.state),
            ...(s.lastOutcomeByRoom[room] ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: null } } : {}),
          };
        }

        const nextOwn = applyToTurn(own);
        if (sameLive(own, nextOwn) && prevTypingState === typing.state) return s;
        const doingChanged = (own?.doing ?? null) !== (nextOwn.doing ?? null);
        const seq = s.doingSeq[room] ?? 1;
        return {
          byRoom: { ...s.byRoom, [room]: nextOwn },
          ...withTypingState(s, room, typingKey, typing.state),
          ...(doingChanged ? { doingSeq: { ...s.doingSeq, [room]: seq + 1 } } : {}),
          ...(s.lastOutcomeByRoom[room] ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: null } } : {}),
        };
      }),

    handOff: (room, turn, messageId, agentId) => {
      let handedOff = false;
      set((s) => {
        const lane = laneFor(s, room, agentId);
        if (lane) {
          if (turn == null || (lane.turn != null && lane.turn !== turn)) return s;
          handedOff = true;
          const key = liveAgentKey(lane);
          return {
            ...withLane(s, room, key, null),
            ...withTypingState(s, room, key, null),
            handedOffId: { ...s.handedOffId, [room]: messageId },
          };
        }
        const current = s.byRoom[room] ?? null;
        const matchesTurn = turn !== undefined && turn !== null && current !== null && (current.turn == null || current.turn === turn);
        if (!matchesTurn) {
          return s;
        }
        handedOff = true;
        const prevEnded = s.lastEndedTurn[room];
        const nextEnded = prevEnded === undefined ? turn : Math.max(prevEnded, turn);
        return {
          byRoom: { ...s.byRoom, [room]: null },
          thinkingHeading: { ...s.thinkingHeading, [room]: null },
          ...withTypingState(s, room, liveAgentKey(current), null),
          handedOffId: { ...s.handedOffId, [room]: messageId },
          lastEndedTurn: nextEnded === prevEnded ? s.lastEndedTurn : { ...s.lastEndedTurn, [room]: nextEnded },
          ...(s.lastOutcomeByRoom[room] ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: null } } : {}),
        };
      });
      return handedOff;
    },

    endTurn: (room, turn, agentId, reason) =>
      set((s) => {
        const normalizedReason = (reason ?? "").toLowerCase();
        const isStopped = normalizedReason === "stopped" || normalizedReason === "cancelled" || normalizedReason === "canceled";
        const isFailed = normalizedReason === "failed" || normalizedReason === "timeout" || normalizedReason === "error";
        const buildOutcome = (src: Live | null): TurnOutcome | null => {
          if (!isStopped && !isFailed) return null;
          return {
            kind: isStopped ? "stopped" : "failed",
            turn,
            agentId: src?.agentId ?? agentId ?? null,
            agentName: src?.agentName ?? null,
            partialText: src?.text ?? "",
            detail: isFailed ? (normalizedReason === "timeout" ? "request timed out" : "something went wrong") : null,
            at: new Date().toISOString(),
          };
        };
        const lane = laneFor(s, room, agentId);
        if (lane) {
          // Another Agent's turn ended: only its lane goes; the room's own turn and its ended mark stay.
          if (lane.turn != null && lane.turn !== turn) return s;
          const outcome = buildOutcome(lane);
          const key = liveAgentKey(lane);
          return {
            ...withLane(s, room, key, null),
            ...withTypingState(s, room, key, null),
            ...(outcome ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: outcome } } : {}),
          };
        }
        const current = s.byRoom[room] ?? null;
        const newerTurnActive = current !== null && current.turn != null && current.turn > turn;
        const prevEnded = s.lastEndedTurn[room];
        const nextEnded = prevEnded === undefined ? turn : Math.max(prevEnded, turn);
        const endedChanged = nextEnded !== prevEnded;
        const clearsLive = !newerTurnActive && (current !== null || (s.thinkingHeading[room] ?? null) !== null);
        const outcome = !newerTurnActive ? buildOutcome(current) : null;
        if (!endedChanged && !clearsLive && !outcome) {
          return s;
        }
        return {
          ...(clearsLive
            ? {
                byRoom: { ...s.byRoom, [room]: null },
                thinkingHeading: { ...s.thinkingHeading, [room]: null },
                ...withTypingState(s, room, liveAgentKey(current), null),
              }
            : {}),
          ...(endedChanged ? { lastEndedTurn: { ...s.lastEndedTurn, [room]: nextEnded } } : {}),
          ...(outcome ? { lastOutcomeByRoom: { ...s.lastOutcomeByRoom, [room]: outcome } } : {}),
        };
      }),
  }));
}

export type LiveStore = ReturnType<typeof createLiveStore>;

function sameSteps(a: readonly LiveStep[] | undefined, b: readonly LiveStep[] | undefined): boolean {
  const listA = a ?? [];
  const listB = b ?? [];
  if (listA.length !== listB.length) return false;
  for (let i = 0; i < listA.length; i += 1) {
    const sa = listA[i];
    const sb = listB[i];
    if (
      !sa ||
      !sb ||
      sa.id !== sb.id ||
      sa.kind !== sb.kind ||
      sa.label !== sb.label ||
      sa.status !== sb.status ||
      sa.detail?.command !== sb.detail?.command ||
      sa.detail?.exit !== sb.detail?.exit ||
      (sa.detail?.files?.length ?? 0) !== (sb.detail?.files?.length ?? 0)
    ) {
      return false;
    }
  }
  return true;
}

function samePlan(a: readonly LivePlanItem[] | undefined, b: readonly LivePlanItem[] | undefined): boolean {
  const la = a ?? [];
  const lb = b ?? [];
  if (la.length !== lb.length) return false;
  return la.every(
    (item, i) =>
      item.id === lb[i]?.id &&
      item.title === lb[i]?.title &&
      item.status === lb[i]?.status &&
      (item.activeLabel ?? null) === (lb[i]?.activeLabel ?? null),
  );
}

function sameThinkingSteps(a: readonly ThinkingStep[] | undefined, b: readonly ThinkingStep[] | undefined): boolean {
  const la = a ?? [];
  const lb = b ?? [];
  if (la.length !== lb.length) return false;
  return la.every((step, i) => step.id === lb[i]?.id && step.label === lb[i]?.label && step.state === lb[i]?.state);
}

function sameGroups(a: readonly LiveActivityGroup[] | undefined, b: readonly LiveActivityGroup[] | undefined): boolean {
  const la = a ?? [];
  const lb = b ?? [];
  if (la.length !== lb.length) return false;
  return la.every(
    (g, i) =>
      g.id === lb[i]?.id &&
      g.kind === lb[i]?.kind &&
      g.summary === lb[i]?.summary &&
      g.status === lb[i]?.status &&
      g.count === lb[i]?.count,
  );
}

function sameSubagents(a: readonly LiveSubagent[] | undefined, b: readonly LiveSubagent[] | undefined): boolean {
  const la = a ?? [];
  const lb = b ?? [];
  if (la.length !== lb.length) return false;
  return la.every(
    (s, i) =>
      s.id === lb[i]?.id &&
      s.status === lb[i]?.status &&
      (s.currentStep ?? null) === (lb[i]?.currentStep ?? null) &&
      (s.toolCount ?? 0) === (lb[i]?.toolCount ?? 0) &&
      (s.conversationId ?? null) === (lb[i]?.conversationId ?? null) &&
      (s.model ?? null) === (lb[i]?.model ?? null) &&
      (s.recentSteps?.length ?? 0) === (lb[i]?.recentSteps?.length ?? 0),
  );
}

function sameContext(a: RoomContextUsage | null | undefined, b: RoomContextUsage | null | undefined): boolean {
  if ((a ?? null) === (b ?? null)) return true;
  if (!a || !b) return false;
  return (
    a.usedTokens === b.usedTokens &&
    a.maxTokens === b.maxTokens &&
    a.percent === b.percent &&
    (a.inputTokens ?? null) === (b.inputTokens ?? null) &&
    (a.cacheReadTokens ?? null) === (b.cacheReadTokens ?? null) &&
    (a.cacheWriteTokens ?? null) === (b.cacheWriteTokens ?? null) &&
    (a.model ?? null) === (b.model ?? null) &&
    a.estimated === b.estimated &&
    (a.compactedAt ?? null) === (b.compactedAt ?? null) &&
    a.updatedAt === b.updatedAt
  );
}

export function sameLive(a: Live | null, b: Live | null): boolean {
  if (a === b) return true;
  if (a === null || b === null) return false;
  return (
    a.text === b.text &&
    (a.doing ?? null) === (b.doing ?? null) &&
    (a.thinking ?? null) === (b.thinking ?? null) &&
    (a.thinkingHeading ?? null) === (b.thinkingHeading ?? null) &&
    (a.startedAt ?? null) === (b.startedAt ?? null) &&
    (a.turn ?? null) === (b.turn ?? null) &&
    (a.agentId ?? null) === (b.agentId ?? null) &&
    (a.agentName ?? null) === (b.agentName ?? null) &&
    sameContext(a.context, b.context) &&
    sameSteps(a.steps, b.steps) &&
    samePlan(a.plan, b.plan) &&
    sameThinkingSteps(a.thinkingSteps, b.thinkingSteps) &&
    sameGroups(a.groups, b.groups) &&
    sameSubagents(a.subagents, b.subagents)
  );
}

/** Whether a polled `live` snapshot belongs to a turn already finished on the stream. */
export function isStalePolledLive(s: LiveState, room: number, polled: Live | null | undefined): boolean {
  const ended = s.lastEndedTurn[room];
  if (ended === undefined || polled?.turn == null) return false;
  return polled.turn <= ended;
}

/** What OpenSecond is doing in a room: the stream's line while connected, the last state's otherwise. */
export function liveLine(s: LiveState, room: number, polled: Live | null | undefined): Live | null {
  if (s.following[room]) return s.byRoom[room] ?? null;
  if (polled == null || isStalePolledLive(s, room, polled)) return null;
  return polled;
}

/**
 * Every live turn in `room`, each Agent's apart: the room's own (as {@link liveLine} gives it) first, then the other
 * Agents' lanes in the order they started.
 */
export function liveTurns(s: LiveState, room: number, polled?: Live | null): Live[] {
  const own = liveLine(s, room, polled);
  const lanes = s.following[room] ? Object.values(s.lanes[room] ?? {}) : [];
  lanes.sort((a, b) => (a.turn ?? 0) - (b.turn ?? 0));
  return own ? [own, ...lanes] : lanes;
}

/** The Agents running a live turn in `room` now, by {@link liveAgentKey}. */
export function activeAgentIds(s: LiveState, room: number, polled?: Live | null): Set<string> {
  return new Set(liveTurns(s, room, polled).map(liveAgentKey));
}

/** Whether the room is actively working: live stream wins while connected, else non-stale polled state or running thread. */
export function isRoomWorking(
  s: LiveState,
  room: number,
  polled: { here: boolean; live?: Live | null; busy?: boolean; threadRunning?: boolean },
): boolean {
  const live = liveLine(s, room, polled.here ? polled.live : null);
  if (live !== null) return true;
  if (polled.threadRunning === true) return true;
  if (!polled.here || s.following[room] === true) return false;
  if (isStalePolledLive(s, room, polled.live)) return false;
  return polled.busy === true;
}

export type PolledRoomLiveState = {
  room?: number | null;
  live?: Live | null;
  busy?: boolean;
  thread?: { running?: boolean } | null;
};

/** Strips cached `live` and non-thread `busy` from a room's cached `/api/state` entry on handoff or turn end. */
export function clearPolledRoomLive<T extends PolledRoomLiveState>(room: number, state: T | undefined): T | undefined {
  if (!state || (state.room != null && state.room !== room)) return state;
  const threadRunning = state.thread?.running === true;
  const hadLive = state.live !== undefined && state.live !== null;
  if (!hadLive && Boolean(state.busy) === threadRunning) return state;
  return { ...state, live: null, busy: threadRunning };
}

/** Drops stale `live` / `busy` from a newly fetched `/api/state` when SSE is idle or the turn already ended. */
export function reconcilePolledState<T extends PolledRoomLiveState>(s: LiveState, room: number, state: T): T {
  if (state.room != null && state.room !== room) return state;
  const liveIdleWhileFollowing = s.following[room] === true && (s.byRoom[room] ?? null) === null;
  const staleTurn = isStalePolledLive(s, room, state.live);
  if (!liveIdleWhileFollowing && !staleTurn) return state;
  return clearPolledRoomLive(room, state) ?? state;
}

/**
 * Whether clients should open a separate per-room SSE stream instead of multiplexing ephemeral
 * room frames over the single Home SSE connection via `PUT /api/live/focus`.
 */
export function shouldUsePerRoomSse(params: { homeSseSupported: boolean; homeFocusSupported: boolean | null }): boolean {
  return !params.homeSseSupported || params.homeFocusSupported === false;
}

export interface ApplyRoomStreamEventParams {
  room: number;
  event: RoomStreamEvent;
  liveStore: { getState(): LiveState };
  onUpdateContext?: (room: number, context: RoomContextUsage | null) => void;
  onClearCachedLive?: (room: number) => void;
  onChatMessage?: (
    room: number,
    message: Extract<RoomStreamEvent, { kind: "chat_message" }>["payload"]["message"],
    meta: { turn?: number | null; agentId?: string | null },
  ) => void;
  onQueue?: (room: number, queued: Extract<RoomStreamEvent, { kind: "queue" }>["payload"]["queued"]) => void;
  onRefreshNeeded?: (room: number) => void;
  hasMessage?: (room: number, messageId: number) => boolean;
}

/**
 * Applies a decoded room live SSE event (`snapshot`, `delta`, `think`, `step`, `plan`,
 * `subagent`, `typing`, `chat_message`, `queue`, `turn_end`) identically whether delivered
 * over the multiplexed Home SSE stream or a legacy per-room SSE fallback.
 */
export function applyRoomStreamEvent(params: ApplyRoomStreamEventParams): void {
  const { room, event, liveStore } = params;
  const state = liveStore.getState();
  switch (event.kind) {
    case "snapshot": {
      const before = state.byRoom[room] ?? null;
      const turnChanged = before?.turn !== undefined && event.payload.live?.turn !== undefined && before.turn !== event.payload.live.turn;
      state.applySnapshot(room, event.payload);
      if (event.payload.live?.context !== undefined) {
        params.onUpdateContext?.(room, event.payload.live.context ?? null);
      }
      if (event.payload.live === null) {
        params.onClearCachedLive?.(room);
        if (before !== null) {
          params.onRefreshNeeded?.(room);
        }
      } else if (turnChanged) {
        params.onRefreshNeeded?.(room);
      }
      break;
    }
    case "delta":
      state.applyDelta(room, event.payload);
      break;
    case "think":
      state.applyThink(room, event.payload);
      break;
    case "step":
      state.applyStep(room, event.payload);
      break;
    case "plan":
      state.applyPlan(room, event.payload);
      break;
    case "subagent":
      state.applySubagent(room, event.payload);
      break;
    case "typing":
      state.applyTyping(room, event.payload);
      break;
    case "chat_message": {
      params.onChatMessage?.(room, event.payload.message, {
        turn: event.payload.turn,
        agentId: event.payload.agentId,
      });
      break;
    }
    case "queue":
      params.onQueue?.(room, event.payload.queued);
      break;
    case "turn_end": {
      state.endTurn(room, event.payload.turn, event.payload.agentId, event.payload.reason);
      if ((liveStore.getState().byRoom[room] ?? null) === null) {
        params.onClearCachedLive?.(room);
      }
      const expectedId = event.payload.messageId;
      const missingMessage = expectedId != null && params.hasMessage !== undefined && !params.hasMessage(room, expectedId);
      if (missingMessage) {
        params.onRefreshNeeded?.(room);
      }
      break;
    }
  }
}
