import { describe, expect, it } from "vitest";
import * as clientSync from "./index";
import {
  applyDragSelection,
  buildSendOptions,
  canPullBackMessage,
  computeDragSelectionRange,
  computeTonightTimestamp,
  formatScheduledTimeLabel,
  GALLERY_DETENTS,
  resolveGalleryDetent,
  shouldUseInAppPhotoGallery,
  type PullBackCheckMessage,
} from "./scheduledAndGestures";

describe("scheduledAndGestures", () => {
  it("re-exports constants and helpers from the package barrel", () => {
    expect(clientSync.GALLERY_DETENTS).toBe(GALLERY_DETENTS);
    expect(clientSync.computeTonightTimestamp).toBe(computeTonightTimestamp);
    expect(clientSync.formatScheduledTimeLabel).toBe(formatScheduledTimeLabel);
    expect(clientSync.buildSendOptions).toBe(buildSendOptions);
    expect(clientSync.canPullBackMessage).toBe(canPullBackMessage);
    expect(clientSync.shouldUseInAppPhotoGallery).toBe(shouldUseInAppPhotoGallery);
    expect(clientSync.computeDragSelectionRange).toBe(computeDragSelectionRange);
    expect(clientSync.applyDragSelection).toBe(applyDragSelection);
    expect(clientSync.resolveGalleryDetent).toBe(resolveGalleryDetent);
  });

  it("exposes gallery detent ratios", () => {
    expect(GALLERY_DETENTS).toEqual({
      keyboardSlotRatio: 0.36,
      expandedRatio: 0.88,
    });
  });

  describe("computeTonightTimestamp", () => {
    it("targets 20:00:00.000 local time on the same day before 20:00", () => {
      const now = new Date(2026, 4, 10, 14, 25, 30, 500);
      const originalMs = now.getTime();
      const iso = computeTonightTimestamp(now);
      const parsed = new Date(iso);

      expect(now.getTime()).toBe(originalMs);
      expect(iso.endsWith("Z")).toBe(true);
      expect(parsed.getFullYear()).toBe(2026);
      expect(parsed.getMonth()).toBe(4);
      expect(parsed.getDate()).toBe(10);
      expect(parsed.getHours()).toBe(20);
      expect(parsed.getMinutes()).toBe(0);
      expect(parsed.getSeconds()).toBe(0);
      expect(parsed.getMilliseconds()).toBe(0);
    });

    it("advances to 20:00:00.000 the next day at or after 20:00 including year rollover", () => {
      const atEight = new Date(2026, 4, 10, 20, 0, 0, 0);
      const nextDay = new Date(computeTonightTimestamp(atEight));
      expect(nextDay.getFullYear()).toBe(2026);
      expect(nextDay.getMonth()).toBe(4);
      expect(nextDay.getDate()).toBe(11);
      expect(nextDay.getHours()).toBe(20);

      const newYearsEve = new Date(2026, 11, 31, 22, 15, 0, 0);
      const rolled = new Date(computeTonightTimestamp(newYearsEve));
      expect(rolled.getFullYear()).toBe(2027);
      expect(rolled.getMonth()).toBe(0);
      expect(rolled.getDate()).toBe(1);
      expect(rolled.getHours()).toBe(20);
      expect(rolled.getMinutes()).toBe(0);
      expect(rolled.getSeconds()).toBe(0);
      expect(rolled.getMilliseconds()).toBe(0);
    });
  });

  describe("formatScheduledTimeLabel", () => {
    it("formats Tonight, Today, Tomorrow, and future dates cleanly", () => {
      const now = new Date(2026, 4, 10, 10, 0, 0, 0);

      expect(formatScheduledTimeLabel(new Date(2026, 4, 10, 20, 0, 0, 0).toISOString(), now)).toBe("Tonight 8:00 PM");
      expect(formatScheduledTimeLabel(new Date(2026, 4, 10, 18, 5, 0, 0).toISOString(), now)).toBe("Tonight 6:05 PM");
      expect(formatScheduledTimeLabel(new Date(2026, 4, 10, 17, 59, 0, 0).toISOString(), now)).toBe("Today 5:59 PM");
      expect(formatScheduledTimeLabel(new Date(2026, 4, 10, 0, 15, 0, 0).toISOString(), now)).toBe("Today 12:15 AM");
      expect(formatScheduledTimeLabel(new Date(2026, 4, 10, 12, 0, 0, 0).toISOString(), now)).toBe("Today 12:00 PM");
      expect(formatScheduledTimeLabel(new Date(2026, 4, 11, 20, 0, 0, 0).toISOString(), now)).toBe("Tomorrow 8:00 PM");
      expect(formatScheduledTimeLabel(new Date(2026, 4, 14, 9, 30, 0, 0).toISOString(), now)).toBe("May 14, 9:30 AM");
    });

    it("handles month/year rollover for Tomorrow", () => {
      const now = new Date(2026, 11, 31, 21, 0, 0, 0);
      expect(formatScheduledTimeLabel(computeTonightTimestamp(now), now)).toBe("Tomorrow 8:00 PM");
    });

    it("returns the raw string gracefully when unparseable", () => {
      expect(formatScheduledTimeLabel("not-a-timestamp")).toBe("not-a-timestamp");
      expect(formatScheduledTimeLabel("")).toBe("");
    });
  });

  describe("buildSendOptions", () => {
    it("returns Now and Tonight when idle", () => {
      const now = new Date(2026, 4, 10, 15, 0, 0, 0);
      const expectedSendAt = computeTonightTimestamp(now);
      const options = buildSendOptions(false, now);

      expect(options).toEqual([
        {
          id: "now",
          label: "Now",
          detail: "Send right away",
        },
        {
          id: "tonight",
          label: "Tonight",
          detail: "Tonight 8:00 PM",
          sendAt: expectedSendAt,
        },
      ]);
      expect(options[0]?.mode).toBeUndefined();
    });

    it("includes interrupt mode and After this one when busy", () => {
      const now = new Date(2026, 4, 10, 21, 0, 0, 0);
      const expectedSendAt = computeTonightTimestamp(now);
      const options = buildSendOptions(true, now);

      expect(options).toEqual([
        {
          id: "now",
          label: "Now",
          detail: "Interrupt and send right away",
          mode: "interrupt",
        },
        {
          id: "after_this",
          label: "After this one",
          detail: "Queue behind the running turn",
          mode: "queue",
        },
        {
          id: "tonight",
          label: "Tonight",
          detail: "Tomorrow 8:00 PM",
          sendAt: expectedSendAt,
        },
      ]);
    });
  });

  describe("canPullBackMessage", () => {
    it("allows pulling back user messages with no later assistant reply", () => {
      const messages: PullBackCheckMessage[] = [
        { id: 1, mine: true, text: "hi" },
        { id: 2, mine: false, text: "hello" },
        { id: 3, mine: true, text: "wait actually" },
        { id: 4, mine: false, event: true, text: "typing started" },
        { id: 5, mine: true, text: "also check tests" },
      ];

      expect(canPullBackMessage(messages, 3)).toBe(true);
      expect(canPullBackMessage(messages, 5)).toBe(true);
    });

    it("rejects missing, non-user, event, or already-answered messages", () => {
      const messages: PullBackCheckMessage[] = [
        { id: 1, mine: true, text: "first" },
        { id: 2, mine: true, event: true, text: "joined room" },
        { id: 3, mine: false, text: "reply" },
        { id: 4, mine: true, text: "follow up" },
      ];

      expect(canPullBackMessage(messages, 999)).toBe(false);
      expect(canPullBackMessage(messages, 1)).toBe(false);
      expect(canPullBackMessage(messages, 2)).toBe(false);
      expect(canPullBackMessage(messages, 3)).toBe(false);
      expect(canPullBackMessage(messages, 4)).toBe(true);
    });
  });

  describe("shouldUseInAppPhotoGallery", () => {
    it("enables in-app gallery only on iOS", () => {
      expect(shouldUseInAppPhotoGallery("ios")).toBe(true);
      expect(shouldUseInAppPhotoGallery("android")).toBe(false);
      expect(shouldUseInAppPhotoGallery("web")).toBe(false);
      expect(shouldUseInAppPhotoGallery("macos")).toBe(false);
      expect(shouldUseInAppPhotoGallery("")).toBe(false);
    });
  });

  describe("computeDragSelectionRange and applyDragSelection", () => {
    it("returns an empty range when totalCount is zero or negative", () => {
      expect(computeDragSelectionRange(0, 3, 0)).toEqual([]);
      expect(computeDragSelectionRange(0, 3, -5)).toEqual([]);
    });

    it("clamps indices and handles forward, reverse, and single-item sweeps", () => {
      expect(computeDragSelectionRange(2, 5, 8)).toEqual([2, 3, 4, 5]);
      expect(computeDragSelectionRange(5, 2, 8)).toEqual([2, 3, 4, 5]);
      expect(computeDragSelectionRange(-4, 2, 5)).toEqual([0, 1, 2]);
      expect(computeDragSelectionRange(3, 99, 5)).toEqual([3, 4]);
      expect(computeDragSelectionRange(2, 2, 5)).toEqual([2]);
    });

    it("adds or removes swept item IDs from a copy of initialSelected without mutating it", () => {
      const ids = ["a", "b", "c", "d", "e"];
      const initial = new Set(["a", "c"]);

      const selected = applyDragSelection(initial, ids, 3, 1, "select");
      expect(selected).toEqual(["a", "c", "b", "d"]);
      expect(Array.from(initial)).toEqual(["a", "c"]);

      const deselected = applyDragSelection(new Set(["a", "b", "c", "d"]), ids, 1, 2, "deselect");
      expect(deselected).toEqual(["a", "d"]);
    });
  });

  describe("resolveGalleryDetent", () => {
    it("resolves transitions from keyboard detent", () => {
      expect(resolveGalleryDetent("keyboard", -60, 0)).toBe("expanded");
      expect(resolveGalleryDetent("keyboard", -10, -500)).toBe("expanded");
      expect(resolveGalleryDetent("keyboard", 80, 0)).toBe("closed");
      expect(resolveGalleryDetent("keyboard", 10, 600)).toBe("closed");
      expect(resolveGalleryDetent("keyboard", -59, -499)).toBe("keyboard");
      expect(resolveGalleryDetent("keyboard", 79, 599)).toBe("keyboard");
      expect(resolveGalleryDetent("keyboard", 0, 0)).toBe("keyboard");
    });

    it("resolves transitions from expanded detent", () => {
      expect(resolveGalleryDetent("expanded", 220, 0)).toBe("closed");
      expect(resolveGalleryDetent("expanded", 20, 1200)).toBe("closed");
      expect(resolveGalleryDetent("expanded", 70, 0)).toBe("keyboard");
      expect(resolveGalleryDetent("expanded", 10, 500)).toBe("keyboard");
      expect(resolveGalleryDetent("expanded", 69, 499)).toBe("expanded");
      expect(resolveGalleryDetent("expanded", -120, -900)).toBe("expanded");
      expect(resolveGalleryDetent("expanded", 0, 0)).toBe("expanded");
    });
  });
});
