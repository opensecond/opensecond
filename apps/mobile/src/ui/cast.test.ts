import { BOT_HAIRSTYLE_LIST } from "@opensecond/bot-icons";
import { describe, expect, it } from "vitest";
import { CAST_ROLES } from "@/theme/warm";
import { CAST_MIDDLE, CAST_STYLES, CRESCENT, FACE_SIDE, castLabel, castRoleFor, facePlacement } from "./cast";

/** Bounding box of the r=35 body disc union an SVG hair path (supports M, L, H, V, C, Q, a, Z). */
function silhouetteBounds(d: string): { minX: number; maxX: number; minY: number; maxY: number } {
  let minX = -35;
  let maxX = 35;
  let minY = -35;
  let maxY = 35;
  const push = (x: number, y: number) => {
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  };
  const tokens = d.match(/[MLHVCQZa]|-?\d*\.?\d+/g) ?? [];
  let i = 0;
  let cmd = "";
  let x = 0;
  let y = 0;
  let sx = 0;
  let sy = 0;
  const num = () => Number(tokens[i++]);
  while (i < tokens.length) {
    if (/^[MLHVCQZa]$/.test(tokens[i]!)) cmd = tokens[i++]!;
    if (cmd === "M") {
      x = sx = num();
      y = sy = num();
      push(x, y);
      cmd = "L";
    } else if (cmd === "L") {
      x = num();
      y = num();
      push(x, y);
    } else if (cmd === "H") {
      x = num();
      push(x, y);
    } else if (cmd === "V") {
      y = num();
      push(x, y);
    } else if (cmd === "Z") {
      x = sx;
      y = sy;
    } else if (cmd === "Q") {
      const cx = num();
      const cy = num();
      const ex = num();
      const ey = num();
      for (let t = 0; t <= 50; t++) {
        const u = t / 50;
        const m = 1 - u;
        push(m * m * x + 2 * m * u * cx + u * u * ex, m * m * y + 2 * m * u * cy + u * u * ey);
      }
      x = ex;
      y = ey;
    } else if (cmd === "C") {
      const x1 = num();
      const y1 = num();
      const x2 = num();
      const y2 = num();
      const ex = num();
      const ey = num();
      for (let t = 0; t <= 50; t++) {
        const u = t / 50;
        const m = 1 - u;
        push(
          m * m * m * x + 3 * m * m * u * x1 + 3 * m * u * u * x2 + u * u * u * ex,
          m * m * m * y + 3 * m * m * u * y1 + 3 * m * u * u * y2 + u * u * u * ey,
        );
      }
      x = ex;
      y = ey;
    } else if (cmd === "a") {
      const rx = num();
      const ry = num();
      num();
      num();
      num();
      const dx = num();
      const dy = num();
      const ex = x + dx;
      const ey = y + dy;
      const mx = (x + ex) / 2;
      const my = (y + ey) / 2;
      push(mx - rx, my - ry);
      push(mx + rx, my + ry);
      x = ex;
      y = ey;
    }
  }
  return { minX, maxX, minY, maxY };
}

describe("the cast", () => {
  it.each(CAST_ROLES)("draws the %s whole and in the middle of its box, so a native canvas cuts nothing off", (role) => {
    const bounds = silhouetteBounds(CAST_STYLES[role].path);
    const middle = CAST_MIDDLE[role];
    expect(bounds.maxX - middle.x).toBeLessThanOrEqual(FACE_SIDE / 2);
    expect(bounds.minX - middle.x).toBeGreaterThanOrEqual(-FACE_SIDE / 2);
    expect(bounds.maxY - middle.y).toBeLessThanOrEqual(FACE_SIDE / 2);
    expect(bounds.minY - middle.y).toBeGreaterThanOrEqual(-FACE_SIDE / 2);
    expect(Math.abs(bounds.maxX + bounds.minX - 2 * middle.x)).toBeLessThan(0.3);
    expect(Math.abs(bounds.maxY + bounds.minY - 2 * middle.y)).toBeLessThan(0.3);
  });

  it("fits every one of the 25 official hairstyles inside FACE_SIDE around its centre", () => {
    expect(BOT_HAIRSTYLE_LIST).toHaveLength(25);
    for (const style of BOT_HAIRSTYLE_LIST) {
      const bounds = silhouetteBounds(style.path);
      expect(bounds.maxX - style.center.x, `${style.code} maxX`).toBeLessThanOrEqual(FACE_SIDE / 2);
      expect(bounds.minX - style.center.x, `${style.code} minX`).toBeGreaterThanOrEqual(-FACE_SIDE / 2);
      expect(bounds.maxY - style.center.y, `${style.code} maxY`).toBeLessThanOrEqual(FACE_SIDE / 2);
      expect(bounds.minY - style.center.y, `${style.code} minY`).toBeGreaterThanOrEqual(-FACE_SIDE / 2);
    }
  });

  it("places a face by its disc's centre, wherever its hairstyle puts the disc in its box", () => {
    const coder = facePlacement("coder", FACE_SIDE, 100, 60);
    expect(coder.left).toBeCloseTo(100 + CAST_MIDDLE.coder.x - FACE_SIDE / 2);
    expect(coder.top).toBeCloseTo(60 + CAST_MIDDLE.coder.y - FACE_SIDE / 2);
    const lead = facePlacement("lead", FACE_SIDE * 2, 100, 60);
    expect(lead.left).toBeCloseTo(100 + 2 * CAST_MIDDLE.lead.x - FACE_SIDE);
    expect(lead.top).toBeCloseTo(60 + 2 * CAST_MIDDLE.lead.y - FACE_SIDE);
  });

  it("gives each role a distinct official hairstyle and preserves the moon crescent", () => {
    expect(CRESCENT).toMatch(/^M28 -35A35 35/);
    const codes = CAST_ROLES.map((role) => CAST_STYLES[role].code);
    expect(new Set(codes).size).toBe(CAST_ROLES.length);
    expect(codes).toEqual(["A1", "A2", "C5", "B3", "D4"]);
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
