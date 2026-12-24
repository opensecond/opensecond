import {
  codeHashOfTyped,
  decodeBase64Url,
  defaultRandomBytes,
  DEVICE_IDENTITY_KEY,
  deviceKeyStatement,
  encodeBase64Url,
  LEGACY_DEVICE_IDENTITY_KEY,
  sealedStaticStatement,
  STATIC_KEY_LIFETIME_MS,
  STATIC_KEY_RENEW_AFTER_MS,
  type DeviceKeyProof,
  type DeviceKeyStore,
  type KeyValueStorage,
  type RandomBytes,
  type SealedRole,
  type StaticKeyHandle,
} from "@opensecond/connect";
import { getNativeCryptoBackend, type NativeCryptoBackend } from "./nativeCrypto";

export { getNativeCryptoBackend, type DeviceKeyProof, type DeviceKeyStore, type NativeCryptoBackend };

class BackendStaticKey implements StaticKeyHandle {
  readonly role: SealedRole;
  readonly identity: Uint8Array;
  readonly publicKey: Uint8Array;
  readonly expires: number;
  readonly signature: Uint8Array;
  private readonly secret: Uint8Array;
  private readonly crypto: NativeCryptoBackend;

  constructor(options: {
    role: SealedRole;
    identity: Uint8Array;
    secret: Uint8Array;
    publicKey: Uint8Array;
    expires: number;
    signature: Uint8Array;
    crypto: NativeCryptoBackend;
  }) {
    this.role = options.role;
    this.identity = options.identity;
    this.secret = options.secret;
    this.publicKey = options.publicKey;
    this.expires = options.expires;
    this.signature = options.signature;
    this.crypto = options.crypto;
  }

  dh(peerPublic: Uint8Array): Promise<Uint8Array | null> {
    return Promise.resolve(this.crypto.x25519SharedSecret(this.secret, peerPublic));
  }

  isDue(nowMs: number): boolean {
    const made = Math.max(0, this.expires - STATIC_KEY_LIFETIME_MS);
    return nowMs >= made + STATIC_KEY_RENEW_AFTER_MS;
  }
}

/**
 * A device's lasting Ed25519 identity key, kept in `storage` and made on first use, and the X25519 static key its
 * sealed sessions use, signed by the identity key and renewed before it runs out.
 * Routes key derivation, signing, and DH operations through the active `NativeCryptoBackend`.
 */
export function createDeviceKeyStore(
  storage: KeyValueStorage,
  random: RandomBytes = defaultRandomBytes,
  now: () => number = () => Date.now(),
  cryptoBackend?: NativeCryptoBackend,
): DeviceKeyStore {
  const resolveCrypto = () => cryptoBackend ?? getNativeCryptoBackend();
  let cachedSeed: Uint8Array | null = null;
  let loadingSeed: Promise<Uint8Array> | null = null;
  let cachedStaticKey: BackendStaticKey | null = null;

  async function loadOrCreateSeed(): Promise<Uint8Array> {
    if (cachedSeed !== null) return cachedSeed;
    const raw = await storage.getItem(DEVICE_IDENTITY_KEY);
    if (raw !== null) {
      const decoded = decodeBase64Url(raw, 32);
      if (decoded.ok) {
        cachedSeed = decoded.bytes;
        return cachedSeed;
      }
    } else {
      const legacy = await storage.getItem(LEGACY_DEVICE_IDENTITY_KEY);
      const decoded = legacy === null ? null : decodeBase64Url(legacy, 32);
      if (decoded?.ok) {
        await storage.setItem(DEVICE_IDENTITY_KEY, encodeBase64Url(decoded.bytes));
        cachedSeed = decoded.bytes;
        return cachedSeed;
      }
    }
    const created = random(32);
    await storage.setItem(DEVICE_IDENTITY_KEY, encodeBase64Url(created));
    cachedSeed = created;
    return created;
  }

  function getIdentitySeed(): Promise<Uint8Array> {
    if (cachedSeed !== null) return Promise.resolve(cachedSeed);
    if (loadingSeed !== null) return loadingSeed;
    loadingSeed = loadOrCreateSeed().finally(() => {
      loadingSeed = null;
    });
    return loadingSeed;
  }

  async function getPublicKey(): Promise<Uint8Array> {
    return resolveCrypto().ed25519PublicKey(await getIdentitySeed());
  }

  async function getStaticKey(): Promise<StaticKeyHandle> {
    const nowMs = now();
    if (cachedStaticKey !== null && !cachedStaticKey.isDue(nowMs) && cachedStaticKey.expires > nowMs) {
      return cachedStaticKey;
    }
    const crypto = resolveCrypto();
    const seed = await getIdentitySeed();
    const secret = new Uint8Array(random(32));
    const expires = nowMs + STATIC_KEY_LIFETIME_MS;
    const identity = crypto.ed25519PublicKey(seed);
    const publicKey = crypto.x25519PublicKey(secret);
    const statementBytes = sealedStaticStatement("device", publicKey, expires);
    const signature = crypto.ed25519Sign(seed, statementBytes);
    cachedStaticKey = new BackendStaticKey({
      role: "device",
      identity,
      secret,
      publicKey,
      expires,
      signature,
      crypto,
    });
    return cachedStaticKey;
  }

  async function signDeviceKeyProof(machineId: string, code: string): Promise<DeviceKeyProof> {
    const crypto = resolveCrypto();
    const seed = await getIdentitySeed();
    const signature = crypto.ed25519Sign(seed, deviceKeyStatement(machineId, codeHashOfTyped(code)));
    return { publicKey: encodeBase64Url(crypto.ed25519PublicKey(seed)), keySignature: encodeBase64Url(signature) };
  }

  return { getIdentitySeed, getPublicKey, getStaticKey, signDeviceKeyProof };
}
