import { describe, expect, it } from "vitest";
import {
  canSwipeReplyMessage,
  computeSwipeOffset,
  computeSwipeProgress,
  finishSwipeReply,
  INITIAL_SWIPE_REPLY_STATE,
  isSwipeTriggered,
  resolveSwipeStartX,
  shouldActivateReplySwipe,
  stepSwipeReply,
  SWIPE_ACTIVATE_DX,
  SWIPE_LEFT_EDGE_GUARD,
  SWIPE_MAX_TRANSLATE,
  SWIPE_TRIGGER_THRESHOLD,
  swipeIndicatorVisual,
} from "./swipeReply";

describe("shouldActivateReplySwipe", () => {
  it("ignores taps, jitter, and drags below the activation threshold", () => {
    expect(shouldActivateReplySwipe(0, 0)).toBe(false);
    expect(shouldActivateReplySwipe(SWIPE_ACTIVATE_DX, 0)).toBe(false);
    expect(shouldActivateReplySwipe(5, 1)).toBe(false);
  });

  it("ignores leftward drags", () => {
    expect(shouldActivateReplySwipe(-30, 0)).toBe(false);
    expect(shouldActivateReplySwipe(-15, 2)).toBe(false);
  });

  it("rejects vertical and diagonal scroll gestures", () => {
    expect(shouldActivateReplySwipe(18, 30)).toBe(false);
    expect(shouldActivateReplySwipe(18, -30)).toBe(false);
    // Boundary: |dx| === |dy| * 1.5 must not activate.
    expect(shouldActivateReplySwipe(15, 10)).toBe(false);
    expect(shouldActivateReplySwipe(15, -10)).toBe(false);
  });

  it("activates on intentional rightward horizontal drags", () => {
    expect(shouldActivateReplySwipe(16, 10)).toBe(true);
    expect(shouldActivateReplySwipe(28, -6)).toBe(true);
    expect(shouldActivateReplySwipe(40, 0)).toBe(true);
  });

  it("yields drags that start inside the left screen-edge guard to native swipe-back", () => {
    expect(shouldActivateReplySwipe(24, 0, 0)).toBe(false);
    expect(shouldActivateReplySwipe(24, 0, 12)).toBe(false);
    expect(shouldActivateReplySwipe(24, 0, SWIPE_LEFT_EDGE_GUARD - 1)).toBe(false);
    expect(shouldActivateReplySwipe(24, 0, SWIPE_LEFT_EDGE_GUARD)).toBe(true);
    expect(shouldActivateReplySwipe(24, 0, 80)).toBe(true);
    expect(shouldActivateReplySwipe(24, 0, 180)).toBe(true);
  });
});

describe("resolveSwipeStartX", () => {
  it("prefers recorded touch-down pageX, then current pageX - dx, then moveX - dx, else undefined", () => {
    expect(resolveSwipeStartX(12, 120, 140, 24)).toBe(12);
    expect(resolveSwipeStartX(null, 120, 140, 24)).toBe(96);
    expect(resolveSwipeStartX(Number.NaN, undefined, 140, 24)).toBe(116);
    expect(resolveSwipeStartX(null, undefined, 0, 24)).toBeUndefined();
  });
});

describe("computeSwipeOffset", () => {
  it("returns 0 for non-positive drag and responds immediately once PanResponder grants", () => {
    expect(computeSwipeOffset(-20)).toBe(0);
    expect(computeSwipeOffset(0)).toBe(0);
    expect(computeSwipeOffset(10)).toBeCloseTo(8.5, 5);
    expect(computeSwipeOffset(10)).toBeLessThan(10);
  });

  it("applies soft resistance and monotonically increases up to the clamp", () => {
    const offsets = [10, 30, 52, 65, 100, 200, 500, 10_000].map(computeSwipeOffset);
    for (let i = 1; i < offsets.length; i++) {
      expect(offsets[i]!).toBeGreaterThanOrEqual(offsets[i - 1]!);
    }
    expect(offsets[0]!).toBeLessThan(10);
    expect(offsets[3]!).toBeGreaterThanOrEqual(SWIPE_TRIGGER_THRESHOLD);
    for (const value of offsets) {
      expect(value).toBeLessThanOrEqual(SWIPE_MAX_TRANSLATE);
    }
    expect(computeSwipeOffset(10_000)).toBeCloseTo(SWIPE_MAX_TRANSLATE, 0);
  });
});

