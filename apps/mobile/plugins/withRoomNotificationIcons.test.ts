import { mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import type { ExpoConfig } from "expo/config";
import { MINIMAL_PBXPROJ } from "./minimalPbxproj";

const req = createRequire(import.meta.url);

type PluginModule = ((config: ExpoConfig, props?: { enableExtension?: boolean }) => ExpoConfig) & {
  EXTENSION_ENV_VAR: string;
  EXTENSION_TARGET_NAME: string;
  COMMUNICATION_ENTITLEMENT: string;
  SEND_MESSAGE_INTENT: string;
  isExtensionEnabled: (props?: { enableExtension?: boolean }, env?: Record<string, string | undefined>) => boolean;
  extensionBundleId: (appBundleId: string) => string;
  applyInfoPlist: (infoPlist: Record<string, unknown>) => Record<string, unknown>;
  applyEntitlements: (entitlements: Record<string, unknown>) => Record<string, unknown>;
  buildExtensionInfoPlist: () => string;
  buildExtensionEntitlementsPlist: () => string;
  writeExtensionFiles: (platformProjectRoot: string) => void;
  applyXcodeProject: (
    project: unknown,
    options: { appBundleId: string; marketingVersion?: string; buildNumber?: string; appleTeamId?: string },
  ) => unknown;
  findTargetUuid: (project: unknown, targetName: string) => string | null;
};

const plugin = req("./withRoomNotificationIcons.js") as PluginModule;
const expoConfigPluginsPath = req.resolve("expo/config-plugins");
const atExpoConfigPluginsPath = req.resolve("@expo/config-plugins", { paths: [expoConfigPluginsPath] });
const xcode = req(req.resolve("xcode", { paths: [atExpoConfigPluginsPath] })) as {
  project: (path: string) => { parseSync: () => void; writeSync: () => string };
};

describe("withRoomNotificationIcons config plugin", () => {
  it("keeps communication entitlement and Xcode extension disabled by default for single-profile signing safety", () => {
    expect(plugin.isExtensionEnabled(undefined, {})).toBe(false);
    expect(plugin.isExtensionEnabled(undefined, { OPENSECOND_IOS_NOTIFICATION_EXTENSION: "0" })).toBe(false);
    expect(plugin.isExtensionEnabled({ enableExtension: false }, { OPENSECOND_IOS_NOTIFICATION_EXTENSION: "1" })).toBe(false);
    expect(plugin.isExtensionEnabled(undefined, { OPENSECOND_IOS_NOTIFICATION_EXTENSION: "1" })).toBe(true);
    expect(plugin.isExtensionEnabled({ enableExtension: true }, {})).toBe(true);

    const baseConfig: ExpoConfig = {
      name: "OpenSecond",
      slug: "opensecond",
      ios: { bundleIdentifier: "ai.opensecond.mobile", entitlements: { "com.apple.developer.healthkit": true } },
    };
    const out = plugin(baseConfig, { enableExtension: false }) as ExpoConfig & {
      mods?: { ios?: Record<string, unknown> };
    };
    expect(out.mods?.ios?.infoPlist).toBeDefined();
    expect(out.mods?.ios?.entitlements).toBeUndefined();
    expect(out.mods?.ios?.dangerous).toBeUndefined();
    expect(out.mods?.ios?.xcodeproj).toBeUndefined();
    expect(out.ios?.entitlements).not.toHaveProperty(plugin.COMMUNICATION_ENTITLEMENT);
  });

  it("attaches Info.plist, communication entitlement, dangerous file mod, and xcodeproj mod when enabled", () => {
    const baseConfig: ExpoConfig = {
      name: "OpenSecond",
      slug: "opensecond",
      ios: { bundleIdentifier: "ai.opensecond.mobile" },
    };
    const out = plugin(baseConfig, { enableExtension: true }) as ExpoConfig & {
      mods?: { ios?: Record<string, unknown> };
    };
    expect(out.mods?.ios?.infoPlist).toBeDefined();
    expect(out.mods?.ios?.entitlements).toBeDefined();
    expect(out.mods?.ios?.dangerous).toBeDefined();
    expect(out.mods?.ios?.xcodeproj).toBeDefined();
  });

  it("adds NSUserActivityTypes INSendMessageIntent and communication entitlement idempotently", () => {
    const plist = plugin.applyInfoPlist({ NSUserActivityTypes: ["NSUserActivityTypeBrowsingWeb"] });
    expect(plist.NSUserActivityTypes).toEqual(["NSUserActivityTypeBrowsingWeb", "INSendMessageIntent"]);
    expect(plugin.applyInfoPlist(plist).NSUserActivityTypes).toEqual(["NSUserActivityTypeBrowsingWeb", "INSendMessageIntent"]);

    const entitlements = plugin.applyEntitlements({ "com.apple.developer.healthkit": true });
    expect(entitlements).toEqual({
      "com.apple.developer.healthkit": true,
      "com.apple.developer.usernotifications.communication": true,
    });
  });

  it("writes NotificationService Swift source, Info.plist, and entitlements and wires the Xcode target idempotently", () => {
    const dir = mkdtempSync(join(tmpdir(), "opensecond-nse-"));
    try {
      plugin.writeExtensionFiles(dir);
      const swiftDst = join(dir, "NotificationService", "NotificationService.swift");
      const plistDst = join(dir, "NotificationService", "Info.plist");
      const entDst = join(dir, "NotificationService", "NotificationService.entitlements");

      expect(existsSync(swiftDst)).toBe(true);
      expect(existsSync(plistDst)).toBe(true);
      expect(existsSync(entDst)).toBe(true);

      const swift = readFileSync(swiftDst, "utf8");
      expect(swift).toContain("UNNotificationServiceExtension");
      expect(swift).toContain("INSendMessageIntent");
      expect(swift).toContain("INPerson");
      expect(swift).toContain("INImage");
      expect(swift).toContain("UIGraphicsImageRenderer");
      expect(swift).toContain("isSafeRelativeImagePath");

      const extPlist = readFileSync(plistDst, "utf8");
      expect(extPlist).toContain("com.apple.usernotifications.service");
      expect(extPlist).toContain("$(PRODUCT_MODULE_NAME).NotificationService");

      const extEnt = readFileSync(entDst, "utf8");
      expect(extEnt).toContain("com.apple.developer.usernotifications.communication");

      const pbxPath = join(dir, "project.pbxproj");
      writeFileSync(pbxPath, MINIMAL_PBXPROJ, "utf8");
      const proj = xcode.project(pbxPath);
      proj.parseSync();

      plugin.applyXcodeProject(proj, {
        appBundleId: "ai.opensecond.mobile",
        marketingVersion: "0.1.0",
        buildNumber: "10010",
        appleTeamId: "ABCDE12345",
      });
      const firstWrite = proj.writeSync();

      expect(plugin.findTargetUuid(proj, "NotificationService")).not.toBeNull();
      expect(firstWrite).toContain("ai.opensecond.mobile.NotificationService");
      expect(firstWrite).toContain("NotificationService/Info.plist");
      expect(firstWrite).toContain("NotificationService/NotificationService.entitlements");
      expect(firstWrite).toContain("NotificationService.swift");
      expect(firstWrite).toContain("Intents.framework");
      expect(firstWrite).toContain("UserNotifications.framework");
      expect(firstWrite).toContain("ABCDE12345");

      plugin.applyXcodeProject(proj, {
        appBundleId: "ai.opensecond.mobile",
        marketingVersion: "0.1.0",
        buildNumber: "10010",
        appleTeamId: "ABCDE12345",
      });
      expect(proj.writeSync()).toBe(firstWrite);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
