import { BOT_CAST, BOT_CAST_ROLES, type BotCastMember, type BotCastRole, type BotDesignRole } from "./cast";
import { BOT_HAIRSTYLES, BOT_HAIRSTYLE_CODES, type BotHairstyle, type BotHairstyleCode } from "./styles";

export interface BotPresetResolution {
  readonly role: BotCastRole;
  readonly style: BotHairstyleCode;
}

export interface BotIconInput {
  readonly id?: string | number | null;
  readonly name?: string | null;
  readonly principal?: string | null;
  readonly lead?: boolean;
  readonly role?: BotCastRole | null;
  readonly preset?: string | null;
  readonly hairstyle?: string | null;
}

export interface ResolvedBotIcon {
  readonly role: BotCastRole;
  readonly style: BotHairstyleCode;
  readonly member: BotCastMember;
  readonly hairstyle: BotHairstyle;
}

const DESIGN_ROLE_TO_CAST: Readonly<Record<BotDesignRole, BotCastRole>> = {
  sun: "lead",
  calendar: "coder",
  travel: "scout",
  inbox: "everyday",
  bills: "guard",
};

const PRESET_TO_ROLE: Readonly<Record<string, BotCastRole>> = {
  // Cast roles
  lead: "lead",
  coder: "coder",
  scout: "scout",
  everyday: "everyday",
  guard: "guard",
  // Design/website role names
  ...DESIGN_ROLE_TO_CAST,
  // Starter teammate presets
  brief: "lead",
  renewals: "everyday",
  "auto-renewal-watcher": "everyday",
  releases: "coder",
  "stale-pr-ci-unblocker": "coder",
  "competitor-pricing-radar": "scout",
  // Legacy / generic bot preset identifiers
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

let styleByKeyCache: ReadonlyMap<string, BotHairstyleCode> | null = null;

function getStyleByKey(): ReadonlyMap<string, BotHairstyleCode> {
  if (styleByKeyCache) return styleByKeyCache;
  styleByKeyCache = new Map(
    BOT_HAIRSTYLE_CODES.flatMap((code) => {
      const style = BOT_HAIRSTYLES[code];
      return [
        [code.toLowerCase(), code],
        [style.slug.toLowerCase(), code],
        [style.name.toLowerCase(), code],
      ];
    }),
  );
  return styleByKeyCache;
}

const ROLE_WORDS: readonly [BotCastRole, RegExp][] = [
  ["coder", /\b(code|coder|coding|dev|developer|engineer|build|builder|programm\w*|software|repo|calendar)\b/i],
  ["scout", /\b(scout|research\w*|search\w*|find\w*|explor\w*|analyst|read\w*|news|travel)\b/i],
  ["guard", /\b(guard|security|secure|review\w*|approv\w*|audit\w*|compliance|safety|watch\w*|bills?)\b/i],
  ["everyday", /\b(everyday|inbox)\b/i],
];

const NON_LEAD_ROLES: readonly BotCastRole[] = ["coder", "scout", "everyday", "guard"];

/** Resolves a hairstyle code from a code (`"A1"`), slug (`"space-buns"`), or display name (`"Space buns"`). */
export function resolveHairstyleCode(input?: string | null): BotHairstyleCode | null {
  if (!input) return null;
  const normalized = input.trim().toLowerCase().replaceAll("_", "-");
  if (!normalized) return null;
  return getStyleByKey().get(normalized) ?? null;
}

/**
 * Resolves a preset identifier (cast role, design role, starter preset slug, legacy bot preset ID,
 * or combined tokens like `"B3-inbox"` / `"coder:B2"`) into a canonical role and hairstyle code.
 */
export function resolveBotPreset(preset?: string | null): BotPresetResolution | null {
  if (!preset) return null;
  const trimmed = preset.trim().toLowerCase();
  if (!trimmed) return null;

  const colonParts = trimmed.split(":");
  if (colonParts.length === 2) {
    const [first, second] = colonParts;
    const role = first ? (PRESET_TO_ROLE[first.trim()] ?? null) : null;
    const style = resolveHairstyleCode(second);
    if (role && style) return { role, style };
  }

  const assetMatch = /^([a-e][1-5])[-_]([a-z]+)(?:[-_]hands)?$/i.exec(trimmed);
  if (assetMatch) {
    const style = resolveHairstyleCode(assetMatch[1]);
    const role = assetMatch[2] ? (PRESET_TO_ROLE[assetMatch[2]] ?? null) : null;
    if (style && role) return { role, style };
  }

  const directRole = PRESET_TO_ROLE[trimmed] ?? PRESET_TO_ROLE[trimmed.replaceAll("_", "-")];
  if (directRole) {
    return { role: directRole, style: BOT_CAST[directRole].defaultStyle };
  }

  const directStyle = resolveHairstyleCode(trimmed);
  if (directStyle) {
    return { role: "everyday", style: directStyle };
  }

  return null;
}

/**
 * Deterministic cast role selection shared by Desktop and Mobile:
 * the primary assistant is always `lead`; explicit presets and role keywords map directly;
 * unknown agents hash stably to one of the four supporting roles (never `lead`).
 */
export function resolveBotRole(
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

  const preset = resolveBotPreset(agent.preset);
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

/** Resolves the full official bot character specification (role, member palette, and hairstyle). */
export function resolveBotIcon(input?: BotIconInput | null): ResolvedBotIcon {
  const preset = resolveBotPreset(input?.preset);
  const role = input?.role ?? (input ? resolveBotRole(input) : "lead");
  const explicitStyle = resolveHairstyleCode(input?.hairstyle);
  const style = explicitStyle ?? preset?.style ?? BOT_CAST[role].defaultStyle;
  return {
    role,
    style,
    member: BOT_CAST[role],
    hairstyle: BOT_HAIRSTYLES[style],
  };
}
