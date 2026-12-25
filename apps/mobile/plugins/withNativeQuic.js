// @ts-check
// Ensures Android Gradle handles duplicate Cronet native libraries cleanly and optionally adds
// the Cronet dependency when OPENSECOND_ANDROID_CRONET=1 is set (or `{ enableAndroidCronet: true }` is passed).
// Leaves iOS App Transport Security untouched because QUIC/WebTransport uses strict HTTPS / TLS 1.3.
const { withAppBuildGradle, withInfoPlist } = require("expo/config-plugins");

const marker = "// OpenSecond native QUIC";
const CRONET_ENV_VAR = "OPENSECOND_ANDROID_CRONET";
const CRONET_DEPENDENCY = 'implementation("org.chromium.net:cronet-embedded:119.6045.31")';
const pickFirstLine = '            pickFirsts += ["**/libcronet*.so"]';

/**
 * @typedef {{ enableAndroidCronet?: boolean }} NativeQuicPluginOptions
 */

/**
 * Whether adding the optional Android Cronet dependency is explicitly enabled.
 * @param {NativeQuicPluginOptions | undefined} props
 * @param {Record<string, string | undefined>} [env]
 * @returns {boolean}
 */
function isAndroidCronetEnabled(props, env = process.env) {
  if (props && typeof props.enableAndroidCronet === "boolean") return props.enableAndroidCronet;
  return env[CRONET_ENV_VAR] === "1";
}

/**
 * Adds a `pickFirsts` rule for `libcronet*.so` inside `packagingOptions.jniLibs`, and optionally
 * adds the Cronet dependency inside `dependencies { ... }`, idempotently.
 * @param {string} gradle
 * @param {{ enableAndroidCronet?: boolean }} [options]
 * @returns {string}
 */
function applyGradle(gradle, options = {}) {
  let out = gradle;
  if (!out.includes(marker)) {
    const jniLibsBlock = /(packagingOptions\s*\{[\s\S]*?jniLibs\s*\{)/;
    if (!jniLibsBlock.test(out)) {
      throw new Error("withNativeQuic: android/app/build.gradle no longer has packagingOptions.jniLibs");
    }
    out = out.replace(jniLibsBlock, `$1\n            ${marker} (plugins/withNativeQuic.js)\n${pickFirstLine}`);
  }
  if (options.enableAndroidCronet && !out.includes("cronet-embedded")) {
    const depsBlock = /(dependencies\s*\{)/;
    if (!depsBlock.test(out)) {
      throw new Error("withNativeQuic: android/app/build.gradle no longer has a dependencies block");
    }
    out = out.replace(depsBlock, `$1\n    ${marker} (plugins/withNativeQuic.js)\n    ${CRONET_DEPENDENCY}`);
  }
  return out;
}

/**
 * Leaves iOS Info.plist ATS rules strictly intact without relaxing TLS requirements.
 * @param {import("expo/config-plugins").InfoPlist} infoPlist
 * @returns {import("expo/config-plugins").InfoPlist}
 */
function applyInfoPlist(infoPlist) {
  return infoPlist;
}

/** @type {import("expo/config-plugins").ConfigPlugin<NativeQuicPluginOptions | undefined>} */
const withNativeQuic = (config, props) => {
  const enableAndroidCronet = isAndroidCronetEnabled(props);

  config = withInfoPlist(config, (mod) => {
    mod.modResults = applyInfoPlist(mod.modResults);
    return mod;
  });

  return withAppBuildGradle(config, (mod) => {
    mod.modResults.contents = applyGradle(mod.modResults.contents, { enableAndroidCronet });
    return mod;
  });
};

module.exports = withNativeQuic;
module.exports.marker = marker;
module.exports.CRONET_ENV_VAR = CRONET_ENV_VAR;
module.exports.CRONET_DEPENDENCY = CRONET_DEPENDENCY;
module.exports.isAndroidCronetEnabled = isAndroidCronetEnabled;
module.exports.applyGradle = applyGradle;
module.exports.applyInfoPlist = applyInfoPlist;
