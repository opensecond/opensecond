/**
 * Zero-dependency pure TypeScript ThumbHash decoder and PNG data-URI encoder.
 * Matches the wire format produced by the server encoder in `crates/opensecond-core/src/thumbhash.rs`.
 */

const BASE64_CHARS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const MAX_CACHE_ENTRIES = 128;

const placeholderCache = new Map<string, string>();

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i += 1) {
    let c = i;
    for (let k = 0; k < 8; k += 1) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[i] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array, start = 0, end = bytes.length): number {
  let c = 0xffffffff;
  for (let i = start; i < end; i += 1) {
    c = CRC_TABLE[(c ^ bytes[i]!) & 0xff]! ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function adler32(bytes: Uint8Array): number {
  let a = 1;
  let b = 0;
  const MOD = 65521;
  for (let i = 0; i < bytes.length; i += 1) {
    a = (a + bytes[i]!) % MOD;
    b = (b + a) % MOD;
  }
  return ((b << 16) | a) >>> 0;
}

function encodeBase64(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const a = bytes[i]!;
    const b = i + 1 < bytes.length ? bytes[i + 1]! : 0;
    const c = i + 2 < bytes.length ? bytes[i + 2]! : 0;
    const triplet = (a << 16) | (b << 8) | c;
    out += BASE64_CHARS[(triplet >> 18) & 63]!;
    out += BASE64_CHARS[(triplet >> 12) & 63]!;
    out += i + 1 < bytes.length ? BASE64_CHARS[(triplet >> 6) & 63]! : "=";
    out += i + 2 < bytes.length ? BASE64_CHARS[triplet & 63]! : "=";
  }
  return out;
}

function base64CharValue(code: number): number {
  if (code >= 65 && code <= 90) return code - 65; // A-Z
  if (code >= 97 && code <= 122) return code - 71; // a-z
  if (code >= 48 && code <= 57) return code + 4; // 0-9
  if (code === 43 || code === 45) return 62; // + or -
  if (code === 47 || code === 95) return 63; // / or _
  return -1;
}

/** Decodes a standard or URL-safe base64 ThumbHash string (padded or unpadded). */
export function decodeThumbHashBase64(base64: string): Uint8Array | null {
  const cleaned = base64.replace(/\s+/g, "").replace(/=+$/, "");
  if (cleaned.length < 2 || cleaned.length % 4 === 1) return null;

  const outLen = Math.floor((cleaned.length * 3) / 4);
  const out = new Uint8Array(outLen);
  let outIdx = 0;
  let buffer = 0;
  let bits = 0;

  for (let i = 0; i < cleaned.length; i += 1) {
    const val = base64CharValue(cleaned.charCodeAt(i));
    if (val < 0) return null;
    buffer = (buffer << 6) | val;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      out[outIdx] = (buffer >> bits) & 0xff;
      outIdx += 1;
    }
  }
  return outIdx === outLen ? out : out.slice(0, outIdx);
}

/** Reads the approximate width / height aspect ratio from a raw ThumbHash byte array. */
export function thumbHashToApproximateAspectRatio(hash: Uint8Array): number | null {
  if (hash.length < 5) return null;
  const header24 = hash[0]! | (hash[1]! << 8) | (hash[2]! << 16);
  const header16 = hash[3]! | (hash[4]! << 8);
  const hasAlpha = (header24 & (1 << 23)) !== 0;
  const lLimit = hasAlpha ? 5 : 7;
  const isLandscape = (header16 & (1 << 15)) !== 0;
  const minor = header16 & 7;
  const lx = isLandscape ? lLimit : minor;
  const ly = isLandscape ? minor : lLimit;
  if (lx <= 0 || ly <= 0) return null;
  return lx / ly;
}

