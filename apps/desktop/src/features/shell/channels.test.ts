import { describe, expect, it } from "vitest";
import type { OpenSecondState, RoomRow } from "@/api/types.ts";
import {
  AGENT_MODE_LABEL,
  AGENT_MODE_LINE,
  activeMention,
  applyScopeView,
  canDeleteChannel,
  channelVisibility,
  filterChannels,
  mentionCandidates,
  replyingToLine,
  roomRoster,
  sidebarAgents,
  sortChannels,
  starredRooms,
  toChannelName,
} from "./channels.ts";

const room = (id: number, name: string, extra: Partial<RoomRow> = {}): RoomRow => ({
  id,
  name,
  unread: 0,
  needs: 0,
  busy: false,
  active: true,
  ...extra,
});

describe("Channels (ADR 0045)", () => {
  it("reads a room from a server a phase behind as a private Channel with the assistant, active", () => {
    const old = room(4, "notes");
    expect(channelVisibility(old)).toBe("private");
    expect(roomRoster(old)).toEqual([{ agent: "main", mode: "active", lanePolicy: "per_channel", role: "member" }]);
    expect(starredRooms({ rooms: [old, room(5, "x", { starred: true })] }).map((r) => r.id)).toEqual([5]);
  });

  it("names a Channel lowercase with words joined by -", () => {
    expect(toChannelName("Release Plan_2026!")).toBe("release-plan-2026");
    expect(toChannelName("  --deep  dark ")).toBe("deep-dark-");
  });

  it("sorts A to Z with public and private mixed, or by recent activity, and filters by name or unread", () => {
    const rows = [
      room(1, "migrate", { visibility: "private", lastAt: "2026-12-01T00:00:00Z", unread: 2 }),
      room(2, "general", { visibility: "public", lastAt: "2026-12-03T00:00:00Z" }),
      room(3, "alpha", { lastAt: "2026-12-02T00:00:00Z" }),
    ];
    expect(sortChannels(rows, "az").map((r) => r.name)).toEqual(["alpha", "general", "migrate"]);
    expect(sortChannels(rows, "recent").map((r) => r.name)).toEqual(["general", "alpha", "migrate"]);
    expect(filterChannels(rows, "#gen", "all").map((r) => r.id)).toEqual([2]);
    expect(filterChannels(rows, "", "unread", 3).map((r) => r.id)).toEqual([1, 3]);
  });

  it("keeps starred Scopes in the order starred and folds a Scope's answer into the state", () => {
    const state = { rooms: [room(1, "a"), room(2, "b")], starred: [2] } as OpenSecondState;
    const next = applyScopeView(state, {
      room: 1,
      name: "a",
      space: 1,
      visibility: "public",
      kind: "ongoing",
      starred: true,
      agents: [{ agent: "main", mode: "listen", lanePolicy: "per_channel", role: "member" }],
      externalConnections: [{ id: 7, room: 1, address: "x@example.com", role: "member", createdAt: "2026-12-01T00:00:00Z" }],
    });
    expect(next.starred).toEqual([2, 1]);
    expect(next.rooms?.[0]).toMatchObject({ visibility: "public", agents: [{ mode: "listen" }] });
    expect(next.externalConnections).toHaveLength(1);
  });

  it("lists the assistant and Agents on the Space's own rosters, never an external agent with its own Space", () => {
    const agents = sidebarAgents(
      {
        emberName: { name: "Ember", custom: false, at: null },
        agents: [{ id: "proof", name: "Proof", principal: "", room: 8, enabled: true, pendingApprovals: 0 }],
      },
      [
        room(2, "general", {
          agents: [{ agent: "researcher", name: "Researcher", mode: "mention", lanePolicy: "per_channel", role: "member" }],
        }),
      ],
    );
    expect(agents.map((a) => a.name)).toEqual(["Your assistant", "Researcher"]);
  });

  it("finds the @ being typed and offers who is here first, then other Agents, then Invite in a thread", () => {
    expect(activeMention("hi @Res", 7)).toEqual({ start: 3, query: "Res" });
    expect(activeMention("mail a@b", 8)).toBeNull();
    expect(activeMention("hi @Res done  ", 14)).toBeNull();
    const choices = mentionCandidates({
      query: "",
      roster: [{ agent: "main", name: "Your assistant", mode: "active", lanePolicy: "per_channel", role: "member" }],
      agents: [
        { id: "main", name: "Your assistant", room: 1, enabled: true },
        { id: "proof", name: "Proof", room: 8, enabled: true },
      ],
      people: [{ id: 3, room: 4, address: "lina@example.com", name: "Lina", role: "thread_guest", createdAt: "2026-12-01T00:00:00Z" }],
      channelLabel: "#general",
      bounded: true,
    });
    expect(choices.map((c) => [c.label, c.outside ?? false])).toEqual([
      ["Your assistant", false],
      ["Lina", false],
      ["Proof", true],
      ["Invite someone outside…", false],
    ]);
  });

  it("labels listen mode as Smart with its subtitle while keeping the wire value", () => {
    expect(AGENT_MODE_LABEL.listen).toBe("Smart");
    expect(AGENT_MODE_LINE.listen).toBe("Answers when relevant");
    const choices = mentionCandidates({
      query: "",
      roster: [{ agent: "architect", name: "Architect", mode: "listen", lanePolicy: "per_channel", role: "member" }],
      agents: [{ id: "architect", name: "Architect", room: 2, enabled: true }],
      people: [],
      channelLabel: "#general",
      bounded: false,
    });
    expect(choices.find((c) => c.agentId === "architect")?.detail).toBe("Smart");
  });

  it("closes the list once what follows @ matches no one, even in a thread", () => {
    const none = mentionCandidates({ query: "Proof and more", roster: [], agents: [], people: [], channelLabel: "", bounded: true });
    expect(none).toEqual([]);
  });

  it("says replying to @person only after a message that mentioned an Agent", () => {
    expect(replyingToLine("@Proof can you check?", ["Proof"], "you")).toBe("replying to @you");
    expect(replyingToLine("can you check?", ["Proof"], "you")).toBeNull();
  });

  it("allows deleting regular, standalone, and archived channels but never Main, agent rooms, or task threads", () => {
    const agents = [
      { id: "main", room: 1 },
      { id: "helper", room: 7 },
    ];
    expect(canDeleteChannel(room(2, "general"), { mainId: 1, agents })).toBe(true);
    expect(canDeleteChannel(room(3, "standalone", { project: null }), { mainId: 1, agents })).toBe(true);
    expect(canDeleteChannel(room(4, "old", { status: "archived", active: false }), { mainId: 1, agents })).toBe(true);
    expect(canDeleteChannel(room(1, "Main", { project: null }), { mainId: 1, agents })).toBe(false);
    expect(canDeleteChannel(room(7, "Helper"), { mainId: 1, agents })).toBe(false);
    expect(canDeleteChannel(room(9, "Task", { task: 12 }), { mainId: 1, agents })).toBe(false);
    expect(canDeleteChannel(room(10, "Thread", { kind: "bounded" }), { mainId: 1, agents })).toBe(false);
    expect(canDeleteChannel(room(11, "Direct DM", { kind: "direct" }), { mainId: 1, agents })).toBe(false);
    expect(canDeleteChannel(undefined, { mainId: 1, agents })).toBe(false);
  });

  it("excludes direct 1:1 DM rooms from filtered channels and preserves null room for headless configured agents", () => {
    const rooms = [room(2, "engineering", { kind: "ongoing" }), room(3, "scout-dm", { kind: "direct" })];
    expect(filterChannels(rooms, "", "all").map((r) => r.id)).toEqual([2]);
    const list = sidebarAgents(
      {
        emberName: { name: "Ember", custom: false, at: null },
        agents: [{ id: "coder", name: "Coder", principal: "owner", room: null, dmRoomId: null, enabled: true, pendingApprovals: 0 }],
      },
      [room(2, "engineering", { agents: [{ agent: "coder", name: "Coder", mode: "active", lanePolicy: "per_channel", role: "member" }] })],
    );
    expect(list.find((a) => a.id === "coder")?.room).toBeNull();
  });
});
