import { describe, expect, it } from "vitest";
import type { RoomRow, ThreadMeta } from "@/api";
import { chatFace, chatHeaderLeftState, chatMenuItems, countUnreadOtherRooms, formatSessionMetaLine } from "./chatHeader";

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

  it("draws a channel with ordered group faces (or empty for # fallback)", () => {
    const channel = { main: false, room: 9, name: "Northstar launch" };
    const icon = { kind: "geometry" as const, shape: "hex", color: "#5B74A8" };
    const members = [
      { agent: "theo", name: "Theo", mode: "active", lanePolicy: "per_channel", role: "member", joinedAt: "2026-12-01T10:00:00Z" },
      {
        agent: "elena",
        name: "Elena",
        mode: "active",
        lanePolicy: "per_channel",
        role: "member",
        isLead: true,
        joinedAt: "2026-12-02T10:00:00Z",
      },
    ];
    const withMembers = chatFace({ ...channel, icon, members });
    expect(withMembers.kind).toBe("channel");
    if (withMembers.kind === "channel") {
      expect(withMembers.room).toBe(9);
      expect(withMembers.icon).toEqual(icon);
      expect(withMembers.faces.map((f) => f.id)).toEqual(["elena", "theo"]);
    }
    expect(chatFace(channel)).toEqual({ kind: "channel", room: 9, faces: [], icon: null });
  });
});

describe("chatMenuItems", () => {
  const room = { agents: null, approvals: null, muted: false, links: 0 };

  it("leads an agent's room with its configuration, then who is here and what it runs on, counts in the labels", () => {
    const items = chatMenuItems({
      agent: { name: "Coder" },
      agents: { count: 3, working: 1 },
      approvals: { name: "Coder", waiting: 2 },
      runtime: { model: "Opus 5.5 · High", device: "Workstation" },
      context: 14,
      muted: false,
      customized: true,
      links: 4,
    });
    expect(items.map((i) => i.id)).toEqual(["agent", "agents", "approvals", "runtime", "usage", "notifications", "node", "device"]);
    expect(items.map((i) => i.label)).toEqual([
      "Agent configuration (Coder)",
      "Agents here (3) · 1 working",
      "Coder's approvals · 2 waiting",
      "Model & device (Opus 5.5 · High, Workstation)",
      "Context usage (14%)",
      "Notifications (custom)",
      "Node card and links (4)",
      "Run on device",
    ]);
  });

  it("leads a channel, which belongs to no one agent, with its roster", () => {
    const items = chatMenuItems({ ...room, agents: { count: 2, working: 0 } });
    expect(items[0]).toEqual({ id: "agents", label: "Agents here (2)", icon: "people-outline" });
    expect(items.map((i) => i.id)).not.toContain("agent");
  });

  it("has no row for the threads, which have a button of their own; inside a thread in-place Plan and Outputs lead", () => {
    expect(chatMenuItems(room).map((i) => i.id)).toEqual(["notifications", "node", "device"]);
    const inside = chatMenuItems({ ...room, thread: { asks: false } });
    expect(inside.slice(0, 3)).toEqual([
      { id: "plan", label: "Plan & progress", icon: "list-outline" },
      { id: "details", label: "Outputs & details", icon: "document-text-outline" },
      { id: "context", label: "Pins, files and context", icon: "list-outline" },
    ]);
    expect(chatMenuItems({ ...room, thread: { asks: true } })[0]!.label).toBe("Plan & progress · waits on you");
  });

  it("leaves out what isn't known yet or was hidden, and says a limited model and a muted room", () => {
    const limited = chatMenuItems({ ...room, runtime: { model: "Opus 5.5", device: "Home", limited: true }, context: 0, muted: true });
    expect(limited.map((i) => i.label).slice(0, 3)).toEqual([
      "Model & device (Opus 5.5, Home, limited)",
      "Context usage (0%)",
      "Notifications (muted)",
    ]);
    const bare = chatMenuItems({ ...room, runtime: null, context: null }).map((i) => i.id);
    expect(bare).not.toContain("runtime");
    expect(bare).not.toContain("usage");
    expect(bare).not.toContain("delete");
  });

  it("includes destructive delete channel only when canDelete is true", () => {
    const withDelete = chatMenuItems({ ...room, canDelete: true });
    expect(withDelete.at(-1)).toEqual({
      id: "delete",
      label: "Delete channel",
      icon: "trash-outline",
      destructive: true,
    });
    expect(chatMenuItems({ ...room, canDelete: false }).map((i) => i.id)).not.toContain("delete");
  });
});

describe("formatSessionMetaLine", () => {
  it("returns empty metadata for null or undefined rooms", () => {
    expect(formatSessionMetaLine(null)).toEqual({
      locationLabel: null,
      branch: null,
      diffLabel: null,
      prLabel: null,
      prState: null,
      deviceOnline: null,
      deviceIsCloud: false,
    });
    expect(formatSessionMetaLine(undefined).locationLabel).toBeNull();
  });

  it("formats project, device, branch, diff, and PR metadata from RoomRow fields", () => {
    expect(
      formatSessionMetaLine(
        room(42, {
          projectName: "calico-billing",
          deviceName: "office",
          deviceOnline: true,
          deviceIsCloud: false,
          branch: "feat/retry-backoff",
          diffAdded: 48,
          diffRemoved: 12,
          prNumber: 412,
          prState: "OPEN",
        }),
      ),
    ).toEqual({
      locationLabel: "calico-billing · office",
      branch: "feat/retry-backoff",
      diffLabel: "+48 -12",
      prLabel: "#412",
      prState: "open",
      deviceOnline: true,
      deviceIsCloud: false,
    });
  });

  it("falls back to Cloud when deviceIsCloud is true without deviceName and omits zero diffs", () => {
    expect(
      formatSessionMetaLine(
        room(43, {
          projectName: "  ",
          deviceName: null,
          deviceIsCloud: true,
          deviceOnline: null,
          branch: "   ",
          diffAdded: 0,
          diffRemoved: 0,
          prNumber: 0,
          prState: "  ",
        }),
      ),
    ).toEqual({
      locationLabel: "Cloud",
      branch: null,
      diffLabel: null,
      prLabel: null,
      prState: null,
      deviceOnline: null,
      deviceIsCloud: true,
    });
  });

  it("formats single-sided diffs cleanly", () => {
    expect(formatSessionMetaLine(room(44, { diffAdded: 19, diffRemoved: null })).diffLabel).toBe("+19");
    expect(formatSessionMetaLine(room(45, { diffAdded: 0, diffRemoved: 7 })).diffLabel).toBe("-7");
  });
});
