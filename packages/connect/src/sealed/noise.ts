import { chacha20poly1305 } from "@noble/ciphers/chacha.js";
import { hmac } from "@noble/hashes/hmac.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { concatBytes, defaultRandomBytes, type RandomBytes, u64le, utf8Encode } from "../bytes";
import { resolveConnectCryptoProvider, type ConnectCryptoProvider } from "../cryptoProvider";
import { type StaticKeyHandle, x25519Dh, x25519PublicKey } from "../signature";

export const NOISE_PROTOCOL_NAME = "Noise_XX_25519_ChaChaPoly_SHA256";
export const NOISE_IK_PROTOCOL_NAME = "Noise_IK_25519_ChaChaPoly_SHA256";
const MAX_NONCE = 0xffff_ffff_ffff_ffffn;

export class NoiseError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "NoiseError";
  }
}

function makeNonce(counter: bigint): Uint8Array {
  return concatBytes(new Uint8Array(4), u64le(counter));
}

function hashSha256(data: Uint8Array, provider: ConnectCryptoProvider | null): Uint8Array {
  return provider ? provider.sha256(data) : sha256(data);
}

function macHmacSha256(key: Uint8Array, data: Uint8Array, provider: ConnectCryptoProvider | null): Uint8Array {
  return provider ? provider.hmacSha256(key, data) : hmac(sha256, key, data);
}

function hkdf2(chainingKey: Uint8Array, ikm: Uint8Array, provider: ConnectCryptoProvider | null): [Uint8Array, Uint8Array] {
  const tempKey = macHmacSha256(chainingKey, ikm, provider);
  const out1 = macHmacSha256(tempKey, new Uint8Array([1]), provider);
  const out2 = macHmacSha256(tempKey, concatBytes(out1, new Uint8Array([2])), provider);
  return [out1, out2];
}

/** Noise `CipherState` for ChaChaPoly (`00000000 || u64le(n)`). */
export class CipherState {
  private key: Uint8Array | null;
  private counter = 0n;
  private readonly cryptoProvider?: ConnectCryptoProvider | null;

  constructor(key: Uint8Array | null = null, cryptoProvider?: ConnectCryptoProvider | null) {
    this.key = key ? new Uint8Array(key) : null;
    this.cryptoProvider = cryptoProvider;
  }

  hasKey(): boolean {
    return this.key !== null;
  }

  nonce(): bigint {
    return this.counter;
  }

  setNonce(nonce: bigint): void {
    this.counter = nonce;
  }

  encryptWithAd(ad: Uint8Array, plaintext: Uint8Array): Uint8Array {
    if (!this.key) return new Uint8Array(plaintext);
    if (this.counter >= MAX_NONCE) throw new NoiseError("Noise nonce exhausted");
    const n = makeNonce(this.counter);
    const provider = resolveConnectCryptoProvider(this.cryptoProvider);
    const out = provider
      ? provider.chacha20Poly1305Encrypt(this.key, n, ad, plaintext)
      : chacha20poly1305(this.key, n, ad).encrypt(plaintext);
    this.counter += 1n;
    return out;
  }

  decryptWithAd(ad: Uint8Array, ciphertext: Uint8Array): Uint8Array {
    if (!this.key) return new Uint8Array(ciphertext);
    if (this.counter >= MAX_NONCE) throw new NoiseError("Noise nonce exhausted");
    const n = makeNonce(this.counter);
    const provider = resolveConnectCryptoProvider(this.cryptoProvider);
    try {
      const out = provider
        ? provider.chacha20Poly1305Decrypt(this.key, n, ad, ciphertext)
        : chacha20poly1305(this.key, n, ad).decrypt(ciphertext);
      this.counter += 1n;
      return out;
    } catch {
      throw new NoiseError("AEAD decryption failed");
    }
  }

