import { describe, expect, it, vi } from "vitest";
import {
  clearThumbHashCache,
  decodeThumbHashBase64,
  resolveImageAspectRatio,
  rgbaToPngDataUri,
  thumbHashToApproximateAspectRatio,
  thumbHashToDataUri,
  thumbHashToRGBA,
} from "./index";

/** Minimal test encoder mirroring `crates/opensecond-core/src/thumbhash.rs`. */
function encodeChannel(channel: number[], width: number, height: number, nx: number, ny: number): [number, number[], number] {
  let dc = 0;
  const ac: number[] = [];
  let scale = 0;
  const fx = new Array<number>(width);
  const norm = width * height;
  for (let cy = 0; cy < ny; cy += 1) {
    for (let cx = 0; cx * ny < nx * (ny - cy); cx += 1) {
      let f = 0;
      for (let x = 0; x < width; x += 1) {
        fx[x] = Math.cos((Math.PI / width) * cx * (x + 0.5));
      }
      for (let y = 0; y < height; y += 1) {
        const fy = Math.cos((Math.PI / height) * cy * (y + 0.5));
        const row = y * width;
        for (let x = 0; x < width; x += 1) {
          f += channel[row + x]! * fx[x]! * fy;
        }
      }
      f /= norm;
      if (cx > 0 || cy > 0) {
        ac.push(f);
        scale = Math.max(scale, Math.abs(f));
      } else {
        dc = f;
      }
    }
  }
  if (scale > 0) {
    for (let i = 0; i < ac.length; i += 1) ac[i] = 0.5 + (0.5 / scale) * ac[i]!;
  } else {
    ac.fill(0.5);
  }
  return [dc, ac, scale];
}

function encodeThumbHashBase64(width: number, height: number, rgba: Uint8Array): string {
  const pixelCount = width * height;
  let avgR = 0;
  let avgG = 0;
  let avgB = 0;
  let avgA = 0;
  for (let i = 0; i < rgba.length; i += 4) {
    const a = rgba[i + 3]! / 255;
    avgR += (a / 255) * rgba[i]!;
    avgG += (a / 255) * rgba[i + 1]!;
    avgB += (a / 255) * rgba[i + 2]!;
    avgA += a;
  }
  if (avgA > 0) {
    avgR /= avgA;
    avgG /= avgA;
    avgB /= avgA;
  }
  const hasAlpha = avgA < pixelCount;
  const lLimit = hasAlpha ? 5 : 7;
  const maxDim = Math.max(width, height);
  const lx = Math.max(1, Math.round((lLimit * width) / maxDim));
  const ly = Math.max(1, Math.round((lLimit * height) / maxDim));

  const luma: number[] = [];
  const yb: number[] = [];
  const rg: number[] = [];
  const alphaCh: number[] = [];
  for (let i = 0; i < rgba.length; i += 4) {
    const a = rgba[i + 3]! / 255;
    const r = avgR * (1 - a) + (a / 255) * rgba[i]!;
    const g = avgG * (1 - a) + (a / 255) * rgba[i + 1]!;
    const b = avgB * (1 - a) + (a / 255) * rgba[i + 2]!;
    luma.push((r + g + b) / 3);
    yb.push((r + g) / 2 - b);
    rg.push(r - g);
    alphaCh.push(a);
  }

  const [lDc, lAc, lScale] = encodeChannel(luma, width, height, Math.max(3, lx), Math.max(3, ly));
  const [pDc, pAc, pScale] = encodeChannel(yb, width, height, 3, 3);
  const [qDc, qAc, qScale] = encodeChannel(rg, width, height, 3, 3);
  const alphaEnc = hasAlpha ? encodeChannel(alphaCh, width, height, 5, 5) : null;

  const isLandscape = width > height;
  const header24 =
    Math.round(63 * lDc) |
    (Math.round(31.5 + 31.5 * pDc) << 6) |
    (Math.round(31.5 + 31.5 * qDc) << 12) |
    (Math.round(31 * lScale) << 18) |
    ((hasAlpha ? 1 : 0) << 23);
  const header16 =
    (isLandscape ? ly : lx) | (Math.round(63 * pScale) << 3) | (Math.round(63 * qScale) << 9) | ((isLandscape ? 1 : 0) << 15);

  const bytes: number[] = [header24 & 0xff, (header24 >> 8) & 0xff, (header24 >> 16) & 0xff, header16 & 0xff, (header16 >> 8) & 0xff];
  if (alphaEnc) {
    bytes.push(Math.round(15 * alphaEnc[0]) | (Math.round(15 * alphaEnc[2]) << 4));
  }
  let odd = false;
  const pushNibble = (v: number) => {
    const n = Math.max(0, Math.min(15, Math.round(15 * v)));
    if (odd) bytes[bytes.length - 1] = (bytes[bytes.length - 1]! | (n << 4)) & 0xff;
    else bytes.push(n);
    odd = !odd;
  };
  for (const c of lAc) pushNibble(c);
  for (const c of pAc) pushNibble(c);
  for (const c of qAc) pushNibble(c);
  if (alphaEnc) {
    for (const c of alphaEnc[1]) pushNibble(c);
  }
  return Buffer.from(bytes).toString("base64");
}

