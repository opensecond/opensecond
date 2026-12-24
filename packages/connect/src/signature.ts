import { ed25519, x25519 } from "@noble/curves/ed25519.js";
import { bytesToNumberLE, concatBytes, equalBytes } from "@noble/curves/utils.js";
import { sha512 } from "@noble/hashes/sha2.js";
import { defaultRandomBytes, isAllZeros, type RandomBytes } from "./bytes";
import { resolveConnectCryptoProvider, type ConnectCryptoProvider } from "./cryptoProvider";
import { sealedStaticStatement } from "./statements";

// Ed25519 by the contract's one verification rule (docs/api.md, "Statements"), so whether a signature verifies never
// depends on the library. A signature R || s by key A over M verifies when s < L; A and R are canonical encodings of
// points in the prime-order subgroup, neither of small order; and [s]B = R + [k]A without the cofactor, with
// k = SHA-512(R || A || M) mod L.

const Point = ed25519.Point;
type EdPoint = ReturnType<typeof Point.fromBytes>;
const order = Point.Fn.ORDER;

function readPoint(bytes: Uint8Array): EdPoint | null {
  if (bytes.length !== 32) return null;
  let point: EdPoint;
  try {
    point = Point.fromBytes(bytes, false);
  } catch {
    return null;
  }
  return point.isSmallOrder() || !point.isTorsionFree() ? null : point;
}

/** Whether 32 bytes are a public key the contract's signature rule accepts. */
export const isPublicKey = (bytes: Uint8Array): boolean => readPoint(bytes) !== null;

/** Whether `signature` (64 bytes) by `publicKey` (32 bytes) verifies over `message`, by the contract's rule. */
export function verifyStrict(publicKey: Uint8Array, message: Uint8Array, signature: Uint8Array): boolean {
  if (signature.length !== 64) return false;
  const a = readPoint(publicKey);
  const rBytes = signature.subarray(0, 32);
  const r = readPoint(rBytes);
  if (a === null || r === null) return false;
  const s = bytesToNumberLE(signature.subarray(32));
  if (s >= order) return false;
  const k = bytesToNumberLE(sha512(concatBytes(rBytes, publicKey, message))) % order;
  const left = Point.BASE.multiplyUnsafe(s);
  const right = r.add(a.multiplyUnsafe(k));
  return equalBytes(left.toBytes(), right.toBytes());
}

/** Derives the 32-byte Ed25519 public key from a 32-byte seed. */
export function ed25519PublicKey(seed: Uint8Array): Uint8Array {
  if (seed.length !== 32) throw new Error(`Ed25519 seed must be 32 bytes, got ${seed.length}`);
  return ed25519.getPublicKey(seed);
}

/** Signs `message` with a 32-byte Ed25519 seed, returning the 64-byte signature. */
export function signEd25519(seed: Uint8Array, message: Uint8Array): Uint8Array {
  if (seed.length !== 32) throw new Error(`Ed25519 seed must be 32 bytes, got ${seed.length}`);
  return ed25519.sign(message, seed);
}

/** Generates a fresh Ed25519 seed and public key. */
export function generateEd25519Key(random: RandomBytes = defaultRandomBytes): { seed: Uint8Array; publicKey: Uint8Array } {
  const seed = random(32);
  return { seed, publicKey: ed25519PublicKey(seed) };
}

/** Derives the 32-byte X25519 public key from a 32-byte scalar. */
export function x25519PublicKey(secret: Uint8Array, cryptoProvider?: ConnectCryptoProvider | null): Uint8Array {
  if (secret.length !== 32) throw new Error(`X25519 secret must be 32 bytes, got ${secret.length}`);
  const provider = resolveConnectCryptoProvider(cryptoProvider);
  return provider ? provider.x25519PublicKey(secret) : x25519.getPublicKey(secret);
}

/** Computes X25519(secret, peerPublic), returning null if the point is low-order / shared secret is 32 zero bytes. */
export function x25519Dh(secret: Uint8Array, peerPublic: Uint8Array, cryptoProvider?: ConnectCryptoProvider | null): Uint8Array | null {
  if (secret.length !== 32 || peerPublic.length !== 32) return null;
  const provider = resolveConnectCryptoProvider(cryptoProvider);
  try {
    const shared = provider ? provider.x25519Dh(secret, peerPublic) : x25519.getSharedSecret(secret, peerPublic);
    if (!shared || shared.length !== 32 || isAllZeros(shared)) return null;
    return shared;
  } catch {
    return null;
  }
}

