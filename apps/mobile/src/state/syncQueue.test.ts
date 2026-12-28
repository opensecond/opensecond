import { describe, expect, it, vi } from "vitest";
import type { StateStorage } from "zustand/middleware";
import { ApiError, OWNER } from "@/api";
import { emptyDiaryBook as emptyBook, type DiaryBook as Book } from "@opensecond/ext-diary/model";
import { createSyncQueueStore, pendingSyncCount } from "./syncQueue";

function memoryStorage(): StateStorage & { snapshot: () => Record<string, string> } {
  const map = new Map<string, string>();
  return {
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => {
      map.set(k, v);
    },
    removeItem: (k) => {
      map.delete(k);
    },
    snapshot: () => Object.fromEntries(map.entries()),
  };
}

describe("durable on-device syncQueue", () => {
  it("persists captures across restarts and flushes FIFO when Home wakes up", async () => {
    const storage = memoryStorage();
    let seq = 0;
    let online = false;
    const store1 = createSyncQueueStore({
      storage,
      newId: () => `item-${++seq}`,
      now: () => new Date("2026-12-07T08:00:00Z"),
      canFlush: () => online,
      sendTask: async () => undefined,
      sendNote: async () => undefined,
      setTimer: () => 0,
      clearTimer: () => undefined,
    });

    expect(store1.getState().enqueue("task", "   ")).toBeNull();
    store1.getState().enqueue("task", "Buy espresso beans");
    store1.getState().enqueue("note", "Thought about onboarding UX");
    expect(store1.getState().items).toHaveLength(2);

    // Rehydrate a fresh store instance from the same storage to verify durability across relaunches.
    const sent: string[] = [];
    const onSynced = vi.fn();
    const store2 = createSyncQueueStore({
      storage,
      newId: () => `item-${++seq}`,
      now: () => new Date("2026-12-07T08:05:00Z"),
      canFlush: () => online,
      sendTask: async (title) => {
        sent.push(`task:${title}`);
      },
      sendNote: async (note) => {
        sent.push(`note:${note.uid}:${note.text}`);
      },
      onSynced,
      setTimer: () => 0,
      clearTimer: () => undefined,
    });
    await store2.persist.rehydrate();
    expect(store2.getState().items).toHaveLength(2);

    online = true;
    const res = await store2.getState().flush();
    expect(res).toEqual({ synced: 2, failed: 0, remaining: 0 });
    expect(sent).toEqual(["task:Buy espresso beans", "note:item-2:Thought about onboarding UX"]);
    expect(store2.getState().items).toEqual([]);
    expect(store2.getState().lastSynced).toEqual({ count: 2, at: Date.parse("2026-12-07T08:05:00Z") });
    expect(onSynced).toHaveBeenCalledTimes(2);
  });

  it("keeps items pending on unreachable/retryable errors and coalesces concurrent flushes", async () => {
    const storage = memoryStorage();
    let seq = 0;
    let reachable = false;
    let calls = 0;
    const store = createSyncQueueStore({
      storage,
      newId: () => `id-${++seq}`,
      canFlush: () => true,
      sendTask: async () => {
        calls += 1;
        if (!reachable) throw new ApiError(0, "Can't reach OpenSecond");
      },
      sendNote: async () => undefined,
      setTimer: () => 0,
      clearTimer: () => undefined,
    });

    store.getState().enqueue("task", "First task");
    // Wait for auto-flush attempt triggered by enqueue while reachable=false.
    await new Promise((r) => setTimeout(r, 10));
    expect(store.getState().items).toHaveLength(1);
    expect(store.getState().items[0]!.status).toBe("pending");
    expect(store.getState().items[0]!.attempts).toBeGreaterThanOrEqual(1);

    reachable = true;
    calls = 0;
    const [a, b] = await Promise.all([store.getState().flush(), store.getState().flush()]);
    expect(a.remaining).toBe(0);
    expect(b.remaining).toBe(0);
    expect(calls).toBe(1);
  });

  it("marks permanent 4xx errors as failed without losing text and supports retryFailed", async () => {
    const storage = memoryStorage();
    let seq = 0;
    let refuse = true;
    const store = createSyncQueueStore({
      storage,
      newId: () => `id-${++seq}`,
      canFlush: () => true,
      sendTask: async () => {
        if (refuse) throw new ApiError(400, "Title rejected");
      },
      sendNote: async () => undefined,
      setTimer: () => 0,
      clearTimer: () => undefined,
    });

    store.getState().enqueue("task", "Bad task");
    await new Promise((r) => setTimeout(r, 10));
    expect(store.getState().items[0]).toMatchObject({ status: "failed", text: "Bad task", lastError: "Title rejected" });

    refuse = false;
    const res = await store.getState().retryFailed();
    expect(res).toEqual({ synced: 1, failed: 0, remaining: 0 });
  });

  it("counts pending items across both capture queue and diary outbox", () => {
    const bookWithOutbox: Book = {
      ...emptyBook,
      outbox: {
        "note-1": {
          uid: "note-1",
          who: OWNER,
          day: "2026-12-07",
          at: "2026-12-07T08:00:00Z",
          text: "Hello",
          created: "2026-12-07T08:00:00Z",
          updated: "2026-12-07T08:00:00Z",
        },
      },
    };
    const count = pendingSyncCount(
      [
        { id: "1", kind: "task", text: "A", createdAt: "", status: "pending", attempts: 0 },
        { id: "2", kind: "task", text: "B", createdAt: "", status: "failed", attempts: 1 },
      ],
      bookWithOutbox,
    );
    expect(count).toBe(2);
  });
});
