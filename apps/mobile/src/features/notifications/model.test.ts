import { describe, expect, it } from "vitest";
import {
  defaultRoomGeometry,
  defaultRoomGeometryColor,
  FILL,
  roomGeometryColor,
  isRoomGeometryShape,
  parseRoomGeometryShape,
  ROOM_GEOMETRIES,
  ROOM_GEOMETRY_SHAPES,
  roomGeometryLabel,
} from "./roomGeometries";
import {
  DEFAULT_ROOM_NOTIFICATION_PREFS,
  HIDDEN_TITLE,
  REDACTED_BODY,
  accessibleBadgeTextColor,
  buildRoomNotificationPatch,
  computeMutedUntil,
  effectiveNotificationMode,
  formatMuteRemaining,
  formatNotificationBannerPreview,
  imageIconServerPath,
  isDefaultRoomNotificationPrefs,
  isRoomMuted,
  normalizeRoomNotificationPrefs,
  roomBadgeFallback,
  summarizeRoomNotifications,
  validateBadgeColor,
  validateBadgeGlyph,
  validateCustomTitle,
  validateGeometryShape,
  sameRoomNotificationIcon,
  validateImageIconPath,
} from "./model";

describe("room notification policy, mute expiry & banner preview", () => {
  const baseNow = 1_800_000_000_000; // 1_800_000_000s

  it("treats active mutedUntil as muted and auto-unmutes once expired", () => {
    const prefs = { ...DEFAULT_ROOM_NOTIFICATION_PREFS, mode: "muted" as const, mutedUntil: 1_800_000_060 };
    expect(effectiveNotificationMode(prefs, baseNow)).toBe("muted");
    expect(isRoomMuted(prefs, baseNow)).toBe(true);

    // Exactly at expiry boundary, server and client auto-treat as unmuted ("all").
    expect(effectiveNotificationMode(prefs, 1_800_000_060_000)).toBe("all");
    expect(isRoomMuted(prefs, 1_800_000_060_000)).toBe(false);

    // Indefinite mute stays muted without mutedUntil.
    const forever = { ...DEFAULT_ROOM_NOTIFICATION_PREFS, mode: "muted" as const, mutedUntil: null };
    expect(effectiveNotificationMode(forever, 2_000_000_000_000)).toBe("muted");
  });

  it("computes mute duration presets and formats remaining time", () => {
    expect(computeMutedUntil("1h", baseNow)).toBe(1_800_003_600);
    expect(computeMutedUntil("8h", baseNow)).toBe(1_800_028_800);
    expect(computeMutedUntil("24h", baseNow)).toBe(1_800_086_400);
    expect(computeMutedUntil("forever", baseNow)).toBeNull();

    expect(formatMuteRemaining(null, baseNow)).toBeNull();
    expect(formatMuteRemaining(1_800_000_000, baseNow)).toBeNull();
    expect(formatMuteRemaining(1_800_000_030, baseNow)).toBe("Less than 1 min left");
    expect(formatMuteRemaining(1_800_000_900, baseNow)).toBe("15 min left");
    expect(formatMuteRemaining(1_800_007_200, baseNow)).toBe("2 hr left");
    expect(formatMuteRemaining(1_800_005_400, baseNow)).toBe("1 hr 30 min left");
  });

  it("formats notification banner preview for full, room_only, hidden, and customTitle", () => {
    expect(
      formatNotificationBannerPreview({
        roomName: "Backend",
        sampleBody: "Deploy finished",
        prefs: { mode: "all", priority: "normal", sound: "default", preview: "full" },
        nowMs: baseNow,
      }),
    ).toEqual({
      title: "Backend",
      body: "Deploy finished",
      muted: false,
      priority: "normal",
      sound: "default",
      soundLabel: "Default",
    });

    expect(
      formatNotificationBannerPreview({
        roomName: "Backend",
        sampleBody: "Secret token leaked",
        prefs: { mode: "important", priority: "time_sensitive", sound: "chime", preview: "room_only", customTitle: "Prod Ops" },
        nowMs: baseNow,
      }),
    ).toEqual({
      title: "Prod Ops",
      body: REDACTED_BODY,
      muted: false,
      priority: "time_sensitive",
      sound: "chime",
      soundLabel: "Chime",
    });

    expect(
      formatNotificationBannerPreview({
        roomName: "Backend",
        sampleBody: "Secret token leaked",
        prefs: {
          mode: "muted",
          mutedUntil: 1_800_003_600,
          priority: "passive",
          sound: "silent",
          preview: "hidden",
          customTitle: "Prod Ops",
        },
        nowMs: baseNow,
      }),
    ).toEqual({
      title: HIDDEN_TITLE,
      body: REDACTED_BODY,
      muted: true,
      priority: "passive",
      sound: "silent",
      soundLabel: "Silent",
    });
  });

  it("summarizes preferences concisely and identifies defaults", () => {
    expect(isDefaultRoomNotificationPrefs(DEFAULT_ROOM_NOTIFICATION_PREFS)).toBe(true);
    expect(summarizeRoomNotifications(DEFAULT_ROOM_NOTIFICATION_PREFS, baseNow)).toBe("All messages");
    expect(
      summarizeRoomNotifications({ mode: "important", priority: "time_sensitive", sound: "ember", preview: "room_only" }, baseNow),
    ).toBe("Important only · Time-Sensitive · Ember · Channel only");
    expect(summarizeRoomNotifications({ mode: "muted", mutedUntil: 1_800_003_600, sound: "silent", preview: "hidden" }, baseNow)).toBe(
      "Muted · 1 hr left · Silent · Preview hidden",
    );
  });

  it("validates custom titles, badge glyphs, hex colours, and safe image paths", () => {
    expect(validateCustomTitle("  Prod   Ops  ")).toEqual({ ok: true, value: "Prod Ops" });
    expect(validateCustomTitle("   ")).toEqual({ ok: true, value: null });
    expect(validateCustomTitle("Line1\nLine2").ok).toBe(false);
    expect(validateCustomTitle("a".repeat(81)).ok).toBe(false);
    expect(validateCustomTitle("Bad\u202Ebidi").ok).toBe(false);

    expect(validateBadgeGlyph(" 🔥 ")).toEqual({ ok: true, value: "🔥" });
    expect(validateBadgeGlyph("👨‍👩‍👧‍👦")).toEqual({ ok: true, value: "👨‍👩‍👧‍👦" });
    expect(validateBadgeGlyph("").ok).toBe(false);
    expect(validateBadgeGlyph("ABCDE").ok).toBe(false);

    expect(validateBadgeColor("#e0501e")).toEqual({ ok: true, value: "#E0501E" });
    expect(validateBadgeColor("#fff").ok).toBe(false);
    expect(validateBadgeColor("E0501E").ok).toBe(false);

    expect(validateImageIconPath("avatars/ops.png")).toEqual({ ok: true, value: "avatars/ops.png" });
    expect(validateImageIconPath("/etc/passwd.png").ok).toBe(false);
    expect(validateImageIconPath("../secret.png").ok).toBe(false);
    expect(validateImageIconPath("avatars/.hidden.png").ok).toBe(false);
    expect(validateImageIconPath("a/b/c/d/e.png").ok).toBe(false);
    expect(validateImageIconPath("avatars/script.sh").ok).toBe(false);
    expect(validateImageIconPath("https://example.com/a.png").ok).toBe(false);
  });

  it("builds minimal tri-state patches and preserves explicit null clears", () => {
    const before = normalizeRoomNotificationPrefs({
      mode: "muted",
      mutedUntil: 1_800_003_600,
      priority: "passive",
      sound: "silent",
      preview: "hidden",
      customTitle: "Ops",
      icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
    });

    expect(buildRoomNotificationPatch(before, before)).toBeNull();
    expect(
      buildRoomNotificationPatch(before, {
        ...before,
        mode: "all",
        mutedUntil: null,
        customTitle: null,
        icon: null,
      }),
    ).toEqual({
      mode: "all",
      mutedUntil: null,
      customTitle: null,
      icon: null,
    });
  });

  it("computes accessible foreground contrast, room initial fallback, and upload URLs", () => {
    expect(accessibleBadgeTextColor("#111827")).toBe("#FFFFFF");
    expect(accessibleBadgeTextColor("#FDE047")).toBe("#111827");
    expect(roomBadgeFallback("backend")).toBe("B");
    expect(roomBadgeFallback("   ")).toBe("E");
    expect(imageIconServerPath("avatars/ops team.png")).toBe("/uploads/avatars/ops%20team.png");
  });
});

