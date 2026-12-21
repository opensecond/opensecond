import { describe, expect, it } from "vitest";
import { DEFAULT_ANDROID_BUILD_NUMBER, DEFAULT_IOS_BUILD_NUMBER, DEFAULT_VERSION, MAX_BUILD_NUMBER, readReleaseBuild } from "./release";

describe("readReleaseBuild", () => {
  it("falls back to local development constants when OPENSECOND_BUILD and OPENSECOND_VERSION are unset or empty", () => {
    for (const env of [
      {},
      { OPENSECOND_BUILD: undefined, OPENSECOND_VERSION: undefined },
      { OPENSECOND_BUILD: "", OPENSECOND_VERSION: "" },
    ]) {
      expect(readReleaseBuild(env)).toEqual({
        version: DEFAULT_VERSION,
        fullVersion: null,
        androidVersionCode: DEFAULT_ANDROID_BUILD_NUMBER,
        iosBuildNumber: String(DEFAULT_IOS_BUILD_NUMBER),
        fromEnv: false,
      });
    }
  });

  it("sets androidVersionCode and iosBuildNumber from valid OPENSECOND_BUILD values", () => {
    for (const [raw, expected] of [
      ["1", 1],
      ["10001", 10_001],
      ["10006", 10_006],
      ["10099", 10_099],
      ["255999999", 255_999_999],
      [String(MAX_BUILD_NUMBER), MAX_BUILD_NUMBER],
    ] as const) {
      expect(readReleaseBuild({ OPENSECOND_BUILD: raw })).toEqual({
        version: DEFAULT_VERSION,
        fullVersion: null,
        androidVersionCode: expected,
        iosBuildNumber: raw,
        fromEnv: true,
      });
    }
  });

  it("throws loudly when OPENSECOND_BUILD is invalid", () => {
    for (const bad of [
      "0",
      "-1",
      "+1",
      "010006",
      "10006.5",
      "1e4",
      "abc",
      "10006abc",
      "   ",
      " 10006 ",
      String(MAX_BUILD_NUMBER + 1),
      "99999999999999999999",
    ]) {
      expect(() => readReleaseBuild({ OPENSECOND_BUILD: bad }), `OPENSECOND_BUILD=${JSON.stringify(bad)}`).toThrow(/OPENSECOND_BUILD/);
    }
  });

  it("extracts plain X.Y.Z marketing version and preserves full OPENSECOND_VERSION", () => {
    for (const [raw, short] of [
      ["0.1.0", "0.1.0"],
      ["0.1.0-alpha.6", "0.1.0"],
      ["0.1.0-beta.1", "0.1.0"],
      ["0.1.0-rc.32", "0.1.0"],
      ["1.2.3", "1.2.3"],
      ["255.99.99", "255.99.99"],
    ] as const) {
      expect(readReleaseBuild({ OPENSECOND_VERSION: raw })).toEqual({
        version: short,
        fullVersion: raw,
        androidVersionCode: DEFAULT_ANDROID_BUILD_NUMBER,
        iosBuildNumber: String(DEFAULT_IOS_BUILD_NUMBER),
        fromEnv: false,
      });
    }
  });

  it("throws loudly when OPENSECOND_VERSION is malformed or out of range", () => {
    for (const bad of [
      "v0.1.0",
      "v0.1.0-alpha.6",
      "0.1",
      "0.1.0.0",
      "01.0.0",
      "0.1.0-alpha.0",
      "0.1.0-alpha.33",
      "0.1.0-alpha.01",
      "0.1.0-gamma.1",
      "0.100.0",
      "0.1.100",
      "256.0.0",
      "   ",
      "0.1.0 ",
    ]) {
      expect(() => readReleaseBuild({ OPENSECOND_VERSION: bad }), `OPENSECOND_VERSION=${JSON.stringify(bad)}`).toThrow(
        /OPENSECOND_VERSION/,
      );
    }
    expect(() => readReleaseBuild({ OPENSECOND_VERSION: "v0.1.0-alpha.6" })).toThrow(/omit the leading 'v'/);
  });

  it("takes a build number apart from the version's own, as a phone release from main has", () => {
    expect(readReleaseBuild({ OPENSECOND_BUILD: "10025", OPENSECOND_VERSION: "0.1.0-alpha.21" })).toEqual({
      version: "0.1.0",
      fullVersion: "0.1.0-alpha.21",
      androidVersionCode: 10_025,
      iosBuildNumber: "10025",
      fromEnv: true,
    });
  });

  it("combines OPENSECOND_BUILD and OPENSECOND_VERSION for tag-driven release builds", () => {
    expect(readReleaseBuild({ OPENSECOND_BUILD: "10006", OPENSECOND_VERSION: "0.1.0-alpha.6" })).toEqual({
      version: "0.1.0",
      fullVersion: "0.1.0-alpha.6",
      androidVersionCode: 10_006,
      iosBuildNumber: "10006",
      fromEnv: true,
    });
  });
});
