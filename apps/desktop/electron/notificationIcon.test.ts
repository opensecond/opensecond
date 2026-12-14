// @vitest-environment node
import { inflateSync } from "node:zlib";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { NativeImage } from "electron";
import {
  buildElectronNotificationOptions,
  clearNotificationIconCache,
  isValidNotificationDataUrl,
  renderBadgePngBuffer,
  renderEclipseMarkPngBuffer,
  resolveNotificationNativeImage,
  type NativeImageFactory,
} from "./notificationIcon.ts";

afterEach(() => {
  clearNotificationIconCache();
});

function createFakeImage(empty = false): NativeImage {
  return {
    isEmpty: () => empty,
  } as unknown as NativeImage;
}

describe("Electron nativeImage room badge helper", () => {
  it("encodes valid anti-aliased RGBA PNG buffers for badge hex colors", () => {
    const orange = renderBadgePngBuffer("#E0501E", 64);
    const blue = renderBadgePngBuffer("#2563EB", 64);

    // Valid PNG magic header
    expect(orange.subarray(0, 8)).toEqual(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));
    // IHDR chunk immediately follows signature with width=64, height=64
    expect(orange.subarray(12, 16).toString("ascii")).toBe("IHDR");
    expect(orange.readUInt32BE(16)).toBe(64);
    expect(orange.readUInt32BE(20)).toBe(64);
    // Ends with IEND chunk
    expect(orange.subarray(orange.length - 8, orange.length - 4).toString("ascii")).toBe("IEND");
    expect(Buffer.compare(orange, blue)).not.toBe(0);
  });

  it("validates PNG/JPEG base64 data URLs and rejects unsafe or oversized payloads", () => {
    const validPng = `data:image/png;base64,${renderBadgePngBuffer("#059669", 32).toString("base64")}`;
    expect(isValidNotificationDataUrl(validPng)).toBe(true);
    expect(isValidNotificationDataUrl("data:image/jpeg;base64,/9j/4AAQSkZJRgABAQ==")).toBe(true);

    expect(isValidNotificationDataUrl("data:image/svg+xml;utf8,<svg></svg>")).toBe(false);
    expect(isValidNotificationDataUrl("javascript:alert(1)")).toBe(false);
    expect(isValidNotificationDataUrl("file:///etc/passwd")).toBe(false);
    expect(isValidNotificationDataUrl("data:image/png;base64,short")).toBe(false);
    expect(isValidNotificationDataUrl(`data:image/png;base64,${"A".repeat(600_000)}`)).toBe(false);
  });

  it("builds Notification options with silent, urgency, cached dataUrl icon, and badge buffer fallback", () => {
    const fakeUrlImg = createFakeImage(false);
    const fakeBufImg = createFakeImage(false);
    const createFromDataURL = vi.fn(() => fakeUrlImg);
    const createFromBuffer = vi.fn(() => fakeBufImg);
    const factory: NativeImageFactory = { createFromDataURL, createFromBuffer };

    const validDataUrl = `data:image/png;base64,${renderBadgePngBuffer("#2563EB", 32).toString("base64")}`;
    const optsWithDataUrl = buildElectronNotificationOptions(
      {
        title: "Production Ops",
        body: "Deployment succeeded",
        silent: true,
        urgency: "critical",
        icon: { kind: "badge", glyph: "🚀", color: "#2563EB" },
        iconDataUrl: validDataUrl,
      },
      factory,
    );

    expect(optsWithDataUrl.title).toBe("Production Ops");
    expect(optsWithDataUrl.body).toBe("Deployment succeeded");
    expect(optsWithDataUrl.silent).toBe(true);
    expect(optsWithDataUrl.urgency).toBe("critical");
    expect(optsWithDataUrl.icon).toBe(fakeUrlImg);
    expect(createFromDataURL).toHaveBeenCalledTimes(1);

    // Second call with identical data URL hits in-memory cache
    const cachedImg = resolveNotificationNativeImage({ iconDataUrl: validDataUrl }, factory);
    expect(cachedImg).toBe(fakeUrlImg);
    expect(createFromDataURL).toHaveBeenCalledTimes(1);

    // Fallback to pure-Node PNG buffer when iconDataUrl is absent/unsafe
    const optsFallback = buildElectronNotificationOptions(
      {
        title: "Build Room",
        body: "Alert",
        silent: false,
        urgency: "low",
        icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
        iconDataUrl: "data:image/svg+xml;base64,PHN2Zz4=",
      },
      factory,
    );
    expect(optsFallback.silent).toBeUndefined();
    expect(optsFallback.urgency).toBe("low");
    expect(optsFallback.icon).toBe(fakeBufImg);
    expect(createFromBuffer).toHaveBeenCalledTimes(1);
  });

  it("renders the OpenSecond eclipse tile, sharp at small sizes, as the fallback when a notification brings no icon", () => {
    const pixels = (png: Buffer) => {
      const dim = png.readUInt32BE(16);
      const idatLength = png.readUInt32BE(33);
      return { dim, raw: inflateSync(png.subarray(41, 41 + idatLength)) };
    };
    const at = ({ dim, raw }: { dim: number; raw: Buffer }, x: number, y: number) => {
      const o = y * (1 + dim * 4) + 1 + x * 4;
      return [raw[o], raw[o + 1], raw[o + 2], raw[o + 3]];
    };

    const small = pixels(renderEclipseMarkPngBuffer(16));
    expect(small.dim).toBe(16);
    // The disc's centre and the crescent's thickest point are solid white, the gap between them obsidian, the corner clear.
    const big = pixels(renderEclipseMarkPngBuffer(64));
    const scale = (64 * 0.66) / 98;
    const originX = 32;
    expect(at(big, Math.floor(originX - 14 * scale), 32)).toEqual([255, 255, 255, 255]);
    expect(at(big, Math.floor(originX + 26 * scale), 32)).toEqual([10, 10, 11, 255]);
    expect(at(big, Math.floor(originX + 40 * scale), 32)).toEqual([255, 255, 255, 255]);
    expect(at(big, 0, 0)[3]).toBeLessThan(255);
    // Snapped at 16 px, the 8 px disc lands on whole pixels: its middle row holds solid white pixels, not a grey smear.
    const row = Array.from({ length: 16 }, (_, x) => at(small, x, 8)[0]);
    expect(row.filter((v) => v === 255).length).toBeGreaterThanOrEqual(5);

    const brandImg = createFakeImage(false);
    const createFromBuffer = vi.fn(() => brandImg);
    const factory: NativeImageFactory = { createFromDataURL: vi.fn(), createFromBuffer };
    expect(resolveNotificationNativeImage({ title: "No icon" }, factory)).toBe(brandImg);
    expect(resolveNotificationNativeImage({ title: "Again" }, factory)).toBe(brandImg);
    expect(createFromBuffer).toHaveBeenCalledTimes(1);
  });
});
