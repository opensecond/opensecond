import { describe, expect, it } from "vitest";
import type { Pending } from "@/state/talk";
import {
  KEYBOARD_HOLD_MS,
  MAX_PIN_RETRIES,
  NEAR_NEWEST,
  PIN_ANIMATED_SETTLE_MS,
  PIN_LANDED_EPSILON,
  PIN_SNAP_SETTLE_MS,
  USER_DETACH_DISTANCE,
  createPinController,
  effectiveKeyboardInset,
  fromNewest,
  isAway,
  isNewSend,
  newestFollowSignature,
  newestOffset,
  visibleContentAnchor,
} from "./pinning";

const pending = (extra: Partial<Pending> = {}): Pending => ({
  text: "hi",
  files: [],
  reply: null,
  quotes: [],
  after: 4,
  note: null,
  failed: false,
  ...extra,
});

describe("the newest message's offset", () => {
  it("is before 0 by the keyboard's inset on iOS, and 0 on Android whether the keyboard is up or not", () => {
    expect(newestOffset("ios", 0)).toBe(0);
    expect(newestOffset("ios", 291)).toBe(-291);
    expect(newestOffset("android", 0)).toBe(0);
    expect(newestOffset("android", 291)).toBe(0);
  });

  it("measures how far up the list sits from it", () => {
    expect(fromNewest("ios", -291, 291)).toBe(0);
    expect(fromNewest("ios", 200, 291)).toBe(491);
    expect(fromNewest("android", 0, 291)).toBe(0);
    expect(fromNewest("android", 200, 291)).toBe(200);
  });
});

describe("effectiveKeyboardInset", () => {
  it("prefers the synchronous native iOS contentInset.top over a stale tracked ref", () => {
    expect(effectiveKeyboardInset("ios", 291, 0)).toBe(0);
    expect(effectiveKeyboardInset("ios", 0, 291)).toBe(291);
    expect(effectiveKeyboardInset("ios", 291, undefined)).toBe(291);
    expect(effectiveKeyboardInset("ios", 291, null)).toBe(291);
    expect(effectiveKeyboardInset("ios", 291, Number.NaN)).toBe(291);
  });

  it("keeps the tracked inset on Android", () => {
    expect(effectiveKeyboardInset("android", 291, 0)).toBe(291);
    expect(effectiveKeyboardInset("android", 0, 291)).toBe(0);
  });
});

describe("away", () => {
  it("is not at the newest with the keyboard up, on either platform", () => {
    // On Android the keyboard's inset is reported while the newest sits at 0: added to the offset, it read as away.
    expect(isAway(fromNewest("android", 0, 291))).toBe(false);
    expect(isAway(fromNewest("ios", -291, 291))).toBe(false);
  });

  it("is further up than the margin, and not within it", () => {
    expect(isAway(fromNewest("android", NEAR_NEWEST, 0))).toBe(false);
    expect(isAway(fromNewest("android", NEAR_NEWEST + 1, 0))).toBe(true);
    expect(isAway(fromNewest("ios", -291 + NEAR_NEWEST + 1, 291))).toBe(true);
    expect(isAway(fromNewest("ios", 40, 0))).toBe(false);
  });
});

describe("a new send", () => {
  it("is a fresh pending message, the first or after another", () => {
    const first = pending();
    expect(isNewSend(undefined, first)).toBe(true);
    expect(isNewSend(first, pending({ text: "again", after: 5 }))).toBe(true);
  });

  it("is not the same one, its note or failure later, or its end", () => {
    const sent = pending();
    expect(isNewSend(sent, sent)).toBe(false);
    expect(isNewSend(sent, { ...sent, note: "Not sent: can't reach OpenSecond", failed: true })).toBe(false);
    expect(isNewSend(sent, { ...sent, note: "Taking a while" })).toBe(false);
    expect(isNewSend(sent, undefined)).toBe(false);
    expect(isNewSend(undefined, undefined)).toBe(false);
  });

  it("is a failed one sent again", () => {
    const failed = pending({ note: "Not sent: can't reach OpenSecond", failed: true });
    expect(isNewSend(failed, pending())).toBe(true);
  });
});

