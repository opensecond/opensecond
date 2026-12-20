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

/** Categorical goal ring/dot colors by goal rank (1..7). */
export const GOAL_COLORS = {
  light: ["#B45A00", "#21803A", "#8E3FBF", "#1F72A8", "#C8203F", "#8A6A00", "#00837C"],
  dark: ["#FF9F0A", "#30D158", "#BF5AF2", "#64D2FF", "#FF375F", "#FFD60A", "#63E6E2"],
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
