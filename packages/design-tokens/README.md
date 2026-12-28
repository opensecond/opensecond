# @opensecond/design-tokens

Pure Layer 0 semantic design tokens aligned with OpenSecond's Morning (light) and Evening (dark) palettes.

## Purity

- Zero runtime `dependencies`
- Zero `@opensecond/*` imports
- Zero DOM, React, React Native, Expo, Electron, or Node built-in imports

## Exports

- `.` — barrel re-exporting all token modules and types
- `./colors` — `ThemeMode`, `SemanticColors`, `LIGHT_COLORS`, `DARK_COLORS`, `getSemanticColors`
- `./spacing` — `SPACING`, `RADII`, `SpacingToken`, `RadiusToken`
- `./typography` — `FontWeight`, `TypographyStyle`, `TypographyRole`, `TYPOGRAPHY`
- `./motion` — `MOTION_DURATION_MS`, `MOTION_EASING`, `MotionDurationToken`, `MotionEasingToken`