/** Role of an identity or static statement: `machine` or `device`. */
export type SealedRole = "machine" | "device";

/** How long a static key statement lives from creation: 48 hours. */
export const STATIC_KEY_LIFETIME_MS = 48 * 3_600_000;
/** How long after creation a side rotates its static key: 24 hours. */
export const STATIC_KEY_RENEW_AFTER_MS = 24 * 3_600_000;
/** Grace period past `expires` accepted by verifiers: 24 hours. */
export const STATIC_KEY_LEEWAY_MS = 24 * 3_600_000;
/** Maximum ahead-of-clock `expires` accepted by verifiers: 72 hours. */
export const STATIC_KEY_MAX_AHEAD_MS = 72 * 3_600_000;

/** Asynchronous static key interface so browsers may keep static private keys in non-extractable WebCrypto. */
export interface StaticKeyHandle {
  readonly role: SealedRole;
  readonly identity: Uint8Array;
  readonly publicKey: Uint8Array;
  readonly expires: number;
  readonly signature: Uint8Array;
  dh(peerPublic: Uint8Array): Promise<Uint8Array | null>;
  isDue(nowMs: number): boolean;
}

/** In-memory static X25519 key pair signed by an Ed25519 identity key. */
export class InMemoryStaticKey implements StaticKeyHandle {
  readonly role: SealedRole;
  readonly identity: Uint8Array;
  readonly publicKey: Uint8Array;
  readonly expires: number;
  readonly signature: Uint8Array;
  private readonly secret: Uint8Array;
  private readonly cryptoProvider?: ConnectCryptoProvider | null;

  constructor(options: {
    role: SealedRole;
    identity: Uint8Array;
    secret: Uint8Array;
    publicKey: Uint8Array;
    expires: number;
    signature: Uint8Array;
    cryptoProvider?: ConnectCryptoProvider | null;
  }) {
    this.role = options.role;
    this.identity = options.identity;
    this.secret = options.secret;
    this.publicKey = options.publicKey;
    this.expires = options.expires;
    this.signature = options.signature;
    this.cryptoProvider = options.cryptoProvider;
  }

  dh(peerPublic: Uint8Array): Promise<Uint8Array | null> {
    return Promise.resolve(x25519Dh(this.secret, peerPublic, this.cryptoProvider));
  }

  isDue(nowMs: number): boolean {
    const made = Math.max(0, this.expires - STATIC_KEY_LIFETIME_MS);
    return nowMs >= made + STATIC_KEY_RENEW_AFTER_MS;
  }
}

/** Creates a static key from a fixed 32-byte X25519 secret, signed by `identitySeed` for `role` expiring at `expiresMs`. */
export function staticKeyFromSecret(
  identitySeed: Uint8Array,
  role: SealedRole,
  secret: Uint8Array,
  expiresMs: number,
  cryptoProvider?: ConnectCryptoProvider | null,
): InMemoryStaticKey {
  const identity = ed25519PublicKey(identitySeed);
  const publicKey = x25519PublicKey(secret, cryptoProvider);
  const statementBytes = sealedStaticStatement(role, publicKey, expiresMs);
  const signature = signEd25519(identitySeed, statementBytes);
  return new InMemoryStaticKey({
    role,
    identity,
    secret: new Uint8Array(secret),
    publicKey,
    expires: expiresMs,
    signature,
    cryptoProvider,
  });
}

/** Generates a fresh X25519 static key for `role`, expiring 48 hours after `nowMs`, signed by `identitySeed`. */
export function generateStaticKey(
  identitySeed: Uint8Array,
  role: SealedRole,
  nowMs: number,
  random: RandomBytes = defaultRandomBytes,
  cryptoProvider?: ConnectCryptoProvider | null,
): InMemoryStaticKey {
  const secret = random(32);
  const expires = nowMs + STATIC_KEY_LIFETIME_MS;
  return staticKeyFromSecret(identitySeed, role, secret, expires, cryptoProvider);
}
