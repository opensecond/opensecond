import { describe, expect, it } from "vitest";
import type { ChatMsg } from "@/api/types.ts";
import { computeUnreadDivider, formatUnreadDividerLabel, MAX_SCROLL_MEMORY_ROOMS, RoomScrollMemory } from "./roomScrollMemory.ts";

function msg(id: number, overrides: Partial<ChatMsg> = {}): ChatMsg {
  return { id, mine: false, time: "10:00", at: "2026-12-28T10:00:00Z", text: `m-${id}`, ...overrides };
}

describe("roomScrollMemory", () => {
  it("evicts least-recently-used rooms past maxRooms and refreshes recency on read", () => {
    const mem = new RoomScrollMemory(3);
    mem.setScroll(1, { scrollTop: 100, atBottom: false });
    mem.setScroll(2, { scrollTop: 200, atBottom: false });
    mem.setScroll(3, { scrollTop: 300, atBottom: true });
    expect(mem.size).toBe(3);

    // Reading room 1 promotes it so room 2 is evicted next.
    expect(mem.getScroll(1)).toEqual({ scrollTop: 100, atBottom: false });
    mem.setScroll(4, { scrollTop: 400, atBottom: false });

    expect(mem.size).toBe(3);
    expect(mem.getScroll(2)).toBeNull();
    expect(mem.getScroll(1)).toEqual({ scrollTop: 100, atBottom: false });
    expect(mem.getScroll(3)).toEqual({ scrollTop: 300, atBottom: true });
    expect(mem.getScroll(4)).toEqual({ scrollTop: 400, atBottom: false });

    // Default bound is 100 rooms.
    const defaultMem = new RoomScrollMemory();
    for (let i = 1; i <= MAX_SCROLL_MEMORY_ROOMS + 10; i += 1) {
      defaultMem.setScroll(i, { scrollTop: i, atBottom: false });
    }
    expect(defaultMem.size).toBe(100);
    expect(defaultMem.getScroll(1)).toBeNull();
    expect(defaultMem.getScroll(10)).toBeNull();
    expect(defaultMem.getScroll(11)).toEqual({ scrollTop: 11, atBottom: false });
  });

  it("stores scroll and unread state independently and supports clear/delete", () => {
    const mem = new RoomScrollMemory();
    mem.setScroll(7, { scrollTop: 250, atBottom: false });
    mem.setUnread(7, { firstUnreadMessageId: 42, count: 2 });

    expect(mem.getUnread(7)).toEqual({ firstUnreadMessageId: 42, count: 2 });
    mem.clearUnread(7);
    expect(mem.getUnread(7)).toBeNull();
    expect(mem.getScroll(7)).toEqual({ scrollTop: 250, atBottom: false });

    mem.delete(7);
    expect(mem.get(7)).toBeNull();

    mem.setUnread(8, { firstUnreadMessageId: 9, count: 1 });
    mem.clear();
    expect(mem.size).toBe(0);
  });

  it("computes unread divider over non-mine, non-event messages and formats labels", () => {
    const messages: ChatMsg[] = [
      msg(1, { mine: true }),
      msg(2, { mine: false }),
      msg(3, { mine: false, event: true }),
      msg(4, { mine: false }),
      msg(5, { mine: true }),
      msg(6, { mine: false }),
    ];

    expect(computeUnreadDivider(messages, 0)).toBeNull();
    expect(computeUnreadDivider(messages, -2)).toBeNull();
    expect(computeUnreadDivider(messages, Number.NaN)).toBeNull();
    expect(computeUnreadDivider([], 2)).toBeNull();
    expect(computeUnreadDivider([msg(1, { mine: true })], 1)).toBeNull();

    // Non-mine non-event candidates are [2, 4, 6].
    expect(computeUnreadDivider(messages, 1)).toEqual({ firstUnreadMessageId: 6, count: 1 });
    expect(computeUnreadDivider(messages, 2)).toEqual({ firstUnreadMessageId: 4, count: 2 });
    expect(computeUnreadDivider(messages, 5)).toEqual({ firstUnreadMessageId: 2, count: 5 });

    expect(formatUnreadDividerLabel(1)).toBe("1 unread message");
    expect(formatUnreadDividerLabel(3)).toBe("3 unread messages");
  });
});
