import type {
  KnownNotificationMode,
  NotificationMode,
  NotificationPreview,
  NotificationPriority,
  NotificationSound,
  RoomNotificationIcon,
  RoomNotificationPage,
  RoomNotificationPatch,
  RoomNotificationPrefs,
} from "@/api/types.ts";
import { parseRoomGeometryShape, type RoomGeometryShape } from "@/features/notifications/roomGeometries.ts";

export const MAX_CUSTOM_TITLE_CHARS = 80;
export const MAX_CUSTOM_TITLE_BYTES = 512;
export const MAX_BADGE_GLYPH_CHARS = 4;
export const MAX_BADGE_GLYPH_BYTES = 64;
export const MAX_ICON_PATH_BYTES = 256;
export const MAX_ICON_PATH_SEGMENTS = 4;

export const HIDDEN_NOTIFICATION_TITLE = "OpenSecond";
export const REDACTED_NOTIFICATION_BODY = "New message";

export const DEFAULT_ROOM_NOTIFICATION_PREFS: Readonly<RoomNotificationPrefs> = {
  mode: "all",
  priority: "normal",
  sound: "default",
  preview: "full",
};

export const NOTIFICATION_MODE_OPTIONS: ReadonlyArray<{ value: KnownNotificationMode; label: string; description: string }> = [
  { value: "all", label: "All messages", description: "Deliver replies, mentions, and important alerts." },
  { value: "important", label: "Important only", description: "Only deliver Needs You asks, approvals, and urgent alerts." },
  { value: "muted", label: "Muted", description: "Silence notifications from this room." },
];

export const MUTE_DURATION_PRESETS: ReadonlyArray<{ id: string; label: string; durationSecs: number | null }> = [
  { id: "1h", label: "1 hour", durationSecs: 3_600 },
  { id: "8h", label: "8 hours", durationSecs: 28_800 },
  { id: "24h", label: "24 hours", durationSecs: 86_400 },
  { id: "forever", label: "Until unmuted", durationSecs: null },
];

export const NOTIFICATION_PRIORITY_OPTIONS: ReadonlyArray<{
  value: "passive" | "normal" | "time_sensitive";
  label: string;
  description: string;
}> = [
  { value: "passive", label: "Passive", description: "Deliver quietly without interrupting active focus." },
  { value: "normal", label: "Normal", description: "Standard notification banner and quiet-hours handling." },
  { value: "time_sensitive", label: "Time-Sensitive", description: "High-urgency delivery that breaks through Quiet Hours." },
];

export const NOTIFICATION_SOUND_OPTIONS: ReadonlyArray<{
  value: "default" | "silent" | "chime" | "ember" | "pulse" | "glass" | "knock";
  label: string;
}> = [
  { value: "default", label: "Default" },
  { value: "silent", label: "Silent" },
  { value: "chime", label: "Chime" },
  { value: "ember", label: "Ember" },
  { value: "pulse", label: "Pulse" },
  { value: "glass", label: "Glass" },
  { value: "knock", label: "Knock" },
];

export const NOTIFICATION_PREVIEW_OPTIONS: ReadonlyArray<{
  value: "full" | "room_only" | "hidden";
  label: string;
  description: string;
}> = [
  { value: "full", label: "Full message", description: "Show room title and message excerpt." },
  { value: "room_only", label: "Channel name only", description: "Hide message content and show “New message”." },
  { value: "hidden", label: "Hidden", description: "Hide both room name and message content." },
];

export const PRESET_BADGE_GLYPHS = ["🔥", "💬", "⚡", "🚀", "🛠️", "📌", "🔔", "🧠", "🎨", "🛡️", "📦", "✨"] as const;

export const PRESET_BADGE_COLORS = [
  "#8F8F8F",
  "#E0501E",
  "#D97706",
  "#059669",
  "#2563EB",
  "#7C3AED",
  "#DB2777",
  "#0891B2",
  "#475569",
] as const;

const ALLOWED_IMAGE_EXTENSIONS = new Set([".png", ".jpg", ".jpeg", ".gif", ".webp", ".heic", ".heif", ".avif", ".bmp", ".ico"]);

const textEncoder = new TextEncoder();

export function utf8ByteLength(text: string): number {
  return textEncoder.encode(text).length;
}

