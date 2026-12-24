import { LINK_SCHEME, type RoomNotificationIcon } from "@/api";
import { isAppLink } from "@/config";
import { validateBadgeColor, validateBadgeGlyph, validateGeometryShape, validateImageIconPath } from "@/features/notifications/model";

export interface PushNotificationMetadata {
  link: string | null;
  roomId: number | null;
  roomName: string | null;
  roomIcon: RoomNotificationIcon | null;
  channelId: string | null;
  thread: string | null;
  priority: string | null;
  sound: string | null;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : null;
}

function triggerPayloadRecords(trigger: unknown): Record<string, unknown>[] {
  const rec = asRecord(trigger);
  if (!rec) return [];
  const out: Record<string, unknown>[] = [];
  if ("remoteMessage" in rec) {
    const remote = asRecord(rec.remoteMessage);
    const data = asRecord(remote?.data);
    if (data) out.push(data);
  }
  if ("payload" in rec) {
    const payload = asRecord(rec.payload);
    if (payload) out.push(payload);
  }
  return out;
}

function readStringField(records: readonly Record<string, unknown>[], ...keys: string[]): string | null {
  for (const record of records) {
    for (const key of keys) {
      const value = record[key];
      if (typeof value === "string") {
        const trimmed = value.trim();
        if (trimmed !== "") return trimmed;
      }
    }
  }
  return null;
}

function readRoomId(records: readonly Record<string, unknown>[]): number | null {
  for (const record of records) {
    for (const key of ["room_id", "room"] as const) {
      const raw = record[key];
      if (typeof raw === "number" && Number.isInteger(raw) && raw > 0) return raw;
      if (typeof raw === "string") {
        const trimmed = raw.trim();
        if (/^\d+$/.test(trimmed)) {
          const parsed = Number.parseInt(trimmed, 10);
          if (Number.isSafeInteger(parsed) && parsed > 0) return parsed;
        }
      }
    }
  }
  return null;
}

/** Parses `room_icon` metadata from either an APNs dictionary object or an FCM JSON-encoded string. */
export function parseRoomIconMetadata(raw: unknown): RoomNotificationIcon | null {
  let candidate: unknown = raw;
  if (typeof candidate === "string") {
    const trimmed = candidate.trim();
    if (trimmed === "") return null;
    try {
      candidate = JSON.parse(trimmed);
    } catch {
      return null;
    }
  }
  const obj = asRecord(candidate);
  if (!obj) return null;
  if (obj.kind === "badge") {
    if (typeof obj.glyph !== "string" || typeof obj.color !== "string") return null;
    const glyph = validateBadgeGlyph(obj.glyph);
    const color = validateBadgeColor(obj.color);
    if (!glyph.ok || !color.ok) return null;
    return { kind: "badge", glyph: glyph.value, color: color.value };
  }
  if (obj.kind === "image") {
    if (typeof obj.path !== "string") return null;
    const path = validateImageIconPath(obj.path);
    if (!path.ok) return null;
    return { kind: "image", path: path.value };
  }
  if (obj.kind === "geometry") {
    if (typeof obj.shape !== "string") return null;
    const shape = validateGeometryShape(obj.shape);
    if (!shape.ok) return null;
    if (obj.color === undefined || obj.color === null) return { kind: "geometry", shape: shape.value };
    if (typeof obj.color !== "string") return null;
    const color = validateBadgeColor(obj.color);
    if (!color.ok) return null;
    return { kind: "geometry", shape: shape.value, color: color.value };
  }
  return null;
}

/** Extracts normalized room/icon/sound/priority/link metadata from Expo notification content data & native trigger payload. */
export function parsePushMetadata(data: unknown, trigger?: unknown): PushNotificationMetadata | null {
  const records: Record<string, unknown>[] = [];
  const dataRecord = asRecord(data);
  if (dataRecord) records.push(dataRecord);
  for (const payload of triggerPayloadRecords(trigger)) records.push(payload);
  if (records.length === 0) return null;

  const rawLink = readStringField(records, "link");
  const link = rawLink && isAppLink(rawLink) ? rawLink : null;

  const roomId = readRoomId(records);
  const roomName = readStringField(records, "room_name");
  const channelId = readStringField(records, "channel_id", "channelId");
  const thread = readStringField(records, "thread", "group");
  const priority = readStringField(records, "priority");
  const sound = readStringField(records, "sound");

  let roomIcon: RoomNotificationIcon | null = null;
  for (const record of records) {
    if (record.room_icon !== undefined) {
      roomIcon = parseRoomIconMetadata(record.room_icon);
      if (roomIcon !== null) break;
    }
  }

  if (
    link === null &&
    roomId === null &&
    roomName === null &&
    roomIcon === null &&
    channelId === null &&
    thread === null &&
    priority === null &&
    sound === null
  ) {
    return null;
  }

  return { link, roomId, roomName, roomIcon, channelId, thread, priority, sound };
}

/** Resolves a deep link from parsed push metadata, falling back to `opensecond://chat?room=<id>` when only `room_id` is set. */
export function roomLinkFromMetadata(meta: PushNotificationMetadata | null): string | null {
  if (!meta) return null;
  if (meta.link) return meta.link;
  if (meta.roomId !== null && meta.roomId > 0) return `${LINK_SCHEME}chat?room=${meta.roomId}`;
  return null;
}
