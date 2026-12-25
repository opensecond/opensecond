// @ts-check
// iOS Notification Service Extension (NSE) for App Group push pre-hydration.
//
// Signing safety: adding an extra `app_extension` target and `com.apple.security.application-groups`
// requires a provisioning profile for `<appBundleId>.NotificationServiceExtension` and the shared
// App Group capability (`group.<appBundleId>`). Both stay disabled unless
// OPENSECOND_IOS_NOTIFICATION_PREHYDRATION=1 is set (or `{ enableExtension: true }` is passed),
// keeping single-profile builds signing-clean.
const fs = require("node:fs");
const path = require("node:path");
const { withDangerousMod, withEntitlementsPlist, withInfoPlist, withXcodeProject } = require("expo/config-plugins");

const EXTENSION_ENV_VAR = "OPENSECOND_IOS_NOTIFICATION_PREHYDRATION";
const EXTENSION_TARGET_NAME = "NotificationServiceExtension";
const APP_GROUPS_ENTITLEMENT = "com.apple.security.application-groups";
const APP_GROUP_INFO_KEY = "OpenSecondAppGroup";
const SWIFT_SOURCE_NAME = "NotificationService.swift";
const EXTENSION_PLIST_NAME = "Info.plist";
const EXTENSION_ENTITLEMENTS_NAME = "NotificationServiceExtension.entitlements";
/** A copy phase's "PlugIns" destination, where app extensions go. */
const PLUGINS_FOLDER = 13;
const DEPLOYMENT_TARGET = "16.2";

/**
 * @typedef {{ enableExtension?: boolean; appGroup?: string }} NotificationPreHydrationOptions
 */

/**
 * Whether adding the NotificationServiceExtension Xcode target and App Group entitlement is enabled.
 * @param {NotificationPreHydrationOptions | undefined} props
 * @param {Record<string, string | undefined>} [env]
 * @returns {boolean}
 */
function isExtensionEnabled(props, env = process.env) {
  if (props && typeof props.enableExtension === "boolean") return props.enableExtension;
  return env[EXTENSION_ENV_VAR] === "1";
}

/**
 * Resolves the shared App Group ID matching `plugins/ios/NotificationService.swift` (`group.<bundleId>`).
 * @param {string} appBundleId
 * @param {string} [customGroup]
 * @returns {string}
 */
function appGroupId(appBundleId, customGroup) {
  if (typeof customGroup === "string" && customGroup.trim() !== "") return customGroup.trim();
  return `group.${appBundleId}`;
}

/**
 * @param {string} appBundleId
 * @returns {string}
 */
function extensionBundleId(appBundleId) {
  return `${appBundleId}.${EXTENSION_TARGET_NAME}`;
}

/**
 * Records the shared App Group identifier in Info.plist so runtime readers and NSE agree.
 * @param {import("expo/config-plugins").InfoPlist} infoPlist
 * @param {string} groupId
 * @returns {import("expo/config-plugins").InfoPlist}
 */
function applyInfoPlist(infoPlist, groupId) {
  infoPlist[APP_GROUP_INFO_KEY] = groupId;
  return infoPlist;
}

/**
 * Adds `groupId` to `com.apple.security.application-groups` idempotently while keeping existing entries.
 * @param {Record<string, unknown>} entitlements
 * @param {string} groupId
 * @returns {Record<string, unknown>}
 */
function applyEntitlements(entitlements, groupId) {
  const existing = Array.isArray(entitlements[APP_GROUPS_ENTITLEMENT])
    ? entitlements[APP_GROUPS_ENTITLEMENT].filter((item) => typeof item === "string")
    : [];
  entitlements[APP_GROUPS_ENTITLEMENT] = existing.includes(groupId) ? existing : [...existing, groupId];
  return entitlements;
}

/**
 * Escapes XML special characters for plist text nodes.
 * @param {string} value
 * @returns {string}
 */
