import {
  BOT_BODY_GRADIENT_GEOMETRY,
  BOT_BODY_PATH,
  BOT_BODY_RADIUS,
  BOT_CAST,
  BOT_CAST_ROLES,
  BOT_FACE_INK,
  BOT_FACE_SPARK,
  BOT_VIEW_BOX,
  botGradients,
  mixHex,
  type BotCastMember,
  type BotCastRole,
  type BotDesignRole,
  type BotGradientStops,
} from "./cast";
import type { BotHairstyle, BotHairstyleCode, BotHairstyleRow } from "./styles";

export {
  BOT_BODY_GRADIENT_GEOMETRY,
  BOT_BODY_PATH,
  BOT_BODY_RADIUS,
  BOT_CAST,
  BOT_CAST_ROLES,
  BOT_FACE_INK,
  BOT_FACE_SPARK,
  BOT_VIEW_BOX,
  botGradients,
  mixHex,
  type BotCastMember,
  type BotCastRole,
  type BotDesignRole,
  type BotGradientStops,
  type BotHairstyle,
  type BotHairstyleCode,
  type BotHairstyleRow,
};

export interface CoreBotPresetResolution {
  readonly role: BotCastRole;
  readonly style: BotHairstyleCode;
}

export interface CoreBotIconInput {
  readonly id?: string | number | null;
  readonly name?: string | null;
  readonly principal?: string | null;
  readonly lead?: boolean;
  readonly role?: BotCastRole | null;
  readonly preset?: string | null;
  readonly hairstyle?: BotHairstyle | BotHairstyleCode | null;
}

export interface ResolvedCoreBotIcon {
  readonly role: BotCastRole;
  readonly style: BotHairstyleCode;
  readonly member: BotCastMember;
  readonly hairstyle: BotHairstyle;
}

export const SIGNATURE_HAIRSTYLE_BY_CODE: Readonly<Partial<Record<BotHairstyleCode, BotHairstyle>>> = {
  A1: {
    code: "A1",
    slug: "bedhead",
    name: "Bedhead",
    row: "tufts",
    path: "M-11 -29 Q-23 -48 -10 -41 L-6 -38 C-10 -54 0 -55 2 -40 C14 -53 16 -44 8 -30Z",
    center: { x: 0, y: -7.8 },
  },
  A2: {
    code: "A2",
    slug: "swoop",
    name: "Swoop",
    row: "tufts",
    path: "M-15 -29 Q-18 -41 -4 -44 Q12 -46 16 -51 C20 -57 23 -39 8 -33 L2 -30Z",
    center: { x: 0, y: -8.6 },
  },
  B3: {
    code: "B3",
    slug: "space-buns",
    name: "Space buns",
    row: "haircuts",
    path: "M-34 -30a11 11 0 1 0 22 0a11 11 0 1 0 -22 0ZM12 -30a11 11 0 1 0 22 0a11 11 0 1 0 -22 0Z",
    center: { x: 0, y: -3 },
  },
  C5: {
    code: "C5",
    slug: "wisp",
    name: "Wisp",
    row: "airy",
    path: "M-20 -35 C-7 -48 12 -53 27 -45 C34 -40 20 -44 13 -40 C26 -41 31 -36 31 -33 Q15 -41 -20 -35Z",
    center: { x: 0, y: -6.9 },
  },
  D4: {
    code: "D4",
    slug: "sprout",
    name: "Sprout",
    row: "nature",
    path: "M-2 -28 Q-1 -52 20 -52 C22 -41 13 -35 3 -35 L3 -27 Z M1 -30 Q-18 -30 -19 -45 Q-2 -46 1 -30Z",
    center: { x: 0, y: -8.5 },
  },
};

/** The five signature hairstyles for the cast roles (`A1`, `A2`, `C5`, `B3`, `D4`). */
export const SIGNATURE_HAIRSTYLES: Readonly<Record<BotCastRole, BotHairstyle>> = {
  lead: SIGNATURE_HAIRSTYLE_BY_CODE.A1!,
  coder: SIGNATURE_HAIRSTYLE_BY_CODE.A2!,
  scout: SIGNATURE_HAIRSTYLE_BY_CODE.C5!,
  everyday: SIGNATURE_HAIRSTYLE_BY_CODE.B3!,
  guard: SIGNATURE_HAIRSTYLE_BY_CODE.D4!,
};

