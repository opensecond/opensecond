/** Left screen-edge width (pt) matching `SWIPE_LEFT_EDGE_GUARD` in chat swipe-to-reply. */
export const EDGE_SWIPE_WIDTH = 32;

/** Minimum horizontal drag (pt) before edge swipe-back claims the gesture. */
export const EDGE_SWIPE_ACTIVATE_DX = 10;

/** Horizontal movement must exceed vertical movement by this factor so vertical scrolling wins. */
export const EDGE_SWIPE_DIRECTION_RATIO = 1.5;

/** Fraction of screen width dragged past which releasing commits the back navigation. */
export const EDGE_SWIPE_COMMIT_RATIO = 0.35;

/** Horizontal release velocity (pt/ms) above which a quick flick commits the back navigation. */
export const EDGE_SWIPE_COMMIT_VX = 0.5;

/**
 * Resolves the touch's starting screen X coordinate, preferring the captured touch-down X
 * over move-time estimates (PanResponder leaves `gesture.x0` at 0 until grant).
 */
export function resolveEdgeSwipeStartX(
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

/** True only for an intentional horizontal back drag beginning inside the leading screen edge. */
export function shouldActivateEdgeSwipe(input: {
  dx: number;
  dy: number;
  startX: number | undefined;
  screenWidth: number;
  isRtl?: boolean;
  leadingInset?: number;
}): boolean {
  const { dx, dy, startX, screenWidth, isRtl = false, leadingInset = 0 } = input;
  if (startX === undefined || !Number.isFinite(startX) || !Number.isFinite(screenWidth) || screenWidth <= 0) {
    return false;
  }
  const safeInset = typeof leadingInset === "number" && Number.isFinite(leadingInset) && leadingInset > 0 ? leadingInset : 0;
  const edgeWidth = EDGE_SWIPE_WIDTH + safeInset;
  const inEdge = isRtl ? startX > screenWidth - edgeWidth : startX < edgeWidth;
  if (!inEdge) return false;
  const directionalDx = isRtl ? -dx : dx;
  return directionalDx > EDGE_SWIPE_ACTIVATE_DX && Math.abs(dx) > Math.abs(dy) * EDGE_SWIPE_DIRECTION_RATIO;
}

/** Clamps a back-drag translation to `[0, screenWidth]` in LTR (or `[-screenWidth, 0]` in RTL). */
export function clampEdgeSwipeOffset(dx: number, screenWidth: number, isRtl = false): number {
  const width = Number.isFinite(screenWidth) && screenWidth > 0 ? screenWidth : 0;
  if (!Number.isFinite(dx) || width === 0) return 0;
  const clamped = isRtl ? Math.min(0, Math.max(-width, dx)) : Math.max(0, Math.min(width, dx));
  return clamped === 0 ? 0 : clamped;
}

/** True when releasing the drag should complete back navigation instead of snapping back. */
export function shouldCommitEdgeSwipe(input: { offset: number; vx: number; screenWidth: number; isRtl?: boolean }): boolean {
  const { offset, vx, screenWidth, isRtl = false } = input;
  if (!Number.isFinite(screenWidth) || screenWidth <= 0) return false;
  const progress = isRtl ? -offset : offset;
  const speed = isRtl ? -vx : vx;
  return progress > screenWidth * EDGE_SWIPE_COMMIT_RATIO || speed > EDGE_SWIPE_COMMIT_VX;
}
