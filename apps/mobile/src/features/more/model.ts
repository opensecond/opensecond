/** The Profile page's line under your name: your Spaces, read as a list ("Personal and Northstar"); null with none. */
export function spacesLine(names: readonly string[]): string | null {
  if (names.length === 0) return null;
  if (names.length === 1) return names[0]!;
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** How the home computer stands, from what the phone knows: no internet, slow connection, polls failing, a first answer still awaited, or online. */
export type HomeState = "online" | "offline" | "connecting" | "reconnecting" | "noInternet";

export function homeState(offline: boolean, answered: boolean, noInternet = false, slowConnecting = false): HomeState {
  if (noInternet) return "noInternet";
  if (slowConnecting) return "reconnecting";
  if (offline) return "offline";
  return answered ? "online" : "connecting";
}

/** The floating capsule's words: the home computer's name (or "Your computer") and how it stands. */
export function homeLabel(name: string | null, state: HomeState): string {
  if (state === "noInternet") return "No internet";
  if (state === "reconnecting") return `${name?.trim() || "Your computer"} · slow connection`;
  return `${name?.trim() || "Your computer"} · ${state}`;
}

/** The Morning/Evening switch's two lights, as prefs keep them, and which one shows now. */
export const DAY_LIGHTS = [
  { light: "morning", label: "Morning", scheme: "light" },
  { light: "evening", label: "Evening", scheme: "dark" },
] as const;

/** The scene's colours for a light: a blue sky and the sun in the Morning, a dusk violet sky, stars and the moon in the Evening. */
export interface SceneInk {
  sky: readonly [string, string, string];
  halo: string;
  orb: string;
  crescent: string;
  cloud: string;
  hills: readonly [string, string, string];
  tree: string;
  trunk: string;
  wall: string;
  wallShade: string;
  roof: string;
  door: string;
  window: string;
  stars: boolean;
  lit: boolean;
}

export function sceneInk(evening: boolean): SceneInk {
  return evening
    ? {
        sky: ["#1C2154", "#5B4587", "#B877AD"],
        halo: "#8F7CC4",
        orb: "#453A76",
        crescent: "#FFD98C",
        cloud: "#8570AD",
        hills: ["#544B88", "#3A3D74", "#2A315C"],
        tree: "#2F4668",
        trunk: "#4B447C",
        wall: "#5C5490",
        wallShade: "#4B447C",
        roof: "#3B2F64",
        door: "#2B2650",
        window: "#FFD27A",
        stars: true,
        lit: true,
      }
    : {
        sky: ["#8FD0FB", "#CDEAF8", "#FFE9CB"],
        halo: "#FFF5D6",
        orb: "#FFF6D8",
        crescent: "#FFD88A",
        cloud: "#FFFFFF",
        hills: ["#ABD3C8", "#86C198", "#5FAB78"],
        tree: "#4A9A68",
        trunk: "#F1E4CB",
        wall: "#FFF8EA",
        wallShade: "#F1E4CB",
        roof: "#E8705A",
        door: "#3F7F9C",
        window: "#8FC9EC",
        stars: false,
        lit: false,
      };
}