export function countGraphemes(text: string): number {
  if (!text) return 0;
  const IntlWithSeg = Intl as typeof Intl & {
    Segmenter?: new (locales?: string, options?: { granularity: "grapheme" }) => { segment(input: string): Iterable<unknown> };
  };
  if (typeof IntlWithSeg.Segmenter === "function") {
    const segmenter = new IntlWithSeg.Segmenter(undefined, { granularity: "grapheme" });
    return Array.from(segmenter.segment(text)).length;
  }
  return Array.from(text).length;
}

function isInvisibleChar(code: number): boolean {
  return (code >= 0x200b && code <= 0x200f) || (code >= 0x202a && code <= 0x202e) || (code >= 0x2060 && code <= 0x2069) || code === 0xfeff;
}

function isPlainOneLine(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (code < 0x20 || (code >= 0x7f && code <= 0x9f) || code === 0x2028 || code === 0x2029) {
      return false;
    }
    if (isInvisibleChar(code)) {
      if (code !== 0x200d || i === text.length - 1) {
        return false;
      }
    }
  }
  return true;
}

export type FieldValidationResult<T> = { ok: true; value: T } | { ok: false; error: string };

/** Validates and normalizes an optional custom notification title matching server limits. */
export function validateCustomTitle(raw: string): FieldValidationResult<string | null> {
  const trimmed = raw.trim();
  if (!trimmed) {
    return { ok: true, value: null };
  }
  if (!isPlainOneLine(trimmed)) {
    return { ok: false, error: "Custom title must be one line of plain text." };
  }
  const normalized = trimmed.replace(/\s+/g, " ");
  if (utf8ByteLength(normalized) > MAX_CUSTOM_TITLE_BYTES || countGraphemes(normalized) > MAX_CUSTOM_TITLE_CHARS) {
    return { ok: false, error: `Custom title must be ${MAX_CUSTOM_TITLE_CHARS} characters at most.` };
  }
  return { ok: true, value: normalized };
}

/** Validates a short badge glyph or emoji matching server limits. */
export function validateBadgeGlyph(raw: string): FieldValidationResult<string> {
  const trimmed = raw.trim();
  if (!trimmed) {
    return { ok: false, error: "Badge glyph must not be empty." };
  }
  if (!isPlainOneLine(trimmed)) {
    return { ok: false, error: "Badge glyph must be one line of plain text." };
  }
  if (utf8ByteLength(trimmed) > MAX_BADGE_GLYPH_BYTES || countGraphemes(trimmed) > MAX_BADGE_GLYPH_CHARS) {
    return { ok: false, error: `Badge glyph must be ${MAX_BADGE_GLYPH_CHARS} characters at most.` };
  }
  return { ok: true, value: trimmed };
}

/** Validates and canonicalizes a `#RRGGBB` colour hex string. */
export function validateBadgeColor(raw: string): FieldValidationResult<string> {
  const trimmed = raw.trim();
  if (!/^#[0-9a-fA-F]{6}$/.test(trimmed)) {
    return { ok: false, error: "Use a hex colour like #8F8F8F." };
  }
  return { ok: true, value: trimmed.toUpperCase() };
}

/** Validates a geometry key against the sixteen canonical shapes (trimmed, lowercased). */
export function validateGeometryShape(raw: string): FieldValidationResult<RoomGeometryShape> {
  const shape = parseRoomGeometryShape(raw);
  return shape ? { ok: true, value: shape } : { ok: false, error: "Pick one of the sixteen geometries." };
}

