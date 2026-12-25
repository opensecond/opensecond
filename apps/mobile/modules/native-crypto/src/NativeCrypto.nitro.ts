import type { HybridObject } from "react-native-nitro-modules";

/**
 * Nitro HybridObject specification for native X25519, Ed25519, ChaCha20-Poly1305,
 * SHA-256/HMAC-SHA256, and Gzip/Zstd acceleration on iOS (Swift) and Android (Kotlin).
 *
 * Keypair methods return a packed 64-byte ArrayBuffer (`[0..32)` secret/seed, `[32..64)` public key)
 * to avoid per-call object allocation across the JSI boundary.
 */
export interface OpenSecondNativeCrypto extends HybridObject<{ ios: "swift"; android: "kotlin" }> {
  isZstdSupported(): boolean;
  isZstdDictSupported(): boolean;
  x25519KeyPair(): ArrayBuffer;
  x25519PublicKey(privateKey: ArrayBuffer): ArrayBuffer;
  x25519SharedSecret(privateKey: ArrayBuffer, publicKey: ArrayBuffer): ArrayBuffer | null;
  ed25519KeyPair(): ArrayBuffer;
  ed25519PublicKey(seed: ArrayBuffer): ArrayBuffer;
  ed25519Sign(seed: ArrayBuffer, message: ArrayBuffer): ArrayBuffer;
  ed25519Verify(publicKey: ArrayBuffer, message: ArrayBuffer, signature: ArrayBuffer): boolean;
  chacha20Poly1305Encrypt(key: ArrayBuffer, nonce: ArrayBuffer, aad: ArrayBuffer, plaintext: ArrayBuffer): ArrayBuffer;
  chacha20Poly1305Decrypt(key: ArrayBuffer, nonce: ArrayBuffer, aad: ArrayBuffer, ciphertext: ArrayBuffer): ArrayBuffer;
  sha256(data: ArrayBuffer): ArrayBuffer;
  hmacSha256(key: ArrayBuffer, data: ArrayBuffer): ArrayBuffer;
  decompressGzip(data: ArrayBuffer): ArrayBuffer;
  decompressZstd(data: ArrayBuffer): ArrayBuffer | null;
  decompressZstdWithDict(data: ArrayBuffer, dict: ArrayBuffer): ArrayBuffer | null;
  compressZstd(data: ArrayBuffer, level: number): ArrayBuffer | null;
}
