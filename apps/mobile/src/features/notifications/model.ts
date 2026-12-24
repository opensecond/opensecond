import type {
  KnownNotificationMode,
  KnownNotificationPreview,
  KnownNotificationPriority,
  KnownNotificationSound,
  NotificationMode,
  NotificationPreview,
  NotificationPriority,
  NotificationSound,
  RoomNotificationIcon,
  RoomNotificationPatch,
  RoomNotificationPrefs,
} from "@/api";
import { parseRoomGeometryShape } from "./roomGeometries";

export const MAX_CUSTOM_TITLE_CHARS = 80;
export const MAX_CUSTOM_TITLE_BYTES = 512;
export const MAX_BADGE_GLYPH_CHARS = 4;
export const MAX_BADGE_GLYPH_BYTES = 64;
export const MAX_ICON_PATH_BYTES = 256;
export const MAX_ICON_PATH_SEGMENTS = 4;

export const HIDDEN_TITLE = "OpenSecond";
export const REDACTED_BODY = "New message";

export interface NormalizedRoomNotificationPrefs {
  mode: KnownNotificationMode;
  mutedUntil: number | null;
  priority: KnownNotificationPriority;
  sound: KnownNotificationSound;
  preview: KnownNotificationPreview;
  customTitle: string | null;
  icon: RoomNotificationIcon | null;
}

export const DEFAULT_ROOM_NOTIFICATION_PREFS: NormalizedRoomNotificationPrefs = {
  mode: "all",
  mutedUntil: null,
  priority: "normal",
  sound: "default",
  preview: "full",
  customTitle: null,
  icon: null,
};

export const MODE_OPTIONS: readonly {
  value: KnownNotificationMode;
  label: string;
  shortLabel: string;
  description: string;
}[] = [
  { value: "all", label: "All messages", shortLabel: "All", description: "Notify for every reply, alert, and activity" },
  { value: "important", label: "Important only", shortLabel: "Important", description: "Only urgent alerts and things waiting on you" },
  { value: "muted", label: "Muted", shortLabel: "Muted", description: "Silence push notifications for this channel" },
];

export type MutePresetId = "1h" | "8h" | "24h" | "forever";

export const MUTE_DURATION_PRESETS: readonly {
  id: MutePresetId;
  label: string;
  seconds: number | null;
}[] = [
  { id: "1h", label: "1 hour", seconds: 3_600 },
  { id: "8h", label: "8 hours", seconds: 28_800 },
  { id: "24h", label: "24 hours", seconds: 86_400 },
  { id: "forever", label: "Until unmuted", seconds: null },
];

export const PRIORITY_OPTIONS: readonly {
  value: KnownNotificationPriority;
  label: string;
  shortLabel: string;
  description: string;
}[] = [
  { value: "passive", label: "Passive", shortLabel: "Passive", description: "Delivered quietly without waking the screen" },
  { value: "normal", label: "Normal", shortLabel: "Normal", description: "Standard active notification" },
  { value: "time_sensitive", label: "Time-Sensitive", shortLabel: "Time-Sensitive", description: "Breaks through Focus when permitted" },
];

export const SOUND_OPTIONS: readonly {
  value: KnownNotificationSound;
  label: string;
}[] = [
  { value: "default", label: "Default" },
  { value: "silent", label: "Silent" },
  { value: "chime", label: "Chime" },
  { value: "ember", label: "Ember" },
  { value: "pulse", label: "Pulse" },
  { value: "glass", label: "Glass" },
  { value: "knock", label: "Knock" },
];

export const PREVIEW_OPTIONS: readonly {
  value: KnownNotificationPreview;
  label: string;
  shortLabel: string;
  description: string;
}[] = [
  { value: "full", label: "Full message", shortLabel: "Full", description: "Show title and message body" },
  { value: "room_only", label: "Channel name only", shortLabel: "Channel only", description: "Show title with “New message”" },
  { value: "hidden", label: "Hidden", shortLabel: "Hidden", description: "Show “OpenSecond” and “New message”" },
];

export const BADGE_GLYPH_PRESETS: readonly string[] = ["🔥", "⚡", "🚀", "🛡️", "💬", "🧠", "📌", "🔧", "🧪", "🌙"];

export const BADGE_COLOR_PRESETS: readonly string[] = [
  "#E0501E",
  "#2563EB",
  "#059669",
  "#7C3AED",
  "#DB2777",
  "#D97706",
  "#0D9488",
  "#475569",
];

