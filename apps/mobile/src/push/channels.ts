import { PUSH_CHANNEL, type RoomNotificationPrefs, type RoomRow } from "@/api";
import {
  asKnownPriority,
  asKnownSound,
  effectiveNotificationMode,
  isDefaultRoomNotificationPrefs,
  normalizeRoomNotificationPrefs,
} from "@/features/notifications/model";

export type AndroidChannelImportanceLevel = "low" | "default" | "high" | "max";

export interface AndroidChannelSpec {
  id: string;
  name: string;
  description: string;
  importance: AndroidChannelImportanceLevel;
  /** Logical sound preset name (`null` when silent/muted, `"default"`, or preset tone). */
  soundPreset: string | null;
  /** Sound passed to `expo-notifications` (`null` for silent, `"default"` unless custom raw audio is bundled). */
  sound: "default" | null;
  enableVibrate: boolean;
  bypassDnd: boolean;
  lightColor?: string;
}

const BASE_CHANNEL_DEFS: readonly {
  suffix: string;
  name: string;
  description: string;
  importance: AndroidChannelImportanceLevel;
  soundPreset: string | null;
  sound: "default" | null;
  enableVibrate: boolean;
  bypassDnd: boolean;
}[] = [
  {
    suffix: "",
    name: "OpenSecond",
    description: "OpenSecond's messages and what needs you",
    importance: "high",
    soundPreset: "default",
    sound: "default",
    enableVibrate: true,
    bypassDnd: false,
  },
  {
    suffix: "_passive",
    name: "OpenSecond (Passive)",
    description: "Quiet room updates delivered without waking the screen",
    importance: "low",
    soundPreset: "default",
    sound: "default",
    enableVibrate: false,
    bypassDnd: false,
  },
  {
    suffix: "_urgent",
    name: "OpenSecond (Time-Sensitive)",
    description: "Urgent room alerts and needs-you requests",
    importance: "max",
    soundPreset: "default",
    sound: "default",
    enableVibrate: true,
    bypassDnd: true,
  },
  {
    suffix: "_silent",
    name: "OpenSecond (Silent)",
    description: "Silent notifications without sound or vibration",
    importance: "low",
    soundPreset: null,
    sound: null,
    enableVibrate: false,
    bypassDnd: false,
  },
  {
    suffix: "_chime",
    name: "OpenSecond (Chime)",
    description: "Channel alerts using the Chime tone",
    importance: "high",
    soundPreset: "chime",
    sound: "default",
    enableVibrate: true,
    bypassDnd: false,
  },
  {
    suffix: "_ember",
    name: "OpenSecond (Ember)",
    description: "Channel alerts using the Ember tone",
    importance: "high",
    soundPreset: "ember",
    sound: "default",
    enableVibrate: true,
    bypassDnd: false,
  },
  {
    suffix: "_pulse",
    name: "OpenSecond (Pulse)",
    description: "Channel alerts using the Pulse tone",
    importance: "high",
    soundPreset: "pulse",
    sound: "default",
    enableVibrate: true,
    bypassDnd: false,
  },
  {
    suffix: "_glass",
    name: "OpenSecond (Glass)",
    description: "Channel alerts using the Glass tone",
    importance: "high",
    soundPreset: "glass",
    sound: "default",
    enableVibrate: true,
    bypassDnd: false,
  },
  {
    suffix: "_knock",
    name: "OpenSecond (Knock)",
    description: "Channel alerts using the Knock tone",
    importance: "high",
    soundPreset: "knock",
    sound: "default",
    enableVibrate: true,
    bypassDnd: false,
  },
];

/** Returns all canonical Android notification channels matching the server's FCM channel IDs. */
export function buildBaseAndroidChannels(): AndroidChannelSpec[] {
  const prefix = PUSH_CHANNEL;
  return BASE_CHANNEL_DEFS.map((def) => ({
    id: `${prefix}${def.suffix}`,
    name: def.name,
    description: def.description,
    importance: def.importance,
    soundPreset: def.soundPreset,
    sound: def.sound,
    enableVibrate: def.enableVibrate,
    bypassDnd: def.bypassDnd,
  }));
}

export const ANDROID_BASE_CHANNELS: readonly AndroidChannelSpec[] = buildBaseAndroidChannels();