/** Validates a safe relative room icon image path matching server rules. */
export function validateImagePath(raw: string): FieldValidationResult<string> {
  const trimmed = raw.trim();
  if (
    !trimmed ||
    utf8ByteLength(trimmed) > MAX_ICON_PATH_BYTES ||
    trimmed.startsWith("/") ||
    trimmed.startsWith("\\") ||
    trimmed.startsWith("~") ||
    /[\\\0:?#%]/.test(trimmed)
  ) {
    return { ok: false, error: "Enter a safe relative image path (e.g. avatars/room.png)." };
  }
  for (let i = 0; i < trimmed.length; i += 1) {
    const code = trimmed.charCodeAt(i);
    if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) {
      return { ok: false, error: "Image path cannot contain control characters." };
    }
  }
  const segments = trimmed.split("/");
  if (segments.length === 0 || segments.length > MAX_ICON_PATH_SEGMENTS) {
    return { ok: false, error: `Image path can have at most ${MAX_ICON_PATH_SEGMENTS} folders.` };
  }
  for (const seg of segments) {
    if (
      !seg ||
      seg === "." ||
      seg === ".." ||
      seg.includes("..") ||
      seg.startsWith(".") ||
      seg.startsWith(" ") ||
      seg.endsWith(" ") ||
      !/^[A-Za-z0-9._ -]+$/.test(seg)
    ) {
      return { ok: false, error: "Image path contains disallowed segments or characters." };
    }
  }
  const last = segments[segments.length - 1] ?? "";
  const dotIdx = last.lastIndexOf(".");
  if (dotIdx <= 0 || dotIdx === last.length - 1) {
    return { ok: false, error: "Image path must include a supported image extension." };
  }
  const ext = last.slice(dotIdx).toLowerCase();
  if (!ALLOWED_IMAGE_EXTENSIONS.has(ext)) {
    return { ok: false, error: "Unsupported image extension." };
  }
  return { ok: true, value: trimmed };
}