const KNOWN_MODES = new Set<KnownNotificationMode>(["all", "important", "muted"]);
const KNOWN_PRIORITIES = new Set<KnownNotificationPriority>(["passive", "normal", "time_sensitive"]);
const KNOWN_SOUNDS = new Set<KnownNotificationSound>(["default", "silent", "chime", "ember", "pulse", "glass", "knock"]);
const KNOWN_PREVIEWS = new Set<KnownNotificationPreview>(["full", "room_only", "hidden"]);
const IMAGE_EXTENSIONS = new Set(["png", "jpg", "jpeg", "gif", "heic", "webp"]);

export function asKnownMode(value: NotificationMode | undefined | null): KnownNotificationMode {
  return value && KNOWN_MODES.has(value as KnownNotificationMode) ? (value as KnownNotificationMode) : "all";
}

export function asKnownPriority(value: NotificationPriority | undefined | null): KnownNotificationPriority {
  return value && KNOWN_PRIORITIES.has(value as KnownNotificationPriority) ? (value as KnownNotificationPriority) : "normal";
}

export function asKnownSound(value: NotificationSound | undefined | null): KnownNotificationSound {
  return value && KNOWN_SOUNDS.has(value as KnownNotificationSound) ? (value as KnownNotificationSound) : "default";
}

export function asKnownPreview(value: NotificationPreview | undefined | null): KnownNotificationPreview {
  return value && KNOWN_PREVIEWS.has(value as KnownNotificationPreview) ? (value as KnownNotificationPreview) : "full";
}

