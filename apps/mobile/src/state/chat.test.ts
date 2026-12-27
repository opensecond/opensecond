import { describe, expect, it, vi } from "vitest";
import type { ChatMsg } from "@/api";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createChatStore, join, pageSize } from "@/state/chat";
import { fakeApi, json } from "@/test/fakes";

const msg = (id: number, text = `m${id}`): ChatMsg => ({ id, mine: id % 2 === 0, text, time: "10:00", at: "2026-11-24T10:00:00Z" });
const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => msg(from + i));
const ids = (list: readonly ChatMsg[]) => list.map((m) => m.id);

describe("join", () => {
  it("keeps what's held before an overlapping page, and the page's copies win", () => {
    const held = [msg(1), msg(2), msg(3, "old")];
    expect(join(held, [msg(3, "new"), msg(4)])).toEqual([msg(1), msg(2), msg(3, "new"), msg(4)]);
  });

  it("keeps what's held before a page that isn't full, gap or not", () => {
    expect(ids(join([msg(1), msg(2)], [msg(10), msg(11)]))).toEqual([1, 2, 10, 11]);
  });

  it("starts over after a full page with a gap before it", () => {
    const page = range(100, 100 + pageSize - 1);
    expect(ids(join([msg(1), msg(2)], page))).toEqual(ids(page));
  });

  it("keeps what's held after the page", () => {
    expect(ids(join([msg(5), msg(6), msg(7)], [msg(5), msg(6)]))).toEqual([5, 6, 7]);
  });

  it("leaves the held chat alone for an empty page", () => {
    expect(ids(join([msg(1)], []))).toEqual([1]);
  });

  it("ignores non-positive optimistic ids in both held and page without duplicating history", () => {
    const held = [msg(500), msg(501)];
    const page = [msg(500), msg(501), msg(-1, "optimistic")];
    expect(ids(join(held, page))).toEqual([500, 501]);

    const dirtyHeld = [msg(-2, "stale"), msg(0, "zero"), msg(10), msg(11)];
    expect(ids(join(dirtyHeld, [msg(11), msg(12), msg(-1, "pending")]))).toEqual([10, 11, 12]);
    expect(ids(join([msg(10), msg(11)], [msg(-1, "only optimistic")]))).toEqual([10, 11]);
  });
});

