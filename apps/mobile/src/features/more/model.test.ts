import { describe, expect, it } from "vitest";
import { DAY_LIGHTS, homeLabel, homeState, sceneInk, spacesLine } from "./model";

describe("the Profile page", () => {
  it("reads your Spaces as a list under your name", () => {
    expect(spacesLine([])).toBeNull();
    expect(spacesLine(["Personal"])).toBe("Personal");
    expect(spacesLine(["Personal", "Northstar"])).toBe("Personal and Northstar");
    expect(spacesLine(["Personal", "Northstar", "Northwind"])).toBe("Personal, Northstar and Northwind");
  });

  it("says how the home computer stands from what the phone knows", () => {
    expect(homeState(true, true)).toBe("offline");
    expect(homeState(false, false)).toBe("connecting");
    expect(homeState(false, true)).toBe("online");
    expect(homeState(true, true, true)).toBe("noInternet");
    expect(homeLabel("Studio Mac", "online")).toBe("Studio Mac · online");
    expect(homeLabel(null, "offline")).toBe("Your computer · offline");
    expect(homeLabel("  ", "online")).toBe("Your computer · online");
    expect(homeLabel("Studio Mac", "noInternet")).toBe("No internet");
  });

  it("switches between Morning and Evening, each its own sky", () => {
    expect(DAY_LIGHTS.map((l) => l.light)).toEqual(["morning", "evening"]);
    const morning = sceneInk(false);
    const evening = sceneInk(true);
    expect(morning.sky[0]).toBe("#8FD0FB");
    expect(morning.stars).toBe(false);
    expect(evening.sky[0]).toBe("#1C2154");
    expect(evening.stars).toBe(true);
    expect(evening.lit).toBe(true);
  });
});