  /** Noise `Rekey()`: encrypt 32 zero bytes under nonce 2^64 - 1 and replace `k`, leaving `n` unchanged. */
  rekey(): void {
    if (!this.key) return;
    const n = makeNonce(MAX_NONCE);
    const ad = new Uint8Array(0);
    const zeros = new Uint8Array(32);
    const provider = resolveConnectCryptoProvider(this.cryptoProvider);
    const out = provider ? provider.chacha20Poly1305Encrypt(this.key, n, ad, zeros) : chacha20poly1305(this.key, n, ad).encrypt(zeros);
    this.key = new Uint8Array(out.subarray(0, 32));
  }
}

/** Noise `SymmetricState` initialized for `Noise_XX_25519_ChaChaPoly_SHA256`. */
export class SymmetricState {
  private ck: Uint8Array;
  private h: Uint8Array;
  private cipher: CipherState;
  private readonly cryptoProvider?: ConnectCryptoProvider | null;

  constructor(protocolName = NOISE_PROTOCOL_NAME, cryptoProvider?: ConnectCryptoProvider | null) {
    this.cryptoProvider = cryptoProvider;
    const nameBytes = utf8Encode(protocolName);
    const provider = resolveConnectCryptoProvider(cryptoProvider);
    this.h = nameBytes.length <= 32 ? concatBytes(nameBytes, new Uint8Array(32 - nameBytes.length)) : hashSha256(nameBytes, provider);
    this.ck = new Uint8Array(this.h);
    this.cipher = new CipherState(null, cryptoProvider);
  }

  handshakeHash(): Uint8Array {
    return new Uint8Array(this.h);
  }

  mixHash(data: Uint8Array): void {
    this.h = hashSha256(concatBytes(this.h, data), resolveConnectCryptoProvider(this.cryptoProvider));
  }

  mixKey(ikm: Uint8Array): void {
    const [nextCk, tempK] = hkdf2(this.ck, ikm, resolveConnectCryptoProvider(this.cryptoProvider));
    this.ck = nextCk;
    this.cipher = new CipherState(tempK, this.cryptoProvider);
  }

  encryptAndHash(plaintext: Uint8Array): Uint8Array {
    const ciphertext = this.cipher.encryptWithAd(this.h, plaintext);
    this.mixHash(ciphertext);
    return ciphertext;
  }

  decryptAndHash(ciphertext: Uint8Array): Uint8Array {
    const plaintext = this.cipher.decryptWithAd(this.h, ciphertext);
    this.mixHash(ciphertext);
    return plaintext;
  }

  split(): [CipherState, CipherState] {
    const [k1, k2] = hkdf2(this.ck, new Uint8Array(0), resolveConnectCryptoProvider(this.cryptoProvider));
    return [new CipherState(k1, this.cryptoProvider), new CipherState(k2, this.cryptoProvider)];
  }
}

export interface NoiseTransport {
  send: CipherState;
  receive: CipherState;
  handshakeHash: Uint8Array;
  remoteStatic: Uint8Array;
}

/** Noise XX initiator (`-> e`, `<- e, ee, s, es`, `-> s, se`). */
export class NoiseInitiator {
  private readonly symmetric: SymmetricState;
  private readonly staticKey: StaticKeyHandle;
  private readonly cryptoProvider?: ConnectCryptoProvider | null;
  private readonly ephSecret: Uint8Array;
  private readonly ephPublic: Uint8Array;
  private remoteEphemeral: Uint8Array | null = null;
  private remoteStatic: Uint8Array | null = null;
  private phase: "msg1" | "msg2" | "msg3" | "done" = "msg1";

  constructor(options: {
    prologue: Uint8Array;
    staticKey: StaticKeyHandle;
    ephemeralSecret?: Uint8Array;
    random?: RandomBytes;
    cryptoProvider?: ConnectCryptoProvider | null;
  }) {
    this.cryptoProvider = options.cryptoProvider;
    this.symmetric = new SymmetricState(NOISE_PROTOCOL_NAME, options.cryptoProvider);
    this.symmetric.mixHash(options.prologue);
    this.staticKey = options.staticKey;
    const rand = options.random ?? defaultRandomBytes;
    const eph = options.ephemeralSecret ? new Uint8Array(options.ephemeralSecret) : rand(32);
    if (eph.length !== 32) throw new NoiseError("Ephemeral secret must be 32 bytes");
    this.ephSecret = eph;
    this.ephPublic = x25519PublicKey(eph, this.cryptoProvider);
  }