describe("computeSwipeProgress and swipeIndicatorVisual", () => {
  it("scales progress from 0 to 1 and clamps past threshold", () => {
    expect(computeSwipeProgress(0)).toBe(0);
    expect(computeSwipeProgress(-5)).toBe(0);
    expect(computeSwipeProgress(SWIPE_TRIGGER_THRESHOLD / 2)).toBeCloseTo(0.5, 5);
    expect(computeSwipeProgress(SWIPE_TRIGGER_THRESHOLD)).toBe(1);
    expect(computeSwipeProgress(SWIPE_MAX_TRANSLATE)).toBe(1);
  });

  it("interpolates indicator opacity, scale, and slide smoothly", () => {
    expect(swipeIndicatorVisual(0)).toEqual({ opacity: 0, scale: 0.6, translateX: -12 });

    const mid = swipeIndicatorVisual(SWIPE_TRIGGER_THRESHOLD / 2);
    expect(mid.opacity).toBeCloseTo(0.5, 5);
    expect(mid.scale).toBeCloseTo(0.8, 5);
    expect(mid.translateX).toBeCloseTo(-4, 5);

    const armed = swipeIndicatorVisual(SWIPE_TRIGGER_THRESHOLD);
    expect(armed).toEqual({ opacity: 1, scale: 1, translateX: 4 });

    const max = swipeIndicatorVisual(SWIPE_MAX_TRANSLATE);
    expect(max.opacity).toBe(1);
    expect(max.scale).toBeCloseTo(1.08, 5);
    expect(max.translateX).toBe(4);
  });
});

describe("stepSwipeReply and finishSwipeReply", () => {
  it("recognizes trigger threshold and cancels reply when released early", () => {
    expect(isSwipeTriggered(SWIPE_TRIGGER_THRESHOLD - 0.1)).toBe(false);
    expect(isSwipeTriggered(SWIPE_TRIGGER_THRESHOLD)).toBe(true);

    const shortStep = stepSwipeReply(INITIAL_SWIPE_REPLY_STATE, 30);
    expect(shortStep.state.armed).toBe(false);
    expect(shortStep.shouldFireHaptic).toBe(false);

    const releasedEarly = finishSwipeReply(shortStep.state);
    expect(releasedEarly.shouldReply).toBe(false);
    expect(releasedEarly.next).toEqual(INITIAL_SWIPE_REPLY_STATE);
  });

  it("fires haptic once when crossing threshold, never twice within one swipe", () => {
    const s1 = stepSwipeReply(INITIAL_SWIPE_REPLY_STATE, 30);
    expect(s1.shouldFireHaptic).toBe(false);
    expect(s1.state.armed).toBe(false);

    // Cross threshold: fires haptic once.
    const s2 = stepSwipeReply(s1.state, 70);
    expect(s2.state.armed).toBe(true);
    expect(s2.shouldFireHaptic).toBe(true);
    expect(s2.state.hapticFired).toBe(true);

    // Dragging further past threshold does not re-fire haptic.
    const s3 = stepSwipeReply(s2.state, 110);
    expect(s3.state.armed).toBe(true);
    expect(s3.shouldFireHaptic).toBe(false);

    // Pulling back below threshold then re-crossing within the same swipe still does not re-fire.
    const s4 = stepSwipeReply(s3.state, 25);
    expect(s4.state.armed).toBe(false);
    expect(s4.state.hapticFired).toBe(true);
    expect(s4.shouldFireHaptic).toBe(false);

    const s5 = stepSwipeReply(s4.state, 75);
    expect(s5.state.armed).toBe(true);
    expect(s5.shouldFireHaptic).toBe(false);

    const released = finishSwipeReply(s5.state);
    expect(released.shouldReply).toBe(true);
    expect(released.next).toEqual(INITIAL_SWIPE_REPLY_STATE);

    // A brand-new swipe after reset fires haptic again cleanly.
    const nextSwipe = stepSwipeReply(released.next, 75);
    expect(nextSwipe.shouldFireHaptic).toBe(true);
  });
});

describe("canSwipeReplyMessage", () => {
  it("allows user and assistant messages with text or attachments", () => {
    expect(canSwipeReplyMessage({ event: false, text: "Hello", files: null })).toBe(true);
    expect(
      canSwipeReplyMessage({
        event: null,
        text: "",
        files: [{ name: "photo.jpg", url: "/uploads/photo.jpg", kind: "image" }],
      }),
    ).toBe(true);
  });

  it("rejects event rows and blank messages without files", () => {
    expect(canSwipeReplyMessage({ event: true, text: "Check-in notice", files: null })).toBe(false);
    expect(canSwipeReplyMessage({ event: false, text: "   \n ", files: [] })).toBe(false);
  });
});
