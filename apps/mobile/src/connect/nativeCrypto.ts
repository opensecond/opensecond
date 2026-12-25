import { chacha20poly1305 } from "@noble/ciphers/chacha.js";
import { ed25519, x25519 } from "@noble/curves/ed25519.js";
import { hmac } from "@noble/hashes/hmac.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { defaultRandomBytes, isAllZeros, verifyStrict, type ConnectCryptoProvider, type RandomBytes } from "@opensecond/connect";
import { gunzipSync } from "fflate";
import { decompress as zstdDecompress } from "fzstd";

const ZSTD_MAGIC = [0x28, 0xb5, 0x2f, 0xfd] as const;
const ZSTD_MAX_BLOCK_SIZE = 131_072;

/**
 * Typed cryptographic and compression backend matching OpenSecond's
 * `Noise_XX_25519_ChaChaPoly_SHA256` protocol and HTTP content-encoding needs.
 */
export interface NativeCryptoBackend {
  readonly implementation: "native" | "js";
  readonly supportsNativeZstd: boolean;
  x25519KeyPair(): { privateKey: Uint8Array; publicKey: Uint8Array };
  x25519PublicKey(privateKey: Uint8Array): Uint8Array;
  x25519SharedSecret(privateKey: Uint8Array, publicKey: Uint8Array): Uint8Array | null;
  ed25519KeyPair(): { seed: Uint8Array; publicKey: Uint8Array };
  ed25519PublicKey(seed: Uint8Array): Uint8Array;
  ed25519Sign(seed: Uint8Array, message: Uint8Array): Uint8Array;
  ed25519Verify(publicKey: Uint8Array, message: Uint8Array, signature: Uint8Array): boolean;
  chacha20Poly1305Encrypt(key: Uint8Array, nonce: Uint8Array, aad: Uint8Array, plaintext: Uint8Array): Uint8Array;
  chacha20Poly1305Decrypt(key: Uint8Array, nonce: Uint8Array, aad: Uint8Array, ciphertext: Uint8Array): Uint8Array;
  sha256(data: Uint8Array): Uint8Array;
  hmacSha256(key: Uint8Array, data: Uint8Array): Uint8Array;
  decompressGzip(data: Uint8Array): Uint8Array;
  decompressZstd(data: Uint8Array): Uint8Array;
  isZstdDictSupported(): boolean;
  decompressZstdWithDict(data: Uint8Array, dict: Uint8Array): Uint8Array | null;
  compressZstd(data: Uint8Array, level?: number): Uint8Array;
}

/**
 * Low-level synchronous bridge implemented by the native Expo/Nitro module.
 * Keypair methods return a packed 64-byte Uint8Array (`[0..32)` secret/seed, `[32..64)` public key).
 */
export interface NativeCryptoBridge {
  isZstdSupported?(): boolean;
  isZstdDictSupported?(): boolean;
  x25519KeyPair(): Uint8Array | null;
  x25519PublicKey(privateKey: Uint8Array): Uint8Array | null;
  x25519SharedSecret(privateKey: Uint8Array, publicKey: Uint8Array): Uint8Array | null;
  ed25519KeyPair(): Uint8Array | null;
  ed25519PublicKey(seed: Uint8Array): Uint8Array | null;
  ed25519Sign(seed: Uint8Array, message: Uint8Array): Uint8Array | null;
  ed25519Verify(publicKey: Uint8Array, message: Uint8Array, signature: Uint8Array): boolean;
  chacha20Poly1305Encrypt(key: Uint8Array, nonce: Uint8Array, aad: Uint8Array, plaintext: Uint8Array): Uint8Array | null;
  chacha20Poly1305Decrypt(key: Uint8Array, nonce: Uint8Array, aad: Uint8Array, ciphertext: Uint8Array): Uint8Array | null;
  sha256(data: Uint8Array): Uint8Array;
  hmacSha256(key: Uint8Array, data: Uint8Array): Uint8Array;
  decompressGzip(data: Uint8Array): Uint8Array;
  decompressZstd(data: Uint8Array): Uint8Array | null;
  decompressZstdWithDict?(data: Uint8Array, dict: Uint8Array): Uint8Array | null;
  compressZstd(data: Uint8Array, level: number): Uint8Array | null;
}

function assertLength(bytes: Uint8Array, expected: number, label: string): void {
  if (bytes.length !== expected) {
    throw new Error(`${label} must be ${expected} bytes, got ${bytes.length}`);
  }
}

function isUniformBlock(data: Uint8Array, start: number, len: number): boolean {
  if (len < 4) return false;
  const first = data[start];
  for (let i = 1; i < len; i += 1) {
    if (data[start + i] !== first) return false;
  }
  return true;
}

