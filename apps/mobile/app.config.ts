import type { ConfigContext, ExpoConfig } from "expo/config";
import { cidrOf, privateIpv4Ranges, privateIpv6Ranges } from "./src/api/localNetwork.ts";
import { PUSH_CHANNEL } from "./src/api/wire.ts";
import { readAccountSettings } from "./src/config/account.ts";
import { checkLiteUrl } from "./src/config/lite.ts";
import { readReleaseBuild, type ReleaseBuildConfig } from "./src/config/release.ts";

// android/ and ios/ are generated from this file by `expo prebuild` (Expo CNG) and never committed.

/**
 * The app's name and domain. The name is what the home screen shows; the domain gives the bundle id and the Android
 * package (opensecond.ai: ai.opensecond.mobile) and the URL scheme (opensecond://).
 */
const BRAND = { name: "OpenSecond", domain: "opensecond.ai" };
const appId = `${BRAND.domain.split(".").reverse().join(".")}.mobile`;
const scheme = BRAND.domain.split(".")[0];

/** The Android channel the server's pushes name. */
const pushChannel = PUSH_CHANNEL;

/**
 * The opensecond.ai account's build-time settings (src/config/account.ts, ADR 0007 section 5), unset in builds from source,
 * which have no account. A half-set or malformed set stops the build here, rather than shipping an app whose account
 * fails at its first use.
 */
export function checkAccountSettings(env: Record<string, string | undefined>): void {
  const account = readAccountSettings({
    publishableKey: env.EXPO_PUBLIC_OPENSECOND_CLERK_PUBLISHABLE_KEY,
    directoryUrl: env.EXPO_PUBLIC_OPENSECOND_DIRECTORY_URL,
    passkeys: env.EXPO_PUBLIC_OPENSECOND_PASSKEYS,
  });
  if (!account.ok) throw new Error(account.error);
}
checkAccountSettings(process.env);

/** Validates release build overrides from the environment and resolves version and build numbers. */
export function checkReleaseBuild(env: Record<string, string | undefined>): ReleaseBuildConfig {
  return readReleaseBuild({
    OPENSECOND_BUILD: env.OPENSECOND_BUILD,
    OPENSECOND_VERSION: env.OPENSECOND_VERSION,
  });
}
checkReleaseBuild(process.env);

/** Why the camera is asked for: photos, videos and scanned documents you attach to a message, and the pairing QR code. */
export const cameraReason =
  "OpenSecond uses the camera when you take a photo, record a video or scan a document to attach to a message, and to scan the QR code that pairs this phone with your server.";
/** Why the microphone is asked for: dictation into the message box, and the sound of videos you record. */
export const microphoneReason = "OpenSecond uses the microphone when you dictate a message and to record sound in videos you take.";
/** Why the photo library is asked for on iOS: showing recent photos in the composer's inline gallery. */
export const photoLibraryReason = "OpenSecond shows your recent photos in the message composer so you can pick and attach them.";
/** Why Health is asked for: Share Health sends daily totals, never raw samples, and nothing is written to Health. */
export const healthReason = "With Share Health on, OpenSecond sends your daily steps, sleep, heart and workouts to your own server.";
/** App Store Connect requires Health's write reason too whenever the HealthKit entitlement is there, though nothing is written. */
const healthWriteReason = "OpenSecond only reads from Health and never writes to it.";

