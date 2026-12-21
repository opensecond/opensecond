import { BOT_BODY_GRADIENT_GEOMETRY, BOT_BODY_PATH, BOT_CAST, BOT_FACE_INK, BOT_FACE_SPARK, BOT_VIEW_BOX, type BotCastRole } from "./cast";
import { BOT_HAIRSTYLES, type BotHairstyleCode } from "./styles";

export interface BotIconSvgOptions {
  readonly role?: BotCastRole;
  readonly style?: BotHairstyleCode;
  readonly hands?: boolean;
  readonly state?: "idle" | "happy" | "sleep";
  readonly size?: number;
  readonly idPrefix?: string;
}

/** Renders a clean, self-contained SVG string matching the official Hair asset exports. */
export function renderBotIconSvg(options: BotIconSvgOptions = {}): string {
  const role = options.role ?? "lead";
  const member = BOT_CAST[role];
  const style = options.style ?? member.defaultStyle;
  const hair = BOT_HAIRSTYLES[style];
  const state = options.state ?? "idle";
  const size = options.size ?? 512;
  const rawPrefix = options.idPrefix ?? `os-${role}-${style.toLowerCase()}`;
  const prefix = rawPrefix.replace(/[^a-zA-Z0-9_-]/g, "") || "os-bot";

  const [bodyTop, bodyMid, bodyBot] = member.gradients.body;
  const [hairTop, hairBot] = member.gradients.hair;
  const [handTop, handBot] = member.gradients.hands;
  const { cx, cy, r } = BOT_BODY_GRADIENT_GEOMETRY;

  const face =
    state === "happy"
      ? `<path d="M-17.5 1L-11.5 -6L-5.5 1M5.5 1L11.5 -6L17.5 1" fill="none" stroke="${BOT_FACE_INK}" stroke-width="4.2" stroke-linecap="round" stroke-linejoin="round"/>`
      : state === "sleep"
        ? `<path d="M-17 -2Q-11.5 4 -6 -2M6 -2Q11.5 4 17 -2" fill="none" stroke="${BOT_FACE_INK}" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>`
        : `<ellipse cx="-11.5" cy="-2" rx="5.2" ry="6.6" fill="${BOT_FACE_INK}"/><ellipse cx="-13.2" cy="-4.6" rx="1.86" ry="1.86" fill="${BOT_FACE_SPARK}"/><ellipse cx="11.5" cy="-2" rx="5.2" ry="6.6" fill="${BOT_FACE_INK}"/><ellipse cx="9.8" cy="-4.6" rx="1.86" ry="1.86" fill="${BOT_FACE_SPARK}"/>`;

  const hands = options.hands
    ? `<ellipse cx="-19" cy="30" rx="7.1" ry="6.8" fill="${BOT_FACE_INK}" opacity="0.09"/><ellipse cx="-19" cy="28" rx="6.8" ry="6.8" fill="url(#${prefix}-h)"/><ellipse cx="19" cy="30" rx="7.1" ry="6.8" fill="${BOT_FACE_INK}" opacity="0.09"/><ellipse cx="19" cy="28" rx="6.8" ry="6.8" fill="url(#${prefix}-h)"/>`
    : "";

  const handDef = options.hands
    ? `<linearGradient id="${prefix}-h" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${handTop}"/><stop offset="1" stop-color="${handBot}"/></linearGradient>`
    : "";

  return `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="${BOT_VIEW_BOX}"><defs><radialGradient id="${prefix}-b" cx="${cx}" cy="${cy}" r="${r}"><stop offset="0" stop-color="${bodyTop}"/><stop offset="0.5" stop-color="${bodyMid}"/><stop offset="1" stop-color="${bodyBot}"/></radialGradient><linearGradient id="${prefix}-r" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${hairTop}"/><stop offset="1" stop-color="${hairBot}"/></linearGradient>${handDef}</defs><path d="${hair.path}" fill="url(#${prefix}-r)"/><path d="${BOT_BODY_PATH}" fill="url(#${prefix}-b)"/>${face}${hands}</svg>`;
}
