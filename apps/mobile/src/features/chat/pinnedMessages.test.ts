import { describe, expect, it } from "vitest";
import {
  computeChatTopInset,
  formatPinnedClock,
  isMessagePinned,
  pinnedAuthorLabel,
  pinnedBarTapMode,
  pinnedCountLabel,
  pinnedPreviewText,
} from "./pinnedMessages";

describe("pinnedMessages helpers", () => {
  it("labels author as You or assistant name", () => {
    expect(pinnedAuthorLabel({ mine: true }, "Atlas")).toBe("You");
    expect(pinnedAuthorLabel({ mine: false }, "Atlas")).toBe("Atlas");
    expect(pinnedAuthorLabel({ mine: false }, "   ")).toBe("OpenSecond");
    expect(pinnedAuthorLabel({ mine: false })).toBe("OpenSecond");
  });

  it("normalizes preview whitespace and falls back to attachment or label", () => {
    expect(pinnedPreviewText({ text: "  Release\n\n  checklist  ", file: null })).toBe("Release checklist");
    expect(pinnedPreviewText({ text: "   ", file: { name: "diagram.png", url: "/uploads/d.png", kind: "image" } })).toBe("diagram.png");
    expect(pinnedPreviewText({ text: "", file: { name: "  ", url: "/uploads/d.bin", kind: "file" } })).toBe("Attachment");
    expect(pinnedPreviewText({ text: "", file: null })).toBe("Pinned message");
  });

  it("formats count labels and bar tap mode", () => {
    expect(pinnedCountLabel(1)).toBe("1 pinned");
    expect(pinnedCountLabel(4)).toBe("4 pinned");
    expect(pinnedBarTapMode(1)).toBe("jump");
    expect(pinnedBarTapMode(2)).toBe("sheet");
  });

  it("excludes events and prefers pinnedIds when provided", () => {
    const pinnedIds = new Set([10]);
    expect(isMessagePinned({ id: 10, event: false, pinned: false }, pinnedIds)).toBe(true);
    expect(isMessagePinned({ id: 11, event: false, pinned: true }, pinnedIds)).toBe(false);
    expect(isMessagePinned({ id: 10, event: true, pinned: true }, pinnedIds)).toBe(false);
    expect(isMessagePinned({ id: 12, event: false, pinned: true })).toBe(true);
    expect(isMessagePinned({ id: 12, event: true, pinned: true })).toBe(false);
  });

  it("formats valid timestamps and safely ignores invalid strings", () => {
    expect(formatPinnedClock("not-a-date")).toBe("");
    expect(formatPinnedClock(null)).toBe("");
    expect(formatPinnedClock("2026-11-25T10:15:00.000Z")).toMatch(/^\d{2}:\d{2}$/);
  });

  it("stacks floating bar top and topInset cleanly without overlapping", () => {
    const none = computeChatTopInset({
      barsTop: 44,
      hasRuntimeBar: false,
      runtimeBarHeight: 36,
      hasThreadBar: false,
      threadBarHeight: 0,
      pinnedCount: 0,
      pinnedBarHeight: 36,
    });
    expect(none.topInset).toBe(44);

    const stacked = computeChatTopInset({
      barsTop: 44,
      hasRuntimeBar: true,
      runtimeBarHeight: 38,
      hasThreadBar: true,
      threadBarHeight: 52,
      pinnedCount: 2,
      pinnedBarHeight: 40,
    });
    expect(stacked.effectiveRuntimeHeight).toBe(38);
    expect(stacked.effectiveThreadHeight).toBe(52);
    expect(stacked.effectivePinnedHeight).toBe(40);
    expect(stacked.pinnedBarTop).toBe(44 + 38 + 52);
    expect(stacked.topInset).toBe(44 + 38 + 52 + 40);

    const withConnection = computeChatTopInset({
      barsTop: 44,
      hasConnectionPill: true,
      connectionPillHeight: 42,
      hasRuntimeBar: true,
      runtimeBarHeight: 38,
      hasThreadBar: true,
      threadBarHeight: 52,
      pinnedCount: 1,
      pinnedBarHeight: 36,
    });
    expect(withConnection.effectiveConnectionHeight).toBe(42);
    expect(withConnection.runtimeBarTop).toBe(44 + 42);
    expect(withConnection.threadBarTop).toBe(44 + 42 + 38);
    expect(withConnection.pinnedBarTop).toBe(44 + 42 + 38 + 52);
    expect(withConnection.topInset).toBe(44 + 42 + 38 + 52 + 36);
  });

  it("starts the list below the bars and the veil's fade, whatever is stacked", () => {
    const base = { barsTop: 110, runtimeBarHeight: 38, threadBarHeight: 50, pinnedBarHeight: 36, veilFade: 20 };
    const bare = computeChatTopInset({ ...base, hasRuntimeBar: false, hasThreadBar: false, pinnedCount: 0 });
    expect([bare.barsBottom, bare.topInset]).toEqual([110, 130]);
    const island = computeChatTopInset({ ...base, hasRuntimeBar: true, hasThreadBar: true, pinnedCount: 1 });
    expect(island.threadBarTop).toBe(148);
    expect(island.pinnedBarTop).toBe(198);
    expect(island.barsBottom).toBe(234);
    expect(island.topInset).toBe(254);
    // A pill grown by larger text moves the list down by as much.
    const grown = computeChatTopInset({ ...base, threadBarHeight: 62, hasRuntimeBar: true, hasThreadBar: true, pinnedCount: 1 });
    expect(grown.topInset - island.topInset).toBe(12);
  });
});