  /** Produces message 1 (`e || EncryptAndHash(payload)`). */
  writeMessage1(payload: Uint8Array = new Uint8Array(0)): Uint8Array {
    if (this.phase !== "msg1") throw new NoiseError("Unexpected phase for message 1");
    this.symmetric.mixHash(this.ephPublic);
    const encPayload = this.symmetric.encryptAndHash(payload);
    this.phase = "msg2";
    return concatBytes(this.ephPublic, encPayload);
  }

  /** Consumes message 2 (`e, ee, s, es`) and returns its decrypted payload. */
  readMessage2(message: Uint8Array): Uint8Array {
    if (this.phase !== "msg2") throw new NoiseError("Unexpected phase for message 2");
    if (message.length < 32 + 48 + 16) throw new NoiseError("Message 2 too short");
    const re = message.subarray(0, 32);
    this.remoteEphemeral = new Uint8Array(re);
    this.symmetric.mixHash(re);

    const ee = x25519Dh(this.ephSecret, re, this.cryptoProvider);
    if (!ee) throw new NoiseError("Zero DH result on ee");
    this.symmetric.mixKey(ee);

    const rs = this.symmetric.decryptAndHash(message.subarray(32, 80));
    if (rs.length !== 32) throw new NoiseError("Invalid remote static key length");
    this.remoteStatic = rs;

    const es = x25519Dh(this.ephSecret, rs, this.cryptoProvider);
    if (!es) throw new NoiseError("Zero DH result on es");
    this.symmetric.mixKey(es);

    const payload = this.symmetric.decryptAndHash(message.subarray(80));
    this.phase = "msg3";
    return payload;
  }

  /** Returns the responder's authenticated X25519 static key after message 2 is read. */
  getRemoteStatic(): Uint8Array | null {
    return this.remoteStatic ? new Uint8Array(this.remoteStatic) : null;
  }

  /** Produces message 3 (`s, se`) and derives transport ciphers (`send = c1`, `receive = c2`). */
  async writeMessage3(payload: Uint8Array = new Uint8Array(0)): Promise<{ message: Uint8Array; transport: NoiseTransport }> {
    if (this.phase !== "msg3" || !this.remoteEphemeral || !this.remoteStatic) {
      throw new NoiseError("Unexpected phase for message 3");
    }
    const encS = this.symmetric.encryptAndHash(this.staticKey.publicKey);
    const se = await this.staticKey.dh(this.remoteEphemeral);
    if (!se) throw new NoiseError("Zero DH result on se");
    this.symmetric.mixKey(se);
    const encPayload = this.symmetric.encryptAndHash(payload);
    const [send, receive] = this.symmetric.split();
    this.phase = "done";
    return {
      message: concatBytes(encS, encPayload),
      transport: {
        send,
        receive,
        handshakeHash: this.symmetric.handshakeHash(),
        remoteStatic: new Uint8Array(this.remoteStatic),
      },
    };
  }
}

/** Noise XX responder (`-> e`, `<- e, ee, s, es`, `-> s, se`). */
export class NoiseResponder {
  private readonly symmetric: SymmetricState;
  private readonly staticKey: StaticKeyHandle;
  private readonly cryptoProvider?: ConnectCryptoProvider | null;
  private readonly ephSecret: Uint8Array;
  private readonly ephPublic: Uint8Array;
  private remoteEphemeral: Uint8Array | null = null;
  private phase: "msg1" | "msg2" | "msg3" | "done" = "msg1";

  constructor(options: {
    prologue: Uint8Array;
    staticKey: StaticKeyHandle;
    ephemeralSecret?: Uint8Array;
    random?: RandomBytes;
    cryptoProvider?: ConnectCryptoProvider | null;
  }) {
    this.cryptoProvider = options.cryptoProvider;
    this.symmetric = new SymmetricState(NOISE_PROTOCOL_NAME, options.cryptoProvider);
    this.symmetric.mixHash(options.prologue);
    this.staticKey = options.staticKey;
    const rand = options.random ?? defaultRandomBytes;
    const eph = options.ephemeralSecret ? new Uint8Array(options.ephemeralSecret) : rand(32);
    if (eph.length !== 32) throw new NoiseError("Ephemeral secret must be 32 bytes");
    this.ephSecret = eph;
    this.ephPublic = x25519PublicKey(eph, this.cryptoProvider);
  }

