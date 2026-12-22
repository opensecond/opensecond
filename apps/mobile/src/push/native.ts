import type { LinkingOptions } from "@react-navigation/native";
import * as Application from "expo-application";
import * as Device from "expo-device";
import * as Notifications from "expo-notifications";
import { AndroidImportance } from "expo-notifications";
import { Linking, Platform } from "react-native";
import type { ApnsEnv, OpenSecondState, RoomRow } from "@/api";
import { isSsoCallbackUrl } from "@/navigation/opensecondLink";
import { roomIdFromAppLink } from "@/state/roomSync";
import { syncBaseAndroidChannels, syncRoomAndroidChannels, type AndroidChannelImportanceLevel, type AndroidChannelSpec } from "./channels";
import { tappedLink } from "./link";
import { parsePushMetadata, roomLinkFromMetadata } from "./metadata";
import { apnsEnv, type PushPlatform } from "./registration";

// expo-notifications behind PushPlatform. getDevicePushTokenAsync gives the native token, which is what the server sends
// to (not Expo's push service): FCM's on Android, the APNs device token (hex) on an iPhone.

// One of the server's alerts while the app is open still shows: the server already holds those for the room on screen.
Notifications.setNotificationHandler({
  handleNotification: async (notification) => {
    const metadata = parsePushMetadata(notification.request.content.data, notification.request.trigger);
    const quiet = metadata?.sound === "silent" || metadata?.priority === "passive";
    return {
      shouldShowBanner: true,
      shouldShowList: true,
      shouldPlaySound: !quiet,
      shouldSetBadge: false,
    };
  },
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
