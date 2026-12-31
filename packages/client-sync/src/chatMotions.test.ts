import { describe, expect, it } from "vitest";
import * as clientSync from "./index";
import {
  canSendWithPendingUploads,
  computeSliceLayout,
  createAnswerPeekEvent,
  deriveDonePillState,
  formatFoldedWorkSummary,
  hasUploadingAttachments,
  shouldSuppressForegroundPush,
  type AnswerPeekEvent,
} from "./chatMotions";

describe("chatMotions", () => {
  it("re-exports motion helpers from the package barrel", () => {
    expect(clientSync.computeSliceLayout).toBe(computeSliceLayout);
    expect(clientSync.deriveDonePillState).toBe(deriveDonePillState);
    expect(clientSync.createAnswerPeekEvent).toBe(createAnswerPeekEvent);
    expect(clientSync.shouldSuppressForegroundPush).toBe(shouldSuppressForegroundPush);
    expect(clientSync.formatFoldedWorkSummary).toBe(formatFoldedWorkSummary);
    expect(clientSync.canSendWithPendingUploads).toBe(canSendWithPendingUploads);
    expect(clientSync.hasUploadingAttachments).toBe(hasUploadingAttachments);
  });

  describe("computeSliceLayout", () => {
    it("handles empty and single-slice counts", () => {
      expect(computeSliceLayout(0, null)).toEqual({ weights: [], visibleCount: 0, overflowCount: 0 });
      expect(computeSliceLayout(-2, 0)).toEqual({ weights: [], visibleCount: 0, overflowCount: 0 });
      expect(computeSliceLayout(1, 0)).toEqual({ weights: [1], visibleCount: 1, overflowCount: 0 });
      expect(computeSliceLayout(1, null)).toEqual({ weights: [1], visibleCount: 1, overflowCount: 0 });
    });

    it("uses equal weights when inactive or index is out of bounds", () => {
      expect(computeSliceLayout(4, null)).toEqual({
        weights: [1, 1, 1, 1],
        visibleCount: 4,
        overflowCount: 0,
      });
      expect(computeSliceLayout(4, -1)).toEqual({
        weights: [1, 1, 1, 1],
        visibleCount: 4,
        overflowCount: 0,
      });
      expect(computeSliceLayout(4, 4)).toEqual({
        weights: [1, 1, 1, 1],
        visibleCount: 4,
        overflowCount: 0,
      });
      expect(computeSliceLayout(4, 1.5)).toEqual({
        weights: [1, 1, 1, 1],
        visibleCount: 4,
        overflowCount: 0,
      });
    });

    it("expands the active slice while keeping every sibling visible and clamped", () => {
      expect(computeSliceLayout(2, 0)).toEqual({
        weights: [2.2, 1],
        visibleCount: 2,
        overflowCount: 0,
      });
      expect(computeSliceLayout(4, 2)).toEqual({
        weights: [1, 1, 3.4, 1],
        visibleCount: 4,
        overflowCount: 0,
      });
      expect(computeSliceLayout(9, 5)).toEqual({
        weights: [1, 1, 1, 1, 1, 4.2],
        visibleCount: 6,
        overflowCount: 3,
      });
      expect(computeSliceLayout(5, 1, 3)).toEqual({
        weights: [1, 2.55, 1],
        visibleCount: 3,
        overflowCount: 2,
      });
    });
  });

  describe("deriveDonePillState", () => {
    it("hides when not scrolled up or nothing is unread/settled", () => {
      expect(deriveDonePillState({ scrolledUp: false, unreadSinceScroll: 3, lastAssistantSettled: true })).toEqual({
        visible: false,
        label: "",
        count: 0,
        preview: null,
      });
      expect(deriveDonePillState({ scrolledUp: true, unreadSinceScroll: 0, lastAssistantSettled: false })).toEqual({
        visible: false,
        label: "",
        count: 0,
        preview: null,
      });
    });

    it("shows Done when settled with zero or one unread reply", () => {
      expect(
        deriveDonePillState({
          scrolledUp: true,
          unreadSinceScroll: 0,
          lastAssistantSettled: true,
          lastAssistantPreview: "  All tests pass  ",
        }),
      ).toEqual({
        visible: true,
        label: "Done",
        count: 1,
        preview: "All tests pass",
      });
      expect(
        deriveDonePillState({
          scrolledUp: true,
          unreadSinceScroll: 1,
          lastAssistantSettled: true,
          lastAssistantPreview: "   ",
        }),
      ).toEqual({
        visible: true,
        label: "Done",
        count: 1,
        preview: null,
      });
    });

    it("distinguishes single vs multiple unread replies", () => {
      expect(
        deriveDonePillState({
          scrolledUp: true,
          unreadSinceScroll: 1,
          lastAssistantPreview: "Working on it",
        }),
      ).toEqual({
        visible: true,
        label: "New reply",
        count: 1,
        preview: "Working on it",
      });
      expect(
        deriveDonePillState({
          scrolledUp: true,
          unreadSinceScroll: 3,
          lastAssistantSettled: true,
          lastAssistantPreview: "Summary ready",
        }),
      ).toEqual({
        visible: true,
        label: "3 new replies",
        count: 3,
        preview: "Summary ready",
      });
    });
  });

  describe("createAnswerPeekEvent and shouldSuppressForegroundPush", () => {
    it("returns null for the active room or blank preview", () => {
      expect(
        createAnswerPeekEvent({
          activeRoomId: 12,
          incomingRoomId: 12,
          roomTitle: "General",
          preview: "Hello",
        }),
      ).toBeNull();
      expect(
        createAnswerPeekEvent({
          activeRoomId: 12,
          incomingRoomId: 13,
          roomTitle: "General",
          preview: "  \n\t  ",
        }),
      ).toBeNull();
    });

    it("collapses whitespace and caps previews at 120 chars", () => {
      const longText = `  ${"alpha beta ".repeat(20)}  `;
      const event = createAnswerPeekEvent({
        activeRoomId: 1,
        incomingRoomId: 2,
        roomTitle: "  Builds  ",
        authorName: "  Ada  ",
        preview: longText,
        messageId: 77,
        nowMs: 1_000,
      });

      expect(event).not.toBeNull();
      expect(event?.roomId).toBe(2);
      expect(event?.roomTitle).toBe("Builds");
      expect(event?.authorName).toBe("Ada");
      expect(event?.messageId).toBe(77);
      expect(event?.receivedAtMs).toBe(1_000);
      expect(event?.preview.includes("\n")).toBe(false);
      expect(event?.preview.length).toBeLessThanOrEqual(120);
      expect(event?.preview.endsWith("…")).toBe(true);
    });

    it("normalizes missing optional fields to null", () => {
      const event = createAnswerPeekEvent({
        activeRoomId: null,
        incomingRoomId: 5,
        roomTitle: "Notes",
        authorName: "   ",
        preview: "Line 1\n  Line 2",
        nowMs: 5_000,
      });

      expect(event).toEqual({
        roomId: 5,
        roomTitle: "Notes",
        authorName: null,
        preview: "Line 1 Line 2",
        messageId: null,
        receivedAtMs: 5_000,
      });
    });

    it("suppresses matching foreground pushes inside the dedupe window", () => {
      const peeks: AnswerPeekEvent[] = [
        {
          roomId: 10,
          roomTitle: "Ops",
          authorName: null,
          preview: "Done",
          messageId: 42,
          receivedAtMs: 10_000,
        },
        {
          roomId: 20,
          roomTitle: "Docs",
          authorName: null,
          preview: "Updated",
          messageId: null,
          receivedAtMs: 10_000,
        },
      ];

      expect(shouldSuppressForegroundPush(peeks, 10, 42, 10_000)).toBe(true);
      expect(shouldSuppressForegroundPush(peeks, 10, 42, 18_000)).toBe(true);
      expect(shouldSuppressForegroundPush(peeks, 10, 42, 18_001)).toBe(false);
      expect(shouldSuppressForegroundPush(peeks, 10, 42, 9_999)).toBe(false);
      expect(shouldSuppressForegroundPush(peeks, 10, 43, 12_000)).toBe(false);
      expect(shouldSuppressForegroundPush(peeks, 10, null, 12_000)).toBe(true);
      expect(shouldSuppressForegroundPush(peeks, 20, 99, 12_000)).toBe(true);
      expect(shouldSuppressForegroundPush(peeks, 99, 42, 12_000)).toBe(false);
      expect(shouldSuppressForegroundPush(peeks, 10, 42, 11_000, 500)).toBe(false);
    });
  });

  describe("formatFoldedWorkSummary", () => {
    it("returns null when all fields are empty, zero, or sub-second", () => {
      expect(formatFoldedWorkSummary({})).toBeNull();
      expect(formatFoldedWorkSummary({ durationMs: 999, steps: 0, files: 0, commands: 0 })).toBeNull();
      expect(formatFoldedWorkSummary({ durationMs: -5000, added: 10, removed: 2 })).toBeNull();
    });

    it("formats durations across seconds, minutes, and hours", () => {
      expect(formatFoldedWorkSummary({ durationMs: 42_000 })).toBe("Worked for 42s");
      expect(formatFoldedWorkSummary({ durationMs: 660_000 })).toBe("Worked for 11m");
      expect(formatFoldedWorkSummary({ durationMs: 3_600_000 })).toBe("Worked for 1h");
      expect(formatFoldedWorkSummary({ durationMs: 4_320_000 })).toBe("Worked for 1h 12m");
    });

    it("prefers files over steps over commands and joins with middle dot", () => {
      expect(formatFoldedWorkSummary({ durationMs: 42_000, files: 1, added: 10, removed: 2, steps: 5, commands: 3 })).toBe(
        "Worked for 42s · 1 file +10 -2",
      );
      expect(formatFoldedWorkSummary({ durationMs: 42_000, files: 3 })).toBe("Worked for 42s · 3 files");
      expect(formatFoldedWorkSummary({ durationMs: 660_000, steps: 1, commands: 4 })).toBe("Worked for 11m · 1 step");
      expect(formatFoldedWorkSummary({ steps: 4 })).toBe("4 steps");
      expect(formatFoldedWorkSummary({ commands: 1 })).toBe("1 command");
      expect(formatFoldedWorkSummary({ durationMs: 12_000, commands: 6 })).toBe("Worked for 12s · 6 commands");
    });
  });

  describe("canSendWithPendingUploads and hasUploadingAttachments", () => {
    it("allows sending non-empty text regardless of attachment failure state", () => {
      expect(canSendWithPendingUploads("hello", [])).toBe(true);
      expect(canSendWithPendingUploads("hello", [{ status: "failed", failed: true, error: "timeout" }])).toBe(true);
    });

    it("allows optimistic sends for queued and uploading attachments without errors", () => {
      expect(canSendWithPendingUploads("   ", [])).toBe(false);
      expect(canSendWithPendingUploads("", [{ status: "queued" }, { status: "uploading" }])).toBe(true);
      expect(canSendWithPendingUploads("", [{ status: "uploaded" }, { status: "ready" }])).toBe(true);
      expect(canSendWithPendingUploads("", [{}])).toBe(true);
    });

    it("blocks empty-text sends if any attachment failed or carries an error", () => {
      expect(canSendWithPendingUploads("", [{ status: "uploading" }, { status: "failed" }])).toBe(false);
      expect(canSendWithPendingUploads("", [{ status: "error" }])).toBe(false);
      expect(canSendWithPendingUploads("", [{ failed: true }])).toBe(false);
      expect(canSendWithPendingUploads("", [{ status: "uploading", error: "network" }])).toBe(false);
    });

    it("detects actively queued or uploading non-failed attachments", () => {
      expect(hasUploadingAttachments([])).toBe(false);
      expect(hasUploadingAttachments([{ status: "uploaded" }, { status: "ready" }])).toBe(false);
      expect(hasUploadingAttachments([{ status: "queued" }])).toBe(true);
      expect(hasUploadingAttachments([{ status: "uploading" }])).toBe(true);
      expect(hasUploadingAttachments([{ status: "uploading", failed: true }])).toBe(false);
      expect(hasUploadingAttachments([{ status: "uploading", error: "boom" }])).toBe(false);
    });
  });
});