  /** Consumes message 1 (`-> e`) and returns its decrypted payload. */
  readMessage1(message: Uint8Array): Uint8Array {
    if (this.phase !== "msg1") throw new NoiseError("Unexpected phase for message 1");
    if (message.length < 32) throw new NoiseError("Message 1 too short");
    const re = message.subarray(0, 32);
    this.remoteEphemeral = new Uint8Array(re);
    this.symmetric.mixHash(re);
    const payload = this.symmetric.decryptAndHash(message.subarray(32));
    this.phase = "msg2";
    return payload;
  }

  /** Produces message 2 (`<- e, ee, s, es`). */
  async writeMessage2(payload: Uint8Array = new Uint8Array(0)): Promise<Uint8Array> {
    if (this.phase !== "msg2" || !this.remoteEphemeral) {
      throw new NoiseError("Unexpected phase for message 2");
    }
    this.symmetric.mixHash(this.ephPublic);
    const ee = x25519Dh(this.ephSecret, this.remoteEphemeral, this.cryptoProvider);
    if (!ee) throw new NoiseError("Zero DH result on ee");
    this.symmetric.mixKey(ee);

    const encS = this.symmetric.encryptAndHash(this.staticKey.publicKey);
    const es = await this.staticKey.dh(this.remoteEphemeral);
    if (!es) throw new NoiseError("Zero DH result on es");
    this.symmetric.mixKey(es);

    const encPayload = this.symmetric.encryptAndHash(payload);
    this.phase = "msg3";
    return concatBytes(this.ephPublic, encS, encPayload);
  }

  /** Consumes message 3 (`-> s, se`) and derives transport ciphers (`send = c2`, `receive = c1`). */
  readMessage3(message: Uint8Array): { payload: Uint8Array; transport: NoiseTransport } {
    if (this.phase !== "msg3") throw new NoiseError("Unexpected phase for message 3");
    if (message.length < 48 + 16) throw new NoiseError("Message 3 too short");
    const rs = this.symmetric.decryptAndHash(message.subarray(0, 48));
    if (rs.length !== 32) throw new NoiseError("Invalid remote static key length");

    const se = x25519Dh(this.ephSecret, rs, this.cryptoProvider);
    if (!se) throw new NoiseError("Zero DH result on se");
    this.symmetric.mixKey(se);

    const payload = this.symmetric.decryptAndHash(message.subarray(48));
    const [receive, send] = this.symmetric.split();
    this.phase = "done";
    return {
      payload,
      transport: {
        send,
        receive,
        handshakeHash: this.symmetric.handshakeHash(),
        remoteStatic: rs,
      },
    };
  }
}

/** Noise IK initiator (`<- s`, `-> e, es, s, ss`, `<- e, ee, se`) for 0-RTT resumption against a pinned server static key. */
export class NoiseIkInitiator {
  private readonly symmetric: SymmetricState;
  private readonly staticKey: StaticKeyHandle;
  private readonly cryptoProvider?: ConnectCryptoProvider | null;
  private readonly remoteStatic: Uint8Array;
  private readonly ephSecret: Uint8Array;
  private readonly ephPublic: Uint8Array;
  private phase: "msg1" | "msg2" | "done" = "msg1";

