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

export type SceneMode = "morning" | "evening";

export function scenePalette(mode: SceneMode): ScenePalette {
  return mode === "evening" ? SCENE_EVENING : SCENE_MORNING;
}

/** The soft tints behind each teammate's card (onboarding's starter picks), Morning then Evening. */
export const CAST_WASH = {
  morning: { lead: "#FFF1D6", everyday: "#FFE5E1", coder: "#E0F0FC", scout: "#ECE7FC", guard: "#DFF5EA" },
  evening: { lead: "#2A2418", everyday: "#2C1E1C", coder: "#18242E", scout: "#221E30", guard: "#182822" },
} as const;

/**
 * The ridge village behind the Lead's greeting (`VillageStrip`), as the `--p-*` values its drawing reads: sunlit in the
 * Morning; twilight, lit windows and stars in the Evening. The same values as the approved W1 frames.
 */
export const VILLAGE_STRIP: Readonly<Record<SceneMode, Readonly<Record<`--p-${string}`, string>>>> = {
  morning: {
    "--p-sun": "#FFF6D8",
    "--p-moon": "#FFD88A",
    "--p-halo": "#FFF5D6",
    "--p-cloud": "#FFFFFF",
    "--p-far": "#ABD3C8",
    "--p-mid": "#86C198",
    "--p-near": "#5FAB78",
    "--p-front": "#4C9968",
    "--p-tree": "#4A9A68",
    "--p-treed": "#3B8557",
    "--p-tree2": "#6DB583",
    "--p-tree2d": "#58A171",
    "--p-pine": "#5F9F88",
    "--p-trunk": "#8A6A4C",
    "--p-wall": "#FFF8EA",
    "--p-walld": "#F1E4CB",
    "--p-trim": "#FFFFFF",
    "--p-win": "#8FC9EC",
    "--p-glow": "rgba(255, 196, 102, 0)",
    "--p-brick": "#C9826A",
    "--p-roofa": "#E8705A",
    "--p-roofad": "#CF5A45",
    "--p-roofb": "#5A8FD0",
    "--p-roofbd": "#4678B8",
    "--p-roofc": "#E9A13B",
    "--p-door1": "#3F7F9C",
    "--p-door2": "#C65F4B",
    "--p-door3": "#4A8A63",
    "--p-post": "#5D5244",
    "--p-lamp": "#FFF3D6",
    "--p-flower": "#FFFFFF",
    "--p-star": "rgba(255, 255, 255, 0)",
  },
  evening: {
    "--p-sun": "#4A3C74",
    "--p-moon": "#FFF0CF",
    "--p-halo": "#9479B8",
    "--p-cloud": "#8D6EA2",
    "--p-far": "#554B82",
    "--p-mid": "#3A3D72",
    "--p-near": "#2A3159",
    "--p-front": "#1F264B",
    "--p-tree": "#2F4668",
    "--p-treed": "#243655",
    "--p-tree2": "#3D4A78",
    "--p-tree2d": "#2F3A62",
    "--p-pine": "#333A6A",
    "--p-trunk": "#262244",
    "--p-wall": "#5C5488",
    "--p-walld": "#4B4476",
    "--p-trim": "#8278AE",
    "--p-win": "#FFD27A",
    "--p-glow": "rgba(255, 196, 102, 0.22)",
    "--p-brick": "#463D6B",
    "--p-roofa": "#3B2F5E",
    "--p-roofad": "#302650",
    "--p-roofb": "#2E3465",
    "--p-roofbd": "#252A55",
    "--p-roofc": "#4A3560",
    "--p-door1": "#2B2650",
    "--p-door2": "#33285A",
    "--p-door3": "#262C58",
    "--p-post": "#1B1F3E",
    "--p-lamp": "#FFDF9A",
    "--p-flower": "#8F86C9",
    "--p-star": "#FFFFFF",
  },
};

/** The banner's wash behind the village, left to right: warm paper into sky by day, dusk into violet by night. */
export const GREETING_WASH: Readonly<Record<SceneMode, string>> = {
  morning: "linear-gradient(96deg, #FFF4DC 0%, #E9F3F6 44%, #A9DAFB 100%)",
  evening: "linear-gradient(96deg, #232038 0%, #3A2F5E 42%, #6A4A82 100%)",
};

/** The greeting's ink on that wash: its line, and the quieter line under it. */
export const GREETING_INK: Readonly<Record<SceneMode, { ink: string; sub: string }>> = {
  morning: { ink: "#1B1712", sub: "#4D463C" },
  evening: { ink: "#F5F2EC", sub: "rgba(245, 242, 236, 0.82)" },
};

/** The village's colours as inline CSS custom properties. */
export function villageStripVars(mode: SceneMode): Record<string, string> {
  return { ...VILLAGE_STRIP[mode] };
}
