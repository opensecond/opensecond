export const MOTION_DURATION_MS = Object.freeze({
  instant: 0,
  fast: 120,
  normal: 200,
  slow: 320,
} as const);

export const MOTION_EASING = Object.freeze({
  standard: "cubic-bezier(0.4, 0, 0.2, 1)",
  decelerate: "cubic-bezier(0.22, 1, 0.36, 1)",
  accelerate: "cubic-bezier(0.4, 0, 1, 1)",
} as const);

export type MotionDurationToken = keyof typeof MOTION_DURATION_MS;
export type MotionEasingToken = keyof typeof MOTION_EASING;
