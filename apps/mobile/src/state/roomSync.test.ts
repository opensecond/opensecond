import { describe, expect, it, vi } from "vitest";
import type { ChatMsg, OpenSecondState } from "@/api";
import {
  createAppResumeHandler,
  createRoomSyncStore,
  handleNotificationOpen,
  isRoomChatStale,
  latestSaidMessage,
  roomIdFromAppLink,
  shouldRefreshRoomOnOpen,
  staleRoomIdsFromState,
  type RoomPreviewLike,
} from "./roomSync";

const msg = (id: number, extra: Partial<ChatMsg> = {}): ChatMsg => ({
  id,
  mine: false,
  text: `m${id}`,
  time: "",
  at: "2026-12-22T10:00:00.000Z",
  ...extra,
});

const row = (id: number, extra: Partial<RoomPreviewLike> = {}): RoomPreviewLike => ({
  id,
  unread: 0,
  last: null,
  lastAt: null,
  lastMine: false,
  ...extra,
});

describe("latestSaidMessage", () => {
  it("skips trailing server event lines", () => {
    expect(latestSaidMessage([msg(1, { mine: true }), msg(2, { event: true })])?.id).toBe(1);
    expect(latestSaidMessage([msg(1, { event: true })])).toBeUndefined();
    expect(latestSaidMessage(undefined)).toBeUndefined();
  });
});

describe("isRoomChatStale", () => {
  it("uses monotonic lastId when available", () => {
    expect(isRoomChatStale(row(2, { lastId: 12 }), [msg(11)])).toBe(true);
    expect(isRoomChatStale(row(2, { lastId: 12 }), [msg(12), msg(13, { event: true })])).toBe(false);
    expect(isRoomChatStale(row(2, { lastId: 12 }), [msg(14)])).toBe(false);
    expect(isRoomChatStale(row(2, { lastId: 1 }), [])).toBe(true);
    expect(isRoomChatStale(row(2, { lastId: 1 }), undefined)).toBe(true);
  });

  it("falls back to lastAt, same-ms lastMine flip, preview text, and unread for older servers", () => {
    // Newer timestamp
    expect(isRoomChatStale(row(2, { lastAt: "2026-12-22T10:00:05.000Z" }), [msg(1, { at: "2026-12-22T10:00:04.000Z" })])).toBe(true);
    // Same timestamp, already caught up
    expect(
      isRoomChatStale(row(2, { lastAt: "2026-12-22T10:00:05.000Z", lastMine: false }), [
        msg(1, { at: "2026-12-22T10:00:05.000Z", mine: false }),
      ]),
    ).toBe(false);
    // Same millisecond, assistant replied right after user's message
    expect(
      isRoomChatStale(row(2, { lastAt: "2026-12-22T10:00:05.000Z", lastMine: false }), [
        msg(1, { at: "2026-12-22T10:00:05.000Z", mine: true }),
      ]),
    ).toBe(true);
    // Empty held chat when room preview has content or unread count
    expect(isRoomChatStale(row(2, { last: "Done!" }), [])).toBe(true);
    expect(isRoomChatStale(row(2, { unread: 1 }), [])).toBe(true);
    expect(isRoomChatStale(row(2), [])).toBe(false);
    // Unread assistant reply when latest held message is ours
    expect(isRoomChatStale(row(2, { unread: 1 }), [msg(1, { mine: true, at: undefined })])).toBe(true);
  });
});

describe("staleRoomIdsFromState", () => {
  it("finds other cached rooms whose preview is ahead while ignoring the fetched room and uncached rooms", () => {
    const state = {
      room: 1,
      rooms: [row(1, { lastId: 50 }), row(2, { lastId: 20 }), row(3, { lastId: 10 }), row(4, { lastId: 99 })],
    } as OpenSecondState;

    const heldChats: Record<number, readonly ChatMsg[] | undefined> = {
      1: [msg(49)],
      2: [msg(19)],
      3: [msg(10)],
    };

    expect(staleRoomIdsFromState(state, heldChats)).toEqual([2]);
  });
});

describe("shouldRefreshRoomOnOpen", () => {
  it("skips forced refetch when chat is held and up to date, and refreshes when uncached, behind, or stale", () => {
    expect(shouldRefreshRoomOnOpen({ hasChat: true, previewAhead: false, seedStale: false })).toBe(false);
    expect(shouldRefreshRoomOnOpen({ hasChat: false, previewAhead: false, seedStale: false })).toBe(true);
    expect(shouldRefreshRoomOnOpen({ hasChat: true, previewAhead: true, seedStale: false })).toBe(true);
    expect(shouldRefreshRoomOnOpen({ hasChat: true, previewAhead: false, seedStale: true })).toBe(true);
  });
});