describe("newestFollowSignature", () => {
  const base = {
    topItemKey: "10",
    latestRowKey: "10",
    latestMessageId: 10,
    quickReplyMessageId: null,
    latestProposalCount: 0,
    hasStreamText: false,
  };

  it("returns null while opening/empty", () => {
    expect(newestFollowSignature({ ...base, topItemKey: undefined })).toBeNull();
  });

  it("changes when a new assistant reply arrives behind the working row", () => {
    const before = newestFollowSignature({ ...base, topItemKey: "working", latestRowKey: "9", latestMessageId: 9 });
    const after = newestFollowSignature({ ...base, topItemKey: "working", latestRowKey: "10", latestMessageId: 10 });
    expect(after).not.toBe(before);
  });

  it("changes for folded event batches, quick replies, proposals, and streamed prose", () => {
    const initial = newestFollowSignature(base);
    expect(newestFollowSignature({ ...base, latestMessageId: 11 })).not.toBe(initial);
    expect(newestFollowSignature({ ...base, quickReplyMessageId: 10 })).not.toBe(initial);
    expect(newestFollowSignature({ ...base, latestProposalCount: 1 })).not.toBe(initial);
    expect(newestFollowSignature({ ...base, hasStreamText: true })).not.toBe(initial);
    expect(newestFollowSignature({ ...base, latestFileCount: 2 })).not.toBe(initial);
  });
});

describe("visibleContentAnchor", () => {
  it("keeps index 0 anchored when pinned so streaming lines and quick replies grow without jitter", () => {
    expect(visibleContentAnchor(false, 0, 5)).toEqual({ minIndexForVisible: 0 });
    expect(visibleContentAnchor(false, 1, 5)).toEqual({ minIndexForVisible: 0 });
    expect(visibleContentAnchor(false, 2, 5)).toEqual({ minIndexForVisible: 0 });
  });

  it("keeps index 0 anchored on idle or single-item lists even while holding position", () => {
    expect(visibleContentAnchor(true, 0, 5)).toEqual({ minIndexForVisible: 0 });
    expect(visibleContentAnchor(true, 1, 1)).toEqual({ minIndexForVisible: 0 });
    expect(visibleContentAnchor(true, 0, 0)).toEqual({ minIndexForVisible: 0 });
  });

  it("skips ephemeral working and pending head rows while holding position, clamped to itemCount - 1", () => {
    expect(visibleContentAnchor(true, 1, 4)).toEqual({ minIndexForVisible: 1 });
    expect(visibleContentAnchor(true, 2, 4)).toEqual({ minIndexForVisible: 2 });
    expect(visibleContentAnchor(true, 2, 2)).toEqual({ minIndexForVisible: 1 });
  });
});