  constructor(options: {
    prologue: Uint8Array;
    staticKey: StaticKeyHandle;
    remoteStatic: Uint8Array;
    ephemeralSecret?: Uint8Array;
    random?: RandomBytes;
    cryptoProvider?: ConnectCryptoProvider | null;
  }) {
    if (options.remoteStatic.length !== 32) {
      throw new NoiseError("Remote static public key must be 32 bytes");
    }
    this.cryptoProvider = options.cryptoProvider;
    this.remoteStatic = new Uint8Array(options.remoteStatic);
    this.symmetric = new SymmetricState(NOISE_IK_PROTOCOL_NAME, options.cryptoProvider);
    this.symmetric.mixHash(options.prologue);
    // Pre-message `<- s`.
    this.symmetric.mixHash(this.remoteStatic);
    this.staticKey = options.staticKey;
    const rand = options.random ?? defaultRandomBytes;
    const eph = options.ephemeralSecret ? new Uint8Array(options.ephemeralSecret) : rand(32);
    if (eph.length !== 32) throw new NoiseError("Ephemeral secret must be 32 bytes");
    this.ephSecret = eph;
    this.ephPublic = x25519PublicKey(eph, this.cryptoProvider);
  }

  /** Produces flight 1 (`-> e, es, s, ss` + encrypted payload). */
  async writeMessage1(payload: Uint8Array = new Uint8Array(0)): Promise<Uint8Array> {
    if (this.phase !== "msg1") throw new NoiseError("Unexpected phase for Noise_IK message 1");
    this.symmetric.mixHash(this.ephPublic);
    const es = x25519Dh(this.ephSecret, this.remoteStatic, this.cryptoProvider);
    if (!es) throw new NoiseError("Zero DH result on es");
    this.symmetric.mixKey(es);
    const encS = this.symmetric.encryptAndHash(this.staticKey.publicKey);
    const ss = await this.staticKey.dh(this.remoteStatic);
    if (!ss) throw new NoiseError("Zero DH result on ss");
    this.symmetric.mixKey(ss);
    const encPayload = this.symmetric.encryptAndHash(payload);
    this.phase = "msg2";
    return concatBytes(this.ephPublic, encS, encPayload);
  }

  /** Consumes flight 2 (`<- e, ee, se`) and derives transport ciphers (`send = c1`, `receive = c2`). */
  readMessage2(message: Uint8Array): { payload: Uint8Array; transport: NoiseTransport } {
    if (this.phase !== "msg2") throw new NoiseError("Unexpected phase for Noise_IK message 2");
    if (message.length < 32 + 16) throw new NoiseError("Noise_IK message 2 too short");
    const re = message.subarray(0, 32);
    this.symmetric.mixHash(re);
    const ee = x25519Dh(this.ephSecret, re, this.cryptoProvider);
    if (!ee) throw new NoiseError("Zero DH result on ee");
    this.symmetric.mixKey(ee);
    // `se`: responder ephemeral `re` with initiator static `s` — async via staticKey.dh.
    throw new NoiseError("Use readMessage2Async for Noise_IK initiator");
  }

  /** Consumes flight 2 (`<- e, ee, se`) asynchronously and derives transport ciphers (`send = c1`, `receive = c2`). */
  async readMessage2Async(message: Uint8Array): Promise<{ payload: Uint8Array; transport: NoiseTransport }> {
    if (this.phase !== "msg2") throw new NoiseError("Unexpected phase for Noise_IK message 2");
    if (message.length < 32 + 16) throw new NoiseError("Noise_IK message 2 too short");
    const re = message.subarray(0, 32);
    this.symmetric.mixHash(re);
    const ee = x25519Dh(this.ephSecret, re, this.cryptoProvider);
    if (!ee) throw new NoiseError("Zero DH result on ee");
    this.symmetric.mixKey(ee);
    const se = await this.staticKey.dh(re);
    if (!se) throw new NoiseError("Zero DH result on se");
    this.symmetric.mixKey(se);
    const payload = this.symmetric.decryptAndHash(message.subarray(32));
    const [send, receive] = this.symmetric.split();
    this.phase = "done";
    return {
      payload,
      transport: {
        send,
        receive,
        handshakeHash: this.symmetric.handshakeHash(),
        remoteStatic: new Uint8Array(this.remoteStatic),
      },
    };
  }
}

