// @ts-check
// Ensures Gradle resolves any duplicate libzstd-jni.so entries cleanly when the local native-crypto module is linked.
const { withAppBuildGradle } = require("expo/config-plugins");

const marker = "// OpenSecond native crypto";
const pickFirstLine = '            pickFirsts += ["**/libzstd-jni.so"]';

/**
 * Adds a `pickFirsts` rule for `libzstd-jni.so` inside `packagingOptions.jniLibs`, once.
 * @param {string} gradle
 * @returns {string}
 */
function apply(gradle) {
  if (gradle.includes(marker)) return gradle;
  const jniLibsBlock = /(packagingOptions\s*\{[\s\S]*?jniLibs\s*\{)/;
  if (!jniLibsBlock.test(gradle)) {
    throw new Error("withNativeCrypto: android/app/build.gradle no longer has packagingOptions.jniLibs");
  }
  return gradle.replace(jniLibsBlock, `$1\n            ${marker} (plugins/withNativeCrypto.js)\n${pickFirstLine}`);
}

/** @type {import("expo/config-plugins").ConfigPlugin} */
const withNativeCrypto = (config) =>
  withAppBuildGradle(config, (mod) => {
    mod.modResults.contents = apply(mod.modResults.contents);
    return mod;
  });

module.exports = withNativeCrypto;
module.exports.apply = apply;
module.exports.marker = marker;
