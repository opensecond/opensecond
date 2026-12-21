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

/**
 * The side of the square a face is drawn in, in the disc's units: it holds the widest character (the coder, 107 across)
 * whole. A native canvas cuts off whatever is drawn past its edge, so every crescent has to end inside this.
 */
export const FACE_SIDE = 108;

/**
 * The middle of each member's whole silhouette, crescents and all, from its disc's centre. Each is drawn around this
 * point, so it sits in the middle of its box whichever way its crescents reach.
 */
export const CAST_MIDDLE: Readonly<Record<CastRole, { x: number; y: number }>> = {
  lead: { x: 13.9, y: -1.5 },
  scout: { x: 0, y: -4.8 },
  coder: { x: 0, y: 0 },
  guard: { x: 0, y: -11 },
  everyday: { x: 2.5, y: -11.7 },
};

/** Where to put a face of `size` so that its disc's centre (not its box's) lands on `x`, `y`: how scenes place the cast. */
export function facePlacement(role: CastRole, size: number, x: number, y: number): { left: number; top: number } {
  const unit = size / FACE_SIDE;
  const middle = CAST_MIDDLE[role];
  return { left: x + middle.x * unit - size / 2, top: y + middle.y * unit - size / 2 };
}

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
