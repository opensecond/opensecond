import type { Pending } from "@/state/talk";

/**
 * How far above the newest message the list may sit and still count as at it: there, what arrives keeps the newest in
 * view; further up you're reading, and nothing moves the page.
 */
export const NEAR_NEWEST = 120;

/** Distance from the newest offset that counts as landed cleanly at the bottom of the latest message. */
export const PIN_LANDED_EPSILON = 4;

/** Maximum corrective non-animated snaps when a programmatic scroll stops short of the newest message. */
export const MAX_PIN_RETRIES = 2;

/** Settle window for an animated scroll-to-newest before checking whether it stopped short. */
export const PIN_ANIMATED_SETTLE_MS = 800;

/** Settle window for a non-animated snap-to-newest. */
export const PIN_SNAP_SETTLE_MS = 300;

/** Fallback hold window if keyboardDidShow/keyboardDidHide never fires after keyboardWillShow/keyboardWillHide. */
export const KEYBOARD_HOLD_MS = 1000;

/**
 * The scroll offset that shows the newest message in the inverted list, given the keyboard's share of the list's end
 * (the inset KeyboardChatScrollView reports). On iOS that share is a content inset at the list's end, so the newest
 * sits before offset 0, at minus the inset. On Android the keyboard controller moves the content by it instead and
 * scrolls it back, so once the keyboard is still the newest is at offset 0 whether the keyboard is up or not.
 */
export function newestOffset(os: string, keyboardInset: number): number {
  return os === "ios" && keyboardInset !== 0 ? -keyboardInset : 0;
}

/** How far the list sits from its newest message, from the offset its scroll events report. */
export function fromNewest(os: string, offsetY: number, keyboardInset: number): number {
  return offsetY - newestOffset(os, keyboardInset);
}

/**
 * Uses the scroll event's synchronous native top inset on iOS when available so `fromNewest` never reads a stale
 * inset reported asynchronously over the JS bridge. On Android the synthetic inset is tracked separately.
 */
export function effectiveKeyboardInset(os: string, trackedInset: number, eventContentInsetTop?: number | null): number {
  if (os === "ios" && typeof eventContentInsetTop === "number" && Number.isFinite(eventContentInsetTop)) {
    return eventContentInsetTop;
  }
  return trackedInset;
}

/** That far from the newest, you scrolled up to read: what arrives shows as a pill instead of moving the page. */
export function isAway(fromNewestPx: number): boolean {
  return fromNewestPx > NEAR_NEWEST;
}

/**
 * A message you just sent (or sent again): a fresh pending one, not yet answered or failed. The talk store makes a new
 * one per send; what happens to it later (a note, a failure) comes on a copy that carries it.
 */
export function isNewSend(before: Pending | undefined, now: Pending | undefined): boolean {
  return now !== undefined && now !== before && now.note === null && !now.failed;
}

export interface FollowSignatureInput {
  topItemKey: string | undefined;
  latestRowKey: string | undefined;
  latestMessageId: number | undefined;
  quickReplyMessageId: number | null;
  latestProposalCount: number;
  hasStreamText: boolean;
  latestFileCount?: number;
}

/**
 * Key describing what sits at the newest edge of the conversation. Changes whenever a new message arrives (even
 * behind the live working row), a quick-reply bar or proposal card appears, attachments arrive, or streamed text begins.
 */
export function newestFollowSignature(input: FollowSignatureInput): string | null {
  if (input.topItemKey === undefined) return null;
  const base = `${input.topItemKey}|${input.latestRowKey ?? ""}|${input.latestMessageId ?? ""}|${input.quickReplyMessageId ?? ""}|${input.latestProposalCount}|${input.hasStreamText ? 1 : 0}`;
  const files = input.latestFileCount ?? 0;
  return files > 0 ? `${base}|f${files}` : base;
}

export type ScrollPhase = "scroll" | "endDrag" | "momentumEnd";

export interface PinAction {
  away: boolean;
  clearUnseen: boolean;
  scroll: { animated: boolean } | null;
  /** Number: (re)arm timer; null: clear timer; undefined: leave unchanged. */
  pinTimerMs?: number | null;
  /** Number: (re)arm timer; null: clear timer; undefined: leave unchanged. */
  keyboardTimerMs?: number | null;
  /** Present on iOS scroll events carrying a finite native contentInset.top. */
  syncedInset?: number;
}

