/**
 * Fixed brand and third-party artwork colours. These are drawings, not theme tokens: third-party logos keep their official colours.
 */

/** The default room badge colour: neutral grey, the canvas has no brand hue. */
export const ROOM_BADGE_DEFAULT_COLOR = "#8F8F8F";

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