/**
 * Pure-JS RFC 8878 Zstandard frame encoder (single-segment frame with raw and RLE blocks).
 * Guarantees interoperability with native libzstd, zstd-jni, Node zlib, and fzstd when native libzstd is unavailable.
 */
function encodeZstdFrame(data: Uint8Array): Uint8Array {
  const len = data.length;
  const headerLen = len <= 255 ? 6 : len <= 65_791 ? 7 : 9;
  const chunks: Uint8Array[] = [];
  let total = headerLen;

  if (len === 0) {
    chunks.push(new Uint8Array([0x01, 0x00, 0x00]));
    total += 3;
  } else {
    for (let offset = 0; offset < len; offset += ZSTD_MAX_BLOCK_SIZE) {
      const chunkLen = Math.min(ZSTD_MAX_BLOCK_SIZE, len - offset);
      const isLast = offset + chunkLen === len ? 1 : 0;
      const rle = isUniformBlock(data, offset, chunkLen);
      const blockType = rle ? 1 : 0;
      const blockHeader = (chunkLen << 3) | (blockType << 1) | isLast;
      const hdr = new Uint8Array(3);
      hdr[0] = blockHeader & 0xff;
      hdr[1] = (blockHeader >>> 8) & 0xff;
      hdr[2] = (blockHeader >>> 16) & 0xff;
      chunks.push(hdr);
      total += 3;
      if (rle) {
        chunks.push(new Uint8Array([data[offset]!]));
        total += 1;
      } else {
        chunks.push(data.subarray(offset, offset + chunkLen));
        total += chunkLen;
      }
    }
  }

  const out = new Uint8Array(total);
  out.set(ZSTD_MAGIC, 0);
  if (len <= 255) {
    out[4] = 0x20;
    out[5] = len;
  } else if (len <= 65_791) {
    const adjusted = len - 256;
    out[4] = 0x60;
    out[5] = adjusted & 0xff;
    out[6] = (adjusted >>> 8) & 0xff;
  } else {
    out[4] = 0xa0;
    out[5] = len & 0xff;
    out[6] = (len >>> 8) & 0xff;
    out[7] = (len >>> 16) & 0xff;
    out[8] = (len >>> 24) & 0xff;
  }

  let cursor = headerLen;
  for (const chunk of chunks) {
    out.set(chunk, cursor);
    cursor += chunk.length;
  }
  return out;
}

/** Pure-JS backend used in Vitest, Expo Go, Web, and as a fallback when a native op is unavailable. */
export function createJsCryptoBackend(random: RandomBytes = defaultRandomBytes): NativeCryptoBackend {
  return {
    implementation: "js",
    supportsNativeZstd: false,

    x25519KeyPair() {
      const privateKey = new Uint8Array(random(32));
      const publicKey = x25519.getPublicKey(privateKey);
      return { privateKey, publicKey };
    },

    x25519PublicKey(privateKey) {
      assertLength(privateKey, 32, "X25519 private key");
      return x25519.getPublicKey(privateKey);
    },

    x25519SharedSecret(privateKey, publicKey) {
      if (privateKey.length !== 32 || publicKey.length !== 32) return null;
      try {
        const shared = x25519.getSharedSecret(privateKey, publicKey);
        if (shared.length !== 32 || isAllZeros(shared)) return null;
        return shared;
      } catch {
        return null;
      }
    },

    ed25519KeyPair() {
      const seed = new Uint8Array(random(32));
      const publicKey = ed25519.getPublicKey(seed);
      return { seed, publicKey };
    },

    ed25519PublicKey(seed) {
      assertLength(seed, 32, "Ed25519 seed");
      return ed25519.getPublicKey(seed);
    },

    ed25519Sign(seed, message) {
      assertLength(seed, 32, "Ed25519 seed");
      return ed25519.sign(message, seed);
    },

    ed25519Verify(publicKey, message, signature) {
      return verifyStrict(publicKey, message, signature);
    },

    chacha20Poly1305Encrypt(key, nonce, aad, plaintext) {
      assertLength(key, 32, "ChaCha20-Poly1305 key");
      assertLength(nonce, 12, "ChaCha20-Poly1305 nonce");
      return chacha20poly1305(key, nonce, aad).encrypt(plaintext);
    },

    chacha20Poly1305Decrypt(key, nonce, aad, ciphertext) {
      assertLength(key, 32, "ChaCha20-Poly1305 key");
      assertLength(nonce, 12, "ChaCha20-Poly1305 nonce");
      if (ciphertext.length < 16) {
        throw new Error("AEAD decryption failed");
      }
      return chacha20poly1305(key, nonce, aad).decrypt(ciphertext);
    },

    sha256(data) {
      return sha256(data);
    },

    hmacSha256(key, data) {
      return hmac(sha256, key, data);
    },

    decompressGzip(data) {
      if (data.length === 0) {
        throw new Error("Invalid empty gzip payload");
      }
      return gunzipSync(data);
    },

    decompressZstd(data) {
      if (data.length === 0) {
        throw new Error("Invalid empty zstd payload");
      }
      return zstdDecompress(data);
    },

    isZstdDictSupported() {
      return false;
    },

    decompressZstdWithDict() {
      return null;
    },

    compressZstd(data) {
      return encodeZstdFrame(data);
    },
  };
}

