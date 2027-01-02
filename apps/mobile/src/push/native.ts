import type { LinkingOptions } from "@react-navigation/native";
import * as Application from "expo-application";
import * as Device from "expo-device";
import * as Notifications from "expo-notifications";
import { AndroidImportance } from "expo-notifications";
import { Linking, Platform } from "react-native";
import { shouldSuppressForegroundPush, type AnswerPeekEvent } from "@opensecond/client-sync/chatMotions";
import type { ApnsEnv, OpenSecondState, RoomRow } from "@/api";
import { isSsoCallbackUrl } from "@/navigation/opensecondLink";
import { roomIdFromAppLink } from "@/state/roomSync";
import { syncBaseAndroidChannels, syncRoomAndroidChannels, type AndroidChannelImportanceLevel, type AndroidChannelSpec } from "./channels";
import { tappedLink } from "./link";
import { parsePushMetadata, roomLinkFromMetadata } from "./metadata";
import { apnsEnv, type PushPlatform } from "./registration";

// expo-notifications behind PushPlatform. getDevicePushTokenAsync gives the native token, which is what the server sends
// to (not Expo's push service): FCM's on Android, the APNs device token (hex) on an iPhone.

const MAX_RECENT_PEEKS = 50;
const PEEK_RETENTION_MS = 60_000;
const recentAnswerPeeks: AnswerPeekEvent[] = [];

/** Records an in-app answer peek banner so duplicate foreground OS pushes are suppressed. */
export function recordAnswerPeek(event: AnswerPeekEvent): void {
  const cutoff = event.receivedAtMs - PEEK_RETENTION_MS;
  while (recentAnswerPeeks.length > 0 && recentAnswerPeeks[0]!.receivedAtMs < cutoff) {
    recentAnswerPeeks.shift();
  }
  recentAnswerPeeks.push(event);
  if (recentAnswerPeeks.length > MAX_RECENT_PEEKS) {
    recentAnswerPeeks.splice(0, recentAnswerPeeks.length - MAX_RECENT_PEEKS);
  }
}

/** Returns true when a foreground OS push duplicates a recently shown answer peek banner. */
export function shouldSuppressForegroundPushForRoom(
  roomId: number,
  messageId: number | null | undefined,
  nowMs = Date.now(),
  windowMs?: number,
): boolean {
  return shouldSuppressForegroundPush(recentAnswerPeeks, roomId, messageId, nowMs, windowMs);
}

/** Clears recorded in-app answer peek events (used by tests and sign-out cleanup). */
export function clearAnswerPeekHistory(): void {
  recentAnswerPeeks.length = 0;
}