export function normalizeIcon(icon: RoomNotificationIcon | null | undefined): RoomNotificationIcon | null {
  if (!icon || typeof icon !== "object") return null;
  if (icon.kind === "badge") {
    const glyph = typeof icon.glyph === "string" ? icon.glyph.trim() : "";
    const color = typeof icon.color === "string" ? icon.color.trim().toUpperCase() : "";
    if (!glyph || !/^#[0-9A-F]{6}$/.test(color)) return null;
    return { kind: "badge", glyph, color };
  }
  if (icon.kind === "image") {
    const path = typeof icon.path === "string" ? icon.path.trim() : "";
    return path ? { kind: "image", path } : null;
  }
  if (icon.kind === "geometry") {
    const shape = typeof icon.shape === "string" ? parseRoomGeometryShape(icon.shape) : null;
    if (!shape) return null;
    const color = typeof icon.color === "string" ? icon.color.trim().toUpperCase() : "";
    return /^#[0-9A-F]{6}$/.test(color) ? { kind: "geometry", shape, color } : { kind: "geometry", shape };
  }
  return null;
}

export function normalizeRoomNotificationPrefs(prefs?: Partial<RoomNotificationPrefs> | null): NormalizedRoomNotificationPrefs {
  if (!prefs) return { ...DEFAULT_ROOM_NOTIFICATION_PREFS };
  const mutedUntil =
    typeof prefs.mutedUntil === "number" && Number.isFinite(prefs.mutedUntil) && prefs.mutedUntil >= 0
      ? Math.trunc(prefs.mutedUntil)
      : null;
  const rawTitle = typeof prefs.customTitle === "string" ? prefs.customTitle.trim().replace(/\s+/g, " ") : "";
  return {
    mode: asKnownMode(prefs.mode),
    mutedUntil,
    priority: asKnownPriority(prefs.priority),
    sound: asKnownSound(prefs.sound),
    preview: asKnownPreview(prefs.preview),
    customTitle: rawTitle === "" ? null : rawTitle,
    icon: normalizeIcon(prefs.icon),
  };
}

export function sameRoomNotificationIcon(a: RoomNotificationIcon | null | undefined, b: RoomNotificationIcon | null | undefined): boolean {
  if (a == null && b == null) return true;
  if (a == null || b == null || a.kind !== b.kind) return false;
  if (a.kind === "badge" && b.kind === "badge") return a.glyph === b.glyph && a.color.toUpperCase() === b.color.toUpperCase();
  if (a.kind === "image" && b.kind === "image") return a.path === b.path;
  if (a.kind === "geometry" && b.kind === "geometry") {
    return a.shape === b.shape && (a.color ?? "").toUpperCase() === (b.color ?? "").toUpperCase();
  }
  return false;
}

export function sameRoomNotificationPrefs(
  aInput: Partial<RoomNotificationPrefs> | null | undefined,
  bInput: Partial<RoomNotificationPrefs> | null | undefined,
): boolean {
  const a = normalizeRoomNotificationPrefs(aInput);
  const b = normalizeRoomNotificationPrefs(bInput);
  return (
    a.mode === b.mode &&
    a.mutedUntil === b.mutedUntil &&
    a.priority === b.priority &&
    a.sound === b.sound &&
    a.preview === b.preview &&
    a.customTitle === b.customTitle &&
    sameRoomNotificationIcon(a.icon, b.icon)
  );
}

export function isDefaultRoomNotificationPrefs(prefs?: Partial<RoomNotificationPrefs> | null): boolean {
  return sameRoomNotificationPrefs(prefs, DEFAULT_ROOM_NOTIFICATION_PREFS);
}

/**
 * Computes effective delivery mode at `nowMs`, matching server `RoomNotificationPrefs::effective_mode_at`:
 * - active `mutedUntil` (`nowSecs < mutedUntil`) -> `"muted"`
 * - `mode === "muted"` with elapsed `mutedUntil` -> `"all"`
 * - otherwise `mode`
 */
export function effectiveNotificationMode(prefs?: Partial<RoomNotificationPrefs> | null, nowMs = Date.now()): KnownNotificationMode {
  const normalized = normalizeRoomNotificationPrefs(prefs);
  const nowSecs = Math.floor(nowMs / 1000);
  if (normalized.mutedUntil !== null && nowSecs < normalized.mutedUntil) {
    return "muted";
  }
  if (normalized.mode === "muted" && normalized.mutedUntil !== null) {
    return "all";
  }
  return normalized.mode;
}

export function isRoomMuted(prefs?: Partial<RoomNotificationPrefs> | null, nowMs = Date.now()): boolean {
  return effectiveNotificationMode(prefs, nowMs) === "muted";
}

export function computeMutedUntil(presetId: MutePresetId, nowMs = Date.now()): number | null {
  const preset = MUTE_DURATION_PRESETS.find((item) => item.id === presetId);
  if (!preset || preset.seconds === null) return null;
  return Math.floor(nowMs / 1000) + preset.seconds;
}

export function formatMuteRemaining(mutedUntil: number | null | undefined, nowMs = Date.now()): string | null {
  if (mutedUntil === null || mutedUntil === undefined) return null;
  const remainingSecs = mutedUntil - Math.floor(nowMs / 1000);
  if (remainingSecs <= 0) return null;
  if (remainingSecs < 60) return "Less than 1 min left";
  const totalMinutes = Math.ceil(remainingSecs / 60);
  if (totalMinutes < 60) return `${totalMinutes} min left`;
  const hours = Math.floor(totalMinutes / 60);
  const mins = totalMinutes % 60;
  return mins === 0 ? `${hours} hr left` : `${hours} hr ${mins} min left`;
}

export interface BannerPreview {
  title: string;
  body: string;
  muted: boolean;
  priority: KnownNotificationPriority;
  sound: KnownNotificationSound;
  soundLabel: string;
}

/** Formats how a notification banner for a room will appear on lock screen / banner under current preview/title/mode prefs. */
export function formatNotificationBannerPreview({
  roomName,
  sampleBody = "Wrapped up the run and verified all checks.",
  prefs,
  nowMs = Date.now(),
}: {
  roomName: string;
  sampleBody?: string;
  prefs?: Partial<RoomNotificationPrefs> | null;
  nowMs?: number;
}): BannerPreview {
  const normalized = normalizeRoomNotificationPrefs(prefs);
  const resolvedName = normalized.customTitle ?? (roomName.trim() || HIDDEN_TITLE);
  const muted = isRoomMuted(normalized, nowMs);
  const soundOption = SOUND_OPTIONS.find((s) => s.value === normalized.sound);
  const soundLabel = soundOption?.label ?? "Default";

  let title = resolvedName;
  let body = sampleBody;
  if (normalized.preview === "room_only") {
    body = REDACTED_BODY;
  } else if (normalized.preview === "hidden") {
    title = HIDDEN_TITLE;
    body = REDACTED_BODY;
  }

  return {
    title,
    body,
    muted,
    priority: normalized.priority,
    sound: normalized.sound,
    soundLabel,
  };
}

export function summarizeRoomNotifications(prefs?: Partial<RoomNotificationPrefs> | null, nowMs = Date.now()): string {
  const normalized = normalizeRoomNotificationPrefs(prefs);
  const mode = effectiveNotificationMode(normalized, nowMs);
  const parts: string[] = [];

  if (mode === "muted") {
    const remaining = formatMuteRemaining(normalized.mutedUntil, nowMs);
    parts.push(remaining ? `Muted · ${remaining}` : "Muted");
  } else if (mode === "important") {
    parts.push("Important only");
  } else {
    parts.push("All messages");
  }

  if (normalized.priority === "time_sensitive") parts.push("Time-Sensitive");
  else if (normalized.priority === "passive") parts.push("Passive");

  if (normalized.sound !== "default") {
    const soundLabel = SOUND_OPTIONS.find((s) => s.value === normalized.sound)?.label ?? normalized.sound;
    parts.push(soundLabel);
  }

  if (normalized.preview === "room_only") parts.push("Channel only");
  else if (normalized.preview === "hidden") parts.push("Preview hidden");

  return parts.join(" · ");
}

function graphemesOf(text: string): string[] {
  if (typeof Intl !== "undefined" && typeof Intl.Segmenter === "function") {
    const segmenter = new Intl.Segmenter(undefined, { granularity: "grapheme" });
    return Array.from(segmenter.segment(text), (entry) => entry.segment);
  }
  return Array.from(text);
}

function utf8ByteLength(text: string): number {
  return new TextEncoder().encode(text).length;
}

function isInvisibleCodePoint(code: number): boolean {
  return (code >= 0x200b && code <= 0x200f) || (code >= 0x202a && code <= 0x202e) || (code >= 0x2060 && code <= 0x2069) || code === 0xfeff;
}

function isPlainText(text: string): boolean {
  for (const grapheme of graphemesOf(text)) {
    const cps = Array.from(grapheme);
    const last = cps.length - 1;
    for (let i = 0; i < cps.length; i += 1) {
      const code = cps[i]!.codePointAt(0)!;
      if (code <= 0x1f || (code >= 0x7f && code <= 0x9f) || code === 0x2028 || code === 0x2029) {
        return false;
      }
      if (isInvisibleCodePoint(code) && !(code === 0x200d && i < last)) {
        return false;
      }
    }
  }
  return true;
}

export type ValidationResult<T> = { ok: true; value: T } | { ok: false; error: string };

export function validateCustomTitle(text: string): ValidationResult<string | null> {
  const trimmed = text.trim();
  if (trimmed === "") return { ok: true, value: null };
  if (!isPlainText(trimmed)) return { ok: false, error: "Custom title must be one line of plain text" };
  const collapsed = trimmed.replace(/\s+/g, " ");
  if (utf8ByteLength(collapsed) > MAX_CUSTOM_TITLE_BYTES || graphemesOf(collapsed).length > MAX_CUSTOM_TITLE_CHARS) {
    return { ok: false, error: `Custom title must be ${MAX_CUSTOM_TITLE_CHARS} characters or fewer` };
  }
  return { ok: true, value: collapsed };
}

export function validateBadgeGlyph(glyph: string): ValidationResult<string> {
  const trimmed = glyph.trim();
  if (trimmed === "") return { ok: false, error: "Choose an emoji or short glyph" };
  if (!isPlainText(trimmed)) return { ok: false, error: "Glyph must be one line of plain text" };
  if (utf8ByteLength(trimmed) > MAX_BADGE_GLYPH_BYTES || graphemesOf(trimmed).length > MAX_BADGE_GLYPH_CHARS) {
    return { ok: false, error: `Glyph must be ${MAX_BADGE_GLYPH_CHARS} characters or fewer` };
  }
  return { ok: true, value: trimmed };
}

export function validateBadgeColor(color: string): ValidationResult<string> {
  const trimmed = color.trim();
  if (!/^#[0-9a-fA-F]{6}$/.test(trimmed)) {
    return { ok: false, error: "Hex colour must look like #E0501E" };
  }
  return { ok: true, value: trimmed.toUpperCase() };
}

export function isValidBadgeColor(color: string): boolean {
  return validateBadgeColor(color).ok;
}

export function validateGeometryShape(shape: string): ValidationResult<string> {
  const key = parseRoomGeometryShape(shape);
  return key ? { ok: true, value: key } : { ok: false, error: "Choose one of the channel geometries" };
}

export function validateImageIconPath(path: string): ValidationResult<string> {
  const trimmed = path.trim();
  if (
    trimmed === "" ||
    utf8ByteLength(trimmed) > MAX_ICON_PATH_BYTES ||
    trimmed.startsWith("/") ||
    trimmed.startsWith("\\") ||
    trimmed.startsWith("~") ||
    /[\\\0:?#%]/.test(trimmed)
  ) {
    return { ok: false, error: "Enter a safe relative image path like avatars/ops.png" };
  }
  for (const ch of trimmed) {
    const code = ch.codePointAt(0)!;
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) {
      return { ok: false, error: "Enter a safe relative image path like avatars/ops.png" };
    }
  }
  const segments = trimmed.split("/");
  if (segments.length === 0 || segments.length > MAX_ICON_PATH_SEGMENTS) {
    return { ok: false, error: "Image path can have at most 4 folders" };
  }
  for (const seg of segments) {
    if (
      seg === "" ||
      seg === "." ||
      seg === ".." ||
      seg.includes("..") ||
      seg.startsWith(".") ||
      seg.startsWith(" ") ||
      seg.endsWith(" ") ||
      !/^[A-Za-z0-9._ -]+$/.test(seg)
    ) {
      return { ok: false, error: "Enter a safe relative image path like avatars/ops.png" };
    }
  }
  const last = segments[segments.length - 1]!;
  const dot = last.lastIndexOf(".");
  if (dot <= 0 || dot === last.length - 1) {
    return { ok: false, error: "Image path must end with .png, .jpg, .webp, .gif, or .heic" };
  }
  const ext = last.slice(dot + 1).toLowerCase();
  if (!IMAGE_EXTENSIONS.has(ext)) {
    return { ok: false, error: "Image path must end with .png, .jpg, .webp, .gif, or .heic" };
  }
  return { ok: true, value: trimmed };
}

export function isValidImageIconPath(path: string): boolean {
  return validateImageIconPath(path).ok;
}

/** Builds a minimal `RoomNotificationPatch` from `before` to `after`, returning `null` when unchanged. */
export function buildRoomNotificationPatch(
  beforeInput: Partial<RoomNotificationPrefs> | null | undefined,
  afterInput: Partial<RoomNotificationPrefs> | null | undefined,
): RoomNotificationPatch | null {
  const before = normalizeRoomNotificationPrefs(beforeInput);
  const after = normalizeRoomNotificationPrefs(afterInput);
  const patch: RoomNotificationPatch = {};
  let changed = false;

  if (after.mode !== before.mode) {
    patch.mode = after.mode;
    changed = true;
  }
  if (after.mutedUntil !== before.mutedUntil) {
    patch.mutedUntil = after.mutedUntil;
    changed = true;
  }
  if (after.priority !== before.priority) {
    patch.priority = after.priority;
    changed = true;
  }
  if (after.sound !== before.sound) {
    patch.sound = after.sound;
    changed = true;
  }
  if (after.preview !== before.preview) {
    patch.preview = after.preview;
    changed = true;
  }
  if (after.customTitle !== before.customTitle) {
    patch.customTitle = after.customTitle;
    changed = true;
  }
  if (!sameRoomNotificationIcon(before.icon, after.icon)) {
    patch.icon = after.icon;
    changed = true;
  }

  return changed ? patch : null;
}

/** Returns `#FFFFFF` or `#111827` for legible contrast over a `#RRGGBB` badge fill. */
export function accessibleBadgeTextColor(hex: string): "#FFFFFF" | "#111827" {
  const normalized = validateBadgeColor(hex);
  if (!normalized.ok) return "#FFFFFF";
  const r = Number.parseInt(normalized.value.slice(1, 3), 16) / 255;
  const g = Number.parseInt(normalized.value.slice(3, 5), 16) / 255;
  const b = Number.parseInt(normalized.value.slice(5, 7), 16) / 255;
  const toLinear = (c: number) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  const luminance = 0.2126 * toLinear(r) + 0.7152 * toLinear(g) + 0.0722 * toLinear(b);
  return luminance > 0.35 ? "#111827" : "#FFFFFF";
}

export function roomBadgeFallback(roomName: string): string {
  const trimmed = roomName.trim();
  if (!trimmed) return "E";
  return (graphemesOf(trimmed)[0] ?? "E").toUpperCase();
}

export function imageIconServerPath(relativePath: string): string {
  const clean = relativePath.trim().replace(/^\/+/, "");
  const encoded = clean
    .split("/")
    .filter((seg) => seg.length > 0)
    .map((seg) => encodeURIComponent(seg))
    .join("/");
  return `/uploads/${encoded}`;
}