describe("room geometry emblems", () => {
  it("keeps the sixteen canonical keys in the shared order, each with drawable parts", () => {
    expect([...ROOM_GEOMETRY_SHAPES]).toEqual([
      "orb",
      "orbit",
      "ring",
      "concentric",
      "eclipse",
      "split",
      "prism",
      "diamond",
      "hex",
      "frame",
      "quad",
      "triad",
      "spark",
      "crosshair",
      "arch",
      "waves",
    ]);
    for (const shape of ROOM_GEOMETRY_SHAPES) {
      expect(ROOM_GEOMETRIES[shape].length).toBeGreaterThan(0);
    }
    expect(roomGeometryLabel("orbit")).toBe("Orbit");
    expect(isRoomGeometryShape("Orbit")).toBe(false);
    expect(parseRoomGeometryShape("  Orbit ")).toBe("orbit");
    expect(parseRoomGeometryShape("circle")).toBeNull();
  });

  it("picks a deterministic default geometry per room key", () => {
    expect(defaultRoomGeometry("1")).toBe("diamond");
    expect(defaultRoomGeometry("2")).toBe("arch");
    expect(defaultRoomGeometry("3")).toBe("split");
    expect(defaultRoomGeometry("4")).toBe("spark");
    expect(defaultRoomGeometry("5")).toBe("concentric");
    const firstSixteen = new Set(Array.from({ length: 16 }, (_, i) => defaultRoomGeometry(String(i + 1))));
    expect(firstSixteen.size).toBe(16);
    expect(defaultRoomGeometry("Design System")).toBe(defaultRoomGeometry("Design System"));
    expect(isRoomGeometryShape(defaultRoomGeometry("Design System"))).toBe(true);
  });

  it("paints every geometry filled and in a palette hue, as Desktop does", () => {
    for (const shape of ROOM_GEOMETRY_SHAPES) {
      expect(ROOM_GEOMETRIES[shape].some(([, paint]) => paint === FILL)).toBe(true);
    }
    // The same default hues as Desktop: room ids step by 3 through the ten, so the first ten never repeat.
    expect(new Set(Array.from({ length: 10 }, (_, i) => defaultRoomGeometryColor(String(i + 1)))).size).toBe(10);
    expect(roomGeometryColor("#4F46E5", "3", "dark")).toBe("#818CF8");
    expect(roomGeometryColor("#818CF8", "3", "light")).toBe("#4F46E5");
    expect(roomGeometryColor("#5B74A8", "3", "dark")).toBe("#5B74A8");
    expect(roomGeometryColor(null, "3", "light")).toMatch(/^#[0-9A-F]{6}$/);
  });

  it("normalizes, compares, validates and patches geometry icons", () => {
    const tinted = normalizeRoomNotificationPrefs({ icon: { kind: "geometry", shape: " HEX ", color: "#5b74a8" } });
    expect(tinted.icon).toEqual({ kind: "geometry", shape: "hex", color: "#5B74A8" });
    const mono = normalizeRoomNotificationPrefs({ icon: { kind: "geometry", shape: "orbit", color: null } });
    expect(mono.icon).toEqual({ kind: "geometry", shape: "orbit" });
    expect(normalizeRoomNotificationPrefs({ icon: { kind: "geometry", shape: "blob" } }).icon).toBeNull();

    expect(sameRoomNotificationIcon({ kind: "geometry", shape: "hex", color: "#5b74a8" }, tinted.icon)).toBe(true);
    expect(sameRoomNotificationIcon({ kind: "geometry", shape: "hex" }, tinted.icon)).toBe(false);
    expect(sameRoomNotificationIcon({ kind: "geometry", shape: "orbit" }, mono.icon)).toBe(true);

    expect(validateGeometryShape("Prism")).toEqual({ ok: true, value: "prism" });
    expect(validateGeometryShape("circle").ok).toBe(false);

    expect(buildRoomNotificationPatch(DEFAULT_ROOM_NOTIFICATION_PREFS, tinted)).toEqual({
      icon: { kind: "geometry", shape: "hex", color: "#5B74A8" },
    });
    expect(buildRoomNotificationPatch(tinted, mono)).toEqual({ icon: { kind: "geometry", shape: "orbit" } });
    expect(buildRoomNotificationPatch(mono, { icon: { kind: "geometry", shape: "orbit" } })).toBeNull();
  });
});
