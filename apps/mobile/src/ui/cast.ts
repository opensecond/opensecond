import type { CastRole } from "@/theme/warm";

/**
 * The cast as opensecond.ai draws it: small characters cut from the mark's disc and its crescent. Where the crescent
 * sits makes the character; its colour says which teammate it is. A face is decoration: the name beside it says the same.
 */

/** The crescent, in the disc's own frame (r = 35 around the origin). */
export const CRESCENT = "M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z";

/** Where each member's crescents sit, drawn behind the disc: the lead's one sun-cut, the scout's two ears, and so on. */
export const CAST_PARTS: Readonly<Record<CastRole, readonly string[]>> = {
  lead: ["rotate(-6)"],
  scout: ["rotate(-132) translate(12 0) scale(.64)", "rotate(-48) translate(12 0) scale(.64)"],
  coder: ["rotate(180) translate(8 0) scale(.72)", "translate(8 0) scale(.72)"],
  guard: ["rotate(-90) translate(-6 0)"],
  everyday: ["rotate(-78) translate(-4 0)"],
};

/** What a face shows: at rest, at work, waiting on you (a sun dot beside it), or asleep (its eyes shut). */
export type CastState = "idle" | "working" | "waiting" | "sleep";

/** The words a role is known by, first match wins; anything else is an everyday teammate. */
const ROLE_WORDS: readonly [CastRole, RegExp][] = [
  ["coder", /\b(code|coder|coding|dev|developer|engineer|build|builder|programm\w*|software|repo)\b/i],
  ["scout", /\b(scout|research\w*|search\w*|find\w*|explor\w*|analyst|read\w*|news)\b/i],
  ["guard", /\b(guard|security|secure|review\w*|approv\w*|audit\w*|compliance|safety|watch\w*)\b/i],
];

/**
 * Which member of the cast a teammate is drawn as: your own assistant is always the lead; the others by the words in
 * their name or slug, and failing that by a stable pick from their id so each keeps one face across launches.
 */
export function castRoleFor(teammate: { id?: string | number | null; name?: string | null; lead?: boolean }): CastRole {
  if (teammate.lead) return "lead";
  const words = `${teammate.name ?? ""} ${typeof teammate.id === "string" ? teammate.id.replace(/[-_]/g, " ") : ""}`;
  for (const [role, pattern] of ROLE_WORDS) if (pattern.test(words)) return role;
  const key = String(teammate.id ?? teammate.name ?? "");
  if (key === "") return "everyday";
  const others: readonly CastRole[] = ["coder", "scout", "everyday", "guard"];
  let hash = 0;
  for (const ch of key) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  return others[hash % others.length]!;
}

/** A face's words for screen readers: its name and what it is doing. */
export function castLabel(name: string, state: CastState): string {
  switch (state) {
    case "working":
      return `${name}, working`;
    case "waiting":
      return `${name}, waiting on you`;
    case "sleep":
      return `${name}, asleep`;
    default:
      return name;
  }
}
