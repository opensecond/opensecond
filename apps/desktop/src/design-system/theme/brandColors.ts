/**
 * Fixed brand and third-party artwork colours. These are drawings, not theme tokens: the ember
 * mark keeps its own glow in every theme, and third-party logos keep their official colours.
 */

export interface EmberPaletteStops {
  glowCenter: string;
  glowOuter: string;
  stop0: string;
  stop30: string;
  stop62: string;
  stop88: string;
  stop100: string;
  crustTop: string;
  crustBottom: string;
  rimStroke: string;
  emberCrack: string;
  cheek: string;
}

export const EMBER_MARK_PALETTES: Record<string, EmberPaletteStops> = {
  ember: {
    glowCenter: "rgba(255, 179, 92, 0.58)",
    glowOuter: "rgba(255, 138, 61, 0)",
    stop0: "#FFE4A0",
    stop30: "#FFB24E",
    stop62: "#FB7E2E",
    stop88: "#E0501E",
    stop100: "#C23C16",
    crustTop: "#4A403B",
    crustBottom: "#231D1B",
    rimStroke: "#FFC870",
    emberCrack: "#FF9A48",
    cheek: "#E2453A",
  },
  amber: {
    glowCenter: "rgba(255, 212, 138, 0.58)",
    glowOuter: "rgba(232, 146, 45, 0)",
    stop0: "#FFF1B8",
    stop30: "#FFD06B",
    stop62: "#F59E2D",
    stop88: "#D46E14",
    stop100: "#A84E0D",
    crustTop: "#493E33",
    crustBottom: "#241D17",
    rimStroke: "#FFE08A",
    emberCrack: "#FFB84D",
    cheek: "#E86A38",
  },
  coral: {
    glowCenter: "rgba(255, 181, 167, 0.58)",
    glowOuter: "rgba(240, 106, 94, 0)",
    stop0: "#FFE6DE",
    stop30: "#FFA899",
    stop62: "#F06A5E",
    stop88: "#CF433E",
    stop100: "#A62A2D",
    crustTop: "#4A3A3A",
    crustBottom: "#24191A",
    rimStroke: "#FFC0B5",
    emberCrack: "#FF8B7E",
    cheek: "#F24957",
  },
  blue: {
    glowCenter: "rgba(147, 197, 253, 0.6)",
    glowOuter: "rgba(59, 130, 246, 0)",
    stop0: "#E0F2FE",
    stop30: "#7DD3FC",
    stop62: "#3B82F6",
    stop88: "#1D4ED8",
    stop100: "#1E3A8A",
    crustTop: "#334155",
    crustBottom: "#172030",
    rimStroke: "#93C5FD",
    emberCrack: "#60A5FA",
    cheek: "#38BDF8",
  },
};

/** The ember face's ink (outline, eyes, smile), the same in every tint. */
export const EMBER_FACE_INK = "#2A2220";
/** The catch-light in the ember's eyes. */
export const EMBER_EYE_HIGHLIGHT = "#FFFFFF";
/** The ember's warm rim. */
export const EMBER_RIM_FILL = "#F6E6D2";

/** The default room badge colour: the ember's own orange. */
export const ROOM_BADGE_DEFAULT_COLOR = "#E0501E";

/**
 * The room-icon palette: ten curated hues, each a luminous shade for the dark themes and a deeper one for Light. A room
 * stores the deep hex (the server takes `#RRGGBB`); either shade maps back to its theme-adaptive `--eh-room-<id>` token.
 */
export const ROOM_ICON_PALETTE = [
  { id: "indigo", label: "Indigo", bright: "#818CF8", deep: "#4F46E5" },
  { id: "cobalt", label: "Cobalt", bright: "#60A5FA", deep: "#2563EB" },
  { id: "teal", label: "Teal", bright: "#2DD4BF", deep: "#0D9488" },
  { id: "emerald", label: "Emerald", bright: "#34D399", deep: "#059669" },
  { id: "amber", label: "Amber", bright: "#FBBF24", deep: "#D97706" },
  { id: "ember", label: "Ember", bright: "#FB923C", deep: "#EA580C" },
  { id: "rose", label: "Rose", bright: "#FB7185", deep: "#E11D48" },
  { id: "violet", label: "Violet", bright: "#A78BFA", deep: "#7C3AED" },
  { id: "fuchsia", label: "Fuchsia", bright: "#E879F9", deep: "#C026D3" },
  { id: "sky", label: "Sky", bright: "#38BDF8", deep: "#0284C7" },
] as const;

export type RoomIconColorId = (typeof ROOM_ICON_PALETTE)[number]["id"];

/** The light plate a room geometry sits on when rasterized into an OS notification icon. */
export const ROOM_GEOMETRY_NOTIFICATION_PLATE = "#F4F0EA";

/** Official four-colour sign-in mark. */
export const GOOGLE_MARK_COLORS = {
  blue: "#4285F4",
  green: "#34A853",
  yellow: "#FBBC05",
  red: "#EA4335",
} as const;

/** Provider marks in the model picker: Claude's spark and Gemini's star keep their own colours in every theme. */
export const PROVIDER_MARK_COLORS = {
  claude: "#D97757",
  gemini: "#6E8CF0",
} as const;
