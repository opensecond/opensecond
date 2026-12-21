// @ts-check
// iOS live activities: what a task is doing, in the Dynamic Island and on the Lock Screen.
//
// The Info.plist always says the app has them. The WidgetKit extension that draws them is one more signed target, with
// an App ID and a provisioning profile of its own (`<appBundleId>.live-activity`), so it is added only when
// OPENSECOND_IOS_LIVE_ACTIVITY_EXTENSION=1 is set (or `{ enableExtension: true }` is passed): a build signed with the
// app's single profile stays signing-clean, and shows no activities.
const fs = require("node:fs");
const path = require("node:path");
const { withDangerousMod, withInfoPlist, withXcodeProject } = require("expo/config-plugins");

const EXTENSION_ENV_VAR = "OPENSECOND_IOS_LIVE_ACTIVITY_EXTENSION";
/** The target, its product and its folder in ios/. Not the bridge pod's name (OpenSecondLiveActivity): both are Swift modules. */
const EXTENSION_TARGET_NAME = "LiveActivityWidget";
const EXTENSION_PLIST_NAME = `${EXTENSION_TARGET_NAME}-Info.plist`;
/** A copy phase's "PlugIns" destination, where extensions go. */
const PLUGINS_FOLDER = 13;
/** ActivityKit's `ActivityContent`, and pushes that carry a stale date, need it. */
const DEPLOYMENT_TARGET = "16.2";
/** The type the app and the widget share: its one source is in the bridge module, which starts the activities. */
const ATTRIBUTES_SOURCE = require.resolve("../modules/live-activity/ios/OpenSecondActivityAttributes.swift");
const ATTRIBUTES_NAME = path.basename(ATTRIBUTES_SOURCE);
const WIDGET_SOURCES = path.dirname(require.resolve("../targets/live-activity/OpenSecondLiveActivityBundle.swift"));

/**
 * @typedef {{ enableExtension?: boolean }} LiveActivitiesPluginOptions
 */

/**
 * Whether adding the WidgetKit extension target is explicitly enabled.
 * @param {LiveActivitiesPluginOptions | undefined} props
 * @param {Record<string, string | undefined>} [env]
 * @returns {boolean}
 */
function isExtensionEnabled(props, env = process.env) {
  if (props && typeof props.enableExtension === "boolean") return props.enableExtension;
  return env[EXTENSION_ENV_VAR] === "1";
}

/**
 * @param {string} appBundleId
 * @returns {string}
 */
function extensionBundleId(appBundleId) {
  return `${appBundleId}.live-activity`;
}

/**
 * Says the app has live activities, and that pushes may update them often.
 * @param {import("expo/config-plugins").InfoPlist} infoPlist
 * @returns {import("expo/config-plugins").InfoPlist}
 */
function applyInfoPlist(infoPlist) {
  infoPlist.NSSupportsLiveActivities = true;
  infoPlist.NSSupportsLiveActivitiesFrequentUpdates = true;
  return infoPlist;
}

/**
 * The widget's Swift files, the shared attributes among them, by name.
 * @returns {string[]}
 */
function swiftSources() {
  const own = fs.readdirSync(WIDGET_SOURCES).filter((name) => name.endsWith(".swift"));
  return [...own, ATTRIBUTES_NAME].sort();
}

/**
 * XML contents for the extension's Info.plist.
 * @returns {string}
 */
