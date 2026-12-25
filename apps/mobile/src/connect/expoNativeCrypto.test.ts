import { zstdCompressSync, zstdDecompressSync, type ZstdOptions } from "node:zlib";
import {
  acceptingGzip,
  concatBytes,
  generateEd25519Key,
  generateStaticKey,
  getConnectCryptoProvider,
  machineIdOf,
  MachineSession,
  resetConnectCryptoProvider,
  SEALED_VERSION_XX,
  SealedSessionClient,
  SYNC_DICT_V1_BYTES,
  utf8Decode,
  utf8Encode,
  YamuxSession,
  type WebSocketLike,
} from "@opensecond/connect";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { NativeCryptoHybrid } from "../../modules/native-crypto";
import { initExpoNativeCrypto } from "./expoNativeCrypto";
import { createJsCryptoBackend, resetNativeCryptoBackend, type NativeCryptoBridge } from "./nativeCrypto";

// @types/node ~22.18 omits the Node 22.23 Zstd `dictionary` option on ZstdOptions.
const withDict = (dictionary: Uint8Array): ZstdOptions => ({ dictionary }) as unknown as ZstdOptions;

const mockState = vi.hoisted(() => ({
  nitro: null as NativeCryptoHybrid | null,
  expoModule: null as NativeCryptoBridge | null,
}));

vi.mock("../../modules/native-crypto", () => ({
  get nativeCryptoModule() {
    return mockState.expoModule;
  },
  tryCreateNitroCryptoHybrid: () => mockState.nitro,
}));

function toArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.slice().buffer;
}

function createSpiedNitroHybrid() {
  const js = createJsCryptoBackend();
  const x25519PublicKey = vi.fn((priv: ArrayBuffer) => toArrayBuffer(js.x25519PublicKey(new Uint8Array(priv))));
  const x25519SharedSecret = vi.fn((priv: ArrayBuffer, pub: ArrayBuffer) => {
    const out = js.x25519SharedSecret(new Uint8Array(priv), new Uint8Array(pub));
    return out ? toArrayBuffer(out) : null;
  });
  const chacha20Poly1305Encrypt = vi.fn((key: ArrayBuffer, nonce: ArrayBuffer, aad: ArrayBuffer, plaintext: ArrayBuffer) =>
    toArrayBuffer(js.chacha20Poly1305Encrypt(new Uint8Array(key), new Uint8Array(nonce), new Uint8Array(aad), new Uint8Array(plaintext))),
  );
  const chacha20Poly1305Decrypt = vi.fn((key: ArrayBuffer, nonce: ArrayBuffer, aad: ArrayBuffer, ciphertext: ArrayBuffer) =>
    toArrayBuffer(js.chacha20Poly1305Decrypt(new Uint8Array(key), new Uint8Array(nonce), new Uint8Array(aad), new Uint8Array(ciphertext))),
  );
  const sha256 = vi.fn((data: ArrayBuffer) => toArrayBuffer(js.sha256(new Uint8Array(data))));
  const hmacSha256 = vi.fn((key: ArrayBuffer, data: ArrayBuffer) =>
    toArrayBuffer(js.hmacSha256(new Uint8Array(key), new Uint8Array(data))),
  );
  const decompressGzip = vi.fn((data: ArrayBuffer) => toArrayBuffer(js.decompressGzip(new Uint8Array(data))));
  const decompressZstd = vi.fn((data: ArrayBuffer) => toArrayBuffer(new Uint8Array(zstdDecompressSync(new Uint8Array(data)))));
  const decompressZstdWithDict = vi.fn((data: ArrayBuffer, dict: ArrayBuffer) =>
    toArrayBuffer(new Uint8Array(zstdDecompressSync(new Uint8Array(data), withDict(new Uint8Array(dict))))),
  );
  const compressZstd = vi.fn((data: ArrayBuffer) => toArrayBuffer(new Uint8Array(zstdCompressSync(new Uint8Array(data)))));

  const hybrid: NativeCryptoHybrid = {
    name: "OpenSecondNativeCrypto",
    equals: () => false,
    dispose: () => {},
    isZstdSupported: () => true,
    isZstdDictSupported: () => true,
    x25519KeyPair: () => {
      const kp = js.x25519KeyPair();
      return toArrayBuffer(concatBytes(kp.privateKey, kp.publicKey));
    },
    x25519PublicKey,
    x25519SharedSecret,
    ed25519KeyPair: () => {
      const kp = js.ed25519KeyPair();
      return toArrayBuffer(concatBytes(kp.seed, kp.publicKey));
    },
    ed25519PublicKey: (seed) => toArrayBuffer(js.ed25519PublicKey(new Uint8Array(seed))),
    ed25519Sign: (seed, msg) => toArrayBuffer(js.ed25519Sign(new Uint8Array(seed), new Uint8Array(msg))),
    ed25519Verify: (pk, msg, sig) => js.ed25519Verify(new Uint8Array(pk), new Uint8Array(msg), new Uint8Array(sig)),
    chacha20Poly1305Encrypt,
    chacha20Poly1305Decrypt,
    sha256,
    hmacSha256,
    decompressGzip,
    decompressZstd,
    decompressZstdWithDict,
    compressZstd,
  };

  return {
    hybrid,
    spies: {
      x25519PublicKey,
      x25519SharedSecret,
      chacha20Poly1305Encrypt,
      chacha20Poly1305Decrypt,
      sha256,
      hmacSha256,
      decompressGzip,
      decompressZstd,
      decompressZstdWithDict,
    },
  };
}

