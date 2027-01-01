import { describe, expect, it } from "vitest";
import { opensecondLink } from "./opensecondLink";
import { TEAMMATE_IMPORT_PATH, teammateImportSlug, teammateLinkFor, teammateSlug } from "./teammateLink";

describe("teammate links", () => {
  it("reads the app link and the pasteable form alike", () => {
    expect(teammateImportSlug("opensecond://import/teammate/research-scout")).toBe("research-scout");
    expect(teammateImportSlug("opensecond:teammate/research-scout")).toBe("research-scout");
    expect(teammateImportSlug("  OpenSecond:Teammate/Research-Scout  ")).toBe("research-scout");
    expect(teammateImportSlug("opensecond://import/teammate/scout/?from=share#x")).toBe("scout");
  });

  it("refuses anything else: another link, a bare slug, a slug with a path or a bad character", () => {
    for (const text of [
      "opensecond://task/4",
      "research-scout",
      "https://example.com/import/teammate/x",
      "opensecond://import/teammate/a/b",
      "opensecond:teammate/",
      "opensecond:teammate/bad_slug",
      "opensecond:teammate/-dash",
      `opensecond:teammate/${"a".repeat(65)}`,
    ])
      expect(teammateImportSlug(text), text).toBeNull();
  });

  it("cleans a slug given alone", () => {
    expect(teammateSlug("Scout")).toBe("scout");
    expect(teammateSlug("two--dashes")).toBeNull();
    expect(teammateSlug(undefined)).toBeNull();
  });

  it("opens the Add a teammate screen from a link in a message, and shares by the same link", () => {
    expect(opensecondLink("opensecond://import/teammate/scout")).toEqual({ screen: "ImportTeammate", slug: "scout" });
    expect(opensecondLink(teammateLinkFor("scout"))).toEqual({ screen: "ImportTeammate", slug: "scout" });
    expect(TEAMMATE_IMPORT_PATH).toBe("import/teammate/:slug");
  });

  it("opens what waits on you (via ExtensionRoute) and your apps by their own links", () => {
    expect(opensecondLink("opensecond://waiting")).toEqual({
      screen: "ExtensionRoute",
      routeId: "tasks.needs_you",
      title: "Waiting",
    });
    expect(opensecondLink("opensecond://apps/")).toEqual({ screen: "Apps" });
    expect(opensecondLink("opensecond://appsfoo")).toBeNull();
  });
});