/** Extracts and validates a safe relative path from an uploaded `/uploads/<name>` URL. */
export function sanitizeUploadedImagePath(uploadUrl: string): string | null {
  const clean = uploadUrl
    .trim()
    .replace(/^\/?uploads\//i, "")
    .replace(/^\/+/, "");
  const checked = validateImagePath(clean);
  return checked.ok ? checked.value : null;
}

/** Validates an entire notification draft before saving. */
export function validateRoomNotificationDraft(
  draft: RoomNotificationPrefs,
):
  | { ok: true; value: RoomNotificationPrefs }
  | { ok: false; errors: Partial<Record<"customTitle" | "glyph" | "color" | "imagePath" | "shape", string>> } {
  const errors: Partial<Record<"customTitle" | "glyph" | "color" | "imagePath" | "shape", string>> = {};
  let cleanTitle: string | null = null;
  if (draft.customTitle) {
    const res = validateCustomTitle(draft.customTitle);
    if (!res.ok) errors.customTitle = res.error;
    else cleanTitle = res.value;
  }

  let cleanIcon: RoomNotificationIcon | null = null;
  if (draft.icon?.kind === "badge") {
    const glyphRes = validateBadgeGlyph(draft.icon.glyph);
    const colorRes = validateBadgeColor(draft.icon.color);
    if (!glyphRes.ok) errors.glyph = glyphRes.error;
    if (!colorRes.ok) errors.color = colorRes.error;
    if (glyphRes.ok && colorRes.ok) {
      cleanIcon = { kind: "badge", glyph: glyphRes.value, color: colorRes.value };
    }
  } else if (draft.icon?.kind === "image") {
    const pathRes = validateImagePath(draft.icon.path);
    if (!pathRes.ok) errors.imagePath = pathRes.error;
    else cleanIcon = { kind: "image", path: pathRes.value };
  } else if (draft.icon?.kind === "geometry") {
    const shapeRes = validateGeometryShape(draft.icon.shape);
    const colorRes = draft.icon.color ? validateBadgeColor(draft.icon.color) : null;
    if (!shapeRes.ok) errors.shape = shapeRes.error;
    if (colorRes && !colorRes.ok) errors.color = colorRes.error;
    if (shapeRes.ok && (!colorRes || colorRes.ok)) {
      cleanIcon = { kind: "geometry", shape: shapeRes.value, ...(colorRes?.ok ? { color: colorRes.value } : {}) };
    }
  }

  if (Object.keys(errors).length > 0) {
    return { ok: false, errors };
  }

  return {
    ok: true,
    value: normalizeRoomNotificationPrefs({
      ...draft,
      customTitle: cleanTitle,
      icon: cleanIcon,
    }),
  };
}

function normalizeIcon(icon: RoomNotificationIcon | null | undefined): RoomNotificationIcon | undefined {
  if (!icon) return undefined;
  if (icon.kind === "badge") {
    const color = /^#[0-9a-fA-F]{6}$/.test(icon.color.trim()) ? icon.color.trim().toUpperCase() : icon.color.trim();
    return { kind: "badge", glyph: icon.glyph.trim(), color };
  }
  if (icon.kind === "geometry") {
    const shape = icon.shape.trim().toLowerCase();
    const rawColor = icon.color?.trim() ?? "";
    const color = /^#[0-9a-fA-F]{6}$/.test(rawColor) ? rawColor.toUpperCase() : rawColor;
    return { kind: "geometry", shape, ...(color ? { color } : {}) };
  }
  return { kind: "image", path: icon.path.trim() };
}

/** Normalizes partial or server-omitted room notification preferences into canonical form. */
export function normalizeRoomNotificationPrefs(prefs?: RoomNotificationPrefs | null): RoomNotificationPrefs {
  const mode: NotificationMode =
    prefs?.mode === "important" || prefs?.mode === "muted" || prefs?.mode === "all" ? prefs.mode : (prefs?.mode ?? "all");
  const priority: NotificationPriority = prefs?.priority ?? "normal";
  const sound: NotificationSound = prefs?.sound ?? "default";
  const preview: NotificationPreview = prefs?.preview ?? "full";
  const mutedUntil =
    typeof prefs?.mutedUntil === "number" && Number.isFinite(prefs.mutedUntil) && prefs.mutedUntil >= 0
      ? Math.floor(prefs.mutedUntil)
      : undefined;
  const customTitle = prefs?.customTitle?.trim() ? prefs.customTitle.trim() : undefined;
  const icon = normalizeIcon(prefs?.icon);

  return {
    mode,
    ...(mutedUntil !== undefined ? { mutedUntil } : {}),
    priority,
    sound,
    preview,
    ...(customTitle !== undefined ? { customTitle } : {}),
    ...(icon !== undefined ? { icon } : {}),
  };
}

/** Returns true when all room notification fields match backwards-compatible defaults. */
export function isDefaultRoomNotificationPrefs(prefs?: RoomNotificationPrefs | null): boolean {
  const norm = normalizeRoomNotificationPrefs(prefs);
  return (
    norm.mode === DEFAULT_ROOM_NOTIFICATION_PREFS.mode &&
    norm.mutedUntil === undefined &&
    norm.priority === DEFAULT_ROOM_NOTIFICATION_PREFS.priority &&
    norm.sound === DEFAULT_ROOM_NOTIFICATION_PREFS.sound &&
    norm.preview === DEFAULT_ROOM_NOTIFICATION_PREFS.preview &&
    norm.customTitle === undefined &&
    norm.icon === undefined
  );
}

/** Computes the effective mode at `nowMs`, auto-treating expired `mutedUntil` windows as unmuted (`all`). */
export function effectiveNotificationMode(prefs?: RoomNotificationPrefs | null, nowMs = Date.now()): KnownNotificationMode {
  const p = normalizeRoomNotificationPrefs(prefs);
  const nowSecs = Math.floor(nowMs / 1000);
  if (typeof p.mutedUntil === "number" && nowSecs < p.mutedUntil) {
    return "muted";
  }
  if (p.mode === "muted" && typeof p.mutedUntil === "number") {
    return "all";
  }
  if (p.mode === "important") return "important";
  if (p.mode === "muted") return "muted";
  return "all";
}

/** Returns whether an event with `importance` should notify under `prefs` at `nowMs`. */
export function shouldDeliverRoomNotification(
  prefs: RoomNotificationPrefs | null | undefined,
  importance: "normal" | "important",
  nowMs = Date.now(),
): boolean {
  const eff = effectiveNotificationMode(prefs, nowMs);
  if (eff === "all") return true;
  if (eff === "important") return importance === "important";
  return false;
}

/** Maps room notification priority to Electron's native `Notification` urgency. */
export function priorityToElectronUrgency(priority: NotificationPriority): "low" | "normal" | "critical" {
  if (priority === "passive") return "low";
  if (priority === "time_sensitive") return "critical";
  return "normal";
}

export interface EvaluateNotificationInput {
  prefs?: RoomNotificationPrefs | null;
  importance: "normal" | "important";
  roomId: number;
  roomName?: string | null;
  senderLabel?: string | null;
  eventTitle?: string | null;
  body: string;
  deepLink?: string;
  quietHoursActive?: boolean;
  nowMs?: number;
}

export interface EvaluatedDesktopNotification {
  title: string;
  body: string;
  deepLink?: string;
  silent: boolean;
  urgency: "low" | "normal" | "critical";
  sound: NotificationSound;
  priority: NotificationPriority;
  icon: RoomNotificationIcon | null;
}

/** Evaluates delivery rules, quiet hours, preview privacy, custom title, sound, urgency, and icon for a desktop notification. */
export function evaluateRoomNotification(input: EvaluateNotificationInput): EvaluatedDesktopNotification | null {
  const p = normalizeRoomNotificationPrefs(input.prefs);
  if (!shouldDeliverRoomNotification(p, input.importance, input.nowMs)) {
    return null;
  }
  if (input.quietHoursActive && p.priority !== "time_sensitive") {
    return null;
  }

  const cleanEventTitle = input.eventTitle?.trim() ?? "";
  const cleanBody = input.body.replace(/\s+/g, " ").trim();
  if (!cleanBody && !cleanEventTitle) {
    return null;
  }

  const roomDisplay = p.customTitle || input.roomName?.trim() || "";
  let title: string;
  let body: string;
  let icon: RoomNotificationIcon | null;

  if (p.preview === "hidden") {
    title = HIDDEN_NOTIFICATION_TITLE;
    body = REDACTED_NOTIFICATION_BODY;
    icon = null;
  } else if (p.preview === "room_only") {
    title = roomDisplay || HIDDEN_NOTIFICATION_TITLE;
    body = REDACTED_NOTIFICATION_BODY;
    icon = p.icon ?? null;
  } else {
    if (cleanEventTitle) {
      title = p.customTitle ? `${p.customTitle} · ${cleanEventTitle}` : cleanEventTitle;
      body = cleanBody || REDACTED_NOTIFICATION_BODY;
    } else {
      title = roomDisplay || input.senderLabel?.trim() || HIDDEN_NOTIFICATION_TITLE;
      body = cleanBody;
    }
    icon = p.icon ?? null;
  }

  const priority = p.priority ?? "normal";
  const sound = p.sound ?? "default";
  return {
    title,
    body,
    ...(input.deepLink ? { deepLink: input.deepLink } : {}),
    silent: sound === "silent",
    urgency: priorityToElectronUrgency(priority),
    sound,
    priority,
    icon,
  };
}

function sameIcon(a?: RoomNotificationIcon | null, b?: RoomNotificationIcon | null): boolean {
  if (!a && !b) return true;
  if (!a || !b || a.kind !== b.kind) return false;
  if (a.kind === "badge" && b.kind === "badge") {
    return a.glyph === b.glyph && a.color.toUpperCase() === b.color.toUpperCase();
  }
  if (a.kind === "image" && b.kind === "image") {
    return a.path === b.path;
  }
  if (a.kind === "geometry" && b.kind === "geometry") {
    return a.shape === b.shape && (a.color ?? "").toUpperCase() === (b.color ?? "").toUpperCase();
  }
  return false;
}

export function areRoomNotificationPrefsEqual(a?: RoomNotificationPrefs | null, b?: RoomNotificationPrefs | null): boolean {
  const na = normalizeRoomNotificationPrefs(a);
  const nb = normalizeRoomNotificationPrefs(b);
  return (
    na.mode === nb.mode &&
    (na.mutedUntil ?? null) === (nb.mutedUntil ?? null) &&
    na.priority === nb.priority &&
    na.sound === nb.sound &&
    na.preview === nb.preview &&
    (na.customTitle ?? null) === (nb.customTitle ?? null) &&
    sameIcon(na.icon, nb.icon)
  );
}

/** Builds a minimal `RoomNotificationPatch` using explicit `null` for cleared fields. */
export function buildRoomNotificationPatch(current: RoomNotificationPrefs, draft: RoomNotificationPrefs): RoomNotificationPatch {
  const cur = normalizeRoomNotificationPrefs(current);
  const next = normalizeRoomNotificationPrefs(draft);
  const patch: RoomNotificationPatch = {};

  if (next.mode !== cur.mode) {
    patch.mode = next.mode;
  }
  const curMuted = cur.mutedUntil ?? null;
  const nextMuted = next.mode === "muted" ? (next.mutedUntil ?? null) : null;
  if (nextMuted !== curMuted) {
    patch.mutedUntil = nextMuted;
  }
  if (next.priority !== cur.priority) {
    patch.priority = next.priority;
  }
  if (next.sound !== cur.sound) {
    patch.sound = next.sound;
  }
  if (next.preview !== cur.preview) {
    patch.preview = next.preview;
  }
  const curTitle = cur.customTitle ?? null;
  const nextTitle = next.customTitle ?? null;
  if (nextTitle !== curTitle) {
    patch.customTitle = nextTitle;
  }
  if (!sameIcon(cur.icon, next.icon)) {
    patch.icon = next.icon ?? null;
  }

  return patch;
}

/** Applies a `RoomNotificationPatch` locally (for preview mode and optimistic updates), matching server semantics. */
export function applyRoomNotificationPatchLocal(
  roomId: number,
  current: RoomNotificationPrefs | null | undefined,
  patch: RoomNotificationPatch,
  nowMs = Date.now(),
): RoomNotificationPage {
  const next: RoomNotificationPrefs = normalizeRoomNotificationPrefs(current);

  if (patch.mode != null) {
    if ((patch.mode === "all" || patch.mode === "important") && patch.mutedUntil === undefined) {
      delete next.mutedUntil;
    }
    next.mode = patch.mode;
  }
  if (patch.mutedUntil === null) {
    delete next.mutedUntil;
  } else if (typeof patch.mutedUntil === "number") {
    next.mutedUntil = Math.max(0, Math.floor(patch.mutedUntil));
  }
  if (patch.priority != null) {
    next.priority = patch.priority;
  }
  if (patch.sound != null) {
    next.sound = patch.sound;
  }
  if (patch.preview != null) {
    next.preview = patch.preview;
  }
  if (patch.customTitle === null) {
    delete next.customTitle;
  } else if (typeof patch.customTitle === "string") {
    const titleRes = validateCustomTitle(patch.customTitle);
    if (titleRes.ok && titleRes.value) next.customTitle = titleRes.value;
    else delete next.customTitle;
  }
  if (patch.icon === null) {
    delete next.icon;
  } else if (patch.icon !== undefined) {
    next.icon = normalizeIcon(patch.icon);
  }

  const normalized = normalizeRoomNotificationPrefs(next);
  return {
    room: roomId,
    notifications: normalized,
    effectiveMode: effectiveNotificationMode(normalized, nowMs),
    updatedAt: new Date(nowMs).toISOString(),
  };
}

/** Formats remaining mute time in human-friendly form, or returns `null` when not muted. */
export function formatMuteRemaining(prefs: RoomNotificationPrefs | null | undefined, nowMs = Date.now()): string | null {
  const eff = effectiveNotificationMode(prefs, nowMs);
  if (eff !== "muted") return null;
  const mutedUntil = prefs?.mutedUntil;
  if (typeof mutedUntil !== "number") return "Until unmuted";
  const remainingSecs = Math.max(0, mutedUntil - Math.floor(nowMs / 1000));
  if (remainingSecs < 60) return "<1m left";
  const totalMins = Math.ceil(remainingSecs / 60);
  const hours = Math.floor(totalMins / 60);
  const mins = totalMins % 60;
  if (hours === 0) return `${mins}m left`;
  if (mins === 0) return `${hours}h left`;
  return `${hours}h ${mins}m left`;
}

/** Returns crisp high-contrast ink (`#FFFFFF` or `#15110E`) for a `#RRGGBB` badge background. */
export function badgeContrastColor(hexColor: string): "#FFFFFF" | "#15110E" {
  const m = /^#([0-9a-fA-F]{2})([0-9a-fA-F]{2})([0-9a-fA-F]{2})$/.exec(hexColor.trim());
  if (!m) return "#FFFFFF";
  const toLinear = (c: number) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  const r = toLinear(parseInt(m[1]!, 16));
  const g = toLinear(parseInt(m[2]!, 16));
  const b = toLinear(parseInt(m[3]!, 16));
  const lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return lum > 0.44 ? "#15110E" : "#FFFFFF";
}

export function notificationModeLabel(mode: NotificationMode): string {
  if (mode === "important") return "Important only";
  if (mode === "muted") return "Muted";
  return "All messages";
}

export function notificationSoundLabel(sound: NotificationSound): string {
  return NOTIFICATION_SOUND_OPTIONS.find((opt) => opt.value === sound)?.label ?? sound;
}

export function notificationPriorityLabel(priority: NotificationPriority): string {
  return NOTIFICATION_PRIORITY_OPTIONS.find((opt) => opt.value === priority)?.label ?? priority;
}

export function notificationPreviewLabel(preview: NotificationPreview): string {
  return NOTIFICATION_PREVIEW_OPTIONS.find((opt) => opt.value === preview)?.label ?? preview;
}
