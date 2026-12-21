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

  it("stacks the floating bars and the topInset cleanly without overlapping", () => {
    const none = computeChatTopInset({ barsTop: 44, pinnedCount: 0, pinnedBarHeight: 36 });
    expect(none.topInset).toBe(44);

    const pinned = computeChatTopInset({ barsTop: 44, pinnedCount: 2, pinnedBarHeight: 40 });
    expect(pinned.effectivePinnedHeight).toBe(40);
    expect(pinned.pinnedBarTop).toBe(44);
    expect(pinned.topInset).toBe(44 + 40);

    const withConnection = computeChatTopInset({
      barsTop: 44,
      hasConnectionPill: true,
      connectionPillHeight: 42,
      pinnedCount: 1,
      pinnedBarHeight: 36,
    });
    expect(withConnection.effectiveConnectionHeight).toBe(42);
    expect(withConnection.pinnedBarTop).toBe(44 + 42);
    expect(withConnection.topInset).toBe(44 + 42 + 36);
  });

  it("starts the list below the bars and the veil's fade, whatever is stacked", () => {
    const base = { barsTop: 110, pinnedBarHeight: 36, veilFade: 20 };
    // A room or a thread with nothing pinned: the list starts right below the bar's fade.
    const bare = computeChatTopInset({ ...base, pinnedCount: 0 });
    expect([bare.barsBottom, bare.topInset]).toEqual([110, 130]);
    const pinned = computeChatTopInset({ ...base, pinnedCount: 1 });
    expect(pinned.pinnedBarTop).toBe(110);
    expect(pinned.barsBottom).toBe(146);
    expect(pinned.topInset).toBe(166);
    // A pill grown by larger text moves the list down by as much.
    const grown = computeChatTopInset({ ...base, pinnedBarHeight: 48, pinnedCount: 1 });
    expect(grown.topInset - pinned.topInset).toBe(12);
  });
});
