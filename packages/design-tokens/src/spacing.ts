export const SPACING = Object.freeze({
  none: 0,
  xxs: 2,
  xs: 4,
  sm: 8,
  md: 12,
  lg: 16,
  xl: 24,
  xxl: 32,
} as const);

export const RADII = Object.freeze({
  none: 0,
  xs: 4,
  sm: 6,
  md: 10,
  lg: 14,
  xl: 20,
  full: 9999,
} as const);

export type SpacingToken = keyof typeof SPACING;
export type RadiusToken = keyof typeof RADII;
