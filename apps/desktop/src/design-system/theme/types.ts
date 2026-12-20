/** Light, dark, or following the operating system appearance. */
export type Appearance = "system" | "light" | "dark";

/** Interface spacing density. */
export type Density = "compact" | "comfortable" | "spacious";

/** Corner rounding across cards, controls, and inputs. */
export type Radius = "sharp" | "balanced" | "rounded";

/** Contrast level for borders and faint text. */
export type ContrastMode = "standard" | "high";

/** How messages are framed in chat. */
export type ChatStyle = "open" | "bubbles";

/** The appearance choice carried in `/api/state` and `/api/theme` (the app reads only these fields). */
export interface ThemeChoice {
  appearance: Appearance;
  density?: Density;
  radius?: Radius;
  contrast?: ContrastMode;
  chatStyle?: ChatStyle;
  at: string | null;
}

/** The part of the `GET /api/theme` payload the app reads. */
export interface ThemePage {
  version: number;
  choice: ThemeChoice;
}

/** Partial theme update payload for `POST /api/theme`. */
export interface ThemeChange {
  appearance?: Appearance;
  density?: Density;
  radius?: Radius;
  contrast?: ContrastMode;
  chatStyle?: ChatStyle;
  preview?: boolean;
}