/** Resolves the canonical server FCM channel id for `(sound, priority)`. */
export function channelIdForPrefs(prefs: Pick<RoomNotificationPrefs, "sound" | "priority">): string {
  const prefix = PUSH_CHANNEL;
  const sound = asKnownSound(prefs.sound);
  const priority = asKnownPriority(prefs.priority);

  switch (sound) {
    case "silent":
      return `${prefix}_silent`;
    case "default":
      switch (priority) {
        case "passive":
          return `${prefix}_passive`;
        case "normal":
          return prefix;
        case "time_sensitive":
          return `${prefix}_urgent`;
      }
    case "chime":
    case "ember":
    case "pulse":
    case "glass":
    case "knock":
      return `${prefix}_${sound}`;
  }
}

export function roomChannelId(roomId: number): string {
  return `${PUSH_CHANNEL}_room_${roomId}`;
}

/** Builds the Android notification channel spec for a room with customized notification prefs. */
export function buildRoomChannelSpec(
  room: Pick<RoomRow, "id" | "name">,
  prefsInput: Partial<RoomNotificationPrefs>,
  nowMs = Date.now(),
): AndroidChannelSpec {
  const prefs = normalizeRoomNotificationPrefs(prefsInput);
  const effective = effectiveNotificationMode(prefs, nowMs);
  const muted = effective === "muted";

  let importance: AndroidChannelImportanceLevel = "high";
  if (muted || prefs.priority === "passive") importance = "low";
  else if (prefs.priority === "time_sensitive") importance = "max";

  const soundPreset = muted || prefs.sound === "silent" ? null : prefs.sound === "default" ? "default" : prefs.sound;
  const sound: "default" | null = soundPreset === null ? null : "default";
  const enableVibrate = !muted && prefs.sound !== "silent" && prefs.priority !== "passive";
  const bypassDnd = !muted && prefs.priority === "time_sensitive";

  const lightColor = prefs.icon?.kind === "badge" || prefs.icon?.kind === "geometry" ? prefs.icon.color : null;
  return {
    id: roomChannelId(room.id),
    name: prefs.customTitle ?? room.name,
    description: `Notifications for ${room.name}`,
    importance,
    soundPreset,
    sound,
    enableVibrate,
    bypassDnd,
    ...(lightColor ? { lightColor } : {}),
  };
}

function fingerprint(spec: AndroidChannelSpec): string {
  return JSON.stringify([
    spec.id,
    spec.name,
    spec.description,
    spec.importance,
    spec.soundPreset,
    spec.sound,
    spec.enableVibrate,
    spec.bypassDnd,
    spec.lightColor ?? null,
  ]);
}

export type SetAndroidChannel = (spec: AndroidChannelSpec) => Promise<void>;
export type DeleteAndroidChannel = (channelId: string) => Promise<void>;

export interface AndroidChannelSyncState {
  fingerprints: Map<string, string>;
}

export function createAndroidChannelSyncState(): AndroidChannelSyncState {
  return { fingerprints: new Map<string, string>() };
}

/** Registers all 9 server-matched Android base channels (`opensecond`, `opensecond_passive`, `opensecond_urgent`, `opensecond_silent`, preset tones). */
export async function syncBaseAndroidChannels(setChannel: SetAndroidChannel, cache?: AndroidChannelSyncState): Promise<void> {
  for (const spec of buildBaseAndroidChannels()) {
    const sig = fingerprint(spec);
    if (cache && cache.fingerprints.get(spec.id) === sig) continue;
    await setChannel(spec);
    cache?.fingerprints.set(spec.id, sig);
  }
}

/** Creates/updates per-room Android channels for customized rooms and deletes channels that reverted to defaults. */
export async function syncRoomAndroidChannels(
  rooms: readonly Pick<RoomRow, "id" | "name" | "notifications">[],
  setChannel: SetAndroidChannel,
  deleteChannel?: DeleteAndroidChannel,
  cache: AndroidChannelSyncState = defaultSyncCache,
  nowMs = Date.now(),
): Promise<void> {
  for (const room of rooms) {
    const id = roomChannelId(room.id);
    if (!room.notifications || isDefaultRoomNotificationPrefs(room.notifications)) {
      if (cache.fingerprints.has(id)) {
        if (deleteChannel) await deleteChannel(id);
        cache.fingerprints.delete(id);
      }
      continue;
    }
    const spec = buildRoomChannelSpec(room, room.notifications, nowMs);
    const sig = fingerprint(spec);
    if (cache.fingerprints.get(id) === sig) continue;
    await setChannel(spec);
    cache.fingerprints.set(id, sig);
  }
}

const defaultSyncCache = createAndroidChannelSyncState();

export function resetAndroidChannelSyncCache(): void {
  defaultSyncCache.fingerprints.clear();
}
