import { describe, expect, it } from "vitest";
import type { AgentRow, OpenSecondState, RoomRow, ScopeAgent } from "@/api";
import { TAB_SCREENS } from "@/navigation/tabScreens";
import {
  DOCK_ITEMS,
  channelRoles,
  homeRows,
  partOfDay,
  searchRows,
  shortWaiting,
  waitingCount,
  waitingPill,
  waitingSummary,
} from "./model";

const room = (id: number, extra: Partial<RoomRow> = {}): RoomRow => ({
  id,
  name: `R${id}`,
  project: id,
  unread: 0,
  needs: 0,
  busy: false,
  active: true,
  ...extra,
});

const agent = (id: string, roomId: number, extra: Partial<AgentRow> = {}): AgentRow => ({
  id,
  name: id,
  principal: "You",
  room: roomId,
  enabled: true,
  pendingApprovals: 0,
  ...extra,
});

const needs = (total: number) => ({ total, later: 0, tasks: total, subtasks: 0, sessions: 0, approvals: 0 });

const state = (extra: Partial<OpenSecondState> = {}): OpenSecondState =>
  ({
    rooms: [
      room(1, { project: null, name: "Main", last: "Done with the draft", lastAt: "2026-12-20T09:00:00Z" }),
      room(5, { project: null, name: "Coder room", busy: true }),
      room(7, { name: "launch", space: 2 }),
      room(8, { name: "archive me", status: "archived", active: false }),
    ],
    agents: [agent("coder-bot", 5, { name: "Builder" })],
    emberName: { name: "Juniper", custom: true },
    ...extra,
  }) as OpenSecondState;

describe("the home list", () => {
  it("lists your assistant first as the lead, then each teammate, then the open channels", () => {
    const rows = homeRows(state(), new Set());
    expect(rows.map((r) => [r.name, r.kind, r.role])).toEqual([
      ["Juniper", "teammate", "lead"],
      ["Builder", "teammate", "coder"],
      ["launch", "channel", expect.any(String)],
    ]);
    expect(rows[0]!.preview).toBe("Done with the draft");
    expect(rows[1]!.state).toBe("working");
  });

  it("puts a sun dot and a short waiting line on a row that waits on you", () => {
    const ask = "Approve the March invoice for the design studio before it is sent on Friday morning to the client";
    const s = state({ needs: needs(2), rooms: state().rooms!.map((r) => (r.id === 1 ? { ...r, ask } : r)) });
    const lead = homeRows(s, new Set())[0]!;
    expect(lead).toMatchObject({ waiting: 2, state: "waiting" });
    expect(lead.waitingPreview!.length).toBeLessThanOrEqual(60);
    expect(lead.waitingPreview).toMatch(/^Approve the March invoice.*…$/);
    expect(homeRows(state(), new Set())[0]).toMatchObject({ waiting: 0, waitingPreview: null });
  });

  it("shows one Space's rows, your lead in every one", () => {
    expect(homeRows(state(), new Set(), 2).map((r) => r.name)).toEqual(["Juniper", "Builder", "launch"]);
    const elsewhere = state({ rooms: state().rooms!.map((r) => (r.id === 5 ? { ...r, space: 3 } : r)) });
    expect(homeRows(elsewhere, new Set(), 2).map((r) => r.name)).toEqual(["Juniper", "launch"]);
  });

  it("finds rows by every word typed, in any case", () => {
    const rows = homeRows(state(), new Set());
    expect(searchRows(rows, "").length).toBe(rows.length);
    expect(searchRows(rows, "BUILD").map((r) => r.name)).toEqual(["Builder"]);
    expect(searchRows(rows, "done draft").map((r) => r.name)).toEqual(["Juniper"]);
    expect(searchRows(rows, "nothing like it")).toEqual([]);
  });

  it("shortens a waiting line at a word, and leaves a short one whole", () => {
    expect(shortWaiting("  Pick a date ")).toBe("Pick a date");
    expect(shortWaiting(null)).toBeNull();
    expect(shortWaiting("word ".repeat(30), 20)).toBe("word word word word…");
  });
});

