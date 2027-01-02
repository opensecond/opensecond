/**
 * Lightweight Core palette for the five cast roles.
 * Zero SVG hair paths, zero motion rig, and zero `@opensecond/ext-agents` imports so Entry JS stays lean.
 */
export type TeammateRole = "lead" | "coder" | "scout" | "everyday" | "guard";

export interface TeammateCastPalette {
  readonly label: string;
  readonly disc: string;
  readonly deep: string;
  readonly hint: string;
}

export const TEAMMATE_ROLES: readonly TeammateRole[] = ["lead", "coder", "scout", "everyday", "guard"];

export const TEAMMATE_CAST: Readonly<Record<TeammateRole, TeammateCastPalette>> = {
  lead: { label: "Lead", disc: "#FFB84D", deep: "#F08A3C", hint: "#FFF3D6" },
  coder: { label: "Coder", disc: "#7CC4F8", deep: "#3F8FDB", hint: "#E6F4FE" },
  scout: { label: "Scout", disc: "#B9A7F8", deep: "#7F69DE", hint: "#F1ECFE" },
  everyday: { label: "Everyday", disc: "#FF8D7A", deep: "#DD5A4C", hint: "#FFEAE6" },
  guard: { label: "Guard", disc: "#7FD9AE", deep: "#36A97A", hint: "#E4F7EE" },
};

const NON_LEAD_ROLES: readonly TeammateRole[] = ["coder", "scout", "everyday", "guard"];

const ROLE_ALIASES: Readonly<Record<string, TeammateRole>> = {
  main: "lead",
  lead: "lead",
  chief: "lead",
  orchestrator: "lead",
  owner: "lead",
  coder: "coder",
  code: "coder",
  dev: "coder",
  developer: "coder",
  engineer: "coder",
  builder: "coder",
  scout: "scout",
  research: "scout",
  researcher: "scout",
  analyst: "scout",
  everyday: "everyday",
  home: "everyday",
  life: "everyday",
  admin: "everyday",
  guard: "guard",
  security: "guard",
  privacy: "guard",
  ops: "guard",
  sentinel: "guard",
};

function hashString(input: string): number {
  let h = 2166136261;
  for (let i = 0; i < input.length; i += 1) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

/** Deterministic role resolution for any agent id/name/preset without loading bot-icons. */
export function resolveBotRole(
  agent: { id: string; name?: string | null; principal?: string | null; preset?: string | null } | null | undefined,
): TeammateRole {
  if (!agent) return "lead";
  const id = agent.id.trim().toLowerCase();
  if (id === "main" || id === "lead" || agent.principal === "owner") return "lead";
  const preset = agent.preset?.trim().toLowerCase();
  if (preset) {
    const base = preset.split(":")[0] ?? preset;
    if (base in ROLE_ALIASES) return ROLE_ALIASES[base]!;
  }
  if (id in ROLE_ALIASES) return ROLE_ALIASES[id]!;
  const name = agent.name?.trim().toLowerCase();
  if (name) {
    if (name in ROLE_ALIASES) return ROLE_ALIASES[name]!;
    for (const token of name.split(/[\s_-]+/)) {
      if (token in ROLE_ALIASES) return ROLE_ALIASES[token]!;
    }
  }
  for (const token of id.split(/[\s_-]+/)) {
    if (token in ROLE_ALIASES) return ROLE_ALIASES[token]!;
  }
  const seed = id || name || "agent";
  return NON_LEAD_ROLES[hashString(seed) % NON_LEAD_ROLES.length] ?? "coder";
}