function readPushMessageId(data: unknown, trigger?: unknown): number | null {
  const candidates: unknown[] = [data];
  if (typeof trigger === "object" && trigger !== null && !Array.isArray(trigger)) {
    const rec = trigger as Record<string, unknown>;
    if ("payload" in rec) candidates.push(rec.payload);
    if ("remoteMessage" in rec && typeof rec.remoteMessage === "object" && rec.remoteMessage !== null) {
      candidates.push((rec.remoteMessage as Record<string, unknown>).data);
    }
  }
  for (const candidate of candidates) {
    if (typeof candidate !== "object" || candidate === null || Array.isArray(candidate)) continue;
    const rec = candidate as Record<string, unknown>;
    for (const key of ["message_id", "messageId"] as const) {
      const raw = rec[key];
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

/** Foreground OS notification policy: suppresses banners that duplicate a recent in-app answer peek. */
export async function handleForegroundNotification(notification: Notifications.Notification): Promise<Notifications.NotificationBehavior> {
  const metadata = parsePushMetadata(notification.request.content.data, notification.request.trigger);
  const messageId = readPushMessageId(notification.request.content.data, notification.request.trigger);
  const suppressed = metadata?.roomId != null && shouldSuppressForegroundPushForRoom(metadata.roomId, messageId);
  if (suppressed) {
    return {
      shouldShowBanner: false,
      shouldShowList: true,
      shouldPlaySound: false,
      shouldSetBadge: false,
    };
  }
  const quiet = metadata?.sound === "silent" || metadata?.priority === "passive";
  return {
    shouldShowBanner: true,
    shouldShowList: true,
    shouldPlaySound: !quiet,
    shouldSetBadge: false,
  };
}

// One of the server's alerts while the app is open still shows unless an in-app peek banner already announced it.
Notifications.setNotificationHandler({
  handleNotification: handleForegroundNotification,
});

const ios = Platform.OS === "ios";

const IMPORTANCE_MAP: Record<AndroidChannelImportanceLevel, AndroidImportance> = {
  low: AndroidImportance.LOW,
  default: AndroidImportance.DEFAULT,
  high: AndroidImportance.HIGH,
  max: AndroidImportance.MAX,
};

async function applyAndroidChannel(spec: AndroidChannelSpec): Promise<void> {
  await Notifications.setNotificationChannelAsync(spec.id, {
    name: spec.name,
    description: spec.description,
    importance: IMPORTANCE_MAP[spec.importance],
    sound: spec.sound,
    enableVibrate: spec.enableVibrate,
    bypassDnd: spec.bypassDnd,
    ...(spec.lightColor ? { lightColor: spec.lightColor, enableLights: true } : {}),
  });
}

async function removeAndroidChannel(channelId: string): Promise<void> {
  await Notifications.deleteNotificationChannelAsync(channelId);
}

/** Syncs per-room Android notification channels from a list of room summaries (no-op on iOS). */
export async function syncRoomNotificationChannels(rooms: readonly Pick<RoomRow, "id" | "name" | "notifications">[]): Promise<void> {
  if (ios) return;
  await syncRoomAndroidChannels(rooms, applyAndroidChannel, removeAndroidChannel);
}

/** Syncs per-room Android notification channels from a hydrated `/api/state` snapshot (no-op on iOS). */
export async function syncRoomNotificationChannelsFromState(state: Pick<OpenSecondState, "rooms">): Promise<void> {
  if (ios || !Array.isArray(state.rooms)) return;
  await syncRoomNotificationChannels(state.rooms);
}

/** The aps-environment of the profile this build was signed with, or null without one (or when it can't be read). */
async function apsEnvironment(): Promise<string | null> {
  try {
    return await Application.getIosPushNotificationServiceEnvironmentAsync();
  } catch {
    return null;
  }
}

/** The APNs service this build's tokens belong to: the device token's and the live activities'. */
export async function apnsEnvironment(): Promise<ApnsEnv> {
  return apnsEnv(await apsEnvironment(), Device.isDevice);
}

export const expoPush: PushPlatform = {
  async prepare() {
    if (ios) return;
    await syncBaseAndroidChannels(applyAndroidChannel);
  },
  async permission() {
    const { status, canAskAgain } = await Notifications.getPermissionsAsync();
    return { status, canAskAgain };
  },
  async requestPermission() {
    return (await Notifications.requestPermissionsAsync({ ios: { allowAlert: true, allowBadge: true, allowSound: true } })).granted;
  },
  async token() {
    return String((await Notifications.getDevicePushTokenAsync()).data);
  },
  async address(token) {
    if (!ios) return { token, platform: "android" };
    return { token, env: await apnsEnvironment() };
  },
  onTokenChange(listener) {
    const subscription = Notifications.addPushTokenListener((token) => listener(String(token.data)));
    return () => subscription.remove();
  },
  async forget() {
    // On Android this deletes the FCM token. iOS keeps its APNs token (Apple advises against unregistering), and the
    // server forgets it with the sign-out.
    if (!ios) await Notifications.unregisterForNotificationsAsync();
  },
};

export interface NotificationOpenEvent {
  link: string;
  roomId: number | null;
}

/** The link and optional room id a tapped notification carries, wherever its platform put the server's data. */
function responseOpenEvent(response: Notifications.NotificationResponse | null): NotificationOpenEvent | null {
  if (!response) return null;
  const { content, trigger } = response.notification.request;
  const metadata = parsePushMetadata(content.data, trigger);
  const link = tappedLink(content.data, trigger) ?? roomLinkFromMetadata(metadata);
  if (!link) return null;
  return { link, roomId: metadata?.roomId ?? roomIdFromAppLink(link) };
}

/** React Navigation's links, with the ones a tapped notification opens (cold start and while running). */
export function createNotificationLinking(
  onOpen?: (event: NotificationOpenEvent) => void,
): Pick<LinkingOptions<object>, "getInitialURL" | "subscribe"> {
  return {
    async getInitialURL() {
      const initial = await Linking.getInitialURL();
      if (initial && !isSsoCallbackUrl(initial)) return initial;
      const opened = responseOpenEvent(Notifications.getLastNotificationResponse());
      if (opened) {
        onOpen?.(opened);
        return opened.link;
      }
      return null;
    },
    subscribe(listener) {
      const links = Linking.addEventListener("url", ({ url }) => {
        if (!isSsoCallbackUrl(url)) listener(url);
      });
      const taps = Notifications.addNotificationResponseReceivedListener((response) => {
        const opened = responseOpenEvent(response);
        if (opened) {
          onOpen?.(opened);
          listener(opened.link);
        }
      });
      return () => {
        links.remove();
        taps.remove();
      };
    },
  };
}

/** Default linking hooks without side-effect callbacks. */
export const notificationLinking = createNotificationLinking();