describe("the Waiting pill", () => {
  it("is not there at all while nothing waits", () => {
    expect(waitingPill(0)).toBeNull();
    expect(waitingPill(-1)).toBeNull();
    expect(waitingPill(Number.NaN)).toBeNull();
  });

  it("counts what waits as Waiting (N), and says what a tap does", () => {
    expect(waitingPill(1)).toEqual({ label: "Waiting (1)", accessibilityLabel: "1 thing waits on you. Opens them one by one." });
    expect(waitingPill(3)!.label).toBe("Waiting (3)");
    expect(waitingPill(140)!.label).toBe("Waiting (99+)");
  });

  it("counts as the old badge did, the server's one count when it sends one", () => {
    expect(waitingCount(state({ needs: needs(4) }), new Set())).toBe(4);
    expect(waitingCount(state(), new Set())).toBe(0);
  });
});

describe("the bottom of the screen", () => {
  it("is a dock of Apps and Search, with no Needs you or Tasks tab anywhere", () => {
    expect(DOCK_ITEMS.map((d) => d.label)).toEqual(["Apps", "Search"]);
    expect(TAB_SCREENS).toEqual(["Home", "Chat", "More"]);
    const names: readonly string[] = TAB_SCREENS;
    expect(names).not.toContain("NeedsYou");
    expect(names).not.toContain("Tasks");
  });

  it("names who waits after the Waiting pill's count, three at most", () => {
    const r = (name: string, waiting: number) => ({ name, waiting }) as Parameters<typeof waitingSummary>[0][number];
    expect(waitingSummary([r("Coder", 0)])).toBeNull();
    expect(waitingSummary([r("Lead", 1), r("Coder", 2), r("Scout", 0)])).toBe("Lead, Coder");
    expect(waitingSummary([r("A", 1), r("B", 1), r("C", 1), r("D", 1), r("E", 1)])).toBe("A, B, C +2");
  });

  it("greets by the part of the day", () => {
    expect([partOfDay(6), partOfDay(11), partOfDay(12), partOfDay(16), partOfDay(17), partOfDay(2)]).toEqual([
      "morning",
      "morning",
      "afternoon",
      "afternoon",
      "evening",
      "evening",
    ]);
  });
});

describe("a channel's faces", () => {
  const member = (id: string, name?: string): ScopeAgent => ({
    agent: id,
    name: name ?? null,
    mode: "active",
    lanePolicy: "per_channel",
    role: "member",
  });

  it("are the bots really in it: one for one bot, whoever it is", () => {
    expect(channelRoles([member("main", "Main")], [])).toEqual(["lead"]);
    expect(channelRoles([member("dev-bot")], [agent("dev-bot", 5, { name: "Builder" })])).toEqual(["coder"]);
    // The same bot listed twice is still one bot; a server that sends no roster has only the assistant there.
    expect(channelRoles([member("main"), member("main")], [])).toEqual(["lead"]);
    expect(channelRoles(undefined, undefined)).toEqual(["lead"]);
    expect(channelRoles([], [])).toEqual(["lead"]);
  });

  it("are each bot's own for two or more, three at most", () => {
    const [main, coder, scout, guard] = [member("main"), member("c", "Coder"), member("s", "Scout"), member("g", "Guard")];
    expect(channelRoles([main, scout], [])).toEqual(["lead", "scout"]);
    expect(channelRoles([main, coder, scout, guard], [])).toEqual(["lead", "coder", "scout"]);
  });

  it("reach the home list's rows from the room's roster", () => {
    const withRoster = (agents?: ScopeAgent[]) =>
      homeRows(state({ rooms: [room(1, { project: null, name: "Main" }), room(7, { name: "launch", agents })] }), new Set()).find(
        (r) => r.room === 7,
      )!;
    expect(withRoster([member("main")])).toMatchObject({ kind: "channel", roles: ["lead"], role: "lead" });
    expect(withRoster([member("main"), member("coder-bot")]).roles).toEqual(["lead", "coder"]);
    expect(withRoster().roles).toHaveLength(1);
  });
});
