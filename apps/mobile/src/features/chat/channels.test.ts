import { describe, expect, it } from "vitest";
import type { ExternalConnection, RoomRow } from "@/api";
import {
  agentsHere,
  assistantName,
  canDeleteChannel,
  channelRows,
  channelSlug,
  externalPeople,
  isBounded,
  isUnread,
  keepsRosters,
  MODE_LABEL,
  MODE_LINE,
  modeOf,
  rosterName,
  rosterOf,
  spaceAgents,
  starredRows,
  visibilityOf,
} from "./channels";

const room = (id: number, extra: Partial<RoomRow> = {}): RoomRow => ({
  id,
  name: `r${id}`,
  project: id,
  unread: 0,
  needs: 0,
  busy: false,
  active: true,
  ...extra,
});

const guest = (id: number, roomId: number, address: string, name?: string): ExternalConnection => ({
  id,
  room: roomId,
  address,
  name,
  role: "member",
  createdAt: "2026-12-01T10:00:00Z",
});

describe("rosters", () => {
  const coder = { agent: "coder", mode: "active" as const, lanePolicy: "per_channel", role: "member" };

  it("puts whoever answers there in a room an older server sent without a roster", () => {
    expect(rosterOf(room(1)).map((a) => a.agent)).toEqual(["main"]);
    expect(rosterOf(room(7, { agents: null }), "coder").map((a) => a.agent)).toEqual(["coder"]);
    // A roster the server did send is taken as it is, an empty one too.
    expect(rosterOf(room(7, { agents: [coder] }), "scout")).toEqual([coder]);
    expect(rosterOf(room(7, { agents: [] }))).toEqual([]);
    expect(rosterOf(undefined)).toEqual([]);
  });

  it("never counts nobody here while an assistant works", () => {
    const main = new Set(["main"]);
    expect(agentsHere(rosterOf(room(1)), main)).toBe(1);
    expect(agentsHere([], main)).toBe(1);
    expect(agentsHere([coder], main)).toBe(2);
    expect(agentsHere([coder], new Set(["coder"]))).toBe(1);
    expect(agentsHere([], new Set())).toBe(0);
  });

  it("knows a server that keeps rosters by its feature, or by the rosters it sends", () => {
    expect(keepsRosters({ features: ["scope_rosters"], rooms: [room(1)] })).toBe(true);
    expect(keepsRosters({ rooms: [room(1), room(2, { agents: [] })] })).toBe(true);
    expect(keepsRosters({ rooms: [room(1)] })).toBe(false);
    expect(keepsRosters(undefined)).toBe(false);
  });
});

