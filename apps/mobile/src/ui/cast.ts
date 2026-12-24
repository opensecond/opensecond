import { BOT_CAST, BOT_HAIRSTYLES, resolveBotRole, type BotHairstyle, type BotHairstyleCode } from "@opensecond/bot-icons";
import type { CastRole } from "@/theme/warm";

/**
 * The official OpenSecond cast: five rounded characters with signature hairstyles from the 25-style library. A face is
 * decoration: the name beside it says the same.
 */

/** The moon crescent, kept for the Morning/Evening sky scene. */
export const CRESCENT = "M28 -35A35 35 0 0 1 28 35A44.82 44.82 0 0 0 28 -35Z";

/** Each cast role's signature hairstyle from the shared library. */
export const CAST_STYLES: Readonly<Record<CastRole, BotHairstyle>> = {
  lead: BOT_HAIRSTYLES[BOT_CAST.lead.defaultStyle],
  coder: BOT_HAIRSTYLES[BOT_CAST.coder.defaultStyle],
  scout: BOT_HAIRSTYLES[BOT_CAST.scout.defaultStyle],
  everyday: BOT_HAIRSTYLES[BOT_CAST.everyday.defaultStyle],
  guard: BOT_HAIRSTYLES[BOT_CAST.guard.defaultStyle],
};

/**
 * The side of the square a face is drawn in, in the disc's units: holds every official hairstyle (up to 90.3 tall,
 * 79.9 wide) and optional hands whole. A native canvas clips past its edge, so every drawing stays centered inside.
 */
export const FACE_SIDE = 108;

/**
 * The middle of each member's whole silhouette, hairstyle and all, from its disc's centre. Each is drawn around this
 * point, so it sits in the middle of its box without clipping.
 */
export const CAST_MIDDLE: Readonly<Record<CastRole, { x: number; y: number }>> = {
  lead: CAST_STYLES.lead.center,
  coder: CAST_STYLES.coder.center,
  scout: CAST_STYLES.scout.center,
  everyday: CAST_STYLES.everyday.center,
  guard: CAST_STYLES.guard.center,
};

/** Where to put a face of `size` so that its disc's centre (not its box's) lands on `x`, `y`: how scenes place the cast. */
export function facePlacement(role: CastRole, size: number, x: number, y: number): { left: number; top: number } {
  const unit = size / FACE_SIDE;
  const middle = CAST_MIDDLE[role];
  return { left: x + middle.x * unit - size / 2, top: y + middle.y * unit - size / 2 };
}

/** What a face shows: at rest, at work, waiting on you (a sun dot beside it), pleased, or asleep (its eyes shut). */
export type CastState = "idle" | "working" | "waiting" | "happy" | "sleep";

/**
 * Which member of the cast a teammate is drawn as: your own assistant is always the lead; matching roles, design roles,
 * or legacy presets map directly; everyone else gets a stable non-lead character for their id.
 */
export function castRoleFor(teammate: {
  id?: string | number | null;
  name?: string | null;
  lead?: boolean;
  preset?: string | null;
}): CastRole {
  return resolveBotRole(teammate);
}

/** A face's words for screen readers: its name and what it is doing. */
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

export type { BotHairstyle, BotHairstyleCode };
