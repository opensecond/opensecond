import { gzipSync, zstdCompressSync, zstdDecompressSync, type ZstdOptions } from "node:zlib";
import { concatBytes, decodeBase64Url, fromHex, toHex, u64le, utf8Decode, utf8Encode, type KeyValueStorage } from "@opensecond/connect";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { connectVectors } from "@/test/vectors";
import { createDeviceKeyStore } from "./deviceKey";
import {
  createJsCryptoBackend,
  createNativeCryptoBackend,
  getNativeCryptoBackend,
  registerNativeCryptoBridge,
  resetNativeCryptoBackend,
  toConnectCryptoProvider,
  type NativeCryptoBackend,
  type NativeCryptoBridge,
} from "./nativeCrypto";

// @types/node ~22.18 omits the Node 22.23 Zstd `dictionary` option on ZstdOptions.
const withDict = (dictionary: Uint8Array): ZstdOptions => ({ dictionary }) as unknown as ZstdOptions;

interface SealedKeysFixture {
  ephemeral: { device: { public: string; scalar: string }; machine: { public: string; scalar: string } };
  identity: {
    device: { public: string; seed: string };
    machine: { machineId: string; public: string; seed: string };
  };
  static: {
    device: { public: string; scalar: string };
    machine: { public: string; scalar: string };
  };
}

interface NoiseVector {
  protocol_name: string;
  init_prologue: string;
  init_static: string;
  init_ephemeral: string;
  resp_prologue: string;
  resp_static: string;
  resp_ephemeral: string;
  handshake_hash: string;
  messages: { payload: string; ciphertext: string }[];
}

interface SignaturesFixture {
  statement: { bytes: string };
  cases: { name: string; publicKey: string; signature: string; accept: boolean }[];
  crossKind: { name: string; publicKey: string; signature: string; accept: boolean }[];
  speccheck: { case: number; message: string; publicKey: string; signature: string; accept: boolean }[];
}

interface X25519ZeroFixture {
  cases: {
    name: string;
    point: string;
    asMessage1E: { toMachine: string };
  }[];
}

const b64 = (text: string, expectedLen: number): Uint8Array => {
  const decoded = decodeBase64Url(text, expectedLen);
  if (!decoded.ok) throw new Error(`Invalid base64url fixture: ${text}`);
  return decoded.bytes;
};

function noiseNonce(counter: bigint): Uint8Array {
  return concatBytes(new Uint8Array(4), u64le(counter));
}

function hkdf2(backend: NativeCryptoBackend, ck: Uint8Array, ikm: Uint8Array): [Uint8Array, Uint8Array] {
  const temp = backend.hmacSha256(ck, ikm);
  const out1 = backend.hmacSha256(temp, new Uint8Array([1]));
  const out2 = backend.hmacSha256(temp, concatBytes(out1, new Uint8Array([2])));
  return [out1, out2];
}

function createNoiseSymmetric(backend: NativeCryptoBackend, protocolName: string) {
  const nameBytes = utf8Encode(protocolName);
  let h: Uint8Array = nameBytes.length <= 32 ? concatBytes(nameBytes, new Uint8Array(32 - nameBytes.length)) : backend.sha256(nameBytes);
  let ck: Uint8Array = new Uint8Array(h);
  let key: Uint8Array | null = null;
  let nonce = 0n;

  return {
    hash: () => h,
    mixHash(data: Uint8Array) {
      h = backend.sha256(concatBytes(h, data));
    },
    mixKey(ikm: Uint8Array) {
      const [nextCk, tempKey] = hkdf2(backend, ck, ikm);
      ck = nextCk;
      key = tempKey;
      nonce = 0n;
    },
    encryptAndHash(pt: Uint8Array): Uint8Array {
      const ct = key ? backend.chacha20Poly1305Encrypt(key, noiseNonce(nonce++), h, pt) : new Uint8Array(pt);
      h = backend.sha256(concatBytes(h, ct));
      return ct;
    },
    decryptAndHash(ct: Uint8Array): Uint8Array {
      const pt = key ? backend.chacha20Poly1305Decrypt(key, noiseNonce(nonce++), h, ct) : new Uint8Array(ct);
      h = backend.sha256(concatBytes(h, ct));
      return pt;
    },
    split() {
      const [k1, k2] = hkdf2(backend, ck, new Uint8Array(0));
      return { k1, k2 };
    },
  };
}