describe("channels", () => {
  it("reads an older server's rooms as private Channels and Tasks as bounded", () => {
    expect(visibilityOf(room(2))).toBe("private");
    expect(visibilityOf(room(2, { visibility: "public" }))).toBe("public");
    expect(isBounded(room(3, { task: 9 }))).toBe(true);
    expect(isBounded(room(3, { kind: "bounded" }))).toBe(true);
    expect(isBounded(room(3, { kind: "ongoing" }))).toBe(false);
  });

  it("lists Channels A to Z, public and private mixed, with paused ones apart and Main, Threads, direct DMs and archived left out", () => {
    const rooms = [
      room(1, { project: null, name: "Main" }),
      room(2, { name: "zeta", visibility: "public" }),
      room(3, { name: "Alpha" }),
      room(4, { name: "beta", active: false, status: "paused" }),
      room(5, { name: "gamma", task: 7 }),
      room(6, { name: "old", active: false, status: "archived" }),
      room(7, { name: "coder-dm", kind: "direct", visibility: "private" }),
    ];
    const { channels, paused } = channelRows(rooms, { mainId: 1 });
    expect(channels.map((r) => r.name)).toEqual(["Alpha", "zeta"]);
    expect(paused.map((r) => r.name)).toEqual(["beta"]);
  });

  it("filters by name, shows unread only, and sorts by recent activity when asked", () => {
    const rooms = [
      room(2, { name: "launch", lastAt: "2026-12-01T10:00:00Z" }),
      room(3, { name: "lunch", unread: 2, lastAt: "2026-12-03T10:00:00Z" }),
      room(4, { name: "design", lastAt: "2026-12-02T10:00:00Z" }),
    ];
    expect(channelRows(rooms, { filter: "LA" }).channels.map((r) => r.name)).toEqual(["launch"]);
    expect(channelRows(rooms, { show: "unread" }).channels.map((r) => r.name)).toEqual(["lunch"]);
    expect(channelRows(rooms, { sort: "recent" }).channels.map((r) => r.name)).toEqual(["lunch", "design", "launch"]);
  });

  it("is bold only while unread and neither muted nor paused", () => {
    expect(isUnread(room(2, { unread: 1 }))).toBe(true);
    expect(isUnread(room(2, { unread: 1 }), true)).toBe(false);
    expect(isUnread(room(2, { unread: 1, status: "paused" }))).toBe(false);
    expect(isUnread(room(2))).toBe(false);
  });

  it("keeps Starred in the order starred, or from each row's own star", () => {
    const rooms = [room(2, { starred: true }), room(3), room(4, { starred: true })];
    expect(starredRows(rooms, [4, 3, 99]).map((r) => r.id)).toEqual([4, 3]);
    expect(starredRows(rooms, undefined).map((r) => r.id)).toEqual([2, 4]);
  });

  it("groups external connections by person, with every Scope they are in", () => {
    const rooms = [room(2, { name: "launch" }), room(3, { name: "design" })];
    const people = externalPeople(
      [guest(1, 2, "dana@example.com", "Dana"), guest(2, 3, "DANA@example.com"), guest(3, 3, "ali@example.com")],
      rooms,
    );
    expect(people.map((p) => [p.name, p.scopes.map((s) => s.room?.name)])).toEqual([
      ["ali@example.com", ["design"]],
      ["Dana", ["launch", "design"]],
    ]);
    expect(externalPeople(undefined, [room(2, { externalConnections: [guest(4, 2, "x@example.com")] })])).toHaveLength(1);
  });

  it("writes a Channel's name lowercase with dashes", () => {
    expect(channelSlug("  Plan the Launch! ")).toBe("plan-the-launch");
    expect(channelSlug("dev__host  alerts--")).toBe("dev-host-alerts");
    expect(channelSlug("!!!")).toBe("");
  });

  it("names the assistant and the roster's Agents", () => {
    expect(assistantName(undefined)).toBe("Your assistant");
    expect(assistantName({ emberName: { name: "Your ember", custom: true, at: null } })).toBe("Your assistant");
    expect(assistantName({ emberName: { name: "Juniper", custom: true, at: null } })).toBe("Juniper");
    const agents = [{ id: "scribe", name: "Scribe", principal: "", room: 5, enabled: true, pendingApprovals: 0 }];
    expect(rosterName({ agent: "main", name: "Main" }, agents, "Juniper")).toBe("Juniper");
    expect(rosterName({ agent: "scribe" }, agents, "Juniper")).toBe("Scribe");
    expect(rosterName({ agent: "ghost" }, agents, "Juniper")).toBe("ghost");
    expect(modeOf({ mode: "listen" })).toBe("listen");
    expect(MODE_LABEL.listen).toBe("Smart");
    expect(MODE_LINE.listen).toBe("Answers when relevant");
    expect(modeOf({ mode: "weird" as never })).toBe("active");
  });

  it("allows deleting regular, standalone, and archived channels but never Main, agent rooms, or task threads", () => {
    const agents = [
      { id: "main", room: 1 },
      { id: "helper", room: 7 },
    ];
    expect(canDeleteChannel(room(2), { mainId: 1, agents })).toBe(true);
    expect(canDeleteChannel(room(3, { project: null }), { mainId: 1, agents })).toBe(true);
    expect(canDeleteChannel(room(4, { status: "archived", active: false }), { mainId: 1, agents })).toBe(true);
    expect(canDeleteChannel(room(1, { project: null }), { mainId: 1, agents })).toBe(false);
    expect(canDeleteChannel(room(7), { mainId: 1, agents })).toBe(false);
    expect(canDeleteChannel(room(9, { task: 12 }), { mainId: 1, agents })).toBe(false);
    expect(canDeleteChannel(room(10, { kind: "bounded" }), { mainId: 1, agents })).toBe(false);
    expect(canDeleteChannel(undefined, { mainId: 1, agents })).toBe(false);
  });
});

describe("spaceAgents", () => {
  const agents = [
    { id: "main", name: "Main", principal: "owner", room: 1, enabled: true, pendingApprovals: 0, homeSpace: 1 },
    { id: "helper", name: "Helper", principal: "owner", room: 2, enabled: true, pendingApprovals: 0, homeSpace: 1 },
    { id: "legacy-personal", name: "Legacy Personal", principal: "owner", room: 3, enabled: true, pendingApprovals: 0 },
    { id: "builder", name: "Builder", principal: "owner", room: 4, enabled: true, pendingApprovals: 0, homeSpace: 2 },
    { id: "disabled-builder", name: "Disabled Builder", principal: "owner", room: 5, enabled: false, pendingApprovals: 0, homeSpace: 2 },
    { id: "liaison", name: "Liaison", principal: "partner", room: 6, enabled: true, pendingApprovals: 0, homeSpace: 3 },
  ];

  it("offers main plus enabled agents belonging to the channel's Space", () => {
    expect(spaceAgents(agents, "Chief", 2)).toEqual([
      { id: "main", name: "Chief" },
      { id: "builder", name: "Builder" },
    ]);
  });

  it("includes agents without homeSpace under Space 1 and excludes other Spaces", () => {
    expect(spaceAgents(agents, "Chief", 1)).toEqual([
      { id: "main", name: "Chief" },
      { id: "helper", name: "Helper" },
      { id: "legacy-personal", name: "Legacy Personal" },
    ]);
  });

  it("falls back to all enabled agents without duplicating main when space is null or undefined", () => {
    const expected = [
      { id: "main", name: "Chief" },
      { id: "helper", name: "Helper" },
      { id: "legacy-personal", name: "Legacy Personal" },
      { id: "builder", name: "Builder" },
      { id: "liaison", name: "Liaison" },
    ];
    expect(spaceAgents(agents, "Chief", null)).toEqual(expected);
    expect(spaceAgents(agents, "Chief", undefined)).toEqual(expected);
  });
});
