import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import type { ExpoConfig } from "expo/config";
import { describe, expect, it } from "vitest";

const req = createRequire(import.meta.url);
type PluginModule = ((config: ExpoConfig, props?: { enableAndroidCronet?: boolean }) => ExpoConfig) & {
  marker: string;
  CRONET_ENV_VAR: string;
  CRONET_DEPENDENCY: string;
  isAndroidCronetEnabled: (props?: { enableAndroidCronet?: boolean }, env?: Record<string, string | undefined>) => boolean;
  applyGradle: (gradle: string, options?: { enableAndroidCronet?: boolean }) => string;
  applyInfoPlist: (infoPlist: Record<string, unknown>) => Record<string, unknown>;
};

const plugin = req("./withNativeQuic.js") as PluginModule;
const fixture = readFileSync(join(__dirname, "fixtures/app-build.gradle"), "utf8");

describe("withNativeQuic config plugin", () => {
  it("adds libcronet*.so pickFirsts inside packagingOptions.jniLibs idempotently", () => {
    const once = plugin.applyGradle(fixture);
    expect(once).toContain(plugin.marker);
    expect(once).toContain('pickFirsts += ["**/libcronet*.so"]');
    expect(once).not.toContain("cronet-embedded");
    expect(plugin.applyGradle(once)).toBe(once);
  });

  it("gates the optional Android Cronet dependency and adds it idempotently when enabled", () => {
    expect(plugin.isAndroidCronetEnabled(undefined, {})).toBe(false);
    expect(plugin.isAndroidCronetEnabled(undefined, { [plugin.CRONET_ENV_VAR]: "1" })).toBe(true);
    expect(plugin.isAndroidCronetEnabled({ enableAndroidCronet: false }, { [plugin.CRONET_ENV_VAR]: "1" })).toBe(false);
    expect(plugin.isAndroidCronetEnabled({ enableAndroidCronet: true }, {})).toBe(true);

    const withCronet = plugin.applyGradle(fixture, { enableAndroidCronet: true });
    expect(withCronet).toContain('pickFirsts += ["**/libcronet*.so"]');
    expect(withCronet).toContain(plugin.CRONET_DEPENDENCY);
    expect(plugin.applyGradle(withCronet, { enableAndroidCronet: true })).toBe(withCronet);
  });

  it("throws when packagingOptions.jniLibs or dependencies block is missing", () => {
    expect(() => plugin.applyGradle("android { defaultConfig {} }")).toThrow(/packagingOptions\.jniLibs/);
    expect(() => plugin.applyGradle("android { packagingOptions { jniLibs {} } }", { enableAndroidCronet: true })).toThrow(
      /dependencies block/,
    );
  });

  it("leaves iOS ATS rules intact without relaxing TLS requirements", () => {
    const plist = {
      NSAppTransportSecurity: {
        NSExceptionDomains: { "local.invalid": { NSExceptionAllowsInsecureHTTPLoads: true } },
      },
    };
    const out = plugin.applyInfoPlist(plist);
    expect(out).toBe(plist);
    expect(out.NSAppTransportSecurity).not.toHaveProperty("NSAllowsArbitraryLoads");
    expect(out.NSAppTransportSecurity).not.toHaveProperty("NSAllowsLocalNetworking");
  });

  it("attaches Android Gradle and iOS Info.plist mods", () => {
    const base: ExpoConfig = { name: "OpenSecond", slug: "opensecond" };
    const modded = plugin(base) as ExpoConfig & {
      mods?: { android?: Record<string, unknown>; ios?: Record<string, unknown> };
    };
    expect(modded.mods?.android?.appBuildGradle).toBeDefined();
    expect(modded.mods?.ios?.infoPlist).toBeDefined();
  });
});