/**
 * Wraps a native bridge with automatic pure-JS fallback for unsupported platform capabilities
 * (for example missing libzstd on simulators or Ed25519 on Android API < 33).
 * Authentication failures (`chacha20Poly1305Decrypt`) and zero DH points (`x25519SharedSecret` returning null)
 * are never masked by falling back.
 */
export function createNativeCryptoBackend(
  bridge: NativeCryptoBridge,
  fallback: NativeCryptoBackend = createJsCryptoBackend(),
): NativeCryptoBackend {
  let nativeZstd = false;
  try {
    nativeZstd = Boolean(bridge.isZstdSupported?.());
  } catch {
    nativeZstd = false;
  }
  let nativeZstdDict = false;
  try {
    nativeZstdDict = Boolean(bridge.isZstdDictSupported?.() && typeof bridge.decompressZstdWithDict === "function");
  } catch {
    nativeZstdDict = false;
  }

  return {
    implementation: "native",
    supportsNativeZstd: nativeZstd,

    x25519KeyPair() {
      try {
        const packed = bridge.x25519KeyPair();
        if (packed && packed.length === 64) {
          return {
            privateKey: new Uint8Array(packed.subarray(0, 32)),
            publicKey: new Uint8Array(packed.subarray(32, 64)),
          };
        }
      } catch {
        // Fall through to pure-JS implementation when platform lacks X25519.
      }
      return fallback.x25519KeyPair();
    },

    x25519PublicKey(privateKey) {
      assertLength(privateKey, 32, "X25519 private key");
      try {
        const pub = bridge.x25519PublicKey(privateKey);
        if (pub && pub.length === 32) {
          return new Uint8Array(pub);
        }
      } catch {
        // Fall through to pure-JS implementation when platform lacks X25519.
      }
      return fallback.x25519PublicKey(privateKey);
    },

    x25519SharedSecret(privateKey, publicKey) {
      if (privateKey.length !== 32 || publicKey.length !== 32) return null;
      try {
        const shared = bridge.x25519SharedSecret(privateKey, publicKey);
        return shared === null ? null : new Uint8Array(shared);
      } catch {
        return fallback.x25519SharedSecret(privateKey, publicKey);
      }
    },

    ed25519KeyPair() {
      try {
        const packed = bridge.ed25519KeyPair();
        if (packed && packed.length === 64) {
          return {
            seed: new Uint8Array(packed.subarray(0, 32)),
            publicKey: new Uint8Array(packed.subarray(32, 64)),
          };
        }
      } catch {
        // Fall through to pure-JS implementation when platform lacks Ed25519.
      }
      return fallback.ed25519KeyPair();
    },

    ed25519PublicKey(seed) {
      assertLength(seed, 32, "Ed25519 seed");
      try {
        const pub = bridge.ed25519PublicKey(seed);
        if (pub && pub.length === 32) {
          return new Uint8Array(pub);
        }
      } catch {
        // Fall through to pure-JS implementation when platform lacks Ed25519.
      }
      return fallback.ed25519PublicKey(seed);
    },

    ed25519Sign(seed, message) {
      assertLength(seed, 32, "Ed25519 seed");
      try {
        const sig = bridge.ed25519Sign(seed, message);
        if (sig && sig.length === 64) {
          return new Uint8Array(sig);
        }
      } catch {
        // Fall through to pure-JS implementation when platform lacks Ed25519.
      }
      return fallback.ed25519Sign(seed, message);
    },

    ed25519Verify(publicKey, message, signature) {
      if (publicKey.length !== 32 || signature.length !== 64) return false;
      try {
        return bridge.ed25519Verify(publicKey, message, signature);
      } catch {
        return fallback.ed25519Verify(publicKey, message, signature);
      }
    },

    chacha20Poly1305Encrypt(key, nonce, aad, plaintext) {
      assertLength(key, 32, "ChaCha20-Poly1305 key");
      assertLength(nonce, 12, "ChaCha20-Poly1305 nonce");
      const out = bridge.chacha20Poly1305Encrypt(key, nonce, aad, plaintext);
      if (out !== null) return new Uint8Array(out);
      return fallback.chacha20Poly1305Encrypt(key, nonce, aad, plaintext);
    },

    chacha20Poly1305Decrypt(key, nonce, aad, ciphertext) {
      assertLength(key, 32, "ChaCha20-Poly1305 key");
      assertLength(nonce, 12, "ChaCha20-Poly1305 nonce");
      if (ciphertext.length < 16) {
        throw new Error("AEAD decryption failed");
      }
      const out = bridge.chacha20Poly1305Decrypt(key, nonce, aad, ciphertext);
      if (out === null) {
        throw new Error("AEAD decryption failed");
      }
      return new Uint8Array(out);
    },

    sha256(data) {
      return new Uint8Array(bridge.sha256(data));
    },

    hmacSha256(key, data) {
      return new Uint8Array(bridge.hmacSha256(key, data));
    },

    decompressGzip(data) {
      if (data.length === 0) {
        throw new Error("Invalid empty gzip payload");
      }
      return new Uint8Array(bridge.decompressGzip(data));
    },

    decompressZstd(data) {
      if (data.length === 0) {
        throw new Error("Invalid empty zstd payload");
      }
      if (!nativeZstd) {
        return fallback.decompressZstd(data);
      }
      try {
        const out = bridge.decompressZstd(data);
        if (out !== null) return new Uint8Array(out);
      } catch {
        // Fall through to pure-JS decoder when native libzstd rejects/fails on a frame.
      }
      return fallback.decompressZstd(data);
    },

    isZstdDictSupported() {
      return nativeZstdDict;
    },

    decompressZstdWithDict(data, dict) {
      if (!nativeZstdDict || data.length === 0 || dict.length === 0 || typeof bridge.decompressZstdWithDict !== "function") {
        return null;
      }
      try {
        const out = bridge.decompressZstdWithDict(data, dict);
        return out === null ? null : new Uint8Array(out);
      } catch {
        return null;
      }
    },

    compressZstd(data, level = 3) {
      if (!nativeZstd) {
        return fallback.compressZstd(data, level);
      }
      try {
        const out = bridge.compressZstd(data, level);
        if (out !== null) return new Uint8Array(out);
      } catch {
        // Fall through to pure-JS frame encoder when native libzstd is unavailable.
      }
      return fallback.compressZstd(data, level);
    },
  };
}

