import type { AgentRow, RoomRow } from "@opensecond/api-types";
import { describe, expect, it } from "vitest";
import * as clientSync from "./index";
import { buildUnifiedList, formatLocationLine, matchesUnifiedQuery, normalizeProviderLogo } from "./unifiedList";

function makeRoom(overrides: Partial<RoomRow> & { id: number; name: string }): RoomRow {
  return {
    active: true,
    busy: false,
    needs: 0,
    unread: 0,
    ...overrides,
  };
}

function makeAgent(overrides: Partial<AgentRow> & { id: string; name: string }): AgentRow {
  return {
    enabled: true,
    principal: "owner",
    ...overrides,
  };
}

const NOW_MS = Date.parse("2026-12-31T12:00:00Z");

describe("unifiedList", () => {
  it("re-exports unified list helpers from the package barrel", () => {
    expect(clientSync.buildUnifiedList).toBe(buildUnifiedList);
    expect(clientSync.matchesUnifiedQuery).toBe(matchesUnifiedQuery);
    expect(clientSync.normalizeProviderLogo).toBe(normalizeProviderLogo);
    expect(clientSync.formatLocationLine).toBe(formatLocationLine);
  });

  it("normalizes provider driver strings to canonical logos", () => {
    expect(normalizeProviderLogo(null)).toBeNull();
    expect(normalizeProviderLogo(undefined)).toBeNull();
    expect(normalizeProviderLogo("   ")).toBeNull();
    expect(normalizeProviderLogo("claude")).toBe("claude");
    expect(normalizeProviderLogo("Anthropic Claude Code")).toBe("claude");
    expect(normalizeProviderLogo("openai")).toBe("openai");
    expect(normalizeProviderLogo("codex-cli")).toBe("openai");
    expect(normalizeProviderLogo("gpt")).toBe("openai");
    expect(normalizeProviderLogo("Gemini 2.5")).toBe("gemini");
    expect(normalizeProviderLogo("google-vertex")).toBe("gemini");
    expect(normalizeProviderLogo("OpenRouter")).toBe("openrouter");
    expect(normalizeProviderLogo("ollama-local")).toBe("ollama");
    expect(normalizeProviderLogo("custom-model")).toBe("generic");
  });

  it("formats compact location lines consistently", () => {
    expect(formatLocationLine({ projectName: "calico-billing", deviceName: "MacBook", deviceIsCloud: false })).toBe(
      "calico-billing · MacBook",
    );
    expect(formatLocationLine({ projectName: "calico-billing", deviceName: null, deviceIsCloud: true })).toBe("calico-billing · Cloud");
    expect(formatLocationLine({ projectName: null, deviceName: null, deviceIsCloud: true })).toBe("Cloud");
    expect(formatLocationLine({ projectName: null, deviceName: "Office PC", deviceIsCloud: false })).toBe("Office PC");
    expect(formatLocationLine({ projectName: "calico-billing", deviceName: null, deviceIsCloud: false })).toBe("calico-billing");
    expect(formatLocationLine({ projectName: "  ", deviceName: "", deviceIsCloud: false })).toBeNull();
  });

  it("assigns circle ownership for bot chats, bot threads, direct threads, and channels", () => {
    const agents = [
      makeAgent({ id: "scout", name: "Scout", dmRoomId: 10, lastActiveAt: "2026-12-31T11:00:00Z" }),
      makeAgent({ id: "legacy-bot", name: "Legacy Bot", room: 11, lastActiveAt: "2026-12-31T10:00:00Z" }),
      makeAgent({ id: "worker", name: "Worker", dmRoomId: 12, room: 99, lastActiveAt: "2026-12-31T09:00:00Z" }),
    ];

    const rooms = [
      makeRoom({ id: 1, name: "OpenSecond", lastAt: "2026-12-31T11:50:00Z" }),
      makeRoom({ id: 10, name: "Scout", lastAt: "2026-12-31T11:00:00Z" }),
      makeRoom({ id: 11, name: "Legacy Bot", lastAt: "2026-12-31T10:00:00Z" }),
      makeRoom({ id: 12, name: "Worker", lastAt: "2026-12-31T09:00:00Z" }),
      makeRoom({ id: 99, name: "General", kind: "ongoing", lastAt: "2026-12-31T08:00:00Z" }),
      makeRoom({ id: 20, name: "Fix billing", kind: "bounded", assignedAgentId: "scout", lastAt: "2026-12-31T07:00:00Z" }),
      makeRoom({
        id: 21,
        name: "Refactor CLI",
        task: 5,
        assignedAgentId: "main",
        providerDriver: "openai",
        lastAt: "2026-12-31T06:00:00Z",
      }),
      makeRoom({ id: 22, name: "Default model thread", kind: "bounded", lastAt: "2026-12-31T05:00:00Z" }),
      makeRoom({ id: 23, name: "Ops channel", kind: "ongoing", assignedAgentId: "worker", lastAt: "2026-12-31T04:00:00Z" }),
    ];

    const result = buildUnifiedList({ rooms, agents, spaceId: null, nowMs: NOW_MS });

    expect(result.main?.roomId).toBe(1);
    const byId = new Map(result.active.map((r) => [r.roomId, r]));

    expect(byId.get(10)).toMatchObject({ kind: "bot_chat", circleOwner: "bot", circleAgentId: "scout", circleProvider: null });
    expect(byId.get(11)).toMatchObject({ kind: "bot_chat", circleOwner: "bot", circleAgentId: "legacy-bot", circleProvider: null });
    expect(byId.get(12)).toMatchObject({ kind: "bot_chat", circleOwner: "bot", circleAgentId: "worker", circleProvider: null });
    // `dmRoomId` takes precedence over legacy `room` so room 99 remains a channel.
    expect(byId.get(99)).toMatchObject({ kind: "channel", circleOwner: "group", circleAgentId: null, circleProvider: null });
    expect(byId.get(20)).toMatchObject({ kind: "bot_thread", circleOwner: "bot", circleAgentId: "scout", circleProvider: null });
    expect(byId.get(21)).toMatchObject({ kind: "direct_thread", circleOwner: "model", circleAgentId: null, circleProvider: "openai" });
    expect(byId.get(22)).toMatchObject({ kind: "direct_thread", circleOwner: "model", circleAgentId: null, circleProvider: "claude" });
    expect(byId.get(23)).toMatchObject({ kind: "channel", circleOwner: "bot", circleAgentId: "worker", circleProvider: null });
  });

  it("derives status, subtitle preference, and sorts active rows by attention then recency then title", () => {
    const rooms = [
      makeRoom({
        id: 2,
        name: "Needs via ask",
        ask: "Approve deploy?",
        doing: "Running build",
        last: "Previous line",
        lastAt: "2026-12-30T00:00:00Z",
      }),
      makeRoom({
        id: 3,
        name: "Needs via count",
        needs: 2,
        last: "Waiting on review",
        lastAt: "2026-12-31T00:00:00Z",
      }),
      makeRoom({
        id: 4,
        name: "Working via live set",
        doing: "Indexing repo",
        last: "Earlier",
        lastAt: "2026-12-29T00:00:00Z",
      }),
      makeRoom({
        id: 5,
        name: "Working via array",
        working: ["scout"],
        last: "Working fallback",
        lastAt: "2026-12-31T10:00:00Z",
      }),
      makeRoom({
        id: 6,
        name: "Beta",
        last: "Idle beta",
        lastAt: "2026-12-31T05:00:00Z",
      }),
      makeRoom({
        id: 7,
        name: "Alpha",
        last: "Idle alpha",
        lastAt: "2026-12-31T05:00:00Z",
      }),
      makeRoom({
        id: 8,
        name: "Older idle",
        last: "Idle older",
        lastAt: "2026-12-28T05:00:00Z",
      }),
    ];

    const result = buildUnifiedList({ rooms, agents: [], spaceId: null, nowMs: NOW_MS, workingRoomIds: new Set([4]) });

    expect(result.active.map((r) => r.roomId)).toEqual([3, 2, 5, 4, 7, 6, 8]);
    expect(result.active[0]).toMatchObject({ status: "needs_you", subtitle: "Waiting on review" });
    expect(result.active[1]).toMatchObject({ status: "needs_you", subtitle: "Approve deploy?" });
    expect(result.active[2]).toMatchObject({ status: "working", subtitle: "Working fallback" });
    expect(result.active[3]).toMatchObject({ status: "working", subtitle: "Indexing repo" });
    expect(result.active[4]).toMatchObject({ status: "idle", subtitle: "Idle alpha" });
  });

  it("folds quiet bots and settled/archived threads while respecting overrides", () => {
    const agents = [
      makeAgent({ id: "quiet-old", name: "Old Bot", dmRoomId: 10, lastActiveAt: "2026-12-20T00:00:00Z" }),
      makeAgent({
        id: "drawer-bot",
        name: "Drawer Bot",
        dmRoomId: 11,
        visibilityMode: "team_drawer",
        lastActiveAt: "2026-12-31T11:00:00Z",
      }),
      makeAgent({ id: "unread-old", name: "Unread Bot", dmRoomId: 12, lastActiveAt: "2026-12-10T00:00:00Z" }),
      makeAgent({ id: "starred-old", name: "Starred Bot", dmRoomId: 13, lastActiveAt: "2026-12-10T00:00:00Z" }),
      makeAgent({ id: "active-bot", name: "Active Bot", dmRoomId: 14, lastActiveAt: "2026-12-29T00:00:00Z" }),
    ];

    const rooms = [
      makeRoom({ id: 10, name: "Old Bot", lastAt: "2026-12-20T00:00:00Z" }),
      makeRoom({ id: 11, name: "Drawer Bot", lastAt: "2026-12-31T11:00:00Z" }),
      makeRoom({ id: 12, name: "Unread Bot", unread: 1, lastAt: "2026-12-10T00:00:00Z" }),
      makeRoom({ id: 13, name: "Starred Bot", starred: true, lastAt: "2026-12-10T00:00:00Z" }),
      makeRoom({ id: 14, name: "Active Bot", lastAt: "2026-12-29T00:00:00Z" }),
      makeRoom({ id: 20, name: "Done thread", kind: "bounded", settled: true, lastAt: "2026-12-30T00:00:00Z" }),
      makeRoom({ id: 21, name: "Archived thread", kind: "bounded", status: "archived", lastAt: "2026-12-29T00:00:00Z" }),
      makeRoom({ id: 22, name: "Settled but working", kind: "bounded", settled: true, busy: true, lastAt: "2026-12-31T00:00:00Z" }),
      makeRoom({ id: 23, name: "Settled needs you", kind: "bounded", settled: true, needs: 1, lastAt: "2026-12-31T01:00:00Z" }),
      makeRoom({ id: 24, name: "Archived channel", kind: "ongoing", status: "archived", lastAt: "2026-12-28T00:00:00Z" }),
    ];

    const result = buildUnifiedList({ rooms, agents, spaceId: null, nowMs: NOW_MS, quietDays: 7 });

    expect(result.quietBots.map((r) => r.roomId)).toEqual([11, 10]);
    expect(result.finished.map((r) => r.roomId)).toEqual([20, 21]);
    expect(result.active.map((r) => r.roomId)).toEqual([23, 22, 14, 24, 13, 12]);

    // When searching, matching quiet bots surface directly in `active`.
    const searchResult = buildUnifiedList({ rooms, agents, spaceId: null, nowMs: NOW_MS, quietDays: 7, query: "drawer" });
    expect(searchResult.quietBots).toEqual([]);
    expect(searchResult.active.map((r) => r.roomId)).toEqual([11]);
  });

  it("filters by spaceId including bot homeSpace", () => {
    const agents = [makeAgent({ id: "work-bot", name: "Work Bot", dmRoomId: 10, homeSpace: 2, lastActiveAt: "2026-12-31T10:00:00Z" })];
    const rooms = [
      makeRoom({ id: 1, name: "OpenSecond", space: 1 }),
      makeRoom({ id: 10, name: "Work Bot", space: 1, lastAt: "2026-12-31T10:00:00Z" }),
      makeRoom({ id: 20, name: "Work Thread", space: 2, kind: "bounded", lastAt: "2026-12-31T09:00:00Z" }),
      makeRoom({ id: 30, name: "Personal Thread", kind: "bounded", lastAt: "2026-12-31T08:00:00Z" }),
    ];

    const space2 = buildUnifiedList({ rooms, agents, spaceId: 2, nowMs: NOW_MS });
    expect(space2.main).toBeNull();
    expect(space2.active.map((r) => r.roomId)).toEqual([10, 20]);

    const space1 = buildUnifiedList({ rooms, agents, spaceId: 1, nowMs: NOW_MS });
    expect(space1.main?.roomId).toBe(1);
    expect(space1.active.map((r) => r.roomId)).toEqual([10, 30]);
  });

  it("matches search queries across metadata, #PR, agent names, and filters main when unmatched", () => {
    const agents = [makeAgent({ id: "a_calico", name: "Calico Reviewer", dmRoomId: 10, lastActiveAt: "2026-12-31T10:00:00Z" })];
    const rooms = [
      makeRoom({ id: 1, name: "OpenSecond", last: "Home summary" }),
      makeRoom({
        id: 20,
        name: "Billing retry",
        kind: "bounded",
        assignedAgentId: "a_calico",
        projectName: "calico-billing",
        deviceName: "Office PC",
        branch: "fix/retry-backoff",
        prNumber: 412,
        prState: "open",
        diffAdded: 42,
        diffRemoved: 10,
        diffFiles: 3,
        providerDriver: "openai",
        ask: "Ship PR?",
      }),
    ];

    expect(buildUnifiedList({ rooms, agents, spaceId: null, query: "office" }).main).toBeNull();
    expect(buildUnifiedList({ rooms, agents, spaceId: null, query: "office" }).active.map((r) => r.roomId)).toEqual([20]);
    expect(buildUnifiedList({ rooms, agents, spaceId: null, query: "#412" }).active.map((r) => r.roomId)).toEqual([20]);
    expect(buildUnifiedList({ rooms, agents, spaceId: null, query: "412" }).active.map((r) => r.roomId)).toEqual([20]);
    expect(buildUnifiedList({ rooms, agents, spaceId: null, query: "backoff" }).active.map((r) => r.roomId)).toEqual([20]);
    expect(buildUnifiedList({ rooms, agents, spaceId: null, query: "reviewer" }).active.map((r) => r.roomId)).toEqual([20]);
    expect(buildUnifiedList({ rooms, agents, spaceId: null, query: "ship pr" }).active.map((r) => r.roomId)).toEqual([20]);
    expect(buildUnifiedList({ rooms, agents, spaceId: null, query: "home summary" }).main?.roomId).toBe(1);
    expect(buildUnifiedList({ rooms, agents, spaceId: null, query: "nonexistent" }).active).toEqual([]);

    const [row] = buildUnifiedList({ rooms, agents, spaceId: null }).active;
    expect(row?.prState).toBe("open");
    expect(row?.diffAdded).toBe(42);
    expect(row?.diffRemoved).toBe(10);
    expect(row?.diffFiles).toBe(3);
    expect(matchesUnifiedQuery(row!, "calico-billing")).toBe(true);
    expect(matchesUnifiedQuery(row!, "a_calico")).toBe(true);
    expect(matchesUnifiedQuery(row!, "missing")).toBe(false);
  });
});