function createSpiedExpoBridge() {
  const js = createJsCryptoBackend();
  const sha256 = vi.fn((data: Uint8Array) => js.sha256(data));
  const decompressZstd = vi.fn((data: Uint8Array) => new Uint8Array(zstdDecompressSync(data)));
  const bridge: NativeCryptoBridge = {
    isZstdSupported: () => true,
    x25519KeyPair: () => null,
    x25519PublicKey: (priv) => js.x25519PublicKey(priv),
    x25519SharedSecret: (priv, pub) => js.x25519SharedSecret(priv, pub),
    ed25519KeyPair: () => null,
    ed25519PublicKey: (seed) => js.ed25519PublicKey(seed),
    ed25519Sign: (seed, msg) => js.ed25519Sign(seed, msg),
    ed25519Verify: (pk, msg, sig) => js.ed25519Verify(pk, msg, sig),
    chacha20Poly1305Encrypt: (k, n, aad, pt) => js.chacha20Poly1305Encrypt(k, n, aad, pt),
    chacha20Poly1305Decrypt: (k, n, aad, ct) => js.chacha20Poly1305Decrypt(k, n, aad, ct),
    sha256,
    hmacSha256: (k, d) => js.hmacSha256(k, d),
    decompressGzip: (d) => js.decompressGzip(d),
    decompressZstd,
    compressZstd: (d) => new Uint8Array(zstdCompressSync(d)),
  };
  return { bridge, spies: { sha256, decompressZstd } };
}

class MockWebSocket implements WebSocketLike {
  binaryType = "arraybuffer";
  readyState = 0;
  onopen: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: { data: string | Uint8Array | ArrayBuffer }) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;
  onclose: ((ev: { code: number; reason?: string }) => void) | null = null;
  private readonly onClientSend: (ws: MockWebSocket, data: string | Uint8Array | ArrayBuffer) => void;

  constructor(onClientSend: (ws: MockWebSocket, data: string | Uint8Array | ArrayBuffer) => void) {
    this.onClientSend = onClientSend;
    queueMicrotask(() => {
      if (this.readyState === 0) {
        this.readyState = 1;
        this.onopen?.({});
      }
    });
  }

  send(data: string | Uint8Array | ArrayBuffer): void {
    this.onClientSend(this, data);
  }

  close(code = 1000, reason = ""): void {
    if (this.readyState >= 2) return;
    this.readyState = 3;
    this.onclose?.({ code, reason });
  }

  deliverFromServer(data: string | Uint8Array): void {
    if (this.readyState !== 1) return;
    this.onmessage?.({ data });
  }
}