/** Decodes raw ThumbHash bytes into a downscaled RGBA8 image. */
export function thumbHashToRGBA(hash: Uint8Array): { w: number; h: number; rgba: Uint8Array } | null {
  if (hash.length < 5) return null;
  const header24 = hash[0]! | (hash[1]! << 8) | (hash[2]! << 16);
  const header16 = hash[3]! | (hash[4]! << 8);

  const lDc = (header24 & 63) / 63;
  const pDc = ((header24 >> 6) & 63) / 31.5 - 1;
  const qDc = ((header24 >> 12) & 63) / 31.5 - 1;
  const lScale = ((header24 >> 18) & 31) / 31;
  const hasAlpha = (header24 & (1 << 23)) !== 0;

  if (hasAlpha && hash.length < 6) return null;

  const pScale = ((header16 >> 3) & 63) / 63;
  const qScale = ((header16 >> 9) & 63) / 63;
  const isLandscape = (header16 & (1 << 15)) !== 0;
  const lMax = hasAlpha ? 5 : 7;
  const minor = header16 & 7;
  const lx = Math.max(3, isLandscape ? lMax : minor);
  const ly = Math.max(3, isLandscape ? minor : lMax);
  const aDc = hasAlpha ? (hash[5]! & 15) / 15 : 1;
  const aScale = hasAlpha ? ((hash[5]! >> 4) & 15) / 15 : 1;

  const acStart = hasAlpha ? 6 : 5;
  let acIndex = 0;

  const decodeChannel = (nx: number, ny: number, scale: number): number[] | null => {
    const ac: number[] = [];
    for (let cy = 0; cy < ny; cy += 1) {
      for (let cx = cy > 0 ? 0 : 1; cx * ny < nx * (ny - cy); cx += 1) {
        const byteIndex = acStart + (acIndex >> 1);
        if (byteIndex >= hash.length) return null;
        const nibble = (hash[byteIndex]! >> ((acIndex & 1) << 2)) & 15;
        ac.push((nibble / 7.5 - 1) * scale);
        acIndex += 1;
      }
    }
    return ac;
  };

  const lAc = decodeChannel(lx, ly, lScale);
  const pAc = decodeChannel(3, 3, pScale);
  const qAc = decodeChannel(3, 3, qScale);
  const aAc = hasAlpha ? decodeChannel(5, 5, aScale) : [];
  if (!lAc || !pAc || !qAc || !aAc) return null;

  const ratio = thumbHashToApproximateAspectRatio(hash) ?? 1;
  const w = Math.max(1, Math.round(ratio > 1 ? 32 : 32 * ratio));
  const h = Math.max(1, Math.round(ratio > 1 ? 32 / ratio : 32));
  const rgba = new Uint8Array(w * h * 4);
  const fx: number[] = new Array(Math.max(lx, 5));
  const fy: number[] = new Array(Math.max(ly, 5));

  for (let y = 0; y < h; y += 1) {
    for (let x = 0; x < w; x += 1) {
      let l = lDc;
      let p = pDc;
      let q = qDc;
      let a = aDc;

      const xLimit = Math.max(lx, hasAlpha ? 5 : 3);
      const yLimit = Math.max(ly, hasAlpha ? 5 : 3);
      for (let cx = 0; cx < xLimit; cx += 1) {
        fx[cx] = Math.cos((Math.PI / w) * (x + 0.5) * cx);
      }
      for (let cy = 0; cy < yLimit; cy += 1) {
        fy[cy] = Math.cos((Math.PI / h) * (y + 0.5) * cy);
      }

      for (let cy = 0, j = 0; cy < ly; cy += 1) {
        const fy2 = fy[cy]! * 2;
        for (let cx = cy > 0 ? 0 : 1; cx * ly < lx * (ly - cy); cx += 1, j += 1) {
          l += lAc[j]! * fx[cx]! * fy2;
        }
      }

      for (let cy = 0, j = 0; cy < 3; cy += 1) {
        const fy2 = fy[cy]! * 2;
        for (let cx = cy > 0 ? 0 : 1; cx < 3 - cy; cx += 1, j += 1) {
          const f = fx[cx]! * fy2;
          p += pAc[j]! * f;
          q += qAc[j]! * f;
        }
      }

      if (hasAlpha) {
        for (let cy = 0, j = 0; cy < 5; cy += 1) {
          const fy2 = fy[cy]! * 2;
          for (let cx = cy > 0 ? 0 : 1; cx < 5 - cy; cx += 1, j += 1) {
            a += aAc[j]! * fx[cx]! * fy2;
          }
        }
      }

      const b = l - (2 / 3) * p;
      const r = (3 * l - b + q) / 2;
      const g = r - q;

      const idx = (y * w + x) * 4;
      rgba[idx] = Math.max(0, Math.min(255, Math.round(r * 255)));
      rgba[idx + 1] = Math.max(0, Math.min(255, Math.round(g * 255)));
      rgba[idx + 2] = Math.max(0, Math.min(255, Math.round(b * 255)));
      rgba[idx + 3] = Math.max(0, Math.min(255, Math.round(a * 255)));
    }
  }

  return { w, h, rgba };
}

function writeU32BE(buf: Uint8Array, offset: number, value: number): void {
  buf[offset] = (value >>> 24) & 0xff;
  buf[offset + 1] = (value >>> 16) & 0xff;
  buf[offset + 2] = (value >>> 8) & 0xff;
  buf[offset + 3] = value & 0xff;
}

