import { describe, expect, it } from "vitest";
import appConfig, { cameraReason, createExpoConfig, microphoneReason, photoLibraryReason } from "../../app.config";
import { cidrOf, privateIpv4Ranges, privateIpv6Ranges } from "@/api/localNetwork";
import { PUSH_CHANNEL } from "@/api/wire";
import { channelId } from "@/push/link";
import { DEFAULT_ANDROID_BUILD_NUMBER, DEFAULT_IOS_BUILD_NUMBER, DEFAULT_VERSION } from "./release";

const config = appConfig({ config: {} } as Parameters<typeof appConfig>[0]);

describe("app.config", () => {
  it("lets plain http reach only the private ranges on iOS, never every host", () => {
    const ats = config.ios?.infoPlist?.NSAppTransportSecurity as Record<string, unknown>;
    expect(ats).not.toHaveProperty("NSAllowsArbitraryLoads");
    expect(ats).not.toHaveProperty("NSAllowsLocalNetworking");
    const exceptions = ats.NSExceptionDomains as Record<string, unknown>;
    expect(Object.keys(exceptions).sort()).toEqual([...privateIpv4Ranges.map(cidrOf), ...privateIpv6Ranges].sort());
    for (const exception of Object.values(exceptions)) expect(exception).toEqual({ NSExceptionAllowsInsecureHTTPLoads: true });
  });

  it("names the app from its domain", () => {
    expect(config.ios?.bundleIdentifier).toBe("ai.opensecond.mobile");
    expect(config.android?.package).toBe("ai.opensecond.mobile");
    expect(config.scheme).toBe("opensecond");
  });

  it("includes the expo-sqlite and native crypto config plugins", () => {
    expect(config.plugins).toContain("expo-sqlite");
    expect(config.plugins).toContain("./plugins/withNativeCrypto.js");
  });

  it("makes the push channel the server names, the one the app creates", () => {
    const notifications = config.plugins?.find((p) => Array.isArray(p) && p[0] === "expo-notifications") as [
      string,
      { defaultChannel: string },
    ];
    expect(notifications[1].defaultChannel).toBe(PUSH_CHANNEL);
    expect(channelId).toBe(notifications[1].defaultChannel);
  });

  it("says why it wants the camera and the microphone, the same in every plugin that asks", () => {
    expect(cameraReason).toMatch(/photo/);
    expect(cameraReason).toMatch(/video/);
    expect(cameraReason).toMatch(/scan a document/);
    expect(microphoneReason).toMatch(/videos/);
    const options = (name: string) =>
      (config.plugins?.find((p) => Array.isArray(p) && p[0] === name) as [string, Record<string, unknown>])[1];
    for (const name of ["expo-camera", "expo-image-picker"]) {
      expect(options(name).cameraPermission).toBe(cameraReason);
      expect(options(name).microphonePermission).toBe(microphoneReason);
    }
    expect(options("expo-audio").microphonePermission).toBe(microphoneReason);
  });

  it("falls back to local development build numbers when OPENSECOND_BUILD and OPENSECOND_VERSION are unset", () => {
    const dev = createExpoConfig({}, {});
    expect(dev.version).toBe(DEFAULT_VERSION);
    expect(dev.ios?.buildNumber).toBe(String(DEFAULT_IOS_BUILD_NUMBER));
    expect(dev.android?.versionCode).toBe(DEFAULT_ANDROID_BUILD_NUMBER);
    expect(dev.ios?.infoPlist).not.toHaveProperty("OpenSecondVersion");
    expect(dev.ios).not.toHaveProperty("appleTeamId");
    expect(dev.android).not.toHaveProperty("googleServicesFile");
  });

  it("wires OPENSECOND_BUILD, OPENSECOND_VERSION, APPLE_TEAM_ID, and GOOGLE_SERVICES_FILE into the config", () => {
    const release = createExpoConfig(
      {},
      {
        OPENSECOND_BUILD: "10006",
        OPENSECOND_VERSION: "0.1.0-alpha.6",
        APPLE_TEAM_ID: "ABCDE12345",
        GOOGLE_SERVICES_FILE: "/path/to/google-services.json",
      },
    );
    expect(release.version).toBe("0.1.0");
    expect(release.ios?.buildNumber).toBe("10006");
    expect(release.android?.versionCode).toBe(10_006);
    expect(release.ios?.infoPlist?.OpenSecondVersion).toBe("0.1.0-alpha.6");
    expect(release.ios?.appleTeamId).toBe("ABCDE12345");
    expect(release.android?.googleServicesFile).toBe("/path/to/google-services.json");
  });

  it("fails loudly when OPENSECOND_BUILD or OPENSECOND_VERSION is invalid", () => {
    expect(() => createExpoConfig({}, { OPENSECOND_BUILD: "0" })).toThrow(/OPENSECOND_BUILD/);
    expect(() => createExpoConfig({}, { OPENSECOND_BUILD: "abc" })).toThrow(/OPENSECOND_BUILD/);
    expect(() => createExpoConfig({}, { OPENSECOND_VERSION: "v0.1.0-alpha.6" })).toThrow(/OPENSECOND_VERSION/);
  });

  it("gates the iOS NotificationService extension behind OPENSECOND_IOS_NOTIFICATION_EXTENSION=1", () => {
    const dev = createExpoConfig({}, {});
    const defaultPlugin = dev.plugins?.find((p) => Array.isArray(p) && p[0] === "./plugins/withRoomNotificationIcons.js") as [
      string,
      { enableExtension: boolean },
    ];
    expect(defaultPlugin[1]).toEqual({ enableExtension: false });
    expect(dev.ios?.entitlements).not.toHaveProperty("com.apple.developer.usernotifications.communication");

    const optIn = createExpoConfig({}, { OPENSECOND_IOS_NOTIFICATION_EXTENSION: "1" });
    const enabledPlugin = optIn.plugins?.find((p) => Array.isArray(p) && p[0] === "./plugins/withRoomNotificationIcons.js") as [
      string,
      { enableExtension: boolean },
    ];
    expect(enabledPlugin[1]).toEqual({ enableExtension: true });
  });

  it("says the iOS app has live activities, and gates their widget behind OPENSECOND_IOS_LIVE_ACTIVITY_EXTENSION=1", () => {
    const widget = (env: Record<string, string>) =>
      createExpoConfig({}, env).plugins?.find((p) => Array.isArray(p) && p[0] === "./plugins/withLiveActivities.js");
    for (const env of [{}, { OPENSECOND_IOS_LIVE_ACTIVITY_EXTENSION: "1" }]) {
      const infoPlist = createExpoConfig({}, env).ios?.infoPlist;
      expect(infoPlist?.NSSupportsLiveActivities).toBe(true);
      expect(infoPlist?.NSSupportsLiveActivitiesFrequentUpdates).toBe(true);
    }
    expect(widget({})).toEqual(["./plugins/withLiveActivities.js", { enableExtension: false }]);
    expect(widget({ OPENSECOND_IOS_LIVE_ACTIVITY_EXTENSION: "1" })).toEqual(["./plugins/withLiveActivities.js", { enableExtension: true }]);
  });

  it("sets NSPhotoLibraryUsageDescription on iOS without enabling the expo-media-library Android plugin", () => {
    expect(config.ios?.infoPlist?.NSPhotoLibraryUsageDescription).toBe(photoLibraryReason);
    expect(photoLibraryReason).toBe("OpenSecond shows your recent photos in the message composer so you can pick and attach them.");
    const hasMediaLibraryPlugin = (config.plugins ?? []).some((p) => {
      if (typeof p === "string") return p === "expo-media-library";
      return Array.isArray(p) && p[0] === "expo-media-library";
    });
    expect(hasMediaLibraryPlugin).toBe(false);
    expect(config.android?.permissions ?? []).not.toContain("READ_MEDIA_IMAGES");
    expect(config.android?.permissions ?? []).not.toContain("android.permission.READ_MEDIA_IMAGES");
  });

  it("forwards valid OPENSECOND_LITE_URL into config.extra and rejects invalid URLs", () => {
    const dev = createExpoConfig({}, {});
    expect(dev.extra).toBeUndefined();

    const custom = createExpoConfig({}, { OPENSECOND_LITE_URL: "https://lite.example.com/v1/chat/completions" });
    expect(custom.extra).toEqual({ opensecondLiteUrl: "https://lite.example.com/v1/chat/completions" });

    expect(() => createExpoConfig({}, { OPENSECOND_LITE_URL: "not-a-url" })).toThrow(/OPENSECOND_LITE_URL/);
  });
});
