import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { ExpoConfig } from "expo/config";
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
type PluginModule = ((config: ExpoConfig, props?: { enableExtension?: boolean }) => ExpoConfig) & {
  EXTENSION_TARGET_NAME: string;
  isExtensionEnabled: (props?: { enableExtension?: boolean }, env?: Record<string, string | undefined>) => boolean;
  applyInfoPlist: (infoPlist: Record<string, unknown>) => Record<string, unknown>;
  swiftSources: () => string[];
  writeExtensionFiles: (platformProjectRoot: string) => void;
  applyXcodeProject: (project: XcodeProject, options: ProjectOptions) => XcodeProject;
  findTargetUuid: (project: XcodeProject, targetName: string) => string | null;
};

const plugin = req("./withLiveActivities.js") as PluginModule;
const notificationIcons = req("./withRoomNotificationIcons.js") as Pick<PluginModule, "applyXcodeProject" | "findTargetUuid">;
const expoConfigPluginsPath = req.resolve("expo/config-plugins");
const atExpoConfigPluginsPath = req.resolve("@expo/config-plugins", { paths: [expoConfigPluginsPath] });
const xcode = req(req.resolve("xcode", { paths: [atExpoConfigPluginsPath] })) as { project: (path: string) => XcodeProject };

const APP = "13B07F861A680F5B00A75B9A";
const ATTRIBUTES = "OpenSecondActivityAttributes.swift";
const options: ProjectOptions = {
  appBundleId: "ai.opensecond.mobile",
  marketingVersion: "0.1.0",
  buildNumber: "10010",
  appleTeamId: "ABCDE12345",
};

const app: ExpoConfig = { name: "OpenSecond", slug: "opensecond", ios: { bundleIdentifier: "ai.opensecond.mobile" } };
type Modded = ExpoConfig & { mods?: { ios?: Record<string, unknown> } };

