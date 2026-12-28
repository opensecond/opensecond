export type FontWeight = "400" | "500" | "600" | "700";

export interface TypographyStyle {
  readonly fontSize: number;
  readonly lineHeight: number;
  readonly fontWeight: FontWeight;
  readonly letterSpacing: number;
}

export type TypographyRole = "micro" | "caption" | "body" | "bodyStrong" | "title" | "heading";

export const TYPOGRAPHY: Readonly<Record<TypographyRole, TypographyStyle>> = Object.freeze({
  micro: Object.freeze({ fontSize: 11, lineHeight: 14, fontWeight: "500", letterSpacing: 0.2 }),
  caption: Object.freeze({ fontSize: 12, lineHeight: 16, fontWeight: "400", letterSpacing: 0.1 }),
  body: Object.freeze({ fontSize: 14, lineHeight: 21, fontWeight: "400", letterSpacing: 0 }),
  bodyStrong: Object.freeze({ fontSize: 14, lineHeight: 21, fontWeight: "600", letterSpacing: 0 }),
  title: Object.freeze({ fontSize: 16, lineHeight: 22, fontWeight: "600", letterSpacing: -0.1 }),
  heading: Object.freeze({ fontSize: 20, lineHeight: 28, fontWeight: "700", letterSpacing: -0.3 }),
});