/**
 * Pure state machine coordinating scroll-to-newest, content-height growth, keyboard transitions, and user drag
 * gestures for the inverted chat list. Keeps the bottom of the newest message visible when following while never
 * hijacking scroll after the user intentionally scrolls up.
 */
export function createPinController() {
  let away = false;
  let distance = 0;
  let observedDistance = 0;
  let dragging = false;
  let momentum = false;
  let keyboardMoving = false;
  let pinning = false;
  let pinAnimated = false;
  let pinRetries = 0;
  let hasScrollSampleSincePin = false;
  let needsPinScroll = false;
  let contentHeight = 0;

  const userScrolling = () => dragging || momentum;

  const beginPin = (animated: boolean): PinAction => {
    away = false;
    distance = 0;
    dragging = false;
    momentum = false;
    pinning = true;
    pinAnimated = animated;
    pinRetries = 0;
    hasScrollSampleSincePin = false;
    needsPinScroll = false;
    return {
      away: false,
      clearUnseen: true,
      scroll: { animated },
      pinTimerMs: animated ? PIN_ANIMATED_SETTLE_MS : PIN_SNAP_SETTLE_MS,
    };
  };

  return {
    beginPin,

    resetForRoom(): PinAction {
      contentHeight = 0;
      observedDistance = 0;
      keyboardMoving = false;
      return { ...beginPin(false), keyboardTimerMs: null };
    },

    onArrival(animated: boolean): PinAction {
      if (away || userScrolling()) return { away, clearUnseen: false, scroll: null };
      if (keyboardMoving) {
        needsPinScroll = true;
        return { away: false, clearUnseen: false, scroll: null };
      }
      if (pinning) {
        const nextAnimated = pinAnimated && animated;
        pinAnimated = nextAnimated;
        pinRetries = 0;
        hasScrollSampleSincePin = false;
        needsPinScroll = false;
        return {
          away: false,
          clearUnseen: true,
          scroll: { animated: nextAnimated },
          pinTimerMs: nextAnimated ? PIN_ANIMATED_SETTLE_MS : PIN_SNAP_SETTLE_MS,
        };
      }
      distance = 0;
      pinning = true;
      pinAnimated = animated;
      pinRetries = 0;
      hasScrollSampleSincePin = false;
      needsPinScroll = false;
      return {
        away: false,
        clearUnseen: true,
        scroll: { animated },
        pinTimerMs: animated ? PIN_ANIMATED_SETTLE_MS : PIN_SNAP_SETTLE_MS,
      };
    },

    onContentSizeChange(height: number): PinAction {
      const prev = contentHeight;
      contentHeight = height;
      if (height <= 0 || height === prev) return { away, clearUnseen: false, scroll: null };
      if (away || userScrolling()) return { away, clearUnseen: false, scroll: null };
      if (keyboardMoving) {
        if (pinning || distance > PIN_LANDED_EPSILON) needsPinScroll = true;
        return { away: false, clearUnseen: false, scroll: null };
      }
      if (pinning) {
        const keepSmooth = pinAnimated && observedDistance > NEAR_NEWEST;
        hasScrollSampleSincePin = false;
        return {
          away: false,
          clearUnseen: true,
          scroll: { animated: keepSmooth },
          pinTimerMs: keepSmooth ? PIN_ANIMATED_SETTLE_MS : PIN_SNAP_SETTLE_MS,
        };
      }
      if (prev > 0 && height > prev && distance > PIN_LANDED_EPSILON) {
        distance = 0;
        pinning = true;
        pinAnimated = false;
        pinRetries = 0;
        hasScrollSampleSincePin = false;
        return {
          away: false,
          clearUnseen: true,
          scroll: { animated: false },
          pinTimerMs: PIN_SNAP_SETTLE_MS,
        };
      }
      return { away: false, clearUnseen: false, scroll: null };
    },

    onBeginDrag(): PinAction {
      dragging = true;
      momentum = false;
      pinning = false;
      needsPinScroll = false;
      pinRetries = 0;
      return { away, clearUnseen: false, scroll: null, pinTimerMs: null };
    },

    onMomentumBegin(): PinAction {
      if (!pinning) momentum = true;
      return { away, clearUnseen: false, scroll: null };
    },

    onScroll(os: string, offsetY: number, trackedInset: number, phase: ScrollPhase, eventContentInsetTop?: number | null): PinAction {
      const inset = effectiveKeyboardInset(os, trackedInset, eventContentInsetTop);
      const syncedInset =
        os === "ios" && typeof eventContentInsetTop === "number" && Number.isFinite(eventContentInsetTop)
          ? eventContentInsetTop
          : undefined;
      const nextDistance = fromNewest(os, offsetY, inset);
      if (keyboardMoving && !userScrolling()) {
        return { away, clearUnseen: false, scroll: null, syncedInset };
      }
      if (pinning && !userScrolling()) {
        const prevObserved = observedDistance;
        observedDistance = nextDistance;
        hasScrollSampleSincePin = true;
        if (phase === "momentumEnd") {
          if (nextDistance <= PIN_LANDED_EPSILON) {
            distance = Math.max(0, nextDistance);
            away = false;
            pinning = false;
            pinRetries = 0;
            return { away: false, clearUnseen: true, scroll: null, pinTimerMs: null, syncedInset };
          }
          if (pinRetries < MAX_PIN_RETRIES) {
            pinRetries += 1;
            pinAnimated = false;
            hasScrollSampleSincePin = false;
            return { away: false, clearUnseen: true, scroll: { animated: false }, pinTimerMs: PIN_SNAP_SETTLE_MS, syncedInset };
          }
          pinning = false;
          distance = nextDistance;
          away = isAway(nextDistance);
          return { away, clearUnseen: !away, scroll: null, pinTimerMs: null, syncedInset };
        }
        if (nextDistance <= PIN_LANDED_EPSILON) {
          distance = 0;
          return { away: false, clearUnseen: true, scroll: null, syncedInset };
        }
        if (nextDistance < prevObserved - 1) {
          return { away: false, clearUnseen: false, scroll: null, pinTimerMs: PIN_ANIMATED_SETTLE_MS, syncedInset };
        }
        return { away: false, clearUnseen: false, scroll: null, syncedInset };
      }
      observedDistance = nextDistance;
      distance = nextDistance;
      away = isAway(nextDistance);
      if (phase === "endDrag") dragging = false;
      if (phase === "momentumEnd") {
        dragging = false;
        momentum = false;
      }
      return { away, clearUnseen: !away, scroll: null, syncedInset };
    },

    onPinTimeout(): PinAction {
      if (!pinning) return { away, clearUnseen: false, scroll: null };
      if (hasScrollSampleSincePin && observedDistance > PIN_LANDED_EPSILON && pinRetries < MAX_PIN_RETRIES) {
        pinRetries += 1;
        pinAnimated = false;
        hasScrollSampleSincePin = false;
        return { away: false, clearUnseen: true, scroll: { animated: false }, pinTimerMs: PIN_SNAP_SETTLE_MS };
      }
      pinning = false;
      pinRetries = 0;
      if (hasScrollSampleSincePin) {
        distance = Math.max(0, observedDistance);
        away = isAway(distance);
      } else {
        distance = 0;
        away = false;
      }
      return { away, clearUnseen: !away, scroll: null, pinTimerMs: null };
    },

    onKeyboardMoving(): PinAction {
      keyboardMoving = true;
      return { away, clearUnseen: false, scroll: null, keyboardTimerMs: KEYBOARD_HOLD_MS };
    },

    onKeyboardSettled(): PinAction {
      keyboardMoving = false;
      if (needsPinScroll && !away && !userScrolling()) {
        needsPinScroll = false;
        distance = 0;
        pinning = true;
        pinAnimated = true;
        pinRetries = 0;
        hasScrollSampleSincePin = false;
        return {
          away: false,
          clearUnseen: true,
          scroll: { animated: true },
          pinTimerMs: PIN_ANIMATED_SETTLE_MS,
          keyboardTimerMs: null,
        };
      }
      away = isAway(distance);
      return { away, clearUnseen: !away, scroll: null, keyboardTimerMs: null };
    },

    onContentInsetChange(os: string, prevInset: number, nextInset: number): PinAction {
      if (os === "ios" && pinning && !keyboardMoving && !userScrolling() && nextInset !== prevInset) {
        hasScrollSampleSincePin = false;
        return { away: false, clearUnseen: true, scroll: { animated: false }, pinTimerMs: PIN_SNAP_SETTLE_MS };
      }
      return { away, clearUnseen: false, scroll: null };
    },

    cancelPin(): PinAction {
      pinning = false;
      needsPinScroll = false;
      pinRetries = 0;
      return { away, clearUnseen: false, scroll: null, pinTimerMs: null };
    },
  };
}
