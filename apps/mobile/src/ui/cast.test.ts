import { describe, expect, it } from "vitest";
import { CAST_ROLES } from "@/theme/warm";
import { CAST_PARTS, CRESCENT, castLabel, castRoleFor } from "./cast";

describe("the cast", () => {
  it("cuts every member from the one disc and crescent, each placed its own way", () => {
    expect(CRESCENT).toMatch(/^M28 -35A35 35/);
    const placements = CAST_ROLES.map((role) => CAST_PARTS[role].join("|"));
    expect(new Set(placements).size).toBe(CAST_ROLES.length);
    for (const role of CAST_ROLES) expect(CAST_PARTS[role].length).toBeGreaterThan(0);
  });

  it("draws your own assistant as the lead, and the others by what their name says they do", () => {
    expect(castRoleFor({ id: "main", name: "Juniper", lead: true })).toBe("lead");
    expect(castRoleFor({ id: "dev-bot", name: "Builder" })).toBe("coder");
    expect(castRoleFor({ id: "x", name: "Market research" })).toBe("scout");
    expect(castRoleFor({ id: "security-review", name: "Gatekeeper" })).toBe("guard");
  });

  it("gives everyone else a face that stays theirs, and never the lead's", () => {
    const a = castRoleFor({ id: "client-a", name: "Client A" });
    expect(castRoleFor({ id: "client-a", name: "Client A" })).toBe(a);
    for (const id of ["a", "b", "c", "d", "e", "f", "g", "h"]) expect(castRoleFor({ id, name: id })).not.toBe("lead");
    expect(castRoleFor({})).toBe("everyday");
  });

  it("says what a face is doing in words, so nothing rests on the picture", () => {
    expect(castLabel("Juniper", "idle")).toBe("Juniper");
    expect(castLabel("Juniper", "waiting")).toBe("Juniper, waiting on you");
    expect(castLabel("Juniper", "working")).toBe("Juniper, working");
    expect(castLabel("Juniper", "sleep")).toBe("Juniper, asleep");
  });
});
