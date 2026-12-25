import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ExpoConfig } from "expo/config";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createExpoConfig } from "../app.config";
import { MINIMAL_PBXPROJ } from "./minimalPbxproj";

const req = createRequire(import.meta.url);

type Entry = Record<string, unknown> & { files?: { value: string; comment: string }[]; buildPhases?: { value: string; comment: string }[] };
type Section = Record<string, Entry | string>;
interface XcodeProject {
  parseSync: () => void;
  writeSync: () => string;
  hash: { project: { objects: Record<string, Section> } };
}
interface ProjectOptions {
  appBundleId: string;
  marketingVersion?: string;
  buildNumber?: string;
  appleTeamId?: string;
}
type PluginModule = ((config: ExpoConfig, props?: { enableExtension?: boolean; appGroup?: string }) => ExpoConfig) & {
  EXTENSION_ENV_VAR: string;
  EXTENSION_TARGET_NAME: string;
  APP_GROUPS_ENTITLEMENT: string;
  APP_GROUP_INFO_KEY: string;
  isExtensionEnabled: (props?: { enableExtension?: boolean }, env?: Record<string, string | undefined>) => boolean;
  appGroupId: (appBundleId: string, customGroup?: string) => string;
  extensionBundleId: (appBundleId: string) => string;
  applyInfoPlist: (infoPlist: Record<string, unknown>, groupId: string) => Record<string, unknown>;
  applyEntitlements: (entitlements: Record<string, unknown>, groupId: string) => Record<string, unknown>;
  writeExtensionFiles: (platformProjectRoot: string, options?: { appBundleId?: string; appGroup?: string }) => void;
  applyXcodeProject: (project: XcodeProject, options: ProjectOptions) => XcodeProject;
  findTargetUuid: (project: XcodeProject, targetName: string) => string | null;
};

const plugin = req("./withNotificationPreHydration.js") as PluginModule;
const liveActivities = req("./withLiveActivities.js") as Pick<PluginModule, "applyXcodeProject" | "findTargetUuid">;
const expoConfigPluginsPath = req.resolve("expo/config-plugins");
const atExpoConfigPluginsPath = req.resolve("@expo/config-plugins", { paths: [expoConfigPluginsPath] });
const xcode = req(req.resolve("xcode", { paths: [atExpoConfigPluginsPath] })) as { project: (path: string) => XcodeProject };

const options: ProjectOptions = {
  appBundleId: "ai.opensecond.mobile",
  marketingVersion: "0.1.0",
  buildNumber: "10010",
  appleTeamId: "ABCDE12345",
};

