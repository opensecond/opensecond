import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StateStorage } from "zustand/middleware";
import type { ChatQuote } from "@/api";
import { DRAFTS_STORAGE_KEY, createDraftStore, formatDraftPreview, selectDraftPreview, selectDraftQuotes, selectDraftText } from "./drafts";

function createMemoryAsyncStorage() {
  const map = new Map<string, string>();
  const writes: string[] = [];
  const storage: StateStorage = {
    getItem: (key) => Promise.resolve(map.get(key) ?? null),
    setItem: (key, value) => {
      map.set(key, value);
      writes.push(value);
      return Promise.resolve();
    },
    removeItem: (key) => {
      map.delete(key);
      return Promise.resolve();
    },
  };
  return { storage, map, writes };
}

const sampleQuote = (id: number, text: string, extra: Partial<ChatQuote> = {}): ChatQuote => ({
  id,
  mine: false,
  text,
  ...extra,
});

describe("useDraftStore (persistent per-room composer drafts)", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("persists draft text and quotes across store unmount/remount hydration", async () => {
    const backing = createMemoryAsyncStorage();
    const first = createDraftStore(backing.storage, { debounceMs: 100, now: () => 1_000 });
    first.getState().setDraftText("server A", 1, "Half typed message");
    first.getState().addDraftQuote("server A", 1, sampleQuote(10, "Earlier reply", { quoted: true }));
    await first.flush();

    expect(backing.map.has(DRAFTS_STORAGE_KEY)).toBe(true);

    const remounted = createDraftStore(backing.storage, { debounceMs: 100, now: () => 2_000 });
    await remounted.persist.rehydrate();

    expect(selectDraftText("server A", 1)(remounted.getState())).toBe("Half typed message");
    expect(selectDraftQuotes("server A", 1)(remounted.getState())).toEqual([sampleQuote(10, "Earlier reply", { quoted: true })]);
    expect(selectDraftPreview("server A", 1)(remounted.getState())).toBe("Half typed message");
  });

  it("isolates drafts across multiple rooms and supports updater callbacks", () => {
    const backing = createMemoryAsyncStorage();
    const store = createDraftStore(backing.storage, { debounceMs: 0 });
    store.getState().setDraftText("server A", 1, "Room one draft");
    store.getState().setDraftText("server A", 2, "Room two draft");
    store.getState().setDraftText("server A", 1, (prev) => `${prev}!`);

    expect(selectDraftText("server A", 1)(store.getState())).toBe("Room one draft!");
    expect(selectDraftText("server A", 2)(store.getState())).toBe("Room two draft");
    expect(selectDraftText("server A", 3)(store.getState())).toBe("");
  });

  it("isolates drafts across servers and clears only the requested server", () => {
    const backing = createMemoryAsyncStorage();
    const store = createDraftStore(backing.storage, { debounceMs: 0 });
    store.getState().setDraftText("server A", 1, "Primary server note");
    store.getState().setDraftText("server B", 1, "Fallback server note");

    expect(selectDraftText("server A", 1)(store.getState())).toBe("Primary server note");
    expect(selectDraftText("server B", 1)(store.getState())).toBe("Fallback server note");

    store.getState().clearServerDrafts("server A");
    expect(selectDraftText("server A", 1)(store.getState())).toBe("");
    expect(selectDraftText("server B", 1)(store.getState())).toBe("Fallback server note");
    expect(store.getState().byServer["server A"]).toBeUndefined();
  });

  it("clears and prunes empty entries on send or when text and quotes become empty", async () => {
    const backing = createMemoryAsyncStorage();
    const store = createDraftStore(backing.storage, { debounceMs: 0 });
    store.getState().setDraftText("server A", 4, "To send");
    store.getState().addDraftQuote("server A", 4, sampleQuote(41, "Context"));

    store.getState().clearDraft("server A", 4);
    expect(store.getState().byServer).toEqual({});

    store.getState().setDraftText("server A", 5, "Temporary");
    store.getState().setDraftText("server A", 5, "");
    expect(store.getState().byServer).toEqual({});

    store.getState().addDraftQuote("server A", 6, sampleQuote(61, "Quoted excerpt", { quoted: true }));
    store.getState().removeDraftQuote("server A", 6, 0);
    expect(store.getState().byServer).toEqual({});

    await store.flush();
    const raw = JSON.parse(backing.map.get(DRAFTS_STORAGE_KEY)!) as { state: { byServer: Record<string, unknown> } };
    expect(raw.state.byServer).toEqual({});
  });

  it("deduplicates quotes and keeps quote-only drafts", () => {
    const backing = createMemoryAsyncStorage();
    const store = createDraftStore(backing.storage, { debounceMs: 0 });
    const q = sampleQuote(7, "Exact excerpt", { quoted: true });
    store.getState().addDraftQuote("server A", 2, q);
    store.getState().addDraftQuote("server A", 2, q);
    expect(selectDraftQuotes("server A", 2)(store.getState())).toHaveLength(1);
    expect(selectDraftText("server A", 2)(store.getState())).toBe("");
    expect(selectDraftPreview("server A", 2)(store.getState())).toBeNull();
  });

  it("debounces rapid typing writes and flushes immediately on demand", async () => {
    const backing = createMemoryAsyncStorage();
    const store = createDraftStore(backing.storage, { debounceMs: 250 });
    store.getState().setDraftText("server A", 1, "H");
    store.getState().setDraftText("server A", 1, "He");
    store.getState().setDraftText("server A", 1, "Hel");
    store.getState().setDraftText("server A", 1, "Hello");
    expect(backing.writes).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(250);
    await store.flush();
    expect(backing.writes).toHaveLength(1);
    expect(backing.writes[0]).toContain("Hello");

    store.getState().setDraftText("server A", 1, "Hello world");
    expect(backing.writes).toHaveLength(1);
    await store.flush();
    expect(backing.writes).toHaveLength(2);
    expect(backing.writes[1]).toContain("Hello world");
  });

  it("formats single-line truncated previews", () => {
    expect(formatDraftPreview("   \n\t  ")).toBeNull();
    expect(formatDraftPreview("hello\n  world")).toBe("hello world");
    expect(formatDraftPreview("a".repeat(20), 10)).toBe("aaaaaaaaa…");
  });
});
