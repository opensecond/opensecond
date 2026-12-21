import { describe, expect, it } from "vitest";
import type { RoomRow, ThreadMeta } from "@/api";
import { chatFace, chatHeaderLeftState, chatMenuItems, countUnreadOtherRooms } from "./chatHeader";

function room(id: number, overrides: Partial<RoomRow> = {}): RoomRow {
  return {
    id,
    name: `Room ${id}`,
    project: id === 1 ? null : id,
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    ...overrides,
  };
}

describe("countUnreadOtherRooms", () => {
  it("sums unread counts across top-level rooms excluding the active room and task threads", () => {
    const rooms = [room(1, { unread: 4 }), room(2, { unread: 2 }), room(3, { unread: 1 }), room(40, { parent: 2, task: 12, unread: 9 })];
    expect(countUnreadOtherRooms(rooms, 1)).toBe(3);
    expect(countUnreadOtherRooms(rooms, 2)).toBe(5);
    expect(countUnreadOtherRooms(undefined, 1)).toBe(0);
  });
});

describe("chatHeaderLeftState", () => {
  it("returns the back-to-your-team button with unread badge when not inside a thread", () => {
    expect(chatHeaderLeftState(null, 0)).toEqual({
      kind: "rooms",
      label: "Team",
      unreadCount: 0,
      accessibilityLabel: "Back to your team",
    });
    expect(chatHeaderLeftState(null, 3)).toEqual({
      kind: "rooms",
      label: "Team",
      unreadCount: 3,
      accessibilityLabel: "Back to your team, 3 unread",
    });
  });

  it("preserves back-to-parent navigation when viewing a task thread", () => {
    const thread: ThreadMeta = { room: 40, task: 12, parent: 2, parentName: "Launch", anchor: 9, running: true };
    expect(chatHeaderLeftState(thread, 5)).toEqual({
      kind: "threadBack",
      label: "Launch",
      accessibilityLabel: "Back to Launch",
    });
  });
});

describe("chatFace", () => {
  it("draws your lead in the main room, an agent's own face in its room, and one face for a thread", () => {
    expect(chatFace({ main: true, room: 1, name: "Main" })).toEqual({ kind: "one", role: "lead", lead: true });
    expect(chatFace({ main: false, room: 7, name: "Coder", agent: { id: "coder", name: "Coder" } })).toEqual({
      kind: "one",
      role: "coder",
      lead: false,
    });
    const thread = chatFace({ main: false, room: 40, name: "Billing PR", thread: true });
    expect(thread.kind).toBe("one");
  });

  it("draws a channel's one bot by itself, and a huddle only of two or more bots really in it", () => {
    const member = (agent: string) => ({ agent, mode: "active" as const, lanePolicy: "per_channel", role: "member" });
    const channel = { main: false, room: 9, name: "Northstar launch" };
    expect(chatFace({ ...channel, roster: [member("main")] })).toEqual({ kind: "one", role: "lead", lead: true });
    expect(chatFace({ ...channel, roster: [member("coder")] })).toEqual({ kind: "one", role: "coder", lead: false });
    expect(chatFace(channel)).toEqual({ kind: "one", role: "lead", lead: true });
    expect(chatFace({ ...channel, roster: [member("main"), member("scout")] })).toEqual({ kind: "group", roles: ["lead", "scout"] });
    const crowd = ["main", "coder", "scout", "guard"].map(member);
    expect(chatFace({ ...channel, roster: crowd })).toEqual({ kind: "group", roles: ["lead", "coder", "scout"] });
  });
});

describe("chatMenuItems", () => {
  it("lists what the bar used to hold, counts in their labels, in the bar's order", () => {
    const items = chatMenuItems({
      agents: { count: 3, working: 1 },
      approvals: { name: "Coder", waiting: 2 },
      threads: true,
      muted: false,
      customized: true,
      links: 4,
    });
    expect(items.map((i) => i.id)).toEqual(["agents", "approvals", "threads", "notifications", "node", "device"]);
    expect(items[0]!.label).toBe("Agents here (3) · 1 working");
    expect(items[1]!.label).toBe("Coder's approvals · 2 waiting");
    expect(items[3]!.label).toBe("Notifications (custom)");
    expect(items[4]!.label).toBe("Node card and links (4)");
  });

  it("holds the model, the device and the context usage, which have no strip of their own in the chat", () => {
    const room = { agents: null, approvals: null, threads: true, muted: false, links: 0 };
    const items = chatMenuItems({ ...room, runtime: { model: "Opus 5.5 · High", device: "Workstation" }, context: 14 });
    expect(items.map((i) => i.id)).toEqual(["runtime", "threads", "context", "notifications", "node", "device"]);
    expect(items[0]).toEqual({ id: "runtime", label: "Model & device (Opus 5.5 · High, Workstation)", icon: "hardware-chip-outline" });
    expect(items[2]).toEqual({ id: "context", label: "Context usage (14%)", icon: "speedometer-outline" });
    const limited = chatMenuItems({ ...room, runtime: { model: "Opus 5.5", device: "Home", limited: true }, context: 0 });
    expect(limited[0]!.label).toBe("Model & device (Opus 5.5, Home, limited)");
    expect(limited[2]!.label).toBe("Context usage (0%)");
    // Not known yet, or hidden in the settings: no row.
    expect(chatMenuItems({ ...room, runtime: null, context: null }).map((i) => i.id)).not.toContain("runtime");
    expect(chatMenuItems({ ...room, context: null }).map((i) => i.id)).not.toContain("context");
  });

  it("leaves out the agents and approvals rows where the room has none, and says when it is muted", () => {
    const items = chatMenuItems({ agents: null, approvals: null, threads: true, muted: true, links: 0 });
    expect(items.map((i) => i.id)).toEqual(["threads", "notifications", "node", "device"]);
    expect(items[1]).toEqual({ id: "notifications", label: "Notifications (muted)", icon: "notifications-off-outline" });
    expect(items[2]!.label).toBe("Node card and links");
  });
});