/**
 * iOS's App Transport Security, as narrow as reaching a self-hosted server by private IP over plain http allows: the
 * server is often reached on a home network or a VPN's CGNAT address, without a certificate. So only the loopback,
 * private (RFC 1918, RFC 4193) and CGNAT (RFC 6598) ranges are exempt, the same ranges the sign-in screen allows plain
 * http to (src/api/localNetwork.ts). Host names always need https; localhost (the Simulator) is an unqualified name,
 * which ATS doesn't block.
 *
 * What Apple's documentation says (read 25 Nov 2026):
 * - NSAllowsLocalNetworking
 *   (https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowslocalnetworking):
 *   iOS 10 to 16 allow connections to IP addresses by default; "In iOS 17, iPadOS 17, and macOS 14, ATS no longer allows
 *   connections to IP addresses by default. Add individual IP addresses and classless inter-domain routing (CIDR)
 *   ranges in the NSExceptionDomains dictionary." NSAllowsLocalNetworking itself enables IP addresses in general, not
 *   only private ones, so it isn't used; nor NSAllowsArbitraryLoads, which turns ATS off.
 * - NSExceptionDomains
 *   (https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsexceptiondomains):
 *   "In iOS 17, iPadOS 17, and macOS 14, you can use an IPv4 address ... or an IPv6 address ... You can also use a
 *   classless inter-domain routing (CIDR) range".
 * Not yet confirmed on a device: the iOS Release run in README.md's manual checks covers it. If the CIDR keys turn out
 * to be ignored, fall back to NSAllowsLocalNetworking, with the app's own rule still in front of it.
 */
const plainHttpExceptions = Object.fromEntries(
  [...privateIpv4Ranges.map(cidrOf), ...privateIpv6Ranges].map((range) => [range, { NSExceptionAllowsInsecureHTTPLoads: true }]),
);

/** Validates optional Ember Lite endpoint overrides at config time. */
export function checkLiteSettings(env: Record<string, string | undefined>): string | undefined {
  const raw = env.EXPO_PUBLIC_OPENSECOND_LITE_URL ?? env.OPENSECOND_LITE_URL;
  if (!raw || raw.trim() === "") return undefined;
  const checked = checkLiteUrl(raw);
  if (!checked.ok) throw new Error(checked.error);
  return checked.url;
}

/**
 * Builds the Expo config from `config` and `env`.
 * Release builds set OPENSECOND_VERSION and OPENSECOND_BUILD, from a shared or a mobile tag or given apart (docs/releasing.md);
 * local dev builds leave them unset.
 */