/** Noise IK responder (`<- s`, `-> e, es, s, ss`, `<- e, ee, se`). */
export class NoiseIkResponder {
  private readonly symmetric: SymmetricState;
  private readonly staticKey: StaticKeyHandle;
  private readonly cryptoProvider?: ConnectCryptoProvider | null;
  private readonly ephSecret: Uint8Array;
  private readonly ephPublic: Uint8Array;
  private remoteEphemeral: Uint8Array | null = null;
  private remoteStatic: Uint8Array | null = null;
  private phase: "msg1" | "msg2" | "done" = "msg1";

  constructor(options: {
    prologue: Uint8Array;
    staticKey: StaticKeyHandle;
    ephemeralSecret?: Uint8Array;
    random?: RandomBytes;
    cryptoProvider?: ConnectCryptoProvider | null;
  }) {
    this.cryptoProvider = options.cryptoProvider;
    this.symmetric = new SymmetricState(NOISE_IK_PROTOCOL_NAME, options.cryptoProvider);
    this.symmetric.mixHash(options.prologue);
    // Pre-message `<- s`.
    this.symmetric.mixHash(options.staticKey.publicKey);
    this.staticKey = options.staticKey;
    const rand = options.random ?? defaultRandomBytes;
    const eph = options.ephemeralSecret ? new Uint8Array(options.ephemeralSecret) : rand(32);
    if (eph.length !== 32) throw new NoiseError("Ephemeral secret must be 32 bytes");
    this.ephSecret = eph;
    this.ephPublic = x25519PublicKey(eph, this.cryptoProvider);
  }

  /** Consumes flight 1 (`-> e, es, s, ss`) and returns its payload plus client static & ephemeral keys. */
  async readMessage1(message: Uint8Array): Promise<{ payload: Uint8Array; remoteStatic: Uint8Array; remoteEphemeral: Uint8Array }> {
    if (this.phase !== "msg1") throw new NoiseError("Unexpected phase for Noise_IK message 1");
    if (message.length < 32 + 48 + 16) throw new NoiseError("Noise_IK message 1 too short");
    const re = new Uint8Array(message.subarray(0, 32));
    this.remoteEphemeral = re;
    this.symmetric.mixHash(re);
    const es = await this.staticKey.dh(re);
    if (!es) throw new NoiseError("Zero DH result on es");
    this.symmetric.mixKey(es);
    const rs = this.symmetric.decryptAndHash(message.subarray(32, 80));
    if (rs.length !== 32) throw new NoiseError("Invalid remote static key length");
    this.remoteStatic = rs;
    const ss = await this.staticKey.dh(rs);
    if (!ss) throw new NoiseError("Zero DH result on ss");
    this.symmetric.mixKey(ss);
    const payload = this.symmetric.decryptAndHash(message.subarray(80));
    this.phase = "msg2";
    return { payload, remoteStatic: new Uint8Array(rs), remoteEphemeral: new Uint8Array(re) };
  }

  /** Produces flight 2 (`<- e, ee, se`) and derives transport ciphers (`send = c2`, `receive = c1`). */
  writeMessage2(payload: Uint8Array = new Uint8Array(0)): { message: Uint8Array; transport: NoiseTransport } {
    if (this.phase !== "msg2" || !this.remoteEphemeral || !this.remoteStatic) {
      throw new NoiseError("Unexpected phase for Noise_IK message 2");
    }
    this.symmetric.mixHash(this.ephPublic);
    const ee = x25519Dh(this.ephSecret, this.remoteEphemeral, this.cryptoProvider);
    if (!ee) throw new NoiseError("Zero DH result on ee");
    this.symmetric.mixKey(ee);
    const se = x25519Dh(this.ephSecret, this.remoteStatic, this.cryptoProvider);
    if (!se) throw new NoiseError("Zero DH result on se");
    this.symmetric.mixKey(se);
    const encPayload = this.symmetric.encryptAndHash(payload);
    const [receive, send] = this.symmetric.split();
    this.phase = "done";
    return {
      message: concatBytes(this.ephPublic, encPayload),
      transport: {
        send,
        receive,
        handshakeHash: this.symmetric.handshakeHash(),
        remoteStatic: new Uint8Array(this.remoteStatic),
      },
    };
  }
}