describe("withLiveActivities config plugin", () => {
  let dir: string;
  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "opensecond-live-"));
  });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  function parsed(text = MINIMAL_PBXPROJ): XcodeProject {
    const path = join(dir, "project.pbxproj");
    writeFileSync(path, text, "utf8");
    const project = xcode.project(path);
    project.parseSync();
    return project;
  }
  const entry = (project: XcodeProject, section: string, uuid: string) =>
    (project.hash.project.objects[section] as Record<string, Entry>)[uuid]!;
  /** The files in a target's build phase, by name. */
  function filesIn(project: XcodeProject, target: string, section: string): string[] {
    const phases = entry(project, "PBXNativeTarget", target).buildPhases ?? [];
    const own = phases.map((phase) => (project.hash.project.objects[section] as Record<string, Entry> | undefined)?.[phase.value]);
    return own.flatMap((phase) => phase?.files ?? []).map((file) => file.comment.replace(/"/g, "").replace(/ in .*$/, ""));
  }

  it("says the app has live activities, and leaves the extension out by default", () => {
    expect(plugin.applyInfoPlist({ Other: 1 })).toEqual({
      Other: 1,
      NSSupportsLiveActivities: true,
      NSSupportsLiveActivitiesFrequentUpdates: true,
    });
    expect(plugin.isExtensionEnabled(undefined, {})).toBe(false);
    expect(plugin.isExtensionEnabled(undefined, { OPENSECOND_IOS_LIVE_ACTIVITY_EXTENSION: "1" })).toBe(true);
    expect(plugin.isExtensionEnabled({ enableExtension: false }, { OPENSECOND_IOS_LIVE_ACTIVITY_EXTENSION: "1" })).toBe(false);

    const without = (plugin({ ...app }, { enableExtension: false }) as Modded).mods?.ios;
    expect(without?.infoPlist).toBeDefined();
    expect(without?.dangerous).toBeUndefined();
    expect(without?.xcodeproj).toBeUndefined();
    const withIt = (plugin({ ...app }, { enableExtension: true }) as Modded).mods?.ios;
    expect(withIt?.infoPlist).toBeDefined();
    expect(withIt?.dangerous).toBeDefined();
    expect(withIt?.xcodeproj).toBeDefined();
  });

  it("writes the widget's Swift files, the attributes it shares with the app, and a WidgetKit Info.plist", () => {
    plugin.writeExtensionFiles(dir);
    const target = join(dir, plugin.EXTENSION_TARGET_NAME);
    expect(readdirSync(target).sort()).toEqual([...plugin.swiftSources(), "LiveActivityWidget-Info.plist"].sort());
    const shared = join(__dirname, "../modules/live-activity/ios", ATTRIBUTES);
    expect(readFileSync(join(target, ATTRIBUTES), "utf8")).toBe(readFileSync(shared, "utf8"));
    // One source for the type: the widget's folder has no copy of its own that could drift.
    expect(existsSync(join(__dirname, "../targets/live-activity", ATTRIBUTES))).toBe(false);
    const plist = readFileSync(join(target, "LiveActivityWidget-Info.plist"), "utf8");
    expect(plist).toContain("<string>com.apple.widgetkit-extension</string>");
    // A widget starts at its @main: naming a principal class stops it from launching.
    expect(plist).not.toContain("NSExtensionPrincipalClass");
  });

  it("adds the widget target, with the shared attributes compiled in the app and in the widget", () => {
    const project = plugin.applyXcodeProject(parsed(), options);
    const target = plugin.findTargetUuid(project, plugin.EXTENSION_TARGET_NAME)!;
    expect(target).not.toBeNull();
    expect(filesIn(project, target, "PBXSourcesBuildPhase").sort()).toEqual(plugin.swiftSources());
    expect(filesIn(project, APP, "PBXSourcesBuildPhase")).toEqual([ATTRIBUTES]);
    expect(filesIn(project, target, "PBXFrameworksBuildPhase").sort()).toEqual([
      "ActivityKit.framework",
      "SwiftUI.framework",
      "WidgetKit.framework",
    ]);
    expect(filesIn(project, APP, "PBXCopyFilesBuildPhase")).toEqual(["LiveActivityWidget.appex"]);

    const list = String(entry(project, "PBXNativeTarget", target).buildConfigurationList);
    const configurations = entry(project, "XCConfigurationList", list).buildConfigurations as { value: string }[];
    expect(configurations).toHaveLength(2);
    for (const { value } of configurations) {
      expect(entry(project, "XCBuildConfiguration", value).buildSettings).toMatchObject({
        PRODUCT_BUNDLE_IDENTIFIER: `"ai.opensecond.mobile.live-activity"`,
        INFOPLIST_FILE: `"LiveActivityWidget/LiveActivityWidget-Info.plist"`,
        IPHONEOS_DEPLOYMENT_TARGET: "16.2",
        APPLICATION_EXTENSION_API_ONLY: "YES",
        MARKETING_VERSION: "0.1.0",
        CURRENT_PROJECT_VERSION: "10010",
        DEVELOPMENT_TEAM: "ABCDE12345",
      });
    }
  });

  it("changes nothing the second time", () => {
    const project = plugin.applyXcodeProject(parsed(), options);
    const once = project.writeSync();
    expect(plugin.applyXcodeProject(project, options).writeSync()).toBe(once);
    expect(plugin.applyXcodeProject(parsed(once), options).writeSync()).toBe(once);
  });

  it("makes the app wait for the widget, in a project that has no target dependency yet", () => {
    const project = parsed(
      MINIMAL_PBXPROJ.replace(/\/\* Begin (PBXTargetDependency|PBXContainerItemProxy) section[^]*?End \1 section \*\/\n/g, ""),
    );
    expect(project.hash.project.objects.PBXTargetDependency).toBeUndefined();
    plugin.applyXcodeProject(project, options);
    const [dependency] = entry(project, "PBXNativeTarget", APP).dependencies as { value: string }[];
    expect(entry(project, "PBXTargetDependency", dependency!.value).target).toBe(
      plugin.findTargetUuid(project, plugin.EXTENSION_TARGET_NAME),
    );
  });

  it.each([
    ["before", [plugin, notificationIcons]],
    ["after", [notificationIcons, plugin]],
  ])("shares the app with the notification extension, added %s it, both embedded ahead of the scripts", (_, plugins) => {
    const script = "00DD1BFF1BD5951E006B06BC";
    const project = parsed(
      MINIMAL_PBXPROJ.replace("				13B07F8C1A680F5B00A75B9A /* Frameworks */,\n", (line) => `${line}				${script} /* Bundle JS */,\n`).replace(
        "/* Begin PBXSourcesBuildPhase section */",
        `/* Begin PBXShellScriptBuildPhase section */
		${script} /* Bundle JS */ = {
			isa = PBXShellScriptBuildPhase;
			buildActionMask = 2147483647;
			files = (
			);
			name = "Bundle JS";
			runOnlyForDeploymentPostprocessing = 0;
			shellPath = /bin/sh;
			shellScript = "true";
		};
/* End PBXShellScriptBuildPhase section */
/* Begin PBXSourcesBuildPhase section */`,
      ),
    );
    for (const each of plugins) each.applyXcodeProject(project, options);
    expect(plugin.findTargetUuid(project, "LiveActivityWidget")).not.toBeNull();
    expect(plugin.findTargetUuid(project, "NotificationService")).not.toBeNull();
    expect(filesIn(project, APP, "PBXCopyFilesBuildPhase").sort()).toEqual(["LiveActivityWidget.appex", "NotificationService.appex"]);
    const phases = entry(project, "PBXNativeTarget", APP).buildPhases ?? [];
    const copies = project.hash.project.objects.PBXCopyFilesBuildPhase as Record<string, Entry>;
    const embedding = phases.findIndex((phase) => (copies[phase.value]?.files ?? []).length > 0);
    expect(embedding).toBeLessThan(phases.findIndex((phase) => phase.value === script));
  });
});