describe("createPinController", () => {
  it("scrolls to newest on arrival and re-snaps when content grows after layout", () => {
    const pin = createPinController();
    expect(pin.onContentSizeChange(800).scroll).toBeNull();

    const arrived = pin.onArrival(true);
    expect(arrived).toMatchObject({ away: false, clearUnseen: true, scroll: { animated: true }, pinTimerMs: PIN_ANIMATED_SETTLE_MS });

    // Message bubble / markdown / quick replies expand after initial scroll fired.
    const grown = pin.onContentSizeChange(1040);
    expect(grown).toMatchObject({ away: false, clearUnseen: true, scroll: { animated: false }, pinTimerMs: PIN_SNAP_SETTLE_MS });

    // Arrives cleanly at offset 0.
    const settled = pin.onScroll("ios", 0, 0, "momentumEnd", 0);
    expect(settled).toMatchObject({ away: false, clearUnseen: true, scroll: null, pinTimerMs: null });
  });

  it("snaps to bottom when content grows while near newest even after a prior pin settled", () => {
    const pin = createPinController();
    pin.onContentSizeChange(900);
    // User sits slightly above 0 (within NEAR_NEWEST).
    expect(pin.onScroll("ios", 48, 0, "momentumEnd", 0).away).toBe(false);

    const grown = pin.onContentSizeChange(1150);
    expect(grown).toMatchObject({ away: false, clearUnseen: true, scroll: { animated: false }, pinTimerMs: PIN_SNAP_SETTLE_MS });
  });

  it("retries non-animated snap when jump-to-bottom stops short on the second-to-last message, bounded by MAX_PIN_RETRIES", () => {
    const pin = createPinController();
    pin.onScroll("ios", 600, 0, "momentumEnd", 0);

    const jump = pin.beginPin(true);
    expect(jump).toMatchObject({ away: false, clearUnseen: true, scroll: { animated: true }, pinTimerMs: PIN_ANIMATED_SETTLE_MS });

    // Long animated scroll stops short at 240 (one message above newest).
    for (let attempt = 1; attempt <= MAX_PIN_RETRIES; attempt += 1) {
      const retry = pin.onScroll("ios", 240, 0, "momentumEnd", 0);
      expect(retry).toMatchObject({ away: false, clearUnseen: true, scroll: { animated: false }, pinTimerMs: PIN_SNAP_SETTLE_MS });
    }

    // After retries are exhausted, controller settles cleanly based on the real offset.
    const final = pin.onScroll("ios", 240, 0, "momentumEnd", 0);
    expect(final).toMatchObject({ away: true, clearUnseen: false, scroll: null, pinTimerMs: null });
  });

  it("retries on pin timeout when stalled short and settles without scrolling when no short sample arrived", () => {
    const stalled = createPinController();
    stalled.onScroll("ios", 500, 0, "momentumEnd", 0);
    stalled.beginPin(true);
    stalled.onScroll("ios", 180, 0, "scroll", 0);
    expect(stalled.onPinTimeout()).toMatchObject({ away: false, scroll: { animated: false }, pinTimerMs: PIN_SNAP_SETTLE_MS });

    const clean = createPinController();
    clean.beginPin(false);
    expect(clean.onPinTimeout()).toMatchObject({ away: false, clearUnseen: true, scroll: null, pinTimerMs: null });
  });

  it("refreshes the settle timer while an animated scroll makes downward progress", () => {
    const pin = createPinController();
    pin.onScroll("ios", 900, 0, "momentumEnd", 0);
    pin.beginPin(true);

    const progress1 = pin.onScroll("ios", 600, 0, "scroll", 0);
    expect(progress1).toMatchObject({ away: false, scroll: null, pinTimerMs: PIN_ANIMATED_SETTLE_MS });

    const progress2 = pin.onScroll("ios", 300, 0, "scroll", 0);
    expect(progress2).toMatchObject({ away: false, scroll: null, pinTimerMs: PIN_ANIMATED_SETTLE_MS });

    const landed = pin.onScroll("ios", PIN_LANDED_EPSILON, 0, "momentumEnd", 0);
    expect(landed).toMatchObject({ away: false, clearUnseen: true, scroll: null, pinTimerMs: null });
  });

  it("re-targets content-size growth smoothly while far away and snaps once near the newest", () => {
    const pin = createPinController();
    pin.onContentSizeChange(1200);
    pin.onScroll("ios", 500, 0, "momentumEnd", 0);
    pin.beginPin(true);

    expect(pin.onContentSizeChange(1400)).toMatchObject({ scroll: { animated: true }, pinTimerMs: PIN_ANIMATED_SETTLE_MS });

    pin.onScroll("ios", 60, 0, "scroll", 0);
    expect(pin.onContentSizeChange(1520)).toMatchObject({ scroll: { animated: false }, pinTimerMs: PIN_SNAP_SETTLE_MS });
  });

  it("syncs iOS contentInset.top synchronously so closing the keyboard does not falsely mark away", () => {
    const pin = createPinController();
    const action = pin.onScroll("ios", 0, 291, "scroll", 0);
    expect(action).toMatchObject({ away: false, clearUnseen: true, syncedInset: 0 });
  });

  it("handles interactive drag during keyboard dismiss without leaving stale away state", () => {
    const pin = createPinController();
    pin.onScroll("ios", 250, 0, "momentumEnd", 0);
    expect(pin.onKeyboardMoving()).toMatchObject({ keyboardTimerMs: KEYBOARD_HOLD_MS });

    // User interactively drags down to the newest message while the keyboard dismisses.
    pin.onBeginDrag();
    const draggingDown = pin.onScroll("ios", 0, 291, "endDrag", 0);
    expect(draggingDown).toMatchObject({ away: false, clearUnseen: true, syncedInset: 0 });

    expect(pin.onKeyboardSettled()).toMatchObject({ away: false, clearUnseen: true, scroll: null, keyboardTimerMs: null });
  });

  it("ignores Android synthetic keyboard scroll events when the user is not dragging", () => {
    const pin = createPinController();
    expect(pin.onKeyboardMoving()).toMatchObject({ keyboardTimerMs: KEYBOARD_HOLD_MS });

    const synthetic = pin.onScroll("android", 291, 291, "scroll");
    expect(synthetic).toMatchObject({ away: false, scroll: null });

    expect(pin.onKeyboardSettled()).toMatchObject({ away: false, clearUnseen: true, scroll: null, keyboardTimerMs: null });
  });

  it("defers arrivals during keyboard animation and flushes them once the keyboard settles", () => {
    const pin = createPinController();
    pin.onKeyboardMoving();
    expect(pin.onArrival(true)).toMatchObject({ away: false, scroll: null });

    expect(pin.onKeyboardSettled()).toMatchObject({
      away: false,
      clearUnseen: true,
      scroll: { animated: true },
      pinTimerMs: PIN_ANIMATED_SETTLE_MS,
      keyboardTimerMs: null,
    });
  });

  it("re-targets iOS scroll offset when contentInset changes mid-pin", () => {
    const pin = createPinController();
    pin.beginPin(true);
    expect(pin.onContentInsetChange("ios", 0, 291)).toMatchObject({
      away: false,
      clearUnseen: true,
      scroll: { animated: false },
      pinTimerMs: PIN_SNAP_SETTLE_MS,
    });
    expect(pin.onContentInsetChange("android", 0, 291).scroll).toBeNull();
  });

  it("never hijacks scroll when user is away or starts dragging mid-pin", () => {
    const pin = createPinController();
    pin.onContentSizeChange(1000);
    pin.onScroll("ios", 400, 0, "momentumEnd", 0);
    expect(pin.onArrival(true)).toMatchObject({ away: true, scroll: null });
    expect(pin.onContentSizeChange(1300)).toMatchObject({ away: true, scroll: null });

    pin.beginPin(true);
    expect(pin.onBeginDrag()).toMatchObject({ away: false, scroll: null, pinTimerMs: null });
    expect(pin.onArrival(true)).toMatchObject({ away: false, scroll: null });
    expect(pin.onContentSizeChange(1600)).toMatchObject({ away: false, scroll: null });
  });

  it("cancels an active pin for quote or pinned-message jumps and resets cleanly on room change", () => {
    const pin = createPinController();
    pin.onContentSizeChange(1200);
    pin.onScroll("ios", 500, 0, "momentumEnd", 0);
    pin.beginPin(true);
    expect(pin.cancelPin()).toMatchObject({ away: false, scroll: null, pinTimerMs: null });

    const reset = pin.resetForRoom();
    expect(reset).toMatchObject({
      away: false,
      holdingPosition: false,
      clearUnseen: true,
      scroll: { animated: false },
      pinTimerMs: PIN_SNAP_SETTLE_MS,
      keyboardTimerMs: null,
    });
  });

  it("holds position during a small mid-drag upward scroll when a new message arrives", () => {
    const pin = createPinController();
    pin.onContentSizeChange(1200);

    expect(pin.onBeginDrag()).toMatchObject({ away: false, holdingPosition: true, scroll: null, pinTimerMs: null });
    expect(pin.onScroll("ios", 40, 0, "scroll", 0)).toMatchObject({
      away: false,
      holdingPosition: true,
      clearUnseen: false,
      scroll: null,
    });

    // New message arrives and expands content while dragging up within NEAR_NEWEST.
    expect(pin.onArrival(true)).toMatchObject({ away: false, holdingPosition: true, clearUnseen: false, scroll: null });
    expect(pin.onContentSizeChange(1420)).toMatchObject({ away: false, holdingPosition: true, clearUnseen: false, scroll: null });

    // Always-on MVCP shifts contentOffset upward by the inserted item height; controller marks away without clearing unseen.
    expect(pin.onScroll("ios", 240, 0, "scroll", 0)).toMatchObject({
      away: true,
      holdingPosition: true,
      clearUnseen: false,
      scroll: null,
    });
  });

  it("stays detached after a gentle upward scroll stopping within NEAR_NEWEST until user scrolls back down", () => {
    const pin = createPinController();
    pin.onContentSizeChange(1200);

    pin.onBeginDrag();
    pin.onScroll("ios", 40, 0, "scroll", 0);
    expect(pin.onScroll("ios", 80, 0, "endDrag", 0, { velocityY: 0, targetOffsetY: 80 })).toMatchObject({
      away: false,
      holdingPosition: true,
      clearUnseen: false,
      scroll: null,
    });
    expect(pin.onArrival(true)).toMatchObject({ away: false, holdingPosition: true, scroll: null });
    expect(pin.onContentSizeChange(1400)).toMatchObject({ away: false, holdingPosition: true, scroll: null });

    // Scrolling back down to <= USER_DETACH_DISTANCE re-attaches auto-follow.
    pin.onBeginDrag();
    expect(pin.onScroll("ios", USER_DETACH_DISTANCE, 0, "endDrag", 0, { velocityY: 0, targetOffsetY: USER_DETACH_DISTANCE })).toMatchObject(
      {
        away: false,
        holdingPosition: false,
        clearUnseen: true,
        scroll: null,
      },
    );

    // Scrolling down from away (500) back into <= NEAR_NEWEST (50) also re-attaches.
    pin.onBeginDrag();
    pin.onScroll("ios", 500, 0, "endDrag", 0, { velocityY: 0, targetOffsetY: 500 });
    expect(pin.onArrival(true)).toMatchObject({ away: true, holdingPosition: true, scroll: null });

    pin.onBeginDrag();
    expect(pin.onScroll("ios", 50, 0, "endDrag", 0, { velocityY: 0, targetOffsetY: 50 })).toMatchObject({
      away: false,
      holdingPosition: false,
      clearUnseen: true,
      scroll: null,
    });
  });

  it("does not detach on tiny accidental touch jitter near the bottom", () => {
    const pin = createPinController();
    pin.onContentSizeChange(1200);

    pin.onBeginDrag();
    pin.onScroll("ios", 10, 0, "scroll", 0);
    expect(pin.onScroll("ios", 10, 0, "endDrag", 0, { velocityY: 0, targetOffsetY: 10 })).toMatchObject({
      away: false,
      holdingPosition: false,
      clearUnseen: true,
      scroll: null,
    });
    expect(pin.onArrival(true)).toMatchObject({
      away: false,
      holdingPosition: false,
      clearUnseen: true,
      scroll: { animated: true },
    });
  });

  it("bridges the iOS endDrag-to-momentumBegin gap on upward flicks released within NEAR_NEWEST", () => {
    const pin = createPinController();
    pin.onContentSizeChange(1600);

    pin.onBeginDrag();
    expect(pin.onScroll("ios", 70, 0, "endDrag", 0, { velocityY: 1.8, targetOffsetY: 480 })).toMatchObject({
      away: false,
      holdingPosition: true,
      clearUnseen: false,
      scroll: null,
    });
    // Arrival and layout growth landing BEFORE onMomentumScrollBegin fires must never snap back.
    expect(pin.onArrival(true)).toMatchObject({ away: false, holdingPosition: true, scroll: null });
    expect(pin.onContentSizeChange(1850)).toMatchObject({ away: false, holdingPosition: true, scroll: null });
    expect(pin.onMomentumBegin()).toMatchObject({ away: false, holdingPosition: true, scroll: null });

    // Shorter upward flick whose target stays inside NEAR_NEWEST also remains detached through momentumEnd.
    const shortFlick = createPinController();
    shortFlick.onContentSizeChange(1600);
    shortFlick.onBeginDrag();
    expect(shortFlick.onScroll("ios", 30, 0, "endDrag", 0, { velocityY: 0.6, targetOffsetY: 90 })).toMatchObject({
      away: false,
      holdingPosition: true,
      clearUnseen: false,
      scroll: null,
    });
    expect(shortFlick.onArrival(true)).toMatchObject({ away: false, holdingPosition: true, scroll: null });
    expect(shortFlick.onContentSizeChange(1750)).toMatchObject({ away: false, holdingPosition: true, scroll: null });
    expect(shortFlick.onMomentumBegin()).toMatchObject({ away: false, holdingPosition: true, scroll: null });
    expect(shortFlick.onScroll("ios", 90, 0, "momentumEnd", 0)).toMatchObject({
      away: false,
      holdingPosition: true,
      clearUnseen: false,
      scroll: null,
    });
    expect(shortFlick.onArrival(true)).toMatchObject({ away: false, holdingPosition: true, scroll: null });
  });

  it("re-pins when always-on MVCP displaces a pinned arrival upward (keyboard closed and open), bounded by MAX_PIN_RETRIES", () => {
    const closed = createPinController();
    expect(closed.onArrival(true)).toMatchObject({ away: false, holdingPosition: false, scroll: { animated: true } });
    // Native MVCP shifts offset by +220 right after inserting a new message while pinned.
    expect(closed.onScroll("ios", 220, 0, "scroll", 0)).toMatchObject({
      away: false,
      holdingPosition: false,
      clearUnseen: true,
      scroll: { animated: true },
      pinTimerMs: PIN_ANIMATED_SETTLE_MS,
    });
    expect(closed.onScroll("ios", 0, 0, "momentumEnd", 0)).toMatchObject({
      away: false,
      holdingPosition: false,
      clearUnseen: true,
      scroll: null,
      pinTimerMs: null,
    });

    const kbOpen = createPinController();
    kbOpen.onScroll("ios", -291, 291, "momentumEnd", 291);
    expect(kbOpen.onArrival(true)).toMatchObject({ away: false, holdingPosition: false, scroll: { animated: true } });
    // With iOS contentInset.top = 291, a +220 MVCP shift puts offset at -71.
    expect(kbOpen.onScroll("ios", -71, 291, "scroll", 291)).toMatchObject({
      away: false,
      holdingPosition: false,
      clearUnseen: true,
      scroll: { animated: true },
      pinTimerMs: PIN_ANIMATED_SETTLE_MS,
      syncedInset: 291,
    });
    expect(kbOpen.onScroll("ios", -291, 291, "momentumEnd", 291)).toMatchObject({
      away: false,
      holdingPosition: false,
      clearUnseen: true,
      scroll: null,
      pinTimerMs: null,
      syncedInset: 291,
    });

    // Bounded repins stop re-scrolling after MAX_PIN_RETRIES and still allow onPinTimeout retry if stalled silently.
    const bounded = createPinController();
    bounded.onArrival(true);
    for (let attempt = 1; attempt <= MAX_PIN_RETRIES; attempt += 1) {
      expect(bounded.onScroll("ios", 220 * attempt, 0, "scroll", 0)).toMatchObject({
        away: false,
        holdingPosition: false,
        clearUnseen: true,
        scroll: { animated: true },
      });
    }
    expect(bounded.onScroll("ios", 220 * (MAX_PIN_RETRIES + 1), 0, "scroll", 0)).toMatchObject({
      away: false,
      holdingPosition: false,
      scroll: null,
    });
    expect(bounded.onPinTimeout()).toMatchObject({
      away: false,
      holdingPosition: false,
      scroll: { animated: false },
      pinTimerMs: PIN_SNAP_SETTLE_MS,
    });
  });
});
