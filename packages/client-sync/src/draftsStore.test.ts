import type { ChatFile, ChatQuote } from "@opensecond/api-types";
import { MAX_REPLY_QUOTES, REPLY_QUOTE_MAX } from "@opensecond/client-api";
import { describe, expect, it, vi } from "vitest";
import {
  DEFAULT_DRAFT_SERVER_KEY,
  appendDraftQuote,
  applyRoomDraftUpdate,
  createDraftsStore,
  formatDraftPreview,
  normalizeDraftServerKey,
  removeDraftQuote,
  sameDraftAttachments,
  sameDraftQuotes,
} from "./draftsStore";

const sampleQuote = (id: number, text: string, extra: Partial<ChatQuote> = {}): ChatQuote => ({
  id,
  mine: false,
  text,
  ...extra,
});

const sampleFile = (url: string, extra: Partial<ChatFile> = {}): ChatFile => ({
  url,
  name: "file.txt",
  kind: "file",
  ...extra,
});

describe("draftsStore", () => {
  it("normalizes server keys and formats single-line truncated previews", () => {
    expect(normalizeDraftServerKey(null)).toBe(DEFAULT_DRAFT_SERVER_KEY);
    expect(normalizeDraftServerKey(undefined)).toBe(DEFAULT_DRAFT_SERVER_KEY);
    expect(normalizeDraftServerKey("   ")).toBe(DEFAULT_DRAFT_SERVER_KEY);
    expect(normalizeDraftServerKey("  srv-1  ")).toBe("srv-1");

    expect(formatDraftPreview("   \n\t  ")).toBeNull();
    expect(formatDraftPreview("hello\n  world")).toBe("hello world");
    expect(formatDraftPreview("a".repeat(20), 10)).toBe("aaaaaaaaa…");
    expect(formatDraftPreview("short", 1)).toBe("s…");
  });

  it("compares quotes and attachments structurally", () => {
    const q1 = sampleQuote(1, "hi", { quoted: true, comment: "note" });
    expect(sameDraftQuotes([q1], [{ ...q1 }])).toBe(true);
    expect(sameDraftQuotes([q1], [sampleQuote(1, "hi", { quoted: false, comment: "note" })])).toBe(false);
    expect(sameDraftQuotes([q1], [sampleQuote(1, "hi", { quoted: true, comment: "other" })])).toBe(false);
    expect(sameDraftQuotes([q1], [])).toBe(false);

    const f1 = sampleFile("/uploads/a.png", { kind: "image", name: "a.png", path: "/tmp/a.png" });
    expect(sameDraftAttachments([f1], [{ ...f1 }])).toBe(true);
    expect(sameDraftAttachments([f1], [{ ...f1, path: "/tmp/b.png" }])).toBe(false);
    expect(sameDraftAttachments([f1], [])).toBe(false);
  });

  it("deduplicates quotes by (id, quoted, normalizedExcerpt), truncates at REPLY_QUOTE_MAX, and caps at MAX_REPLY_QUOTES", () => {
    const longText = `  ${"x".repeat(REPLY_QUOTE_MAX + 50)}  `;
    const first = appendDraftQuote([], sampleQuote(1, longText, { quoted: true }));
    expect(first).toHaveLength(1);
    expect(first[0]?.text).toHaveLength(REPLY_QUOTE_MAX);

    // Same (id, quoted, normalizedExcerpt) is deduplicated even with extra surrounding whitespace / truncation.
    expect(appendDraftQuote(first, sampleQuote(1, `${"x".repeat(REPLY_QUOTE_MAX)}ignored`, { quoted: true }))).toHaveLength(1);
    // Same id with quoted=false is a distinct key.
    const withWhole = appendDraftQuote(first, sampleQuote(1, "ignored body", { quoted: false }));
    expect(withWhole).toHaveLength(2);
    // Same id with quoted=false again is deduplicated even when text differs.
    expect(appendDraftQuote(withWhole, sampleQuote(1, "different body", { quoted: false }))).toHaveLength(2);

    // Enforce MAX_REPLY_QUOTES cap.
    let list: ChatQuote[] = [];
    for (let i = 1; i <= MAX_REPLY_QUOTES + 3; i += 1) {
      list = appendDraftQuote(list, sampleQuote(i, `quote ${i}`, { quoted: true }));
    }
    expect(list).toHaveLength(MAX_REPLY_QUOTES);

    // Out-of-bounds removal returns a shallow copy unchanged; in-bounds removes the target index.
    expect(removeDraftQuote(list, -1)).toHaveLength(MAX_REPLY_QUOTES);
    expect(removeDraftQuote(list, MAX_REPLY_QUOTES)).toHaveLength(MAX_REPLY_QUOTES);
    expect(removeDraftQuote(list, 1)).toHaveLength(MAX_REPLY_QUOTES - 1);
    expect(removeDraftQuote(list, 1).some((q) => q.id === 2)).toBe(false);
  });

  it("prunes empty rooms and empty servers and preserves state identity on no-ops", () => {
    const store = createDraftsStore({ now: () => 1_000 });
    const initial = store.getState();
    expect(applyRoomDraftUpdate(initial, "s1", 1, "", [], [], 1_000)).toBe(initial);

    store.getState().setDraftText("s1", 1, "hello");
    const afterSet = store.getState();
    expect(applyRoomDraftUpdate(afterSet, "s1", 1, "hello", [], [], 2_000)).toBe(afterSet);

    store.getState().setDraftText("s1", 1, "");
    expect(store.getState().byServer).toEqual({});
  });

  it("supports text, quote, attachment, clear, and server isolation with callbacks", () => {
    let clock = 100;
    const onRoomChange = vi.fn();
    const onServerClear = vi.fn();
    const store = createDraftsStore({
      now: () => {
        clock += 1;
        return clock;
      },
      onRoomChange,
      onServerClear,
    });

    store.getState().setDraftText("s1", 1, "Draft");
    store.getState().setDraftText("s1", 1, (prev) => `${prev}!`);
    store.getState().addDraftQuote("s1", 1, sampleQuote(10, "ctx", { quoted: true }));
    store.getState().addDraftQuote("s1", 1, sampleQuote(10, "  ctx  ", { quoted: true }));
    store.getState().addDraftAttachment("s1", 1, sampleFile("/uploads/a.png", { path: "/tmp/a.png" }));
    store.getState().addDraftAttachment("s1", 1, sampleFile("/uploads/a.png", { path: "/tmp/other.png" }));
    store.getState().setDraftText("s2", 1, "Other server");

    expect(store.getState().byServer.s1?.[1]).toEqual({
      text: "Draft!",
      quotes: [sampleQuote(10, "ctx", { quoted: true })],
      attachments: [sampleFile("/uploads/a.png", { path: "/tmp/a.png" })],
      updatedAt: 105,
    });
    expect(store.getState().byServer.s2?.[1]?.text).toBe("Other server");

    // Removing by path and quote index clears room and server when text is also cleared.
    store.getState().removeDraftAttachment("s1", 1, "/tmp/a.png");
    store.getState().removeDraftQuote("s1", 1, 0);
    expect(store.getState().byServer.s1?.[1]?.attachments).toEqual([]);
    expect(store.getState().byServer.s1?.[1]?.quotes).toEqual([]);

    store.getState().clearDraft("s1", 1);
    expect(store.getState().byServer.s1).toBeUndefined();
    expect(store.getState().byServer.s2?.[1]?.text).toBe("Other server");

    // Calling clearDraft on an already-empty room still fires onRoomChange(scope, roomId, null) once.
    onRoomChange.mockClear();
    store.getState().clearDraft("s1", 1);
    expect(onRoomChange).toHaveBeenCalledTimes(1);
    expect(onRoomChange).toHaveBeenCalledWith("s1", 1, null);

    // Clearing server drafts isolates s2 and calls onServerClear even when absent.
    store.getState().clearServerDrafts("s2");
    expect(store.getState().byServer).toEqual({});
    store.getState().clearServerDrafts("missing");
    expect(onServerClear).toHaveBeenNthCalledWith(1, "s2");
    expect(onServerClear).toHaveBeenNthCalledWith(2, "missing");
  });
});
