import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const plugin = createRequire(import.meta.url)("./withNativeCrypto.js") as {
  apply: (gradle: string) => string;
  marker: string;
};

const fixture = readFileSync(join(__dirname, "fixtures/app-build.gradle"), "utf8");

describe("withNativeCrypto", () => {
  it("adds libzstd-jni.so pickFirsts inside packagingOptions.jniLibs once", () => {
    const once = plugin.apply(fixture);
    expect(once).toContain(plugin.marker);
    expect(once).toContain('pickFirsts += ["**/libzstd-jni.so"]');
    expect(plugin.apply(once)).toBe(once);
  });

  it("throws when packagingOptions.jniLibs is missing", () => {
    expect(() => plugin.apply("android { defaultConfig {} }")).toThrow(/packagingOptions\.jniLibs/);
  });
});