function averageRgba(rgba: Uint8Array): [number, number, number, number] {
  let r = 0;
  let g = 0;
  let b = 0;
  let a = 0;
  const n = rgba.length / 4;
  for (let i = 0; i < rgba.length; i += 4) {
    r += rgba[i]!;
    g += rgba[i + 1]!;
    b += rgba[i + 2]!;
    a += rgba[i + 3]!;
  }
  return [r / n, g / n, b / n, a / n];
}

function makeSolid(w: number, h: number, r: number, g: number, b: number, a = 255): Uint8Array {
  const buf = new Uint8Array(w * h * 4);
  for (let i = 0; i < buf.length; i += 4) {
    buf[i] = r;
    buf[i + 1] = g;
    buf[i + 2] = b;
    buf[i + 3] = a;
  }
  return buf;
}

describe("thumbHash decoder and PNG placeholder encoder", () => {
  it("decodes opaque landscape and portrait images preserving color and aspect ratio", () => {
    const landscape = encodeThumbHashBase64(16, 10, makeSolid(16, 10, 210, 120, 48));
    const landscapeBytes = decodeThumbHashBase64(landscape)!;
    expect(thumbHashToApproximateAspectRatio(landscapeBytes)).toBeCloseTo(7 / 4, 2);

    const decodedL = thumbHashToRGBA(landscapeBytes)!;
    expect(decodedL.w).toBeGreaterThan(decodedL.h);
    const [rL, gL, bL, aL] = averageRgba(decodedL.rgba);
    expect(Math.abs(rL - 210)).toBeLessThan(12);
    expect(Math.abs(gL - 120)).toBeLessThan(12);
    expect(Math.abs(bL - 48)).toBeLessThan(12);
    expect(aL).toBe(255);

    const portrait = encodeThumbHashBase64(10, 16, makeSolid(10, 16, 60, 140, 220));
    const decodedP = thumbHashToRGBA(decodeThumbHashBase64(portrait)!)!;
    expect(decodedP.h).toBeGreaterThan(decodedP.w);
    const [rP, gP, bP] = averageRgba(decodedP.rgba);
    expect(Math.abs(rP - 60)).toBeLessThan(12);
    expect(Math.abs(gP - 140)).toBeLessThan(12);
    expect(Math.abs(bP - 220)).toBeLessThan(12);
  });

  it("decodes standard and URL-safe base64 (padded, unpadded, and with whitespace) identically", () => {
    const baseBytes = decodeThumbHashBase64(encodeThumbHashBase64(16, 10, makeSolid(16, 10, 180, 90, 40)))!;
    // Set AC bytes so the base64 representation contains both `+` (62) and `/` (63), and ends with `==` (length 19).
    const tweaked = new Uint8Array(baseBytes);
    tweaked[6] = 0xfb;
    tweaked[7] = 0xff;
    tweaked[8] = 0xff;

    const stdPadded = Buffer.from(tweaked).toString("base64");
    expect(stdPadded).toContain("+");
    expect(stdPadded).toContain("/");
    expect(stdPadded.endsWith("==")).toBe(true);

    const stdUnpadded = stdPadded.replace(/=+$/, "");
    const urlPadded = stdPadded.replaceAll("+", "-").replaceAll("/", "_");
    const urlUnpadded = urlPadded.replace(/=+$/, "");
    const withWhitespace = `  ${urlPadded.slice(0, 8)}\n\t${urlPadded.slice(8)}  `;

    expect(decodeThumbHashBase64(stdPadded)).toEqual(tweaked);
    expect(decodeThumbHashBase64(stdUnpadded)).toEqual(tweaked);
    expect(decodeThumbHashBase64(urlPadded)).toEqual(tweaked);
    expect(decodeThumbHashBase64(urlUnpadded)).toEqual(tweaked);
    expect(decodeThumbHashBase64(withWhitespace)).toEqual(tweaked);
    expect(thumbHashToDataUri(urlUnpadded)?.startsWith("data:image/png;base64,")).toBe(true);
  });

  it("decodes transparent images including alpha channel", () => {
    const rgba = makeSolid(12, 12, 100, 180, 90, 128);
    const hash = encodeThumbHashBase64(12, 12, rgba);
    const decoded = thumbHashToRGBA(decodeThumbHashBase64(hash)!)!;
    const [, , , a] = averageRgba(decoded.rgba);
    expect(Math.abs(a - 128)).toBeLessThan(20);
  });

  it("encodes valid PNG data URIs with signature, IHDR, IDAT, and IEND chunks", () => {
    clearThumbHashCache();
    const uri = rgbaToPngDataUri(2, 2, makeSolid(2, 2, 255, 0, 128, 255));
    expect(uri.startsWith("data:image/png;base64,")).toBe(true);
    const raw = Buffer.from(uri.slice("data:image/png;base64,".length), "base64");
    expect([...raw.subarray(0, 8)]).toEqual([137, 80, 78, 71, 13, 10, 26, 10]);
    expect(raw.subarray(12, 16).toString("ascii")).toBe("IHDR");
    expect(raw.includes(Buffer.from("IDAT", "ascii"))).toBe(true);
    expect(raw.subarray(raw.length - 8, raw.length - 4).toString("ascii")).toBe("IEND");

    const hash = encodeThumbHashBase64(16, 12, makeSolid(16, 12, 120, 120, 120));
    const first = thumbHashToDataUri(hash);
    const second = thumbHashToDataUri(hash);
    expect(first).toBe(second);
    expect(first?.startsWith("data:image/png;base64,")).toBe(true);
  });

  it("evicts least-recently-used entries past capacity 128 and clears cleanly", () => {
    clearThumbHashCache();
    const hashes: string[] = [];
    for (let i = 0; i < 129; i += 1) {
      const r = (i % 6) * 50;
      const g = (Math.floor(i / 6) % 6) * 50;
      const b = Math.floor(i / 36) * 60;
      hashes.push(encodeThumbHashBase64(8, 8, makeSolid(8, 8, r, g, b)));
    }
    expect(new Set(hashes).size).toBe(129);

    const cosSpy = vi.spyOn(Math, "cos");
    try {
      // Cache hit check and clearThumbHashCache verification.
      const sample = hashes[0]!;
      cosSpy.mockClear();
      const first = thumbHashToDataUri(sample);
      expect(first).not.toBeNull();
      expect(cosSpy).toHaveBeenCalled();

      cosSpy.mockClear();
      expect(thumbHashToDataUri(sample)).toBe(first);
      expect(cosSpy).not.toHaveBeenCalled();

      clearThumbHashCache();
      cosSpy.mockClear();
      expect(thumbHashToDataUri(sample)).toBe(first);
      expect(cosSpy).toHaveBeenCalled();

      // Fill cache to capacity (128): h[0]..h[127].
      clearThumbHashCache();
      for (let i = 0; i < 128; i += 1) {
        expect(thumbHashToDataUri(hashes[i])).not.toBeNull();
      }

      // Touch h[0] so it moves to MRU; h[1] becomes LRU.
      cosSpy.mockClear();
      expect(thumbHashToDataUri(hashes[0])).not.toBeNull();
      expect(cosSpy).not.toHaveBeenCalled();

      // Insert h[128] to evict h[1] while retaining h[0].
      expect(thumbHashToDataUri(hashes[128])).not.toBeNull();

      cosSpy.mockClear();
      expect(thumbHashToDataUri(hashes[0])).not.toBeNull();
      expect(cosSpy).not.toHaveBeenCalled();

      cosSpy.mockClear();
      expect(thumbHashToDataUri(hashes[1])).not.toBeNull();
      expect(cosSpy).toHaveBeenCalled();
    } finally {
      cosSpy.mockRestore();
      clearThumbHashCache();
    }
  });

  it("resolves exact dimensions before falling back to ThumbHash aspect ratio", () => {
    const landscape = encodeThumbHashBase64(16, 9, makeSolid(16, 9, 80, 80, 80));
    expect(resolveImageAspectRatio({ width: 1200, height: 800, thumbhash: landscape })).toBeCloseTo(1.5, 5);
    expect(resolveImageAspectRatio({ width: null, height: null, thumbhash: landscape })).toBeCloseTo(7 / 4, 2);
    expect(resolveImageAspectRatio({ width: 0, height: 100, thumbhash: landscape })).toBeCloseTo(7 / 4, 2);
    expect(resolveImageAspectRatio({ width: -10, height: 100, thumbhash: landscape })).toBeCloseTo(7 / 4, 2);
    expect(resolveImageAspectRatio({ width: Number.NaN, height: 100, thumbhash: landscape })).toBeCloseTo(7 / 4, 2);
    expect(resolveImageAspectRatio({ width: Number.POSITIVE_INFINITY, height: 100, thumbhash: landscape })).toBeCloseTo(7 / 4, 2);
    expect(resolveImageAspectRatio({ width: 0, height: 100, thumbhash: null })).toBeNull();
    expect(resolveImageAspectRatio({ width: undefined, height: undefined, thumbhash: "%%%" })).toBeNull();
    expect(resolveImageAspectRatio({})).toBeNull();
  });

  it("rejects empty, malformed, and truncated ThumbHash inputs cleanly", () => {
    expect(decodeThumbHashBase64("")).toBeNull();
    expect(decodeThumbHashBase64("   ")).toBeNull();
    expect(decodeThumbHashBase64("%%%")).toBeNull();
    expect(decodeThumbHashBase64("a")).toBeNull();
    expect(decodeThumbHashBase64("ab=cd")).toBeNull();
    expect(thumbHashToRGBA(new Uint8Array([1, 2, 3]))).toBeNull();
    expect(thumbHashToRGBA(new Uint8Array([0, 0, 0, 0, 0]))).toBeNull();
    // Alpha flag set (bit 23) with fewer than 6 bytes.
    expect(thumbHashToRGBA(new Uint8Array([0, 0, 0x80, 0x05, 0x80]))).toBeNull();
    // Valid header with truncated AC nibble stream.
    const valid = decodeThumbHashBase64(encodeThumbHashBase64(16, 10, makeSolid(16, 10, 120, 120, 120)))!;
    expect(thumbHashToRGBA(valid.subarray(0, 8))).toBeNull();
    expect(thumbHashToDataUri("not-a-valid-hash")).toBeNull();
    expect(thumbHashToDataUri("")).toBeNull();
    expect(thumbHashToDataUri(null)).toBeNull();
    expect(thumbHashToDataUri(undefined)).toBeNull();
  });
});
