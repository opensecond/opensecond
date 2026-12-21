import {
  BOT_CAST,
  BOT_CAST_ROLES,
  BOT_FACE_INK,
  BOT_FACE_SPARK,
  SIGNATURE_HAIRSTYLES,
  resolveCoreBotIcon,
  resolveCoreBotPreset,
  resolveCoreBotRole,
  type BotCastRole,
  type BotDesignRole,
  type BotGradientStops,
  type BotHairstyle,
  type BotHairstyleCode,
} from "@opensecond/bot-icons/core";

export {
  SIGNATURE_HAIRSTYLES,
  resolveCoreBotIcon as resolveBotIcon,
  resolveCoreBotPreset as resolveBotPreset,
  resolveCoreBotRole as resolveBotRole,
  type BotDesignRole,
  type BotGradientStops,
  type BotHairstyle,
  type BotHairstyleCode,
};

/**
 * The cast: five teammates drawn from the official OpenSecond character set. Each role pairs a signature colour with
 * its default hairstyle from the 25-style library, matching the mobile app and website in every theme.
 */
export type TeammateRole = BotCastRole;

export interface TeammateCastMember {
  /** What the teammate is called when nobody has named it. */
  label: string;
  /** Corresponding role name used by the website and design presets. */
  designRole: BotDesignRole;
  /** The disc. */
  disc: string;
  /** The hairstyle, hands, and marks it makes (thinking dots, a question, sleep). */
  deep: string;
  /** Soft accent tint from the official palette. */
  hint: string;
  /** Signature hairstyle code for this role. */
  style: BotHairstyleCode;
  /** SVG path for this role's signature hairstyle, drawn behind the disc. */
  hairPath: string;
  /** Gradient stop triplets/pairs matching the official vector exports. */
  gradients: BotGradientStops;
}

export const TEAMMATE_ROLES: readonly TeammateRole[] = BOT_CAST_ROLES;

function toCastMember(role: TeammateRole): TeammateCastMember {
  const member = BOT_CAST[role];
  const hairstyle = SIGNATURE_HAIRSTYLES[role];
  return {
    label: member.label,
    designRole: member.designRole,
    disc: member.disc,
    deep: member.deep,
    hint: member.hint,
    style: member.defaultStyle,
    hairPath: hairstyle.path,
    gradients: member.gradients,
  };
}

export const TEAMMATE_CAST: Readonly<Record<TeammateRole, TeammateCastMember>> = {
  lead: toCastMember("lead"),
  coder: toCastMember("coder"),
  scout: toCastMember("scout"),
  everyday: toCastMember("everyday"),
  guard: toCastMember("guard"),
};

/** The eyes and closed-eye strokes. */
export const TEAMMATE_FACE_INK = BOT_FACE_INK;
/** The glint in each eye. */
export const TEAMMATE_FACE_SPARK = BOT_FACE_SPARK;