describe("roomIdFromAppLink", () => {
  it("parses chat query and room path links and rejects invalid values", () => {
    expect(roomIdFromAppLink("opensecond://chat?room=4")).toBe(4);
    expect(roomIdFromAppLink("opensecond://chat?foo=bar&room=12#top")).toBe(12);
    expect(roomIdFromAppLink("opensecond://room/7")).toBe(7);
    expect(roomIdFromAppLink("opensecond://chat?room=0")).toBeNull();
    expect(roomIdFromAppLink("opensecond://chat?room=abc")).toBeNull();
    expect(roomIdFromAppLink("opensecond://task/9")).toBeNull();
    expect(roomIdFromAppLink(null)).toBeNull();
  });
});

describe("createRoomSyncStore", () => {
  it("tracks pause state, global reconnects, per-room reconnects, and reveal triggers", () => {
    const store = createRoomSyncStore();
    expect(store.getState().ssePaused).toBe(false);
    store.getState().setSsePaused(true);
    expect(store.getState().ssePaused).toBe(true);
    store.getState().bumpReconnectAll();
    store.getState().bumpRoomReconnect(4);
    store.getState().bumpRevealNewest(4);
    expect(store.getState().reconnectSeq).toBe(1);
    expect(store.getState().roomReconnectSeq[4]).toBe(1);
    expect(store.getState().revealNewestSeq[4]).toBe(1);
    store.getState().reset();
    expect(store.getState()).toMatchObject({
      ssePaused: false,
      reconnectSeq: 0,
      roomReconnectSeq: {},
      revealNewestSeq: {},
      jumpTargetByRoom: {},
    });
  });

  it("queues jump-to-message requests with monotonic seq per room and clears only matching seq", () => {
    const store = createRoomSyncStore();
    store.getState().requestJumpToMessage(4, 101);
    expect(store.getState().jumpTargetByRoom[4]).toEqual({ id: 101, seq: 1 });

    store.getState().requestJumpToMessage(4, 202);
    expect(store.getState().jumpTargetByRoom[4]).toEqual({ id: 202, seq: 2 });

    // Stale seq must not clear a newer jump request.
    store.getState().clearJumpToMessage(4, 1);
    expect(store.getState().jumpTargetByRoom[4]).toEqual({ id: 202, seq: 2 });

    store.getState().clearJumpToMessage(4, 2);
    expect(store.getState().jumpTargetByRoom[4]).toBeUndefined();
  });
});

describe("createAppResumeHandler", () => {
  it("pauses on background and forces reconnect + refresh on return to active", () => {
    const onBackground = vi.fn();
    const onResumeFromBackground = vi.fn();
    const onActive = vi.fn();
    const onChange = createAppResumeHandler({ onBackground, onResumeFromBackground, onActive });

    onChange("inactive");
    onChange("background");
    onChange("inactive");
    onChange("active");

    expect(onBackground).toHaveBeenCalledTimes(1);
    expect(onResumeFromBackground).toHaveBeenCalledTimes(1);
    expect(onActive).toHaveBeenCalledTimes(1);
  });

  it("does not tear down SSE for brief inactive -> active overlays", () => {
    const onBackground = vi.fn();
    const onResumeFromBackground = vi.fn();
    const onActive = vi.fn();
    const onChange = createAppResumeHandler({ onBackground, onResumeFromBackground, onActive });

    onChange("inactive");
    onChange("active");

    expect(onBackground).not.toHaveBeenCalled();
    expect(onResumeFromBackground).not.toHaveBeenCalled();
    expect(onActive).toHaveBeenCalledTimes(1);
  });
});

describe("handleNotificationOpen", () => {
  it("forces refresh, SSE reconnect, and revealNewest for the notification room", () => {
    const refreshRoom = vi.fn();
    expect(handleNotificationOpen({ link: "opensecond://chat?room=6" }, { refreshRoom })).toBe(6);
    expect(refreshRoom).toHaveBeenCalledWith(6, { revealNewest: true, reconnectLive: true });
  });

  it("prefers explicit roomId and falls back to refreshing all states when unknown", () => {
    const refreshRoom = vi.fn();
    expect(handleNotificationOpen({ link: "opensecond://chat?room=2", roomId: 9 }, { refreshRoom })).toBe(9);
    expect(refreshRoom).toHaveBeenLastCalledWith(9, { revealNewest: true, reconnectLive: true });

    expect(handleNotificationOpen({ link: "opensecond://waiting" }, { refreshRoom })).toBeNull();
    expect(refreshRoom).toHaveBeenLastCalledWith(undefined, { revealNewest: true, reconnectLive: true });
  });
});