export function createExpoConfig(config: ConfigContext["config"], env: Record<string, string | undefined> = process.env): ExpoConfig {
  checkAccountSettings(env);
  const release = checkReleaseBuild(env);
  const opensecondLiteUrl = checkLiteSettings(env);
  // What differs between builders comes from the environment (env.example): the Firebase file, the Apple team and, at
  // Gradle time, the release keystore (plugins/withReleaseSigning.js). The server is typed in at pairing, never built in.
  const googleServicesFile = env.GOOGLE_SERVICES_FILE;
  const appleTeamId = env.APPLE_TEAM_ID;

  return {
    ...config,
    ...(opensecondLiteUrl ? { extra: { ...(config.extra ?? {}), opensecondLiteUrl } } : {}),
    name: BRAND.name,
    slug: "opensecond",
    scheme,
    version: release.version,
    orientation: "default",
    // The OpenSecond eclipse, white on obsidian (assets/brand/render.py); iOS and Android get their own variants below.
    icon: "./assets/icon.png",
    userInterfaceStyle: "automatic",
    platforms: ["android", "ios"],
    ios: {
      bundleIdentifier: appId,
      // iOS 18's home screen styles: dark draws the eclipse on the system's dark backdrop, tinted is greyscale for the tint.
      icon: { light: "./assets/icon.png", dark: "./assets/icon-dark.png", tinted: "./assets/icon-tinted.png" },
      buildNumber: release.iosBuildNumber,
      supportsTablet: false,
      ...(appleTeamId ? { appleTeamId } : {}),
      // Share Health (modules/health): reading HealthKit, and Health waking the app for new data. Nothing is written to it,
      // and no clinical records are read, so the access list is empty.
      entitlements: {
        "com.apple.developer.healthkit": true,
        "com.apple.developer.healthkit.access": [],
        "com.apple.developer.healthkit.background-delivery": true,
      },
      infoPlist: {
        NSAppTransportSecurity: { NSExceptionDomains: plainHttpExceptions },
        NSPhotoLibraryUsageDescription: photoLibraryReason,
        NSHealthShareUsageDescription: healthReason,
        NSHealthUpdateUsageDescription: healthWriteReason,
        // What a task is doing shows in the Dynamic Island and on the Lock Screen (plugins/withLiveActivities.js).
        NSSupportsLiveActivities: true,
        NSSupportsLiveActivitiesFrequentUpdates: true,
        // No encryption of its own beyond HTTPS: TestFlight needs no export compliance answer.
        ITSAppUsesNonExemptEncryption: false,
        ...(release.fullVersion ? { OpenSecondVersion: release.fullVersion } : {}),
      },
    },
    android: {
      package: appId,
      versionCode: release.androidVersionCode,
      // Android 13 on: a back swipe shows where it goes before it gets there.
      predictiveBackGestureEnabled: true,
      // The eclipse inside the adaptive icon's safe zone, on obsidian; the monochrome layer is Android 13's themed icon.
      adaptiveIcon: {
        foregroundImage: "./assets/adaptive-foreground.png",
        backgroundImage: "./assets/adaptive-background.png",
        monochromeImage: "./assets/adaptive-monochrome.png",
        backgroundColor: "#0A0A0B",
      },
      // FCM push: without the file the app builds and runs, only without push.
      ...(googleServicesFile ? { googleServicesFile } : {}),
    },
    plugins: [
      "expo-secure-store",
      "expo-sqlite",
      // The native tab bar: Material 3's bottom navigation on Android wants a Material 3 app theme.
      ["react-native-bottom-tabs", { theme: "material3" }],
      // The server's pushes name this channel (its name on the wire); FCM uses it too for any that arrive before
      // the app made it.
      ["expo-notifications", { defaultChannel: pushChannel, icon: "./assets/notification-icon.png", color: "#E0501E" }],
      // Plain HTTP to a server on a private network, in release builds too. Android's network security config can't name
      // address ranges (only hosts), so cleartext is on for the app and the sign-in screen keeps plain http to private and
      // CGNAT addresses and localhost (src/api/localNetwork.ts); host names always need https.
      ["expo-build-properties", { android: { usesCleartextTraffic: true } }],
      // Dictation into the message box records the microphone; nothing plays or records in the background.
      ["expo-audio", { microphonePermission: microphoneReason, enableBackgroundPlayback: false }],
      // expo-camera scans pairing QR codes and documents; it records no video itself, so it asks for no microphone on
      // Android. Each plugin gets the same reasons: one given none puts in its own default.
      ["expo-camera", { cameraPermission: cameraReason, microphonePermission: microphoneReason, recordAudioAndroid: false }],
      // Photos and videos come from the photo picker or the system camera; a video's sound needs the microphone
      // (RECORD_AUDIO on Android, which expo-audio asks for too).
      [
        "expo-image-picker",
        {
          cameraPermission: cameraReason,
          microphonePermission: microphoneReason,
          photosPermission: "Pictures you pick go to OpenSecond with your message.",
        },
      ],
      "expo-video",
      // The camera is optional on Android: the app installs on a device without one.
      "./plugins/withScannerCamera.js",
      "./plugins/withNativeCrypto.js",
      "./plugins/withNativeQuic.js",
      "./plugins/withReleaseSigning.js",
      ["./plugins/withRoomNotificationIcons.js", { enableExtension: env.OPENSECOND_IOS_NOTIFICATION_EXTENSION === "1" }],
      ["./plugins/withNotificationPreHydration.js", { enableExtension: env.OPENSECOND_IOS_NOTIFICATION_PREHYDRATION === "1" }],
      ["./plugins/withLiveActivities.js", { enableExtension: env.OPENSECOND_IOS_LIVE_ACTIVITY_EXTENSION === "1" }],
    ],
  };
}

export default ({ config }: ConfigContext): ExpoConfig => createExpoConfig(config, process.env);
