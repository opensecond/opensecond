import { chacha20poly1305 } from "@noble/ciphers/chacha.js";
import { x25519 } from "@noble/curves/ed25519.js";
import { hmac } from "@noble/hashes/hmac.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { isAllZeros } from "./bytes";

/**
 * Optional crypto and HTTP decompression backend for `@opensecond/connect`.
 * Mobile runtimes can register a native CryptoKit/BoringSSL + libzstd provider so Noise
 * transport encryption, X25519, SHA-256/HMAC-SHA256, and HTTP decompression avoid pure-JS overhead.
 */
export interface ConnectCryptoProvider {
  chacha20Poly1305Encrypt(key: Uint8Array, nonce: Uint8Array, aad: Uint8Array, plaintext: Uint8Array): Uint8Array;
  chacha20Poly1305Decrypt(key: Uint8Array, nonce: Uint8Array, aad: Uint8Array, ciphertext: Uint8Array): Uint8Array;
  x25519Dh(secret: Uint8Array, peerPublic: Uint8Array): Uint8Array | null;
  x25519PublicKey(secret: Uint8Array): Uint8Array;
  sha256(data: Uint8Array): Uint8Array;
  hmacSha256(key: Uint8Array, data: Uint8Array): Uint8Array;
  decompressZstd?: (data: Uint8Array) => Uint8Array;
  decompressZstdWithDict?: (data: Uint8Array, dict: Uint8Array) => Uint8Array;
  decompressGzip?: (data: Uint8Array) => Uint8Array;
  compressZstd?: (data: Uint8Array, level?: number) => Uint8Array | null;
}

export type ConnectDecompressionProvider = Pick<ConnectCryptoProvider, "decompressZstd" | "decompressZstdWithDict" | "decompressGzip">;

/** Default pure-JS `@noble` crypto provider; HTTP decompression stays unset so `http1` streams gzip via `fflate`. */
export const defaultConnectCryptoProvider: ConnectCryptoProvider = {
  chacha20Poly1305Encrypt(key, nonce, aad, plaintext) {
    return chacha20poly1305(key, nonce, aad).encrypt(plaintext);
  },

  chacha20Poly1305Decrypt(key, nonce, aad, ciphertext) {
    return chacha20poly1305(key, nonce, aad).decrypt(ciphertext);
  },

  x25519Dh(secret, peerPublic) {
    if (secret.length !== 32 || peerPublic.length !== 32) return null;
    try {
      const shared = x25519.getSharedSecret(secret, peerPublic);
      if (shared.length !== 32 || isAllZeros(shared)) return null;
      return shared;
    } catch {
      return null;
    }
  },

  x25519PublicKey(secret) {
    if (secret.length !== 32) throw new Error(`X25519 secret must be 32 bytes, got ${secret.length}`);
    return x25519.getPublicKey(secret);
  },

  sha256(data) {
    return sha256(data);
  },

  hmacSha256(key, data) {
    return hmac(sha256, key, data);
  },
};

let activeProvider: ConnectCryptoProvider | null = null;

/** Sets the module-level crypto/decompression provider (`null` restores pure-JS defaults). */
export function setConnectCryptoProvider(provider: ConnectCryptoProvider | null): void {
  activeProvider = provider;
}

/** Returns the active module-level provider, or `null` when using pure-JS defaults. */
export function getConnectCryptoProvider(): ConnectCryptoProvider | null {
  return activeProvider;
}

/** Clears any module-level provider so callers and tests return to pure-JS defaults. */
export function resetConnectCryptoProvider(): void {
  activeProvider = null;
}

/** Resolves an optional per-call override (`undefined` uses module-level provider; `null` forces pure-JS default). */
export function resolveConnectCryptoProvider(override?: ConnectCryptoProvider | null): ConnectCryptoProvider | null {
  return override !== undefined ? override : activeProvider;
}

/** Resolves an optional per-call decompression override (`undefined` uses module-level provider; `null` forces pure-JS default). */
export function resolveDecompressionProvider(override?: ConnectDecompressionProvider | null): ConnectDecompressionProvider | null {
  return override !== undefined ? override : activeProvider;
}
