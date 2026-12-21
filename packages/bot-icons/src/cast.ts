import type { BotHairstyleCode } from "./styles";

/** The five cast roles used across OpenSecond apps. */
export type BotCastRole = "lead" | "coder" | "scout" | "everyday" | "guard";

/** The five character names used by the website and design presets. */
export type BotDesignRole = "sun" | "calendar" | "travel" | "inbox" | "bills";

export type BotCastPresetName = "favourites" | "tufts" | "haircuts" | "airy" | "nature" | "playful";

export const BOT_CAST_ROLES: readonly BotCastRole[] = ["lead", "coder", "scout", "everyday", "guard"];

/** Native square frame enclosing the r=35 disc, all 25 hairstyles, and optional hands. */
export const BOT_VIEW_BOX = "-52 -61 104 104";

/** Radius of the circular character body. */
export const BOT_BODY_RADIUS = 35;

/** Circular body path matching the official vector exports. */
export const BOT_BODY_PATH = "M0 -35 A35 35 0 1 1 0 35 A35 35 0 1 1 0 -35Z";

/** Warm ink used for eyes and closed-eye strokes. */
export const BOT_FACE_INK = "#241D16";

/** Highlight glint in each open eye. */
export const BOT_FACE_SPARK = "#FFFFFF";

/** Default body radial gradient geometry in objectBoundingBox percentages (equivalent to cx=-16, cy=-20, r=57 on r=35). */
export const BOT_BODY_GRADIENT_GEOMETRY = { cx: "27%", cy: "21%", r: "81%" } as const;

export interface BotGradientStops {
  readonly body: readonly [string, string, string];
  readonly hair: readonly [string, string];
  readonly hands: readonly [string, string];
}

export interface BotCastMember {
  readonly role: BotCastRole;
  readonly designRole: BotDesignRole;
  /** Default display label when an agent has no custom name. */
  readonly label: string;
  /** Primary body disc colour. */
  readonly disc: string;
  /** Hairstyle, hands, and status accent colour. */
  readonly deep: string;
  /** Soft accent tint from the official palette. */
  readonly hint: string;
  /** Signature hairstyle code from the featured mix. */
  readonly defaultStyle: BotHairstyleCode;
  readonly gradients: BotGradientStops;
}

/** Linear RGB interpolation between two 6-digit hex colours. */
export function mixHex(a: string, b: string, t: number): string {
  const channel = (offset: number): string => {
    const start = Number.parseInt(a.slice(offset, offset + 2), 16);
    const end = Number.parseInt(b.slice(offset, offset + 2), 16);
    return Math.round(start * (1 - t) + end * t)
      .toString(16)
      .padStart(2, "0")
      .toUpperCase();
  };
  return `#${channel(1)}${channel(3)}${channel(5)}`;
}

/** Computes the official body, hair, and hand gradient stops for a disc/deep pair. */
export function botGradients(disc: string, deep: string): BotGradientStops {
  return {
    body: [mixHex(disc, "#FFF1D8", 0.26), disc.toUpperCase(), mixHex(disc, deep, 0.13)],
    hair: [mixHex(deep, disc, 0.32), deep.toUpperCase()],
    hands: [mixHex(disc, deep, 0.22), deep.toUpperCase()],
  };
}

function defineMember(
  role: BotCastRole,
  designRole: BotDesignRole,
  label: string,
  disc: string,
  deep: string,
  hint: string,
  defaultStyle: BotHairstyleCode,
): BotCastMember {
  return {
    role,
    designRole,
    label,
    disc,
    deep,
    hint,
    defaultStyle,
    gradients: botGradients(disc, deep),
  };
}

export const BOT_CAST: Readonly<Record<BotCastRole, BotCastMember>> = {
  lead: defineMember("lead", "sun", "Lead", "#FFB84D", "#F08A3C", "#FFB961", "A1"),
  coder: defineMember("coder", "calendar", "Coder", "#7CC4F8", "#3F8FDB", "#99D5FF", "A2"),
  scout: defineMember("scout", "travel", "Scout", "#B9A7F8", "#7F69DE", "#C8B8FF", "C5"),
  everyday: defineMember("everyday", "inbox", "Everyday", "#FF8D7A", "#DD5A4C", "#FF9581", "B3"),
  guard: defineMember("guard", "bills", "Guard", "#7FD9AE", "#36A97A", "#85EBBE", "D4"),
};

/** The six official cast presets mapping each cast role to a hairstyle code. */
export const BOT_CAST_PRESETS: Readonly<Record<BotCastPresetName, Readonly<Record<BotCastRole, BotHairstyleCode>>>> = {
  favourites: { lead: "A1", coder: "A2", everyday: "B3", guard: "D4", scout: "C5" },
  tufts: { lead: "A1", coder: "A2", everyday: "A3", guard: "A4", scout: "A5" },
  haircuts: { lead: "B1", coder: "B2", everyday: "B3", guard: "B4", scout: "B5" },
  airy: { lead: "C1", coder: "C2", everyday: "C3", guard: "C4", scout: "C5" },
  nature: { lead: "D1", coder: "D2", everyday: "D3", guard: "D4", scout: "D5" },
  playful: { lead: "E1", coder: "E2", everyday: "E3", guard: "E4", scout: "E5" },
};