describe("withNotificationPreHydration config plugin", () => {
  let dir: string;
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "opensecond-prehydrate-"));
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  function parsed(text = MINIMAL_PBXPROJ): XcodeProject {
    const path = join(dir, "project.pbxproj");
    writeFileSync(path, text, "utf8");
    const project = xcode.project(path);
    project.parseSync();
    return project;
  }

  it("keeps the NSE target and App Group entitlement disabled by default for single-profile signing safety", () => {
    expect(plugin.isExtensionEnabled(undefined, {})).toBe(false);
    expect(plugin.isExtensionEnabled(undefined, { [plugin.EXTENSION_ENV_VAR]: "1" })).toBe(true);
    expect(plugin.isExtensionEnabled({ enableExtension: false }, { [plugin.EXTENSION_ENV_VAR]: "1" })).toBe(false);
    expect(plugin.isExtensionEnabled({ enableExtension: true }, {})).toBe(true);
    expect(plugin.appGroupId("ai.opensecond.mobile")).toBe("group.ai.opensecond.mobile");
    expect(plugin.appGroupId("ai.opensecond.mobile", "group.custom.app")).toBe("group.custom.app");
    expect(plugin.extensionBundleId("ai.opensecond.mobile")).toBe("ai.opensecond.mobile.NotificationServiceExtension");

    const base: ExpoConfig = {
      name: "OpenSecond",
      slug: "opensecond",
      ios: { bundleIdentifier: "ai.opensecond.mobile", entitlements: { "com.apple.developer.healthkit": true } },
    };
    const without = plugin(base, { enableExtension: false }) as ExpoConfig & { mods?: { ios?: Record<string, unknown> } };
    expect(without.mods?.ios?.infoPlist).toBeDefined();
    expect(without.mods?.ios?.entitlements).toBeUndefined();
    expect(without.mods?.ios?.dangerous).toBeUndefined();
    expect(without.mods?.ios?.xcodeproj).toBeUndefined();

    const withIt = plugin(base, { enableExtension: true }) as ExpoConfig & { mods?: { ios?: Record<string, unknown> } };
    expect(withIt.mods?.ios?.infoPlist).toBeDefined();
    expect(withIt.mods?.ios?.entitlements).toBeDefined();
    expect(withIt.mods?.ios?.dangerous).toBeDefined();
    expect(withIt.mods?.ios?.xcodeproj).toBeDefined();
  });

  it("sets OpenSecondAppGroup in Info.plist and appends the App Group entitlement idempotently", () => {
    expect(plugin.applyInfoPlist({ Other: 1 }, "group.ai.opensecond.mobile")).toEqual({
      Other: 1,
      OpenSecondAppGroup: "group.ai.opensecond.mobile",
    });

    const once = plugin.applyEntitlements(
      {
        "com.apple.developer.healthkit": true,
        [plugin.APP_GROUPS_ENTITLEMENT]: ["group.existing.one"],
      },
      "group.ai.opensecond.mobile",
    );
    expect(once).toEqual({
      "com.apple.developer.healthkit": true,
      [plugin.APP_GROUPS_ENTITLEMENT]: ["group.existing.one", "group.ai.opensecond.mobile"],
    });
    expect(plugin.applyEntitlements(once, "group.ai.opensecond.mobile")).toEqual(once);
  });

  it("writes NotificationService.swift, Info.plist, and entitlements and wires the Xcode target idempotently", () => {
    plugin.writeExtensionFiles(dir, { appBundleId: "ai.opensecond.mobile" });
    const targetDir = join(dir, plugin.EXTENSION_TARGET_NAME);
    const swiftPath = join(targetDir, "NotificationService.swift");
    const plistPath = join(targetDir, "Info.plist");
    const entPath = join(targetDir, "NotificationServiceExtension.entitlements");

    expect(existsSync(swiftPath)).toBe(true);
    expect(existsSync(plistPath)).toBe(true);
    expect(existsSync(entPath)).toBe(true);

    const swift = readFileSync(swiftPath, "utf8");
    expect(swift).toContain("UNNotificationServiceExtension");
    expect(swift).toContain("pending-messages.jsonl");
    expect(swift).toContain("NSFileCoordinator");
    expect(swift).toContain("serviceExtensionTimeWillExpire");
    expect(swift).toContain("containerURL(forSecurityApplicationGroupIdentifier:");

    const plist = readFileSync(plistPath, "utf8");
    expect(plist).toContain("com.apple.usernotifications.service");
    expect(plist).toContain("OpenSecondAppGroup");
    expect(plist).toContain("group.ai.opensecond.mobile");

    const ent = readFileSync(entPath, "utf8");
    expect(ent).toContain("com.apple.security.application-groups");
    expect(ent).toContain("group.ai.opensecond.mobile");

    const project = parsed();
    plugin.applyXcodeProject(project, options);
    const firstWrite = project.writeSync();

    expect(plugin.findTargetUuid(project, plugin.EXTENSION_TARGET_NAME)).not.toBeNull();
    expect(firstWrite).toContain("ai.opensecond.mobile.NotificationServiceExtension");
    expect(firstWrite).toContain("NotificationServiceExtension/Info.plist");
    expect(firstWrite).toContain("NotificationServiceExtension/NotificationServiceExtension.entitlements");
    expect(firstWrite).toContain("UserNotifications.framework");
    expect(firstWrite).toContain("ABCDE12345");

    plugin.applyXcodeProject(project, options);
    expect(project.writeSync()).toBe(firstWrite);
  });

  it("coexists cleanly with withLiveActivities when both extensions are added", () => {
    const project = parsed();
    liveActivities.applyXcodeProject(project, options);
    plugin.applyXcodeProject(project, options);

    expect(liveActivities.findTargetUuid(project, "LiveActivityWidget")).not.toBeNull();
    expect(plugin.findTargetUuid(project, plugin.EXTENSION_TARGET_NAME)).not.toBeNull();
  });

  it("registers withNativeQuic and gated withNotificationPreHydration in app.config.ts", () => {
    const dev = createExpoConfig({}, {});
    expect(dev.plugins).toContain("./plugins/withNativeQuic.js");
    expect(dev.plugins).toContainEqual(["./plugins/withNotificationPreHydration.js", { enableExtension: false }]);
    expect(dev.ios?.entitlements).not.toHaveProperty(plugin.APP_GROUPS_ENTITLEMENT);

    const enabled = createExpoConfig({}, { OPENSECOND_IOS_NOTIFICATION_PREHYDRATION: "1" });
    expect(enabled.plugins).toContainEqual(["./plugins/withNotificationPreHydration.js", { enableExtension: true }]);
  });
});
