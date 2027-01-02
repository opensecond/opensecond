import type { CastRole } from "@/theme/warm";

/** The moon crescent, kept for the Morning/Evening sky scene. */
export const CRESCENT = "M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z";

/** Standard unit square for scene avatar placement. */
export const FACE_SIDE = 108;

/** Neutral silhouette centers for Core scene placement. */
export const CAST_MIDDLE: Readonly<Record<CastRole, { x: number; y: number }>> = {
  lead: { x: 0, y: 0 },
  coder: { x: 0, y: 0 },
  scout: { x: 0, y: 0 },
  everyday: { x: 0, y: 0 },
  guard: { x: 0, y: 0 },
};

/** Where to place an avatar of `size` so its center lands on `(x, y)`. */
export function facePlacement(role: CastRole, size: number, x: number, y: number): { left: number; top: number } {
  const unit = size / FACE_SIDE;
  const middle = CAST_MIDDLE[role];
  return { left: x + middle.x * unit - size / 2, top: y + middle.y * unit - size / 2 };
}

/** What an avatar shows: at rest, at work, waiting on you, pleased, or asleep. */
export type CastState = "idle" | "working" | "waiting" | "happy" | "sleep";

const PRESET_TO_ROLE: Readonly<Record<string, CastRole>> = {
  lead: "lead",
  coder: "coder",
  scout: "scout",
  everyday: "everyday",
  guard: "guard",
  sun: "lead",
  calendar: "coder",
  travel: "scout",
  inbox: "everyday",
  bills: "guard",
  default: "lead",
  main: "lead",
  assistant: "lead",
  owner: "lead",
  dev: "coder",
  developer: "coder",
  engineer: "coder",
  builder: "coder",
  research: "scout",
  analyst: "scout",
  search: "scout",
  security: "guard",
  audit: "guard",
  review: "guard",
  privacy: "guard",
  compliance: "guard",
  ops: "everyday",
  support: "everyday",
  helper: "everyday",
  general: "everyday",
};

const ROLE_WORDS: readonly (readonly [CastRole, RegExp])[] = [
  ["coder", /\b(code|coder|coding|dev|developer|engineer|build|builder|programm\w*|software|repo|calendar)\b/i],
  ["scout", /\b(scout|research\w*|search\w*|find\w*|explor\w*|analyst|read\w*|news|travel)\b/i],
  ["guard", /\b(guard|security|secure|review\w*|approv\w*|audit\w*|compliance|safety|watch\w*|bills?)\b/i],
  ["everyday", /\b(everyday|inbox)\b/i],
];

const NON_LEAD_ROLES: readonly CastRole[] = ["coder", "scout", "everyday", "guard"];

/** Deterministic accent role selection for Core UI (zero bot-icon package dependency). */
export function castRoleFor(teammate?: {
  id?: string | number | null;
  name?: string | null;
  lead?: boolean;
  preset?: string | null;
  principal?: string | null;
}): CastRole {
  if (!teammate) return "lead";
  if (teammate.lead === true || teammate.id === "main" || teammate.principal === "owner") return "lead";
  if (teammate.preset) {
    const key = teammate.preset.trim().toLowerCase().replaceAll("_", "-");
    const mapped = PRESET_TO_ROLE[key];
    if (mapped) return mapped === "lead" ? "scout" : mapped;
  }
  const words = `${teammate.name ?? ""} ${typeof teammate.id === "string" ? teammate.id.replace(/[-_]/g, " ") : ""}`;
  for (const [role, pattern] of ROLE_WORDS) {
    if (pattern.test(words)) return role;
  }
  const key = String(teammate.id ?? teammate.name ?? "");
  if (key === "") return "everyday";
  let hash = 0;
  for (const ch of key) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  return NON_LEAD_ROLES[hash % NON_LEAD_ROLES.length]!;
}

/** Deterministic role + look key for Core group avatar deduplication without bot-icon imports. */
export function resolveCoreLookKey(teammate: {
  id?: string | number | null;
  name?: string | null;
  lead?: boolean;
  preset?: string | null;
}): { readonly role: CastRole; readonly lookKey: string } {
  const role = castRoleFor(teammate);
  return { role, lookKey: role };
}

/** Spoken label for an avatar: its name and what it is doing. */
export function castLabel(name: string, state: CastState): string {
  switch (state) {
    case "working":
      return `${name}, working`;
    case "waiting":
      return `${name}, waiting on you`;
    case "happy":
      return `${name}, done`;
    case "sleep":
      return `${name}, asleep`;
    default:
      return name;
  }
}

const AVATAR_TILE_BG: Readonly<Record<"light" | "dark", Readonly<Record<CastRole, string>>>> = {
  light: {
    lead: "#FBEBCF",
    coder: "#DCEBF7",
    scout: "#E9E3FB",
    everyday: "#FBE1DC",
    guard: "#DCF3E7",
  },
  dark: {
    lead: "#2A2012",
    coder: "#17242F",
    scout: "#211C33",
    everyday: "#301B18",
    guard: "#152820",
  },
};

/** Soft rounded-square backdrop tint behind an avatar badge. */
export function avatarTileBg(role: CastRole, scheme: "light" | "dark"): string {
  return AVATAR_TILE_BG[scheme][role];
}