let activeBackend: NativeCryptoBackend | null = null;

/** Registers a native bridge (or clears back to pure-JS when null) and returns the active backend. */
export function registerNativeCryptoBridge(bridge: NativeCryptoBridge | null): NativeCryptoBackend {
  activeBackend = bridge === null ? createJsCryptoBackend() : createNativeCryptoBackend(bridge);
  return activeBackend;
}

/** Returns the active crypto/compression backend (pure-JS fallback by default in Node, Web, and Expo Go). */
export function getNativeCryptoBackend(): NativeCryptoBackend {
  if (activeBackend === null) {
    activeBackend = createJsCryptoBackend();
  }
  return activeBackend;
}

/** Adapts a `NativeCryptoBackend` into `@opensecond/connect`'s `ConnectCryptoProvider` seam. */
export function toConnectCryptoProvider(backend: NativeCryptoBackend): ConnectCryptoProvider {
  const provider: ConnectCryptoProvider = {
    chacha20Poly1305Encrypt: (key, nonce, aad, plaintext) => backend.chacha20Poly1305Encrypt(key, nonce, aad, plaintext),
    chacha20Poly1305Decrypt: (key, nonce, aad, ciphertext) => backend.chacha20Poly1305Decrypt(key, nonce, aad, ciphertext),
    x25519Dh: (secret, peerPublic) => backend.x25519SharedSecret(secret, peerPublic),
    x25519PublicKey: (secret) => backend.x25519PublicKey(secret),
    sha256: (data) => backend.sha256(data),
    hmacSha256: (key, data) => backend.hmacSha256(key, data),
    decompressZstd: (data) => backend.decompressZstd(data),
  };
  if (backend.implementation === "native") {
    provider.decompressGzip = (data) => backend.decompressGzip(data);
  }
  if (backend.supportsNativeZstd) {
    provider.compressZstd = (data, level) => backend.compressZstd(data, level);
  }
  if (backend.isZstdDictSupported()) {
    provider.decompressZstdWithDict = (data, dict) => {
      const out = backend.decompressZstdWithDict(data, dict);
      if (out === null) {
        throw new Error("Failed to decompress dictionary zstd payload");
      }
      return out;
    };
  }
  return provider;
}

/** Clears the cached backend instance so tests or runtime initialization can re-register cleanly. */
export function resetNativeCryptoBackend(): void {
  activeBackend = null;
}