function createMemoryStorage(): KeyValueStorage {
  const store = new Map<string, string>();
  return {
    getItem: async (k) => store.get(k) ?? null,
    setItem: async (k, v) => {
      store.set(k, v);
    },
    deleteItem: async (k) => {
      store.delete(k);
    },
  };
}

describe("NativeCryptoBackend (pure-JS fallback & shared vectors)", () => {
  beforeEach(() => {
    resetNativeCryptoBackend();
  });

  it("defaults to pure-JS fallback cleanly in Node/Vitest", () => {
    const backend = getNativeCryptoBackend();
    expect(backend.implementation).toBe("js");
    expect(backend.supportsNativeZstd).toBe(false);
  });

  it("matches X25519 key derivation, commutativity, and low-order rejection vectors", () => {
    const backend = createJsCryptoBackend();
    const keys = connectVectors<SealedKeysFixture>("sealed/keys.json");

    expect(toHex(backend.x25519PublicKey(fromHex(keys.ephemeral.device.scalar)))).toBe(keys.ephemeral.device.public);
    expect(toHex(backend.x25519PublicKey(fromHex(keys.ephemeral.machine.scalar)))).toBe(keys.ephemeral.machine.public);

    const kpA = backend.x25519KeyPair();
    const kpB = backend.x25519KeyPair();
    expect(kpA.privateKey).toHaveLength(32);
    expect(kpA.publicKey).toHaveLength(32);
    const ab = backend.x25519SharedSecret(kpA.privateKey, kpB.publicKey);
    const ba = backend.x25519SharedSecret(kpB.privateKey, kpA.publicKey);
    expect(ab).not.toBeNull();
    expect(toHex(ab!)).toBe(toHex(ba!));

    const zeroCases = connectVectors<X25519ZeroFixture>("sealed/x25519-zero.json");
    for (const c of zeroCases.cases) {
      const lowOrder = fromHex(c.point);
      expect(backend.x25519SharedSecret(kpA.privateKey, lowOrder), c.name).toBeNull();
    }
    expect(backend.x25519SharedSecret(kpA.privateKey, new Uint8Array(32))).toBeNull();
    expect(backend.x25519SharedSecret(new Uint8Array(31), kpB.publicKey)).toBeNull();
  });

  it("matches Ed25519 key derivation, deterministic signing, and strict verification vectors", () => {
    const backend = createJsCryptoBackend();
    const keys = connectVectors<SealedKeysFixture>("sealed/keys.json");
    const sigVectors = connectVectors<SignaturesFixture>("signatures.json");

    expect(toHex(backend.ed25519PublicKey(fromHex(keys.identity.device.seed)))).toBe(keys.identity.device.public);
    expect(toHex(backend.ed25519PublicKey(fromHex(keys.identity.machine.seed)))).toBe(keys.identity.machine.public);

    const pair = backend.ed25519KeyPair();
    expect(pair.seed).toHaveLength(32);
    expect(pair.publicKey).toHaveLength(32);
    const message = utf8Encode("opensecond native crypto test");
    const sig1 = backend.ed25519Sign(pair.seed, message);
    const sig2 = backend.ed25519Sign(pair.seed, message);
    expect(toHex(sig1)).toBe(toHex(sig2));
    expect(backend.ed25519Verify(pair.publicKey, message, sig1)).toBe(true);
    expect(backend.ed25519Verify(pair.publicKey, utf8Encode("tampered"), sig1)).toBe(false);

    const stmt = fromHex(sigVectors.statement.bytes);
    for (const c of [...sigVectors.cases, ...sigVectors.crossKind]) {
      expect(backend.ed25519Verify(b64(c.publicKey, 32), stmt, b64(c.signature, 64)), c.name).toBe(c.accept);
    }
    for (const c of sigVectors.speccheck) {
      expect(backend.ed25519Verify(fromHex(c.publicKey), fromHex(c.message), fromHex(c.signature)), `case ${c.case}`).toBe(c.accept);
    }
  });

  it("matches ChaCha20-Poly1305 RFC 8439 §2.8.2 and Noise_XX handshake vectors", () => {
    const backend = createJsCryptoBackend();

    const key = fromHex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f");
    const nonce = fromHex("070000004041424344454647");
    const aad = fromHex("50515253c0c1c2c3c4c5c6c7");
    const pt = utf8Encode(
      "Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.",
    );
    const expected =
      "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc3ff4def08e4b7a9de576d26586cec64b61161ae10b594f09e26a7e902ecbd0600691";

    const ct = backend.chacha20Poly1305Encrypt(key, nonce, aad, pt);
    expect(toHex(ct)).toBe(expected);
    expect(utf8Decode(backend.chacha20Poly1305Decrypt(key, nonce, aad, ct))).toBe(utf8Decode(pt));

    const tampered = new Uint8Array(ct);
    tampered[tampered.length - 1] = (tampered[tampered.length - 1] ?? 0) ^ 0xff;
    expect(() => backend.chacha20Poly1305Decrypt(key, nonce, aad, tampered)).toThrow();
    expect(() => backend.chacha20Poly1305Decrypt(key, nonce, new Uint8Array(aad.length), ct)).toThrow();

    // Drive Noise_XX handshake vectors purely through NativeCryptoBackend primitives.
    for (const file of ["sealed/noise-cacophony.json", "sealed/noise-xx.json"]) {
      const fixture = connectVectors<{ vectors: NoiseVector[] }>(file);
      for (const vec of fixture.vectors) {
        const initS = fromHex(vec.init_static);
        const initE = fromHex(vec.init_ephemeral);
        const initEPub = backend.x25519PublicKey(initE);
        const initSPub = backend.x25519PublicKey(initS);

        const respS = fromHex(vec.resp_static);
        const respE = fromHex(vec.resp_ephemeral);
        const respEPub = backend.x25519PublicKey(respE);
        const respSPub = backend.x25519PublicKey(respS);

        const iSym = createNoiseSymmetric(backend, vec.protocol_name);
        iSym.mixHash(fromHex(vec.init_prologue));
        const rSym = createNoiseSymmetric(backend, vec.protocol_name);
        rSym.mixHash(fromHex(vec.resp_prologue));

        // Message 1: -> e
        iSym.mixHash(initEPub);
        const m1 = concatBytes(initEPub, iSym.encryptAndHash(fromHex(vec.messages[0]!.payload)));
        expect(toHex(m1)).toBe(vec.messages[0]!.ciphertext);
        rSym.mixHash(m1.subarray(0, 32));
        expect(toHex(rSym.decryptAndHash(m1.subarray(32)))).toBe(vec.messages[0]!.payload);

        // Message 2: <- e, ee, s, es
        rSym.mixHash(respEPub);
        rSym.mixKey(backend.x25519SharedSecret(respE, initEPub)!);
        const encRS = rSym.encryptAndHash(respSPub);
        rSym.mixKey(backend.x25519SharedSecret(respS, initEPub)!);
        const m2 = concatBytes(respEPub, encRS, rSym.encryptAndHash(fromHex(vec.messages[1]!.payload)));
        expect(toHex(m2)).toBe(vec.messages[1]!.ciphertext);

        iSym.mixHash(m2.subarray(0, 32));
        iSym.mixKey(backend.x25519SharedSecret(initE, respEPub)!);
        expect(toHex(iSym.decryptAndHash(m2.subarray(32, 80)))).toBe(toHex(respSPub));
        iSym.mixKey(backend.x25519SharedSecret(initE, respSPub)!);
        expect(toHex(iSym.decryptAndHash(m2.subarray(80)))).toBe(vec.messages[1]!.payload);

        // Message 3: -> s, se
        const encIS = iSym.encryptAndHash(initSPub);
        iSym.mixKey(backend.x25519SharedSecret(initS, respEPub)!);
        const m3 = concatBytes(encIS, iSym.encryptAndHash(fromHex(vec.messages[2]!.payload)));
        expect(toHex(m3)).toBe(vec.messages[2]!.ciphertext);

        expect(toHex(rSym.decryptAndHash(m3.subarray(0, 48)))).toBe(toHex(initSPub));
        rSym.mixKey(backend.x25519SharedSecret(respE, initSPub)!);
        expect(toHex(rSym.decryptAndHash(m3.subarray(48)))).toBe(vec.messages[2]!.payload);

        expect(toHex(iSym.hash())).toBe(vec.handshake_hash);
        expect(toHex(rSym.hash())).toBe(vec.handshake_hash);

        const iSplit = iSym.split();
        const rSplit = rSym.split();
        expect(toHex(iSplit.k1)).toBe(toHex(rSplit.k1));
        expect(toHex(iSplit.k2)).toBe(toHex(rSplit.k2));
      }
    }
  });

  it("matches NIST SHA-256 and RFC 4231 HMAC-SHA256 vectors", () => {
    const backend = createJsCryptoBackend();
    expect(toHex(backend.sha256(utf8Encode("")))).toBe("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    expect(toHex(backend.sha256(utf8Encode("abc")))).toBe("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    expect(toHex(backend.sha256(utf8Encode("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")))).toBe(
      "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
    );

    expect(toHex(backend.hmacSha256(new Uint8Array(20).fill(0x0b), utf8Encode("Hi There")))).toBe(
      "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
    );
    expect(toHex(backend.hmacSha256(utf8Encode("Jefe"), utf8Encode("what do ya want for nothing?")))).toBe(
      "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
    );
    expect(toHex(backend.hmacSha256(new Uint8Array(20).fill(0xaa), new Uint8Array(50).fill(0xdd)))).toBe(
      "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe",
    );
  });

  it("decompresses gzip and round-trips zstd interoperably with node:zlib", () => {
    const backend = createJsCryptoBackend();
    const samples: Uint8Array[] = [
      new Uint8Array(0),
      utf8Encode("hello world"),
      new Uint8Array(1024).fill(0x41),
      utf8Encode(JSON.stringify({ rooms: Array.from({ length: 40 }, (_, i) => ({ id: i, title: `Room ${i}` })) })),
      new Uint8Array(200_000).map((_, i) => (i * 37 + 13) & 0xff),
    ];

    for (const sample of samples) {
      const gz = new Uint8Array(gzipSync(sample));
      expect(toHex(backend.decompressGzip(gz))).toBe(toHex(sample));

      const encoded = backend.compressZstd(sample);
      expect(toHex(backend.decompressZstd(encoded))).toBe(toHex(sample));
      expect(toHex(new Uint8Array(zstdDecompressSync(encoded)))).toBe(toHex(sample));

      const nodeZstd = new Uint8Array(zstdCompressSync(sample));
      expect(toHex(backend.decompressZstd(nodeZstd))).toBe(toHex(sample));
    }

    expect(() => backend.decompressGzip(new Uint8Array(0))).toThrow();
    expect(() => backend.decompressGzip(new Uint8Array([1, 2, 3, 4]))).toThrow();
    expect(() => backend.decompressZstd(new Uint8Array(0))).toThrow();
  });

  it("falls back gracefully when native bridge lacks libzstd or platform Ed25519 without masking auth failures", () => {
    const js = createJsCryptoBackend();
    const shaSpy = vi.fn((data: Uint8Array) => js.sha256(data));
    const bridge: NativeCryptoBridge = {
      isZstdSupported: () => false,
      x25519KeyPair: () => null,
      x25519PublicKey: (priv) => js.x25519PublicKey(priv),
      x25519SharedSecret: (priv, pub) => js.x25519SharedSecret(priv, pub),
      ed25519KeyPair: () => {
        throw new Error("Ed25519 unavailable on this platform");
      },
      ed25519PublicKey: () => null,
      ed25519Sign: () => null,
      ed25519Verify: () => {
        throw new Error("Ed25519 unavailable on this platform");
      },
      chacha20Poly1305Encrypt: (k, n, aad, pt) => js.chacha20Poly1305Encrypt(k, n, aad, pt),
      chacha20Poly1305Decrypt: () => null,
      sha256: shaSpy,
      hmacSha256: (k, d) => js.hmacSha256(k, d),
      decompressGzip: (d) => js.decompressGzip(d),
      decompressZstd: () => null,
      compressZstd: () => null,
    };

    const native = createNativeCryptoBackend(bridge, js);
    expect(native.implementation).toBe("native");
    expect(native.supportsNativeZstd).toBe(false);

    const payload = utf8Encode("zstd fallback check");
    expect(toHex(native.sha256(payload))).toBe(toHex(js.sha256(payload)));
    expect(shaSpy).toHaveBeenCalledOnce();

    const compressed = native.compressZstd(payload);
    expect(toHex(native.decompressZstd(compressed))).toBe(toHex(payload));

    // Ed25519 falls back cleanly when native throws or returns null.
    const pair = native.ed25519KeyPair();
    const sig = native.ed25519Sign(pair.seed, payload);
    expect(native.ed25519Verify(pair.publicKey, payload, sig)).toBe(true);

    // AEAD decrypt failures must throw rather than falling back to JS.
    expect(() => native.chacha20Poly1305Decrypt(new Uint8Array(32), new Uint8Array(12), new Uint8Array(0), new Uint8Array(24))).toThrow(
      /AEAD decryption failed/,
    );
    // Low-order DH null must never fall back to JS.
    const lowOrderBridge: NativeCryptoBridge = { ...bridge, x25519SharedSecret: () => null };
    const lowOrderNative = createNativeCryptoBackend(lowOrderBridge, js);
    const kpA = js.x25519KeyPair();
    const kpB = js.x25519KeyPair();
    expect(lowOrderNative.x25519SharedSecret(kpA.privateKey, kpB.publicKey)).toBeNull();
  });

  it("routes createDeviceKeyStore crypto operations through the registered NativeCryptoBackend", async () => {
    const js = createJsCryptoBackend();
    const edPubSpy = vi.fn((seed: Uint8Array) => js.ed25519PublicKey(seed));
    const edSignSpy = vi.fn((seed: Uint8Array, msg: Uint8Array) => js.ed25519Sign(seed, msg));
    const dhSpy = vi.fn((priv: Uint8Array, pub: Uint8Array) => js.x25519SharedSecret(priv, pub));
    const bridge: NativeCryptoBridge = {
      isZstdSupported: () => false,
      x25519KeyPair: () => null,
      x25519PublicKey: (priv) => js.x25519PublicKey(priv),
      x25519SharedSecret: dhSpy,
      ed25519KeyPair: () => null,
      ed25519PublicKey: edPubSpy,
      ed25519Sign: edSignSpy,
      ed25519Verify: (pk, msg, sig) => js.ed25519Verify(pk, msg, sig),
      chacha20Poly1305Encrypt: (k, n, aad, pt) => js.chacha20Poly1305Encrypt(k, n, aad, pt),
      chacha20Poly1305Decrypt: (k, n, aad, ct) => js.chacha20Poly1305Decrypt(k, n, aad, ct),
      sha256: (d) => js.sha256(d),
      hmacSha256: (k, d) => js.hmacSha256(k, d),
      decompressGzip: (d) => js.decompressGzip(d),
      decompressZstd: () => null,
      compressZstd: () => null,
    };

    registerNativeCryptoBridge(bridge);
    const store = createDeviceKeyStore(
      createMemoryStorage(),
      (size) => new Uint8Array(size).fill(7),
      () => 1_795_561_073_000,
    );
    const pub = await store.getPublicKey();
    expect(pub).toHaveLength(32);
    expect(edPubSpy).toHaveBeenCalled();

    const proof = await store.signDeviceKeyProof("7ap25vy2kzsc4mt4wbb7tq6kdenky67o", "ABCD-EFGH");
    expect(proof.publicKey).toBeTruthy();
    expect(proof.keySignature).toBeTruthy();
    expect(edSignSpy).toHaveBeenCalled();

    const staticKey = await store.getStaticKey();
    const peer = js.x25519KeyPair();
    const shared = await staticKey.dh(peer.publicKey);
    expect(shared).not.toBeNull();
    expect(dhSpy).toHaveBeenCalledWith(expect.any(Uint8Array), peer.publicKey);
  });

  it("gates isZstdDictSupported and decompressZstdWithDict cleanly on JS and native bridges", () => {
    const js = createJsCryptoBackend();
    expect(js.isZstdDictSupported()).toBe(false);
    expect(js.decompressZstdWithDict(new Uint8Array([1]), new Uint8Array([2]))).toBeNull();
    expect(toConnectCryptoProvider(js).decompressZstdWithDict).toBeUndefined();

    const dict = new Uint8Array(Buffer.from("synthetic dictionary bytes repeated synthetic dictionary bytes"));
    const input = new Uint8Array(Buffer.from("synthetic dictionary payload synthetic dictionary bytes"));
    const compressed = new Uint8Array(zstdCompressSync(input, withDict(dict)));
    const native = createNativeCryptoBackend(
      {
        isZstdSupported: () => true,
        isZstdDictSupported: () => true,
        x25519KeyPair: () => null,
        x25519PublicKey: (priv) => js.x25519PublicKey(priv),
        x25519SharedSecret: (priv, pub) => js.x25519SharedSecret(priv, pub),
        ed25519KeyPair: () => null,
        ed25519PublicKey: (seed) => js.ed25519PublicKey(seed),
        ed25519Sign: (seed, msg) => js.ed25519Sign(seed, msg),
        ed25519Verify: (pk, msg, sig) => js.ed25519Verify(pk, msg, sig),
        chacha20Poly1305Encrypt: (k, n, aad, pt) => js.chacha20Poly1305Encrypt(k, n, aad, pt),
        chacha20Poly1305Decrypt: (k, n, aad, ct) => js.chacha20Poly1305Decrypt(k, n, aad, ct),
        sha256: (d) => js.sha256(d),
        hmacSha256: (k, d) => js.hmacSha256(k, d),
        decompressGzip: (d) => js.decompressGzip(d),
        decompressZstd: (d) => new Uint8Array(zstdDecompressSync(d)),
        decompressZstdWithDict: (d, k) => new Uint8Array(zstdDecompressSync(d, withDict(k))),
        compressZstd: (d) => new Uint8Array(zstdCompressSync(d)),
      },
      js,
    );
    expect(native.isZstdDictSupported()).toBe(true);
    expect(Buffer.from(native.decompressZstdWithDict(compressed, dict)!).toString("utf8")).toBe(
      "synthetic dictionary payload synthetic dictionary bytes",
    );
    const provider = toConnectCryptoProvider(native);
    expect(provider.decompressZstdWithDict).toBeTypeOf("function");
    expect(Buffer.from(provider.decompressZstdWithDict!(compressed, dict)).toString("utf8")).toBe(
      "synthetic dictionary payload synthetic dictionary bytes",
    );
  });
});