const PRESET_TO_ROLE: Readonly<Record<string, BotCastRole>> = {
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
  brief: "lead",
  renewals: "everyday",
  "auto-renewal-watcher": "everyday",
  releases: "coder",
  "stale-pr-ci-unblocker": "coder",
  "competitor-pricing-radar": "scout",
  default: "lead",
  main: "lead",
  assistant: "lead",
  bot: "lead",
  robot: "lead",
  orb: "lead",
  eclipse: "lead",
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

const ROLE_WORDS: readonly [BotCastRole, RegExp][] = [
  ["coder", /\b(code|coder|coding|dev|developer|engineer|build|builder|programm\w*|software|repo|calendar)\b/i],
  ["scout", /\b(scout|research\w*|search\w*|find\w*|explor\w*|analyst|read\w*|news|travel)\b/i],
  ["guard", /\b(guard|security|secure|review\w*|approv\w*|audit\w*|compliance|safety|watch\w*|bills?)\b/i],
  ["everyday", /\b(everyday|inbox)\b/i],
];

const NON_LEAD_ROLES: readonly BotCastRole[] = ["coder", "scout", "everyday", "guard"];

/** Lean preset resolver backed by the five signature roles and legacy/starter preset IDs. */
export function resolveCoreBotPreset(preset?: string | null): CoreBotPresetResolution | null {
  if (!preset) return null;
  const trimmed = preset.trim().toLowerCase();
  if (!trimmed) return null;

  const directRole = PRESET_TO_ROLE[trimmed] ?? PRESET_TO_ROLE[trimmed.replaceAll("_", "-")];
  if (directRole) {
    return { role: directRole, style: BOT_CAST[directRole].defaultStyle };
  }

  return null;
}

/** Deterministic cast role selection without pulling in the full 25-style catalog. */
export function resolveCoreBotRole(
  agent:
    | {
        readonly id?: string | number | null;
        readonly name?: string | null;
        readonly principal?: string | null;
        readonly lead?: boolean;
        readonly preset?: string | null;
      }
    | null
    | undefined,
): BotCastRole {
  if (!agent) return "lead";
  if (agent.lead === true || agent.id === "main" || agent.principal === "owner") return "lead";

  const preset = resolveCoreBotPreset(agent.preset);
  if (preset) return preset.role === "lead" ? "scout" : preset.role;

  const words = `${agent.name ?? ""} ${typeof agent.id === "string" ? agent.id.replace(/[-_]/g, " ") : ""}`;
  for (const [role, pattern] of ROLE_WORDS) {
    if (pattern.test(words)) return role;
  }

  const exactCandidates = [typeof agent.id === "string" ? agent.id : "", agent.name ?? ""];
  for (const raw of exactCandidates) {
    const k = raw.trim().toLowerCase();
    const named = BOT_CAST_ROLES.find((r) => r === k || BOT_CAST[r].label.toLowerCase() === k);
    if (named && named !== "lead") return named;
  }

  const key = String(agent.id ?? agent.name ?? "");
  if (key === "") return "everyday";

  let hash = 0;
  for (const ch of key) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  return NON_LEAD_ROLES[hash % NON_LEAD_ROLES.length]!;
}

/**
 * Resolves a cast icon using only the five signature styles unless a full `BotHairstyle` object is provided directly.
 * Keeps entry bundles lean when the full 25-style picker is loaded lazily.
 */
export function resolveCoreBotIcon(input?: CoreBotIconInput | null): ResolvedCoreBotIcon {
  const preset = resolveCoreBotPreset(input?.preset);
  const role = input?.role ?? (input ? resolveCoreBotRole(input) : "lead");
  const supplied = input?.hairstyle;
  if (supplied && typeof supplied === "object") {
    return {
      role,
      style: supplied.code,
      member: BOT_CAST[role],
      hairstyle: supplied,
    };
  }
  const styleFromCode = supplied ? SIGNATURE_HAIRSTYLE_BY_CODE[supplied] : undefined;
  const hairstyle = styleFromCode ?? (preset ? SIGNATURE_HAIRSTYLE_BY_CODE[preset.style] : undefined) ?? SIGNATURE_HAIRSTYLES[role];
  return {
    role,
    style: hairstyle.code,
    member: BOT_CAST[role],
    hairstyle,
  };
}
