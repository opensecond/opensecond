import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StateStorage } from "zustand/middleware";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import {
  createSqliteDraftStore,
  DEFAULT_DRAFT_DEBOUNCE_MS,
  DRAFTS_STORAGE_KEY,
  selectDraftAttachments,
  selectDraftQuotes,
  selectDraftText,
} from "./drafts";

function createMemoryStorage(seed: Record<string, string> = {}) {
  const data = new Map(Object.entries(seed));
  const storage: StateStorage = {
    getItem: (key) => Promise.resolve(data.get(key) ?? null),
    setItem: (key, value) => {
      data.set(key, value);
      return Promise.resolve();
    },
    removeItem: (key) => {
      data.delete(key);
      return Promise.resolve();
    },
  };
  return { storage, data };
}

describe("createSqliteDraftStore (real node:sqlite)", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("persists text, quotes, and staged attachments across cold restarts with <= 200 ms debounce and flush", async () => {
    expect(DEFAULT_DRAFT_DEBOUNCE_MS).toBeLessThanOrEqual(200);
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:alpha";

    const store = createSqliteDraftStore({ mirror, debounceMs: DEFAULT_DRAFT_DEBOUNCE_MS, now: () => 1_735_034_400_000 });
    store.getState().setDraftText(sid, 1, "Draft one");
    store.getState().addDraftQuote(sid, 1, { id: 10, mine: false, text: "Quoted text", quoted: true });
    store.getState().addDraftAttachment(sid, 1, { name: "doc.pdf", url: "/uploads/doc.pdf", kind: "file" });

    // Debounced: not yet committed before 150 ms.
    expect(mirror.getDraft(sid, 1)).toBeNull();

    // Immediate flush on blur/background commits synchronously.
    await store.flush();
    expect(mirror.getDraft(sid, 1)?.text).toBe("Draft one");
    expect(mirror.getDraft(sid, 1)?.quotes).toHaveLength(1);
    expect(mirror.getDraft(sid, 1)?.attachments).toHaveLength(1);

    // Rapid edits commit after debounce interval.
    store.getState().setDraftText(sid, 2, "H");
    store.getState().setDraftText(sid, 2, "Hello room 2");
    await vi.advanceTimersByTimeAsync(DEFAULT_DRAFT_DEBOUNCE_MS);
    expect(mirror.getDraft(sid, 2)?.text).toBe("Hello room 2");

    // Simulate cold restart with fresh store instance on same SQLite DB.
    const cold = createSqliteDraftStore({ mirror });
    cold.hydrateServer(sid);
    expect(selectDraftText(sid, 1)(cold.getState())).toBe("Draft one");
    expect(selectDraftQuotes(sid, 1)(cold.getState())).toHaveLength(1);
    expect(selectDraftAttachments(sid, 1)(cold.getState())).toEqual([{ name: "doc.pdf", url: "/uploads/doc.pdf", kind: "file" }]);
    expect(selectDraftText(sid, 2)(cold.getState())).toBe("Hello room 2");

    // Clear removes immediately from SQLite.
    cold.getState().clearDraft(sid, 1);
    expect(mirror.getDraft(sid, 1)).toBeNull();

    // clearServerDrafts isolates servers.
    cold.getState().setDraftText("machine:beta", 2, "Beta draft");
    await cold.flush();
    cold.getState().clearServerDrafts(sid);
    expect(mirror.getDraft(sid, 2)).toBeNull();
    expect(mirror.getDraft("machine:beta", 2)?.text).toBe("Beta draft");

    adapter.closeSync();
  });

  it("imports Phase 1A AsyncStorage drafts once without clobbering newer SQLite drafts and deletes old key", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:alpha";

    // Pre-existing newer SQLite draft for room 1.
    mirror.upsertDraft(sid, 1, {
      text: "Newer SQLite draft",
      quotes: [],
      attachments: [],
      updatedAt: new Date(5_000).toISOString(),
    });

    const legacy = createMemoryStorage({
      [DRAFTS_STORAGE_KEY]: JSON.stringify({
        state: {
          byServer: {
            "legacy-key": {
              "1": { text: "Stale AsyncStorage draft", quotes: [], updatedAt: 1_000 },
              "2": { text: "Imported room 2 draft", quotes: [{ id: 9, mine: true, text: "Q" }], updatedAt: 2_000 },
            },
          },
        },
        version: 1,
      }),
    });

    const store = createSqliteDraftStore({ mirror, legacyStorage: legacy.storage });
    const imported = await store.migrateLegacyAsyncStorage(() => sid);
    expect(imported).toBe(1);
    expect(legacy.data.has(DRAFTS_STORAGE_KEY)).toBe(false);
    expect(mirror.getDraft(sid, 1)?.text).toBe("Newer SQLite draft");
    expect(mirror.getDraft(sid, 2)?.text).toBe("Imported room 2 draft");
    expect(mirror.getDraft(sid, 2)?.quotes).toHaveLength(1);

    adapter.closeSync();
  });
});
