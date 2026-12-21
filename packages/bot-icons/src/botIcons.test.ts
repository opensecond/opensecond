import { describe, expect, it } from "vitest";
import {
  BOT_CAST,
  BOT_CAST_PRESETS,
  BOT_CAST_ROLES,
  BOT_FACE_INK,
  BOT_FACE_SPARK,
  BOT_HAIRSTYLES,
  BOT_HAIRSTYLE_CODES,
  BOT_HAIRSTYLE_LIST,
  BOT_VIEW_BOX,
  mixHex,
  renderBotIconSvg,
  resolveBotIcon,
  resolveBotPreset,
  resolveBotRole,
  resolveHairstyleCode,
} from "./index";

describe("@opensecond/bot-icons", () => {
  it("exposes all 25 official hairstyles with unique codes, slugs, and names", () => {
    expect(BOT_HAIRSTYLE_CODES).toHaveLength(25);
    expect(BOT_HAIRSTYLE_LIST).toHaveLength(25);
    expect(new Set(BOT_HAIRSTYLE_LIST.map((s) => s.code)).size).toBe(25);
    expect(new Set(BOT_HAIRSTYLE_LIST.map((s) => s.slug)).size).toBe(25);
    expect(new Set(BOT_HAIRSTYLE_LIST.map((s) => s.name)).size).toBe(25);
    for (const style of BOT_HAIRSTYLE_LIST) {
      expect(style.path).toMatch(/^M/);
      expect(Math.abs(style.center.x)).toBeLessThanOrEqual(10);
      expect(Math.abs(style.center.y)).toBeLessThanOrEqual(12);
    }
  });

  it("defines the five signature cast members with exact official palettes and gradient stops", () => {
    expect(BOT_CAST_ROLES).toEqual(["lead", "coder", "scout", "everyday", "guard"]);
    expect(BOT_VIEW_BOX).toBe("-52 -61 104 104");
    expect(BOT_FACE_INK).toBe("#241D16");
    expect(BOT_FACE_SPARK).toBe("#FFFFFF");

    expect(BOT_CAST.lead.defaultStyle).toBe("A1");
    expect(BOT_CAST.coder.defaultStyle).toBe("A2");
    expect(BOT_CAST.everyday.defaultStyle).toBe("B3");
    expect(BOT_CAST.guard.defaultStyle).toBe("D4");
    expect(BOT_CAST.scout.defaultStyle).toBe("C5");

    expect(BOT_CAST.lead.gradients.body).toEqual(["#FFC771", "#FFB84D", "#FDB24B"]);
    expect(BOT_CAST.lead.gradients.hair).toEqual(["#F59941", "#F08A3C"]);
    expect(BOT_CAST.lead.gradients.hands).toEqual(["#FCAE49", "#F08A3C"]);
    expect(mixHex("#7FD9AE", "#FFF1D8", 0.26)).toBe("#A0DFB9");
    expect(mixHex("#36A97A", "#7FD9AE", 0.32)).toBe("#4DB88B");
  });

  it("defines all six complete cast presets", () => {
    expect(Object.keys(BOT_CAST_PRESETS)).toEqual(["favourites", "tufts", "haircuts", "airy", "nature", "playful"]);
    for (const preset of Object.values(BOT_CAST_PRESETS)) {
      for (const role of BOT_CAST_ROLES) {
        expect(BOT_HAIRSTYLES[preset[role]]).toBeDefined();
      }
    }
    expect(BOT_CAST_PRESETS.favourites).toEqual({
      lead: "A1",
      coder: "A2",
      everyday: "B3",
      guard: "D4",
      scout: "C5",
    });
  });

  it("resolves hairstyle codes, slugs, and display names", () => {
    expect(resolveHairstyleCode("a1")).toBe("A1");
    expect(resolveHairstyleCode("space-buns")).toBe("B3");
    expect(resolveHairstyleCode("Space buns")).toBe("B3");
    expect(resolveHairstyleCode("top_knot")).toBe("E2");
    expect(resolveHairstyleCode("Three rays")).toBe("C1");
    expect(resolveHairstyleCode("")).toBeNull();
    expect(resolveHairstyleCode("unknown")).toBeNull();
  });

  it("maps legacy preset IDs, design roles, starter presets, and asset keys cleanly", () => {
    expect(resolveBotPreset("sun")).toEqual({ role: "lead", style: "A1" });
    expect(resolveBotPreset("calendar")).toEqual({ role: "coder", style: "A2" });
    expect(resolveBotPreset("inbox")).toEqual({ role: "everyday", style: "B3" });
    expect(resolveBotPreset("bills")).toEqual({ role: "guard", style: "D4" });
    expect(resolveBotPreset("travel")).toEqual({ role: "scout", style: "C5" });
    expect(resolveBotPreset("auto-renewal-watcher")).toEqual({ role: "everyday", style: "B3" });
    expect(resolveBotPreset("stale-pr-ci-unblocker")).toEqual({ role: "coder", style: "A2" });
    expect(resolveBotPreset("competitor-pricing-radar")).toEqual({ role: "scout", style: "C5" });
    expect(resolveBotPreset("robot")).toEqual({ role: "lead", style: "A1" });
    expect(resolveBotPreset("eclipse")).toEqual({ role: "lead", style: "A1" });
    expect(resolveBotPreset("security")).toEqual({ role: "guard", style: "D4" });
    expect(resolveBotPreset("B3-inbox")).toEqual({ role: "everyday", style: "B3" });
    expect(resolveBotPreset("coder:E5")).toEqual({ role: "coder", style: "E5" });
    expect(resolveBotPreset("C4")).toEqual({ role: "everyday", style: "C4" });
  });

  it("assigns roles deterministically and reserves lead for the primary assistant", () => {
    expect(resolveBotRole(null)).toBe("lead");
    expect(resolveBotRole({ id: "main", name: "Assistant" })).toBe("lead");
    expect(resolveBotRole({ id: "custom", name: "Helper", lead: true })).toBe("lead");
    expect(resolveBotRole({ id: "custom", name: "Helper", principal: "owner" })).toBe("lead");
    expect(resolveBotRole({ id: "dev-bot", name: "Builder" })).toBe("coder");
    expect(resolveBotRole({ id: "x", name: "Market research" })).toBe("scout");
    expect(resolveBotRole({ id: "security-review", name: "Gatekeeper" })).toBe("guard");
    expect(resolveBotRole({ id: "bot-a", preset: "robot" })).toBe("scout");
    expect(resolveBotRole({})).toBe("everyday");

    const pick = resolveBotRole({ id: "client-a", name: "Client A" });
    expect(resolveBotRole({ id: "client-a", name: "Client A" })).toBe(pick);
    for (const id of ["a", "b", "c", "d", "e", "f", "g", "h", "lead"]) {
      expect(resolveBotRole({ id, name: id })).not.toBe("lead");
    }

    const icon = resolveBotIcon({ id: "x", name: "Coder", hairstyle: "C4" });
    expect(icon.role).toBe("coder");
    expect(icon.style).toBe("C4");
  });

  it("renders valid self-contained SVGs with optional hands and states", () => {
    const idle = renderBotIconSvg({ role: "lead", idPrefix: "test1" });
    expect(idle).toContain(`viewBox="${BOT_VIEW_BOX}"`);
    expect(idle).toContain('id="test1-b"');
    expect(idle).toContain('id="test1-r"');
    expect(idle).not.toContain('id="test1-h"');
    expect(idle).toContain(BOT_HAIRSTYLES.A1.path);

    const withHands = renderBotIconSvg({ role: "guard", style: "D4", hands: true, state: "happy", size: 64, idPrefix: "test2" });
    expect(withHands).toContain('width="64" height="64"');
    expect(withHands).toContain('id="test2-h"');
    expect(withHands).toContain(BOT_HAIRSTYLES.D4.path);
    expect(withHands).toContain("M-17.5 1L-11.5 -6L-5.5 1");

    const sleep = renderBotIconSvg({ role: "scout", state: "sleep", idPrefix: "test3" });
    expect(sleep).toContain("M-17 -2Q-11.5 4 -6 -2");
  });
});
