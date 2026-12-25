import { requireOptionalNativeModule, type NativeModule } from "expo";
import { NitroModules } from "react-native-nitro-modules";
import type { OpenSecondNativeCrypto as NativeCryptoHybrid } from "./src/NativeCrypto.nitro";

// Native crypto & compression module (ios/NativeCryptoModule.swift, android/.../NativeCryptoModule.kt).
// Returns null when running in Expo Go, Web, or a build that does not link the local native module.

declare class OpenSecondNativeCrypto extends NativeModule {
  isZstdSupported(): boolean;
  isZstdDictSupported(): boolean;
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
  decompressZstdWithDict(data: Uint8Array, dict: Uint8Array): Uint8Array | null;
  compressZstd(data: Uint8Array, level: number): Uint8Array | null;
}

export const nativeCryptoModule = requireOptionalNativeModule<OpenSecondNativeCrypto>("OpenSecondNativeCrypto");

export type { NativeCryptoHybrid };

/** Attempts to instantiate the Nitro HybridObject when registered in the current binary; returns null otherwise. */
export function tryCreateNitroCryptoHybrid(): NativeCryptoHybrid | null {
  try {
    return NitroModules.createHybridObject<NativeCryptoHybrid>("OpenSecondNativeCrypto");
  } catch {
    return null;
  }
}