function buildExtensionInfoPlist() {
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>$(DEVELOPMENT_LANGUAGE)</string>
  <key>CFBundleDisplayName</key>
  <string>OpenSecond</string>
  <key>CFBundleExecutable</key>
  <string>$(EXECUTABLE_NAME)</string>
  <key>CFBundleIdentifier</key>
  <string>$(PRODUCT_BUNDLE_IDENTIFIER)</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>$(PRODUCT_NAME)</string>
  <key>CFBundlePackageType</key>
  <string>XPC!</string>
  <key>CFBundleShortVersionString</key>
  <string>$(MARKETING_VERSION)</string>
  <key>CFBundleVersion</key>
  <string>$(CURRENT_PROJECT_VERSION)</string>
  <key>NSExtension</key>
  <dict>
    <key>NSExtensionPointIdentifier</key>
    <string>com.apple.widgetkit-extension</string>
  </dict>
</dict>
</plist>
`;
}

/**
 * Writes the widget's Swift files, the shared attributes and the Info.plist into `ios/LiveActivityWidget/`.
 * @param {string} platformProjectRoot
 */
function writeExtensionFiles(platformProjectRoot) {
  const targetDir = path.join(platformProjectRoot, EXTENSION_TARGET_NAME);
  fs.mkdirSync(targetDir, { recursive: true });
  for (const name of swiftSources()) {
    const source = name === ATTRIBUTES_NAME ? ATTRIBUTES_SOURCE : path.join(WIDGET_SOURCES, name);
    fs.copyFileSync(source, path.join(targetDir, name));
  }
  fs.writeFileSync(path.join(targetDir, EXTENSION_PLIST_NAME), buildExtensionInfoPlist(), "utf8");
}

/**
 * @param {string} value
 * @returns {string}
 */
function stripQuotes(value) {
  return value.replace(/^"+|"+$/g, "");
}

/**
 * @param {import("expo/config-plugins").XcodeProject} project
 * @param {string} targetName
 * @returns {string | null}
 */
function findTargetUuid(project, targetName) {
  for (const [key, entry] of Object.entries(project.pbxNativeTargetSection())) {
    if (key.endsWith("_comment") || typeof entry !== "object" || entry === null) continue;
    if (typeof entry.name === "string" && stripQuotes(entry.name) === targetName) return key;
  }
  return null;
}

/**
 * Compiles the shared attributes in the app's own target too, from the same file as the widget's.
 * @param {import("expo/config-plugins").XcodeProject} project
 * @param {string} appTarget
 */
function addAttributesToApp(project, appTarget) {
  const references = project.pbxFileReferenceSection();
  const fileRef = Object.keys(references).find((key) => {
    const entry = references[key];
    return typeof entry === "object" && entry !== null && stripQuotes(String(entry.path ?? "")) === ATTRIBUTES_NAME;
  });
  if (fileRef === undefined) throw new Error(`${ATTRIBUTES_NAME} is not in the Xcode project`);
  const file = { uuid: project.generateUuid(), fileRef, basename: ATTRIBUTES_NAME, group: "Sources", target: appTarget };
  project.addToPbxBuildFileSection(file);
  // Looked up in the target itself: the `xcode` package answers with another target's phase when this one has none.
  const own = project
    .pbxNativeTargetSection()
    [appTarget].buildPhases.find(/** @param {{ comment?: string }} phase */ (phase) => phase.comment === "Sources");
  const phase = own
    ? project.hash.project.objects.PBXSourcesBuildPhase[own.value]
    : project.addBuildPhase([], "PBXSourcesBuildPhase", "Sources", appTarget, undefined, undefined).buildPhase;
  phase.files.push({ value: file.uuid, comment: `${ATTRIBUTES_NAME} in Sources` });
}

/**
 * Puts the phases that embed the extensions before the app's first script phase after its sources: Xcode finds a cycle
 * when an extension is copied in after a script that reads the app's bundle. All of them, for the `xcode` package puts an
 * extension in the first such phase, whichever target it was made for.
 * @param {import("expo/config-plugins").XcodeProject} project
 * @param {string} appTarget
 */
function embedBeforeScripts(project, appTarget) {
  const phases = /** @type {{ value: string; comment?: string }[]} */ (project.pbxNativeTargetSection()[appTarget].buildPhases);
  const copies = project.hash.project.objects.PBXCopyFilesBuildPhase ?? {};
  const embeds = phases.filter((phase) => copies[phase.value]?.dstSubfolderSpec === PLUGINS_FOLDER);
  for (const embed of embeds) phases.splice(phases.indexOf(embed), 1);
  const compiled = phases.findIndex((phase) => phase.comment === "Sources");
  const scripts = project.hash.project.objects.PBXShellScriptBuildPhase ?? {};
  const script = phases.findIndex((phase, index) => index > compiled && scripts[phase.value] !== undefined);
  phases.splice(script === -1 ? phases.length : script, 0, ...embeds);
}

/**
 * Adds the WidgetKit extension target to an iOS XcodeProject, idempotently.
 * @param {import("expo/config-plugins").XcodeProject} project
 * @param {{
 *   appBundleId: string;
 *   marketingVersion?: string;
 *   buildNumber?: string;
 *   appleTeamId?: string;
 * }} options
 * @returns {import("expo/config-plugins").XcodeProject}
 */
function applyXcodeProject(project, options) {
  if (findTargetUuid(project, EXTENSION_TARGET_NAME) !== null) return project;

  const appTarget = String(project.getFirstTarget().uuid);
  // A new project has neither section, and without them the app wouldn't wait for the widget to be built.
  const objects = project.hash.project.objects;
  objects.PBXTargetDependency = objects.PBXTargetDependency ?? {};
  objects.PBXContainerItemProxy = objects.PBXContainerItemProxy ?? {};

  const sources = swiftSources();
  const target = project.addTarget(EXTENSION_TARGET_NAME, "app_extension", EXTENSION_TARGET_NAME);
  embedBeforeScripts(project, appTarget);
  const group = project.addPbxGroup([...sources, EXTENSION_PLIST_NAME], EXTENSION_TARGET_NAME, EXTENSION_TARGET_NAME);

  const firstProject = project.getFirstProject();
  const mainGroup = project.getPBXGroupByKey(firstProject.firstProject.mainGroup);
  if (mainGroup && Array.isArray(mainGroup.children)) {
    const children = /** @type {{ value?: string; comment?: string }[]} */ (mainGroup.children);
    if (!children.some((child) => child.value === group.uuid)) {
      children.push({ value: group.uuid, comment: EXTENSION_TARGET_NAME });
    }
  }

  project.addBuildPhase(sources, "PBXSourcesBuildPhase", "Sources", target.uuid, undefined, undefined);
  project.addBuildPhase(
    ["ActivityKit", "SwiftUI", "WidgetKit"].map((name) => `System/Library/Frameworks/${name}.framework`),
    "PBXFrameworksBuildPhase",
    "Frameworks",
    target.uuid,
    "frameworks",
    undefined,
  );
  addAttributesToApp(project, appTarget);

  const buildConfigs = project.pbxXCBuildConfigurationSection();
  const targetConfigList = project.pbxXCConfigurationList()[String(target.pbxNativeTarget.buildConfigurationList)];
  if (targetConfigList && Array.isArray(targetConfigList.buildConfigurations)) {
    for (const ref of targetConfigList.buildConfigurations) {
      const cfg = buildConfigs[String(ref.value)];
      if (!cfg || typeof cfg !== "object" || !cfg.buildSettings) continue;
      cfg.buildSettings.PRODUCT_BUNDLE_IDENTIFIER = `"${extensionBundleId(options.appBundleId)}"`;
      cfg.buildSettings.PRODUCT_NAME = `"${EXTENSION_TARGET_NAME}"`;
      cfg.buildSettings.INFOPLIST_FILE = `"${EXTENSION_TARGET_NAME}/${EXTENSION_PLIST_NAME}"`;
      cfg.buildSettings.IPHONEOS_DEPLOYMENT_TARGET = DEPLOYMENT_TARGET;
      cfg.buildSettings.APPLICATION_EXTENSION_API_ONLY = "YES";
      cfg.buildSettings.SWIFT_VERSION = "5.0";
      cfg.buildSettings.TARGETED_DEVICE_FAMILY = `"1"`;
      cfg.buildSettings.SKIP_INSTALL = "YES";
      cfg.buildSettings.CODE_SIGN_STYLE = "Automatic";
      cfg.buildSettings.MARKETING_VERSION = options.marketingVersion ?? "1.0";
      cfg.buildSettings.CURRENT_PROJECT_VERSION = options.buildNumber ?? "1";
      if (options.appleTeamId) cfg.buildSettings.DEVELOPMENT_TEAM = options.appleTeamId;
    }
  }

  const attributes = firstProject.firstProject.attributes;
  if (attributes && typeof attributes === "object") {
    attributes.TargetAttributes = attributes.TargetAttributes ?? {};
    attributes.TargetAttributes[String(target.uuid)] = {
      ProvisioningStyle: "Automatic",
      ...(options.appleTeamId ? { DevelopmentTeam: options.appleTeamId } : {}),
    };
  }

  return project;
}

/** @type {import("expo/config-plugins").ConfigPlugin<LiveActivitiesPluginOptions | undefined>} */
const withLiveActivities = (config, props) => {
  config = withInfoPlist(config, (mod) => {
    mod.modResults = applyInfoPlist(mod.modResults);
    return mod;
  });

  if (!isExtensionEnabled(props)) return config;

  config = withDangerousMod(config, [
    "ios",
    (mod) => {
      writeExtensionFiles(mod.modRequest.platformProjectRoot);
      return mod;
    },
  ]);

  return withXcodeProject(config, (mod) => {
    mod.modResults = applyXcodeProject(mod.modResults, {
      appBundleId: mod.ios?.bundleIdentifier ?? "ai.opensecond.mobile",
      marketingVersion: mod.version,
      buildNumber: mod.ios?.buildNumber,
      appleTeamId: mod.ios?.appleTeamId,
    });
    return mod;
  });
};

module.exports = withLiveActivities;
module.exports.EXTENSION_ENV_VAR = EXTENSION_ENV_VAR;
module.exports.EXTENSION_TARGET_NAME = EXTENSION_TARGET_NAME;
module.exports.isExtensionEnabled = isExtensionEnabled;
module.exports.extensionBundleId = extensionBundleId;
module.exports.applyInfoPlist = applyInfoPlist;
module.exports.swiftSources = swiftSources;
module.exports.buildExtensionInfoPlist = buildExtensionInfoPlist;
module.exports.writeExtensionFiles = writeExtensionFiles;
module.exports.applyXcodeProject = applyXcodeProject;
module.exports.findTargetUuid = findTargetUuid;
