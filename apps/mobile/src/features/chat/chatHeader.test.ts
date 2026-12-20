import { describe, expect, it } from "vitest";
import type { RoomRow, ThreadMeta } from "@/api";
import { chatHeaderLeftState, countUnreadOtherRooms } from "./chatHeader";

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