describe("chat store", () => {
  it("holds a room's empty first page: a room with no messages yet is open, not still opening", () => {
    const { api } = fakeApi();
    const store = createChatStore(api);
    store.getState().hold(5, []);
    expect(store.getState().chats[5]).toEqual([]);
  });

  it("catches up from the last message held, then loads earlier ones until the first", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/history", (r) => {
      const after = r.url.searchParams.get("after");
      const before = r.url.searchParams.get("before");
      if (after === "0") return json(200, { chat: range(100, 159) });
      if (after === "159") return json(200, { chat: [msg(160)] });
      if (before === "100") return json(200, { chat: range(40, 99) });
      if (before === "40") return json(200, { chat: range(1, 39) });
      return json(400, { error: "unexpected" });
    });
    const store = createChatStore(api);

    await store.getState().catchUp(5);
    await store.getState().catchUp(5);
    expect(store.getState().chats[5]?.at(-1)?.id).toBe(160);

    await store.getState().loadEarlier(5);
    expect(store.getState().complete[5]).toBe(false);
    await store.getState().loadEarlier(5);
    expect(store.getState().complete[5]).toBe(true);
    expect(ids(store.getState().chats[5]!)).toEqual(ids(range(1, 160)));
    await store.getState().loadEarlier(5);
    expect(server.to("/api/history")).toHaveLength(4);
  });

  it("loads earlier pages once when asked twice at the same time", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/history", () => json(200, { chat: range(40, 99) }));
    const store = createChatStore(api);
    store.getState().hold(2, range(100, 110));
    await Promise.all([store.getState().loadEarlier(2), store.getState().loadEarlier(2)]);
    expect(server.to("/api/history")).toHaveLength(1);
    expect(ids(store.getState().chats[2]!)).toEqual(ids(range(40, 110)));
  });

  it("forgets that it held the first message once a page starts the chat over", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/history", () => json(200, { chat: range(1, 9) }));
    const store = createChatStore(api);
    store.getState().hold(3, range(10, 20));
    await store.getState().loadEarlier(3);
    expect(store.getState().complete[3]).toBe(true);
    store.getState().hold(3, range(500, 500 + pageSize - 1));
    expect(store.getState().complete[3]).toBe(false);
  });

  it("doesn't change its chats for a page it already holds", () => {
    const { api } = fakeApi();
    const store = createChatStore(api);
    store.getState().hold(1, [msg(1), msg(2)]);
    const before = store.getState().chats;
    store.getState().hold(1, store.getState().chats[1]!);
    expect(store.getState().chats).toBe(before);
  });

  it("sets and syncs pinned flags across held non-event messages preserving object identity when unchanged", () => {
    const { api } = fakeApi();
    const store = createChatStore(api);
    const event: ChatMsg = { id: 3, mine: false, event: true, text: "[deploy] ok", time: "10:02", at: "2026-11-24T10:02:00Z" };
    store.getState().hold(1, [msg(1), msg(2), event]);

    store.getState().setPinned(1, 1, true);
    expect(store.getState().chats[1]?.[0]?.pinned).toBe(true);
    expect(store.getState().chats[1]?.[1]?.pinned).toBeUndefined();

    // Events cannot be pinned.
    store.getState().setPinned(1, 3, true);
    expect(store.getState().chats[1]?.[2]?.pinned).toBeUndefined();

    // Preserves reference identity when setPinned / syncPinned changes nothing.
    const unchangedBefore = store.getState().chats;
    store.getState().setPinned(1, 1, true);
    store.getState().syncPinned(1, new Set([1, 3]));
    expect(store.getState().chats).toBe(unchangedBefore);

    // Sync updates earlier + newer pages together and unpins omitted ids.
    store.getState().syncPinned(1, new Set([2]));
    expect(store.getState().chats[1]?.[0]?.pinned).toBe(false);
    expect(store.getState().chats[1]?.[1]?.pinned).toBe(true);
    expect(store.getState().chats[1]?.[2]?.pinned).toBeUndefined();
  });

  it("patches inline decision blocks optimistically and restores snapshots cleanly", () => {
    const { api } = fakeApi();
    const store = createChatStore(api);
    const decisionMsg: ChatMsg = {
      ...msg(10, "Which option?"),
      blocks: [
        {
          kind: "decision",
          payload: { question: "Ship?", options: ["Yes", "No"], state: "open", taskId: 77, threadId: 9 },
        },
      ],
    };
    store.getState().hold(1, [decisionMsg]);

    // Non-matching target preserves identity and returns null.
    const unchangedBefore = store.getState().chats;
    expect(store.getState().patchDecisionBlock(1, { taskId: 999 }, "Yes")).toBeNull();
    expect(store.getState().chats).toBe(unchangedBefore);

    const snapshot = store.getState().patchDecisionBlock(1, { taskId: 77 }, "Yes");
    expect(snapshot).not.toBeNull();
    expect(store.getState().chats[1]?.[0]?.blocks?.[0]?.payload).toMatchObject({
      state: "answered",
      answeredChoice: "Yes",
    });

    store.getState().restoreRoomMessages(1, snapshot!);
    expect(store.getState().chats[1]?.[0]?.blocks?.[0]?.payload).toMatchObject({
      state: "open",
    });
  });

  it("serves SQLite-first earlier rows without hitting the network or setting complete", async () => {
    const { server, api } = fakeApi();
    const readLocalEarlier = vi.fn(() => [msg(-1, "optimistic"), msg(95), msg(96), msg(100, "duplicate"), msg(101, "newer")]);
    const onFetchedEarlier = vi.fn();
    const store = createChatStore(api, { readLocalEarlier, onFetchedEarlier });
    store.getState().hold(4, range(100, 105));

    await store.getState().loadEarlier(4);

    expect(readLocalEarlier).toHaveBeenCalledWith(4, 100, pageSize);
    expect(server.to("/api/history")).toHaveLength(0);
    expect(onFetchedEarlier).not.toHaveBeenCalled();
    expect(store.getState().complete[4]).toBeUndefined();
    expect(ids(store.getState().chats[4]!)).toEqual([95, 96, 100, 101, 102, 103, 104, 105]);
  });

  it("fetches from server on local miss, persists via onFetchedEarlier, and tracks complete accurately", async () => {
    const { server, api } = fakeApi();
    const fullOlder = range(40, 99);
    const tailOlder = range(1, 39);
    server.on("GET", "/api/history", (r) => {
      const before = r.url.searchParams.get("before");
      if (before === "100") return json(200, { chat: fullOlder });
      if (before === "40") return json(200, { chat: tailOlder });
      return json(400, { error: "unexpected" });
    });
    const readLocalEarlier = vi.fn(() => []);
    const onFetchedEarlier = vi.fn();
    const store = createChatStore(api, { readLocalEarlier, onFetchedEarlier });
    store.getState().hold(6, range(100, 105));

    await store.getState().loadEarlier(6);
    expect(server.to("/api/history")).toHaveLength(1);
    expect(store.getState().complete[6]).toBe(false);
    expect(onFetchedEarlier).toHaveBeenLastCalledWith(6, fullOlder, true);

    await store.getState().loadEarlier(6);
    expect(server.to("/api/history")).toHaveLength(2);
    expect(store.getState().complete[6]).toBe(true);
    expect(onFetchedEarlier).toHaveBeenLastCalledWith(6, tailOlder, false);
    expect(ids(store.getState().chats[6]!)).toEqual(ids(range(1, 105)));
  });

  it("persists fetched earlier pages into SQLite mirror and reads them locally on a fresh store", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:chat-scroll";
    mirror.upsertRooms(sid, [{ id: 8, name: "History", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }]);
    mirror.upsertMessages(sid, 8, range(100, 105), { hasEarlier: true });

    const { server, api } = fakeApi();
    server.on("GET", "/api/history", (r) => {
      if (r.url.searchParams.get("before") === "100") return json(200, { chat: range(40, 99) });
      return json(400, { error: "unexpected" });
    });

    const opts = {
      readLocalEarlier: (room: number, beforeId: number, limit: number) => mirror.listMessages(sid, room, limit, beforeId),
      onFetchedEarlier: (room: number, messages: readonly ChatMsg[], hasEarlier: boolean) =>
        mirror.upsertMessages(sid, room, messages, { hasEarlier }),
    };

    try {
      const store1 = createChatStore(api, opts);
      store1.getState().hold(8, range(100, 105));
      await store1.getState().loadEarlier(8);
      expect(server.to("/api/history")).toHaveLength(1);
      expect(store1.getState().complete[8]).toBe(false);
      expect(mirror.getRoom(sid, 8)?.hasEarlier).toBe(true);

      // Fresh chat store over the same SQLite DB gets [40..99] with zero network calls.
      const store2 = createChatStore(api, opts);
      store2.getState().hold(8, range(100, 105));
      await store2.getState().loadEarlier(8);
      expect(server.to("/api/history")).toHaveLength(1);
      expect(ids(store2.getState().chats[8]!)).toEqual(ids(range(40, 105)));
      expect(store2.getState().complete[8]).toBeUndefined();
    } finally {
      adapter.closeSync();
    }
  });

  it("propagates errors and clears loading so a retry runs cleanly", async () => {
    let fail = true;
    const { server, api } = fakeApi();
    server.on("GET", "/api/history", () => {
      if (fail) return json(500, { error: "boom" });
      return json(200, { chat: range(90, 99) });
    });
    const onFetchedEarlier = vi.fn();
    const store = createChatStore(api, { readLocalEarlier: () => [], onFetchedEarlier });
    store.getState().hold(9, range(100, 105));

    await expect(store.getState().loadEarlier(9)).rejects.toThrow();
    expect(onFetchedEarlier).not.toHaveBeenCalled();

    fail = false;
    await store.getState().loadEarlier(9);
    expect(server.to("/api/history")).toHaveLength(2);
    expect(ids(store.getState().chats[9]!)).toEqual(ids(range(90, 105)));
    expect(store.getState().complete[9]).toBe(true);
    expect(onFetchedEarlier).toHaveBeenCalledTimes(1);
  });

  it("propagates synchronous readLocalEarlier errors and clears loading", async () => {
    let shouldThrow = true;
    const { server, api } = fakeApi();
    server.on("GET", "/api/history", () => json(200, { chat: range(95, 99) }));
    const store = createChatStore(api, {
      readLocalEarlier: () => {
        if (shouldThrow) throw new Error("sqlite busy");
        return [];
      },
    });
    store.getState().hold(11, range(100, 102));

    await expect(store.getState().loadEarlier(11)).rejects.toThrow("sqlite busy");

    shouldThrow = false;
    await store.getState().loadEarlier(11);
    expect(server.to("/api/history")).toHaveLength(1);
    expect(ids(store.getState().chats[11]!)).toEqual(ids(range(95, 102)));
  });
});
