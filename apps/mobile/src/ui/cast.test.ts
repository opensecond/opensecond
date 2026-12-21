import { describe, expect, it } from "vitest";
import { CAST_ROLES } from "@/theme/warm";
import { CAST_MIDDLE, CAST_PARTS, CRESCENT, FACE_SIDE, castLabel, castRoleFor, facePlacement } from "./cast";

/** Points along a member's outline, in its disc's frame: the disc's edge, and each crescent's outer arc where it is placed. */
function outline(role: (typeof CAST_ROLES)[number]): [number, number][] {
  const turn = (deg: number, r: number, cx = 0): [number, number] => {
    const a = (deg * Math.PI) / 180;
    return [cx + r * Math.cos(a), r * Math.sin(a)];
  };
  const disc = Array.from({ length: 360 }, (_, deg) => turn(deg, 35));
  const arc = Array.from({ length: 181 }, (_, i) => turn(i - 90, 35, 28));
  const placed = CAST_PARTS[role].flatMap((transform) => {
    const steps = [...transform.matchAll(/(\w+)\(([^)]*)\)/g)].reverse();
    return arc.map((point) =>
      steps.reduce<[number, number]>(([x, y], [, kind, args]) => {
        const [a = 0, b = 0] = args!.split(" ").map(Number);
        if (kind === "translate") return [x + a, y + b];
        if (kind === "scale") return [x * a, y * a];
        const rad = (a * Math.PI) / 180;
        return [x * Math.cos(rad) - y * Math.sin(rad), x * Math.sin(rad) + y * Math.cos(rad)];
      }, point),
    );
  });
  return [...disc, ...placed];
}

describe("the cast", () => {
  it.each(CAST_ROLES)("draws the %s whole and in the middle of its box, so a native canvas cuts nothing off", (role) => {
    const points = outline(role);
    for (const axis of [0, 1] as const) {
      const middle = axis === 0 ? CAST_MIDDLE[role].x : CAST_MIDDLE[role].y;
      const at = points.map((p) => p[axis] - middle);
      expect(Math.max(...at)).toBeLessThanOrEqual(FACE_SIDE / 2);
      expect(Math.min(...at)).toBeGreaterThanOrEqual(-FACE_SIDE / 2);
      expect(Math.abs(Math.max(...at) + Math.min(...at))).toBeLessThan(0.2);
    }
  });

  it("places a face by its disc's centre, wherever its crescents put the disc in its box", () => {
    expect(facePlacement("coder", FACE_SIDE, 100, 60)).toEqual({ left: 46, top: 6 });
    const lead = facePlacement("lead", FACE_SIDE * 2, 100, 60);
    expect(lead.left).toBeCloseTo(100 + 2 * CAST_MIDDLE.lead.x - FACE_SIDE);
    expect(lead.top).toBeCloseTo(60 + 2 * CAST_MIDDLE.lead.y - FACE_SIDE);
  });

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
