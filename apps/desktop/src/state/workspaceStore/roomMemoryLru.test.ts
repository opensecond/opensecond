import { describe, expect, it } from "vitest";
import type { ChatMsg, PinnedMessage } from "@/api/types.ts";
import { MAX_HOT_MESSAGES_PER_ROOM, MAX_HOT_ROOMS, collectProtectedRoomIds, pruneRoomMemory, touchRoomLru } from "./roomMemoryLru.ts";

function makeMessages(roomId: number, count: number): ChatMsg[] {
  return Array.from({ length: count }, (_, idx) => ({
    id: roomId * 1000 + idx + 1,
    mine: idx % 2 === 0,
    time: "10:00",
    at: "2026-12-27T10:00:00.000Z",
    text: `r${roomId}-m${idx + 1}`,
  }));
}

function makePinned(id: number): PinnedMessage[] {
  return [{ id, mine: false, at: "2026-12-27T10:00:00.000Z", pinnedAt: "2026-12-27T10:01:00.000Z", text: "pinned", file: null }];
}

describe("roomMemoryLru", () => {
  it("moves touched room IDs to the tail without duplicates or mutation", () => {
    const initial = [1, 2, 3];
    expect(touchRoomLru(initial, 4)).toEqual([1, 2, 3, 4]);
    expect(touchRoomLru(initial, 2)).toEqual([1, 3, 2]);
    expect(touchRoomLru([1, 2, 2, 3], 2)).toEqual([1, 3, 2]);
    expect(initial).toEqual([1, 2, 3]);
  });

  it("returns original references when within room and message limits", () => {
    const roomMessages: Record<number, ChatMsg[]> = { 1: makeMessages(1, 5), 2: makeMessages(2, 5) };
    const roomHasEarlier: Record<number, boolean> = { 1: false, 2: false };
    const pinnedByRoom: Record<number, PinnedMessage[]> = { 1: makePinned(1) };

    const result = pruneRoomMemory({
      roomMessages,
      roomHasEarlier,
      pinnedByRoom,
      order: [1, 2],
      protectedRoomIds: new Set(),
      activeRoomId: 2,
    });

    expect(result.evictedRoomIds).toEqual([]);
    expect(result.roomMessages).toBe(roomMessages);
    expect(result.roomHasEarlier).toBe(roomHasEarlier);
    expect(result.pinnedByRoom).toBe(pinnedByRoom);
    expect(result.order).toEqual([1, 2]);
  });

  it("evicts oldest rooms over MAX_HOT_ROOMS (40) while preserving active and protected rooms", () => {
    const roomMessages: Record<number, ChatMsg[]> = {};
    const roomHasEarlier: Record<number, boolean> = {};
    const pinnedByRoom: Record<number, PinnedMessage[]> = {};
    const order: number[] = [];

    for (let id = 1; id <= MAX_HOT_ROOMS + 3; id += 1) {
      roomMessages[id] = makeMessages(id, 2);
      roomHasEarlier[id] = false;
      pinnedByRoom[id] = makePinned(id);
      order.push(id);
    }

    // Room 1 is active, room 2 has a draft, room 3 has an active live turn -> oldest evictable are 4, 5, 6.
    const protectedRoomIds = collectProtectedRoomIds(
      { 2: "unfinished draft", 9: "   " },
      { 3: { turn: 1, text: "thinking" }, 10: null },
      { 11: { "agent-a": { turn: 2 } }, 12: {} },
    );
    expect(protectedRoomIds.has(2)).toBe(true);
    expect(protectedRoomIds.has(3)).toBe(true);
    expect(protectedRoomIds.has(11)).toBe(true);
    expect(protectedRoomIds.has(9)).toBe(false);
    expect(protectedRoomIds.has(10)).toBe(false);
    expect(protectedRoomIds.has(12)).toBe(false);

    const result = pruneRoomMemory({
      roomMessages,
      roomHasEarlier,
      pinnedByRoom,
      order,
      protectedRoomIds,
      activeRoomId: 1,
    });

    expect(Object.keys(result.roomMessages)).toHaveLength(MAX_HOT_ROOMS);
    expect(result.evictedRoomIds).toEqual([4, 5, 6]);
    expect(result.roomMessages[1]).toBeDefined();
    expect(result.roomMessages[2]).toBeDefined();
    expect(result.roomMessages[3]).toBeDefined();
    for (const evictedId of [4, 5, 6]) {
      expect(result.roomMessages[evictedId]).toBeUndefined();
      expect(result.roomHasEarlier[evictedId]).toBeUndefined();
      expect(result.pinnedByRoom[evictedId]).toBeUndefined();
      expect(result.order).not.toContain(evictedId);
    }
  });

  it("trims non-active room messages beyond MAX_HOT_MESSAGES_PER_ROOM (200) while keeping active intact", () => {
    const activeMsgs = makeMessages(1, MAX_HOT_MESSAGES_PER_ROOM + 35);
    const backgroundMsgs = makeMessages(2, MAX_HOT_MESSAGES_PER_ROOM + 25);

    const result = pruneRoomMemory({
      roomMessages: { 1: activeMsgs, 2: backgroundMsgs },
      roomHasEarlier: { 1: false, 2: false },
      pinnedByRoom: {},
      order: [2, 1],
      protectedRoomIds: new Set(),
      activeRoomId: 1,
    });

    expect(result.roomMessages[1]).toHaveLength(MAX_HOT_MESSAGES_PER_ROOM + 35);
    expect(result.roomHasEarlier[1]).toBe(false);
    expect(result.roomMessages[2]).toHaveLength(MAX_HOT_MESSAGES_PER_ROOM);
    expect(result.roomMessages[2]?.[0]?.id).toBe(2026);
    expect(result.roomMessages[2]?.at(-1)?.id).toBe(2225);
    expect(result.roomHasEarlier[2]).toBe(true);
  });
});
