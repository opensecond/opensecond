/**
 * The village scenes behind the warm screens (onboarding, the first greeting, the Look tiles): a sunny Morning and a
 * twilight Evening, the same world as opensecond.ai. Drawings only; app chrome never takes these colours.
 */
export interface ScenePalette {
  skyTop: string;
  skyBottom: string;
  /** The eclipse in the sky: the disc and its crescent, and the haze around them. */
  orb: string;
  orbCrescent: string;
  orbHaze: string;
  cloud: string;
  hillFar: string;
  hillMid: string;
  hillNear: string;
  meadow: string;
  path: string;
  wall: string;
  wallSide: string;
  roofCoral: string;
  roofGold: string;
  domeBlue: string;
  domeBlueDeep: string;
  doorTeal: string;
  doorRed: string;
  doorGreen: string;
  window: string;
  tree: string;
  treeDeep: string;
  pine: string;
  trunk: string;
  lamp: string;
  flowers: string;
  /** Evening only: stars and glowing windows (Morning keeps them off). */
  star: string;
}

export const SCENE_MORNING: ScenePalette = {
  skyTop: "#8FD0FA",
  skyBottom: "#E3F1F2",
  orb: "#FFF4D6",
  orbCrescent: "#FFD98A",
  orbHaze: "#FFF6DC",
  cloud: "#FFFFFF",
  hillFar: "#AED6C7",
  hillMid: "#88C49C",
  hillNear: "#62AE78",
  meadow: "#4E9C68",
  path: "#F4DFB8",
  wall: "#FDF6EA",
  wallSide: "#F1E2C6",
  roofCoral: "#E8705D",
  roofGold: "#F0A33D",
  domeBlue: "#5B8FD6",
  domeBlueDeep: "#4675B8",
  doorTeal: "#3F7F9A",
  doorRed: "#C9604E",
  doorGreen: "#3E8A5E",
  window: "#8CC6EC",
  tree: "#4C9C68",
  treeDeep: "#3B8457",
  pine: "#5B9F86",
  trunk: "#7A5A44",
  lamp: "#FFF3C4",
  flowers: "#FFFFFF",
  star: "#FFFFFF",
};

export const SCENE_EVENING: ScenePalette = {
  skyTop: "#1E1B3A",
  skyBottom: "#6A4E86",
  orb: "#FFE3A3",
  orbCrescent: "#FFC65C",
  orbHaze: "#8A6FB0",
  cloud: "#4B3F6E",
  hillFar: "#3A3A62",
  hillMid: "#2D3354",
  hillNear: "#232A45",
  meadow: "#1B2138",
  path: "#4C4566",
  wall: "#4A4566",
  wallSide: "#3B3756",
  roofCoral: "#7A4E6E",
  roofGold: "#8A6A5A",
  domeBlue: "#3D4F8A",
  domeBlueDeep: "#2F3E72",
  doorTeal: "#2B3E5C",
  doorRed: "#5A3A52",
  doorGreen: "#2E4A48",
  window: "#FFC65C",
  tree: "#2A4A4A",
  treeDeep: "#203C3E",
  pine: "#2C4848",
  trunk: "#3A3040",
  lamp: "#FFD27A",
  flowers: "#B9A7F8",
  star: "#FFF4D6",
};

export function scenePalette(mode: "morning" | "evening"): ScenePalette {
  return mode === "evening" ? SCENE_EVENING : SCENE_MORNING;
}

/** The soft tints behind each teammate's card (onboarding's starter picks), Morning then Evening. */
export const CAST_WASH = {
  morning: { lead: "#FFF1D6", everyday: "#FFE5E1", coder: "#E0F0FC", scout: "#ECE7FC", guard: "#DFF5EA" },
  evening: { lead: "#2A2418", everyday: "#2C1E1C", coder: "#18242E", scout: "#221E30", guard: "#182822" },
} as const;