function escapeXml(value) {
  return value.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

/**
 * XML contents for `ios/NotificationServiceExtension/Info.plist`.
 * @param {string} groupId
 * @returns {string}
 */
function buildExtensionInfoPlist(groupId) {
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>$(DEVELOPMENT_LANGUAGE)</string>
  <key>CFBundleDisplayName</key>
  <string>${EXTENSION_TARGET_NAME}</string>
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
  <key>${APP_GROUP_INFO_KEY}</key>
  <string>${escapeXml(groupId)}</string>
  <key>NSExtension</key>
  <dict>
    <key>NSExtensionPointIdentifier</key>
    <string>com.apple.usernotifications.service</string>
    <key>NSExtensionPrincipalClass</key>
    <string>$(PRODUCT_MODULE_NAME).NotificationService</string>
  </dict>
</dict>
</plist>
`;
}

/**
 * XML contents for `ios/NotificationServiceExtension/NotificationServiceExtension.entitlements`.
 * @param {string} groupId
 * @returns {string}
 */
function buildExtensionEntitlementsPlist(groupId) {
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>${APP_GROUPS_ENTITLEMENT}</key>
  <array>
    <string>${escapeXml(groupId)}</string>
  </array>
</dict>
</plist>
`;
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
  const targets = project.pbxNativeTargetSection();
  for (const [key, entry] of Object.entries(targets)) {
    if (key.endsWith("_comment") || typeof entry !== "object" || entry === null) continue;
    if (typeof entry.name === "string" && stripQuotes(entry.name) === targetName) {
      return key;
    }
  }
  return null;
}

/**
 * Moves extension embed copy phases ahead of shell script phases after compilation to avoid Xcode cycles.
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
 * Copies the NSE Swift source and writes Info.plist and entitlements into `ios/NotificationServiceExtension/`.
 * @param {string} platformProjectRoot
 * @param {{ appGroup?: string; appBundleId?: string }} [options]
 */
function writeExtensionFiles(platformProjectRoot, options = {}) {
  const targetDir = path.join(platformProjectRoot, EXTENSION_TARGET_NAME);
  fs.mkdirSync(targetDir, { recursive: true });
  const swiftSrc = require.resolve("./ios/NotificationServiceExtension/NotificationService.swift");
  const groupId = appGroupId(options.appBundleId ?? "ai.opensecond.mobile", options.appGroup);
  fs.copyFileSync(swiftSrc, path.join(targetDir, SWIFT_SOURCE_NAME));
  fs.writeFileSync(path.join(targetDir, EXTENSION_PLIST_NAME), buildExtensionInfoPlist(groupId), "utf8");
  fs.writeFileSync(path.join(targetDir, EXTENSION_ENTITLEMENTS_NAME), buildExtensionEntitlementsPlist(groupId), "utf8");
}

/**
 * Adds the `NotificationServiceExtension` app extension target to an iOS XcodeProject, idempotently.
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
  if (findTargetUuid(project, EXTENSION_TARGET_NAME) !== null) {
    return project;
  }

  const appTarget = String(project.getFirstTarget().uuid);
  const objects = project.hash.project.objects;
  objects.PBXTargetDependency = objects.PBXTargetDependency ?? {};
  objects.PBXContainerItemProxy = objects.PBXContainerItemProxy ?? {};

  const target = project.addTarget(EXTENSION_TARGET_NAME, "app_extension", EXTENSION_TARGET_NAME);
  embedBeforeScripts(project, appTarget);
  const group = project.addPbxGroup(
    [SWIFT_SOURCE_NAME, EXTENSION_PLIST_NAME, EXTENSION_ENTITLEMENTS_NAME],
    EXTENSION_TARGET_NAME,
    EXTENSION_TARGET_NAME,
  );

  const firstProject = project.getFirstProject();
  const mainGroup = project.getPBXGroupByKey(firstProject.firstProject.mainGroup);
  if (mainGroup && Array.isArray(mainGroup.children)) {
    const children = /** @type {{ value?: string; comment?: string }[]} */ (mainGroup.children);
    if (!children.some((child) => child.value === group.uuid)) {
      children.push({ value: group.uuid, comment: EXTENSION_TARGET_NAME });
    }
  }

  project.addBuildPhase([SWIFT_SOURCE_NAME], "PBXSourcesBuildPhase", "Sources", target.uuid, undefined, undefined);
  project.addBuildPhase(
    ["System/Library/Frameworks/UserNotifications.framework", "System/Library/Frameworks/Foundation.framework"],
    "PBXFrameworksBuildPhase",
    "Frameworks",
    target.uuid,
    "frameworks",
    undefined,
  );

  const extBundle = extensionBundleId(options.appBundleId);
  const buildConfigs = project.pbxXCBuildConfigurationSection();
  const targetConfigList = project.pbxXCConfigurationList()[String(target.pbxNativeTarget.buildConfigurationList)];
  if (targetConfigList && Array.isArray(targetConfigList.buildConfigurations)) {
    for (const ref of targetConfigList.buildConfigurations) {
      const cfg = buildConfigs[String(ref.value)];
      if (!cfg || typeof cfg !== "object" || !cfg.buildSettings) continue;
      cfg.buildSettings.PRODUCT_BUNDLE_IDENTIFIER = `"${extBundle}"`;
      cfg.buildSettings.PRODUCT_NAME = `"${EXTENSION_TARGET_NAME}"`;
      cfg.buildSettings.INFOPLIST_FILE = `"${EXTENSION_TARGET_NAME}/${EXTENSION_PLIST_NAME}"`;
      cfg.buildSettings.CODE_SIGN_ENTITLEMENTS = `"${EXTENSION_TARGET_NAME}/${EXTENSION_ENTITLEMENTS_NAME}"`;
      cfg.buildSettings.APPLICATION_EXTENSION_API_ONLY = "YES";
      cfg.buildSettings.IPHONEOS_DEPLOYMENT_TARGET = DEPLOYMENT_TARGET;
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

/** @type {import("expo/config-plugins").ConfigPlugin<NotificationPreHydrationOptions | undefined>} */
const withNotificationPreHydration = (config, props) => {
  const bundleId = config.ios?.bundleIdentifier ?? "ai.opensecond.mobile";
  const groupId = appGroupId(bundleId, props?.appGroup);

  config = withInfoPlist(config, (mod) => {
    mod.modResults = applyInfoPlist(mod.modResults, groupId);
    return mod;
  });

  if (!isExtensionEnabled(props)) {
    return config;
  }

  config = withEntitlementsPlist(config, (mod) => {
    mod.modResults = /** @type {import("expo/config-plugins").ExportedConfigWithProps["modResults"]} */ (
      applyEntitlements(mod.modResults, groupId)
    );
    return mod;
  });

  config = withDangerousMod(config, [
    "ios",
    (mod) => {
      writeExtensionFiles(mod.modRequest.platformProjectRoot, {
        appBundleId: mod.ios?.bundleIdentifier ?? bundleId,
        appGroup: props?.appGroup,
      });
      return mod;
    },
  ]);

  return withXcodeProject(config, (mod) => {
    mod.modResults = applyXcodeProject(mod.modResults, {
      appBundleId: mod.ios?.bundleIdentifier ?? bundleId,
      marketingVersion: mod.version,
      buildNumber: mod.ios?.buildNumber,
      appleTeamId: mod.ios?.appleTeamId,
    });
    return mod;
  });
};

module.exports = withNotificationPreHydration;
module.exports.EXTENSION_ENV_VAR = EXTENSION_ENV_VAR;
module.exports.EXTENSION_TARGET_NAME = EXTENSION_TARGET_NAME;
module.exports.APP_GROUPS_ENTITLEMENT = APP_GROUPS_ENTITLEMENT;
module.exports.APP_GROUP_INFO_KEY = APP_GROUP_INFO_KEY;
module.exports.isExtensionEnabled = isExtensionEnabled;
module.exports.appGroupId = appGroupId;
module.exports.extensionBundleId = extensionBundleId;
module.exports.applyInfoPlist = applyInfoPlist;
module.exports.applyEntitlements = applyEntitlements;
module.exports.buildExtensionInfoPlist = buildExtensionInfoPlist;
module.exports.buildExtensionEntitlementsPlist = buildExtensionEntitlementsPlist;
module.exports.writeExtensionFiles = writeExtensionFiles;
module.exports.applyXcodeProject = applyXcodeProject;
module.exports.findTargetUuid = findTargetUuid;
