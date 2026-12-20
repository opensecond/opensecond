import type { Appearance, ThemePage } from "./types.ts";

/** The theme choice before the server answers: follow the system appearance with the default layout. */
export const builtInTheme: ThemePage = {
  version: 3,
  choice: {
    appearance: "system",
    density: "comfortable",
    radius: "balanced",
    contrast: "standard",
    chatStyle: "open",
    at: null,
  },
};

/** Goal ring and dot colours by rank (1..7): the cast first (Coder, Lead, Everyday, Guard, Scout), deep in the Morning and bright in the Evening. */
export const GOAL_COLORS = {
  light: ["#3F8FDB", "#F08A3C", "#DD5A4C", "#36A97A", "#7F69DE", "#A87400", "#00837C"],
  dark: ["#7CC4F8", "#FFB84D", "#FF8D7A", "#7FD9AE", "#B9A7F8", "#FFD60A", "#63E6E2"],
} as const;

/** What each appearance is called: the Morning (light), the Evening (dark), or following the sun (the system setting). */
export const APPEARANCE_LABELS: Readonly<Record<Appearance, string>> = {
  light: "Morning",
  dark: "Evening",
  system: "Follow the sun",
};

/** Where this device keeps the last appearance someone picked, so the app opens in it before the server answers. */
export const APPEARANCE_STORAGE_KEY = "opensecond:appearance";

/** The appearance saved on this device, or `null` when none was picked (or storage is blocked). */
export function readSavedAppearance(): Appearance | null {
  try {
    if (typeof localStorage === "undefined") return null;
    const raw = localStorage.getItem(APPEARANCE_STORAGE_KEY);
    return raw === "light" || raw === "dark" || raw === "system" ? raw : null;
  } catch {
    return null;
  }
}

/** Keeps an appearance on this device; a blocked storage keeps it for this session only. */
export function saveAppearance(appearance: Appearance): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(APPEARANCE_STORAGE_KEY, appearance);
  } catch {
    // Restricted storage: the choice lasts this session.
  }
}
