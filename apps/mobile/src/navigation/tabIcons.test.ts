import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

describe("Your ember's tab icon", () => {
  const faces = readFileSync(new URL("../ui/emberFaces.ts", import.meta.url), "utf8");
  // The tints the server lists (the API's fixture), the default drawn as the brand's own face.
  const page = JSON.parse(
    readFileSync(new URL("../../../../crates/opensecond-api/tests/fixtures/theme_page.json", import.meta.url), "utf8"),
  ) as { tints: { id: string }[] };

  it("ships and bundles the ember in every tint the server lists, and off duty", () => {
    const names = [...page.tints.map((t) => (t.id === "ember" ? "opensecond-face" : `opensecond-face-${t.id}`)), "opensecond-face-off"];
    expect(names).toContain("opensecond-face-blue");
    for (const name of names) {
      expect(existsSync(new URL(`../../assets/${name}.png`, import.meta.url)), name).toBe(true);
      expect(faces).toContain(`require("../../assets/${name}.png")`);
    }
  });
});