function makePngChunk(type: string, data: Uint8Array): Uint8Array {
  const chunk = new Uint8Array(12 + data.length);
  writeU32BE(chunk, 0, data.length);
  chunk[4] = type.charCodeAt(0);
  chunk[5] = type.charCodeAt(1);
  chunk[6] = type.charCodeAt(2);
  chunk[7] = type.charCodeAt(3);
  chunk.set(data, 8);
  writeU32BE(chunk, 8 + data.length, crc32(chunk, 4, 8 + data.length));
  return chunk;
}

/** Encodes a small RGBA8 buffer into an uncompressed standards-compliant PNG data URI. */
export function rgbaToPngDataUri(w: number, h: number, rgba: Uint8Array): string {
  const rowStride = w * 4;
  const raw = new Uint8Array(h * (1 + rowStride));
  for (let y = 0; y < h; y += 1) {
    const dst = y * (1 + rowStride);
    raw[dst] = 0; // filter type None
    raw.set(rgba.subarray(y * rowStride, (y + 1) * rowStride), dst + 1);
  }

  const maxBlock = 65535;
  const blockCount = Math.max(1, Math.ceil(raw.length / maxBlock));
  const zlibLen = 2 + blockCount * 5 + raw.length + 4;
  const zlib = new Uint8Array(zlibLen);
  zlib[0] = 0x78;
  zlib[1] = 0x01;
  let pos = 2;
  let rawOffset = 0;
  for (let i = 0; i < blockCount; i += 1) {
    const len = Math.min(maxBlock, raw.length - rawOffset);
    const nlen = len ^ 0xffff;
    const isFinal = i === blockCount - 1 ? 1 : 0;
    zlib[pos] = isFinal;
    zlib[pos + 1] = len & 0xff;
    zlib[pos + 2] = (len >>> 8) & 0xff;
    zlib[pos + 3] = nlen & 0xff;
    zlib[pos + 4] = (nlen >>> 8) & 0xff;
    pos += 5;
    zlib.set(raw.subarray(rawOffset, rawOffset + len), pos);
    pos += len;
    rawOffset += len;
  }
  writeU32BE(zlib, pos, adler32(raw));

  const ihdrData = new Uint8Array(13);
  writeU32BE(ihdrData, 0, w);
  writeU32BE(ihdrData, 4, h);
  ihdrData[8] = 8; // bit depth
  ihdrData[9] = 6; // color type RGBA
  ihdrData[10] = 0; // compression deflate
  ihdrData[11] = 0; // filter adaptive
  ihdrData[12] = 0; // interlace none

  const signature = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = makePngChunk("IHDR", ihdrData);
  const idat = makePngChunk("IDAT", zlib);
  const iend = makePngChunk("IEND", new Uint8Array(0));

  const png = new Uint8Array(signature.length + ihdr.length + idat.length + iend.length);
  let offset = 0;
  png.set(signature, offset);
  offset += signature.length;
  png.set(ihdr, offset);
  offset += ihdr.length;
  png.set(idat, offset);
  offset += idat.length;
  png.set(iend, offset);

  return `data:image/png;base64,${encodeBase64(png)}`;
}

/** Decodes a base64 ThumbHash string into a cached PNG data URI for instant frame-0 display. */
export function thumbHashToDataUri(base64: string | null | undefined): string | null {
  if (!base64) return null;
  const key = base64.trim();
  if (!key) return null;

  const cached = placeholderCache.get(key);
  if (cached) {
    placeholderCache.delete(key);
    placeholderCache.set(key, cached);
    return cached;
  }

  const hash = decodeThumbHashBase64(key);
  if (!hash) return null;
  const decoded = thumbHashToRGBA(hash);
  if (!decoded) return null;
  const uri = rgbaToPngDataUri(decoded.w, decoded.h, decoded.rgba);
  placeholderCache.set(key, uri);
  while (placeholderCache.size > MAX_CACHE_ENTRIES) {
    const oldest = placeholderCache.keys().next().value;
    if (oldest === undefined) break;
    placeholderCache.delete(oldest);
  }
  return uri;
}

/** Clears the bounded in-memory ThumbHash placeholder LRU cache. */
export function clearThumbHashCache(): void {
  placeholderCache.clear();
}

/** Resolves an image's frame-0 aspect ratio from exact dimensions, falling back to ThumbHash header metadata. */
export function resolveImageAspectRatio(meta: { width?: number | null; height?: number | null; thumbhash?: string | null }): number | null {
  const { width, height, thumbhash } = meta;
  if (
    typeof width === "number" &&
    typeof height === "number" &&
    Number.isFinite(width) &&
    Number.isFinite(height) &&
    width > 0 &&
    height > 0
  ) {
    return width / height;
  }
  if (!thumbhash) return null;
  const bytes = decodeThumbHashBase64(thumbhash);
  if (!bytes) return null;
  return thumbHashToApproximateAspectRatio(bytes);
}
