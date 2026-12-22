import type { ChatMsg } from "@/api";

/** Minimum rightward drag (px) before swipe-to-reply claims the gesture. */
export const SWIPE_ACTIVATE_DX = 10;

/** Left screen-edge width (pt) reserved for native iOS interactive pop / Android system edge-back. */
export const SWIPE_LEFT_EDGE_GUARD = 32;

/** Horizontal drag must exceed vertical drag by this ratio so scrolling is unaffected. */
export const SWIPE_DIRECTION_RATIO = 1.5;

/** Translated message offset (px) that arms the reply trigger and haptic tick. */
export const SWIPE_TRIGGER_THRESHOLD = 52;

/** Maximum rightward translation (px) under damped resistance. */
export const SWIPE_MAX_TRANSLATE = 72;

const SWIPE_BASE_RESISTANCE = 0.85;
const SWIPE_KNEE_DRAG = 52;

/** Whether a chat message row supports swipe-right-to-reply (excludes event lines). */
export function canSwipeReplyMessage(message: Pick<ChatMsg, "event" | "text" | "files">): boolean {
  if (message.event) return false;
  return message.text.trim().length > 0 || (message.files?.length ?? 0) > 0;
}

/** Resolves the touch's starting screen X coordinate, preferring the captured touch-down X over move-time estimates. */
export function resolveSwipeStartX(
  recordedStartX: number | null,
  pageX: number | undefined,
  moveX: number,
  dx: number,
): number | undefined {
  if (recordedStartX !== null && Number.isFinite(recordedStartX)) return recordedStartX;
  if (typeof pageX === "number" && Number.isFinite(pageX)) return pageX - dx;
  if (Number.isFinite(moveX) && moveX > 0) return moveX - dx;
  return undefined;
}

/** Activates only on an intentional rightward horizontal drag away from the left screen edge. */
export function shouldActivateReplySwipe(dx: number, dy: number, startX?: number): boolean {
  if (startX !== undefined && startX < SWIPE_LEFT_EDGE_GUARD) return false;
  return dx > SWIPE_ACTIVATE_DX && Math.abs(dx) > Math.abs(dy) * SWIPE_DIRECTION_RATIO;
}

/** Converts post-grant rightward drag distance (`dx`, which PanResponder resets to 0 on grant) into a damped, clamped bubble translation. */
export function computeSwipeOffset(dx: number): number {
  if (dx <= 0) return 0;
  if (dx <= SWIPE_KNEE_DRAG) {
    return dx * SWIPE_BASE_RESISTANCE;
  }
  const baseOffset = SWIPE_KNEE_DRAG * SWIPE_BASE_RESISTANCE;
  const headroom = SWIPE_MAX_TRANSLATE - baseOffset;
  const extra = (dx - SWIPE_KNEE_DRAG) * SWIPE_BASE_RESISTANCE;
  return Math.min(SWIPE_MAX_TRANSLATE, baseOffset + (extra * headroom) / (extra + headroom));
}

/** Normalized 0..1 swipe progress toward the reply threshold. */
export function computeSwipeProgress(offset: number): number {
  if (offset <= 0) return 0;
  return Math.min(1, offset / SWIPE_TRIGGER_THRESHOLD);
}

/** True once the translated offset crosses the reply trigger threshold. */
export function isSwipeTriggered(offset: number): boolean {
  return offset >= SWIPE_TRIGGER_THRESHOLD;
}

/** Indicator opacity, scale, and horizontal slide derived from the current swipe offset. */
export function swipeIndicatorVisual(offset: number): { opacity: number; scale: number; translateX: number } {
  const progress = computeSwipeProgress(offset);
  const overshoot =
    offset > SWIPE_TRIGGER_THRESHOLD
      ? Math.min(1, (offset - SWIPE_TRIGGER_THRESHOLD) / (SWIPE_MAX_TRANSLATE - SWIPE_TRIGGER_THRESHOLD))
      : 0;
  return {
    opacity: progress,
    scale: 0.6 + 0.4 * progress + 0.08 * overshoot,
    translateX: -12 + 16 * progress,
  };
}

export interface SwipeReplyState {
  offset: number;
  armed: boolean;
  hapticFired: boolean;
}

export const INITIAL_SWIPE_REPLY_STATE: SwipeReplyState = {
  offset: 0,
  armed: false,
  hapticFired: false,
};

export interface SwipeReplyStep {
  state: SwipeReplyState;
  shouldFireHaptic: boolean;
}

/** Advances swipe gesture state and signals a haptic tick once per swipe when crossing threshold. */
export function stepSwipeReply(prev: SwipeReplyState, dx: number): SwipeReplyStep {
  const offset = computeSwipeOffset(dx);
  const armed = isSwipeTriggered(offset);
  const shouldFireHaptic = armed && !prev.hapticFired;
  return {
    state: {
      offset,
      armed,
      hapticFired: prev.hapticFired || shouldFireHaptic,
    },
    shouldFireHaptic,
  };
}

/** Resolves swipe release: reports whether reply should trigger and resets gesture state. */
export function finishSwipeReply(state: SwipeReplyState): { shouldReply: boolean; next: SwipeReplyState } {
  return {
    shouldReply: state.armed,
    next: INITIAL_SWIPE_REPLY_STATE,
  };
}