describe("initExpoNativeCrypto", () => {
  beforeEach(() => {
    mockState.nitro = null;
    mockState.expoModule = null;
    resetConnectCryptoProvider();
    resetNativeCryptoBackend();
  });

  afterEach(() => {
    mockState.nitro = null;
    mockState.expoModule = null;
    resetConnectCryptoProvider();
    resetNativeCryptoBackend();
  });

  it("registers the Nitro HybridObject backend with @opensecond/connect and negotiates zstd, gzip", async () => {
    const { hybrid, spies } = createSpiedNitroHybrid();
    mockState.nitro = hybrid;

    const backend = initExpoNativeCrypto();
    expect(backend.implementation).toBe("native");
    expect(backend.supportsNativeZstd).toBe(true);
    expect(getConnectCryptoProvider()).not.toBeNull();
    expect(acceptingGzip().get("accept-encoding")).toBe("zstd, gzip");

    const nowMs = 1_800_000_000_000;
    const relayDomain = "relay.example";
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const deviceKey = generateEd25519Key();
    const machineStatic = generateStaticKey(machineKey.seed, "machine", nowMs, undefined, null);
    const expectedBody = JSON.stringify({ hello: "native-zstd", rows: Array.from({ length: 40 }, (_, i) => i) });
    const compressed = new Uint8Array(zstdCompressSync(utf8Encode(expectedBody)));
    let seenAcceptEncoding = "";

    const wsFactory = () => {
      const machine = new MachineSession({
        staticKey: machineStatic,
        machineId,
        relayHost: relayDomain,
        speaks: [SEALED_VERSION_XX],
        cryptoProvider: null,
      });
      const yamux = new YamuxSession({
        side: "server",
        onOutput: (b) => {
          machine.send(b);
          const out = machine.takeOutput();
          if (out.length > 0) ws.deliverFromServer(out);
        },
        onIncomingStream: (stream) => {
          (async () => {
            const reqText = utf8Decode(await stream.readAll());
            seenAcceptEncoding = /^accept-encoding:\s*(.+)$/im.exec(reqText)?.[1]?.trim() ?? "";
            const head = `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: zstd\r\nContent-Length: ${compressed.length}\r\n\r\n`;
            await stream.write(concatBytes(utf8Encode(head), compressed));
            stream.closeWrite();
          })().catch(() => {
            stream.reset();
          });
        },
      });
      const ws = new MockWebSocket((_sock, data) => {
        if (typeof data === "string") return;
        const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
        machine
          .receive(bytes, nowMs)
          .then(() => {
            while (true) {
              const ev = machine.pollEvent();
              if (!ev) break;
              if (ev.type === "hello") machine.decide({ type: "accept", kind: "device" });
              else if (ev.type === "data") yamux.receive(ev.data);
            }
            const out = machine.takeOutput();
            if (out.length > 0) ws.deliverFromServer(out);
          })
          .catch(() => {
            ws.close(1002, "server error");
          });
      });
      return ws;
    };

    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs, undefined, null),
      pinnedKey: machineKey.publicKey,
      webSocketFactory: wsFactory,
      webTransportFactory: null,
      now: () => nowMs,
    });

    const res = await client.fetch("/api/state");
    expect(res.status).toBe(200);
    expect(res.headers.get("content-encoding")).toBeNull();
    expect(res.headers.get("content-length")).toBeNull();
    expect(await res.json()).toEqual(JSON.parse(expectedBody));
    expect(seenAcceptEncoding).toBe("zstd, gzip");

    expect(spies.x25519PublicKey).toHaveBeenCalled();
    expect(spies.x25519SharedSecret).toHaveBeenCalled();
    expect(spies.chacha20Poly1305Encrypt).toHaveBeenCalled();
    expect(spies.chacha20Poly1305Decrypt).toHaveBeenCalled();
    expect(spies.sha256).toHaveBeenCalled();
    expect(spies.hmacSha256).toHaveBeenCalled();
    expect(spies.decompressZstd).toHaveBeenCalledTimes(1);
    client.close();
  });

  it("falls back to the Expo native module bridge when Nitro is unavailable", () => {
    const { bridge, spies } = createSpiedExpoBridge();
    mockState.expoModule = bridge;

    const backend = initExpoNativeCrypto();
    expect(backend.implementation).toBe("native");
    expect(backend.supportsNativeZstd).toBe(true);
    expect(acceptingGzip().get("accept-encoding")).toBe("zstd, gzip");

    const provider = getConnectCryptoProvider();
    expect(provider).not.toBeNull();
    const payload = utf8Encode("expo module zstd check");
    expect(provider!.sha256(payload)).toHaveLength(32);
    expect(utf8Decode(provider!.decompressZstd!(new Uint8Array(zstdCompressSync(payload))))).toBe("expo module zstd check");
    expect(spies.sha256).toHaveBeenCalledOnce();
    expect(spies.decompressZstd).toHaveBeenCalledOnce();
  });

  it("falls back to pure-JS backend with fzstd zstd decoding and leaves gzip streaming unset", () => {
    const backend = initExpoNativeCrypto();
    expect(backend.implementation).toBe("js");
    expect(backend.supportsNativeZstd).toBe(false);
    expect(acceptingGzip().get("accept-encoding")).toBe("zstd, gzip");

    const provider = getConnectCryptoProvider();
    expect(provider).not.toBeNull();
    expect(provider!.decompressGzip).toBeUndefined();
    const payload = utf8Encode("pure-js fzstd fallback payload");
    const decoded = provider!.decompressZstd!(new Uint8Array(zstdCompressSync(payload)));
    expect(utf8Decode(decoded)).toBe("pure-js fzstd fallback payload");
    expect(provider!.decompressZstdWithDict).toBeUndefined();
  });

  it("exposes decompressZstdWithDict on ConnectCryptoProvider only when native dict support is true", () => {
    const { hybrid, spies } = createSpiedNitroHybrid();
    mockState.nitro = hybrid;
    const backend = initExpoNativeCrypto();
    expect(backend.isZstdDictSupported()).toBe(true);
    const provider = getConnectCryptoProvider();
    expect(provider?.decompressZstdWithDict).toBeTypeOf("function");

    const raw = utf8Encode('{"seq":1,"reset":false}');
    const compressed = new Uint8Array(zstdCompressSync(raw, withDict(SYNC_DICT_V1_BYTES)));
    expect(utf8Decode(provider!.decompressZstdWithDict!(compressed, SYNC_DICT_V1_BYTES))).toBe('{"seq":1,"reset":false}');
    expect(spies.decompressZstdWithDict).toHaveBeenCalledOnce();

    mockState.nitro = { ...hybrid, isZstdDictSupported: () => false };
    const disabled = initExpoNativeCrypto();
    expect(disabled.isZstdDictSupported()).toBe(false);
    expect(getConnectCryptoProvider()?.decompressZstdWithDict).toBeUndefined();
  });
});
