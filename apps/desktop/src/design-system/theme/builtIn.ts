import type { ThemePage } from "./types.ts";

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
