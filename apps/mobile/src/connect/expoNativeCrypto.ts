import { setConnectCryptoProvider } from "@opensecond/connect";
import { nativeCryptoModule, tryCreateNitroCryptoHybrid, type NativeCryptoHybrid } from "../../modules/native-crypto";
import { registerNativeCryptoBridge, toConnectCryptoProvider, type NativeCryptoBackend, type NativeCryptoBridge } from "./nativeCrypto";

function toArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  if (bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength && bytes.buffer instanceof ArrayBuffer) {
    return bytes.buffer;
  }
  return bytes.slice().buffer;
}

function toBytes(buffer: ArrayBuffer | null): Uint8Array | null {
  return buffer === null ? null : new Uint8Array(buffer);
}

function adaptNitroHybrid(hybrid: NativeCryptoHybrid): NativeCryptoBridge {
  return {
    isZstdSupported: () => hybrid.isZstdSupported(),
    isZstdDictSupported: () => hybrid.isZstdDictSupported(),
    x25519KeyPair: () => new Uint8Array(hybrid.x25519KeyPair()),
    x25519PublicKey: (privateKey) => new Uint8Array(hybrid.x25519PublicKey(toArrayBuffer(privateKey))),
    x25519SharedSecret: (privateKey, publicKey) => toBytes(hybrid.x25519SharedSecret(toArrayBuffer(privateKey), toArrayBuffer(publicKey))),
    ed25519KeyPair: () => new Uint8Array(hybrid.ed25519KeyPair()),
    ed25519PublicKey: (seed) => new Uint8Array(hybrid.ed25519PublicKey(toArrayBuffer(seed))),
    ed25519Sign: (seed, message) => new Uint8Array(hybrid.ed25519Sign(toArrayBuffer(seed), toArrayBuffer(message))),
    ed25519Verify: (publicKey, message, signature) =>
      hybrid.ed25519Verify(toArrayBuffer(publicKey), toArrayBuffer(message), toArrayBuffer(signature)),
    chacha20Poly1305Encrypt: (key, nonce, aad, plaintext) =>
      new Uint8Array(
        hybrid.chacha20Poly1305Encrypt(toArrayBuffer(key), toArrayBuffer(nonce), toArrayBuffer(aad), toArrayBuffer(plaintext)),
      ),
    chacha20Poly1305Decrypt: (key, nonce, aad, ciphertext) =>
      new Uint8Array(
        hybrid.chacha20Poly1305Decrypt(toArrayBuffer(key), toArrayBuffer(nonce), toArrayBuffer(aad), toArrayBuffer(ciphertext)),
      ),
    sha256: (data) => new Uint8Array(hybrid.sha256(toArrayBuffer(data))),
    hmacSha256: (key, data) => new Uint8Array(hybrid.hmacSha256(toArrayBuffer(key), toArrayBuffer(data))),
    decompressGzip: (data) => new Uint8Array(hybrid.decompressGzip(toArrayBuffer(data))),
    decompressZstd: (data) => toBytes(hybrid.decompressZstd(toArrayBuffer(data))),
    decompressZstdWithDict: (data, dict) => toBytes(hybrid.decompressZstdWithDict(toArrayBuffer(data), toArrayBuffer(dict))),
    compressZstd: (data, level) => toBytes(hybrid.compressZstd(toArrayBuffer(data), level)),
  };
}

/**
 * Registers the native crypto/compression bridge when available in the runtime binary
 * (preferring the Nitro HybridObject, then the Expo native module, then pure-JS fallback).
 * Imported only from `src/services.ts` so Node/Vitest never loads native Expo/Nitro modules.
 */
export function initExpoNativeCrypto(): NativeCryptoBackend {
  const nitro = tryCreateNitroCryptoHybrid();
  const backend = nitro !== null ? registerNativeCryptoBridge(adaptNitroHybrid(nitro)) : registerNativeCryptoBridge(nativeCryptoModule);
  setConnectCryptoProvider(toConnectCryptoProvider(backend));
  return backend;
}
