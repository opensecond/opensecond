import { gunzipSync, gzipSync, zstdCompressSync, zstdDecompressSync, type ZstdOptions } from "node:zlib";

// @types/node ~22.18 omits the Node 22.23 Zstd `dictionary` option on ZstdOptions.
const withDict = (dictionary: Uint8Array): ZstdOptions => ({ dictionary }) as unknown as ZstdOptions;
import { afterEach, describe, expect, it, vi } from "vitest";
import { concatBytes, toHex, utf8Decode, utf8Encode } from "./bytes";
import {
  defaultConnectCryptoProvider,
  getConnectCryptoProvider,
  resetConnectCryptoProvider,
  setConnectCryptoProvider,
  type ConnectCryptoProvider,
} from "./cryptoProvider";
import { acceptingGzip, executeHttp1OverStream, Http1Error } from "./http1";
import { SYNC_DICT_V1_BYTES, SYNC_DICT_V1_VERSION, SYNC_ZSTD_DICT_HEADER } from "./syncDictV1";
import { machineIdOf } from "./machineId";
import { SealedSessionClient, type WebSocketLike } from "./relay/transport";
import { MachineSession } from "./sealed/machine";
import { CipherState, NoiseError, SymmetricState } from "./sealed/noise";
import { SEALED_VERSION_IK, SEALED_VERSION_XX } from "./sealed/preamble";
import { ReplayCache } from "./sealed/replay";
import { generateEd25519Key, generateStaticKey, x25519Dh, x25519PublicKey } from "./signature";
import { YamuxSession, type YamuxStream } from "./yamux";

function createSpiedProvider(options?: { withGzip?: boolean; withZstd?: boolean }) {
  const chacha20Poly1305Encrypt = vi.fn((key: Uint8Array, nonce: Uint8Array, aad: Uint8Array, plaintext: Uint8Array) =>
    defaultConnectCryptoProvider.chacha20Poly1305Encrypt(key, nonce, aad, plaintext),
  );
  const chacha20Poly1305Decrypt = vi.fn((key: Uint8Array, nonce: Uint8Array, aad: Uint8Array, ciphertext: Uint8Array) =>
    defaultConnectCryptoProvider.chacha20Poly1305Decrypt(key, nonce, aad, ciphertext),
  );
  const x25519DhSpy = vi.fn((secret: Uint8Array, peerPublic: Uint8Array) => defaultConnectCryptoProvider.x25519Dh(secret, peerPublic));
  const x25519PublicKeySpy = vi.fn((secret: Uint8Array) => defaultConnectCryptoProvider.x25519PublicKey(secret));
  const sha256Spy = vi.fn((data: Uint8Array) => defaultConnectCryptoProvider.sha256(data));
  const hmacSha256Spy = vi.fn((key: Uint8Array, data: Uint8Array) => defaultConnectCryptoProvider.hmacSha256(key, data));
  const decompressZstdSpy = vi.fn((data: Uint8Array) => {
    if (data.length === 0) throw new Error("empty zstd payload");
    return new Uint8Array(zstdDecompressSync(data));
  });
  const decompressGzipSpy = vi.fn((data: Uint8Array) => {
    if (data.length === 0) throw new Error("empty gzip payload");
    return new Uint8Array(gunzipSync(data));
  });

  const provider: ConnectCryptoProvider = {
    chacha20Poly1305Encrypt,
    chacha20Poly1305Decrypt,
    x25519Dh: x25519DhSpy,
    x25519PublicKey: x25519PublicKeySpy,
    sha256: sha256Spy,
    hmacSha256: hmacSha256Spy,
  };
  if (options?.withZstd !== false) {
    provider.decompressZstd = decompressZstdSpy;
  }
  if (options?.withGzip !== false) {
    provider.decompressGzip = decompressGzipSpy;
  }

  return {
    provider,
    spies: {
      chacha20Poly1305Encrypt,
      chacha20Poly1305Decrypt,
      x25519Dh: x25519DhSpy,
      x25519PublicKey: x25519PublicKeySpy,
      sha256: sha256Spy,
      hmacSha256: hmacSha256Spy,
      decompressZstd: decompressZstdSpy,
      decompressGzip: decompressGzipSpy,
    },
  };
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

function wirePureJsServer(options: {
  machineSeed: Uint8Array;
  machineId: string;
  relayDomain: string;
  nowMs: number;
  speaks: readonly number[];
  replayCache?: ReplayCache;
  onHttp: (reqText: string, stream: YamuxStream) => Promise<void>;
}) {
  const machineStatic = generateStaticKey(options.machineSeed, "machine", options.nowMs, undefined, null);

  const factory = () => {
    const machine = new MachineSession({
      staticKey: machineStatic,
      machineId: options.machineId,
      relayHost: options.relayDomain,
      speaks: options.speaks,
      replayCache: options.replayCache,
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
          const req = await stream.readAll();
          await options.onHttp(utf8Decode(req), stream);
        })().catch(() => {
          stream.reset();
        });
      },
    });
    const ws = new MockWebSocket((_sock, data) => {
      if (typeof data === "string") return;
      const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
      machine
        .receive(bytes, options.nowMs)
        .then(() => {
          while (true) {
            const ev = machine.pollEvent();
            if (!ev) break;
            if (ev.type === "hello") {
              machine.decide({ type: "accept", kind: "device" });
            } else if (ev.type === "early_data_0rtt") {
              yamux.receive(ev.data);
              const out = machine.takeOutput();
              if (out.length > 0) ws.deliverFromServer(out);
            } else if (ev.type === "data") {
              yamux.receive(ev.data);
            }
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

  return { factory, machineStatic };
}

async function runHttpPair(
  handler: (reqText: string, stream: YamuxStream) => Promise<void>,
  opts: {
    method?: string;
    target?: string;
    headers?: Record<string, string>;
    cryptoProvider?: ConnectCryptoProvider | null;
  },
) {
  let serverRef: YamuxSession | null = null;
  let clientRef: YamuxSession | null = null;
  const server = new YamuxSession({
    side: "server",
    onOutput: (b) => clientRef?.receive(b),
    onIncomingStream: (s) => {
      (async () => {
        const reqBytes = await s.readAll();
        await handler(utf8Decode(reqBytes), s);
      })().catch(() => {
        s.reset();
      });
    },
  });
  const client = new YamuxSession({
    side: "client",
    onOutput: (b) => serverRef?.receive(b),
  });
  serverRef = server;
  clientRef = client;

  const stream = client.openStream();
  return executeHttp1OverStream(stream, {
    method: opts.method ?? "GET",
    target: opts.target ?? "/api/test",
    host: "7ap25vy2kzsc4mt4wbb7tq6kdenky67o",
    headers: opts.headers,
    cryptoProvider: opts.cryptoProvider,
  });
}

describe("ConnectCryptoProvider seam", () => {
  afterEach(() => {
    resetConnectCryptoProvider();
  });

  it("defaults to null, delegates crypto primitives when set, and resets cleanly", () => {
    expect(getConnectCryptoProvider()).toBeNull();

    const secretA = new Uint8Array(32).fill(0x11);
    const secretB = new Uint8Array(32).fill(0x22);
    const expectedPubA = x25519PublicKey(secretA);
    const expectedPubB = x25519PublicKey(secretB);
    const expectedShared = x25519Dh(secretA, expectedPubB)!;

    const { provider, spies } = createSpiedProvider();
    setConnectCryptoProvider(provider);
    expect(getConnectCryptoProvider()).toBe(provider);

    expect(toHex(x25519PublicKey(secretA))).toBe(toHex(expectedPubA));
    expect(toHex(x25519Dh(secretA, expectedPubB)!)).toBe(toHex(expectedShared));
    expect(spies.x25519PublicKey).toHaveBeenCalledOnce();
    expect(spies.x25519Dh).toHaveBeenCalledOnce();

    const sym = new SymmetricState();
    sym.mixHash(utf8Encode("prologue"));
    sym.mixKey(expectedShared);
    const [tx] = sym.split();
    const ad = utf8Encode("ad");
    const pt = utf8Encode("hello provider");
    const ct = tx.encryptWithAd(ad, pt);

    const refSym = new SymmetricState(undefined, null);
    refSym.mixHash(utf8Encode("prologue"));
    refSym.mixKey(expectedShared);
    const [refTx] = refSym.split();
    const refDecryptSym = new SymmetricState(undefined, null);
    refDecryptSym.mixHash(utf8Encode("prologue"));
    refDecryptSym.mixKey(expectedShared);
    const [refRxForTx] = refDecryptSym.split();
    const providerDecryptSym = new SymmetricState();
    providerDecryptSym.mixHash(utf8Encode("prologue"));
    providerDecryptSym.mixKey(expectedShared);
    const [providerRxForRef] = providerDecryptSym.split();
    expect(utf8Decode(refRxForTx.decryptWithAd(ad, ct))).toBe("hello provider");
    const refCt = refTx.encryptWithAd(ad, pt);
    expect(toHex(ct)).toBe(toHex(refCt));
    expect(utf8Decode(providerRxForRef.decryptWithAd(ad, refCt))).toBe("hello provider");

    tx.rekey();
    refRxForTx.rekey();
    const afterRekey = tx.encryptWithAd(ad, utf8Encode("after rekey"));
    expect(utf8Decode(refRxForTx.decryptWithAd(ad, afterRekey))).toBe("after rekey");

    expect(spies.sha256).toHaveBeenCalled();
    expect(spies.hmacSha256).toHaveBeenCalled();
    expect(spies.chacha20Poly1305Encrypt).toHaveBeenCalled();
    expect(spies.chacha20Poly1305Decrypt).toHaveBeenCalled();

    // Defensive zero-DH and AEAD failure semantics.
    const zeroDhProvider: ConnectCryptoProvider = {
      ...provider,
      x25519Dh: () => new Uint8Array(32),
      chacha20Poly1305Decrypt: () => {
        throw new Error("bad tag");
      },
    };
    expect(x25519Dh(secretA, expectedPubB, zeroDhProvider)).toBeNull();
    const failingCipher = new CipherState(new Uint8Array(32).fill(5), zeroDhProvider);
    expect(failingCipher.nonce()).toBe(0n);
    expect(() => failingCipher.decryptWithAd(new Uint8Array(0), new Uint8Array(24))).toThrow(NoiseError);
    expect(failingCipher.nonce()).toBe(0n);

    const encCallsBeforeReset = spies.chacha20Poly1305Encrypt.mock.calls.length;
    const pubCallsBeforeReset = spies.x25519PublicKey.mock.calls.length;
    resetConnectCryptoProvider();
    expect(getConnectCryptoProvider()).toBeNull();
    expect(toHex(x25519PublicKey(secretA))).toBe(toHex(expectedPubA));
    const fallbackCipher = new CipherState(new Uint8Array(32).fill(7));
    fallbackCipher.encryptWithAd(ad, pt);
    expect(spies.x25519PublicKey).toHaveBeenCalledTimes(pubCallsBeforeReset);
    expect(spies.chacha20Poly1305Encrypt).toHaveBeenCalledTimes(encCallsBeforeReset);
  });

  it("wires per-client SealedSessionClient (Noise_XX) with zstd, gzip, and streaming SSE against pure-JS server", async () => {
    const nowMs = 1_800_000_000_000;
    const relayDomain = "relay.example";
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const deviceKey = generateEd25519Key();
    const { provider, spies } = createSpiedProvider();

    const stateJson = JSON.stringify({ items: Array.from({ length: 80 }, (_, i) => ({ id: i, text: `Item ${i}` })) });
    const zstdBody = new Uint8Array(zstdCompressSync(utf8Encode(stateJson)));
    const gzipJson = JSON.stringify({ ok: true, data: "gzipped payload ".repeat(40) });
    const gzipBody = new Uint8Array(gzipSync(utf8Encode(gzipJson)));
    const seenAcceptEncodings: string[] = [];
    let sendSecondSseChunk: (() => void) | null = null;
    const secondSseReady = new Promise<void>((resolve) => {
      sendSecondSseChunk = resolve;
    });

    const server = wirePureJsServer({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain,
      nowMs,
      speaks: [SEALED_VERSION_XX],
      onHttp: async (reqText, stream) => {
        const match = /^accept-encoding:\s*(.+)$/im.exec(reqText);
        seenAcceptEncodings.push(match?.[1]?.trim() ?? "");
        const target = reqText.split(" ")[1] ?? "";
        if (target === "/api/zstd") {
          const head = `HTTP/1.1 200 OK\r\nETag: W/"z1"\r\nContent-Encoding: zstd\r\nContent-Length: ${zstdBody.length}\r\n\r\n`;
          await stream.write(concatBytes(utf8Encode(head), zstdBody));
          stream.closeWrite();
        } else if (target === "/api/gzip") {
          const head = `HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: ${gzipBody.length}\r\n\r\n`;
          await stream.write(concatBytes(utf8Encode(head), gzipBody));
          stream.closeWrite();
        } else if (target === "/api/live") {
          await stream.write(utf8Encode("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n"));
          const chunk1 = utf8Encode("data: first\n\n");
          await stream.write(concatBytes(utf8Encode(`${chunk1.length.toString(16)}\r\n`), chunk1, utf8Encode("\r\n")));
          await secondSseReady;
          const chunk2 = utf8Encode("data: second\n\n");
          await stream.write(concatBytes(utf8Encode(`${chunk2.length.toString(16)}\r\n`), chunk2, utf8Encode("\r\n0\r\n\r\n")));
          stream.closeWrite();
        }
      },
    });

    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs, undefined, null),
      pinnedKey: machineKey.publicKey,
      webSocketFactory: server.factory,
      webTransportFactory: null,
      cryptoProvider: provider,
      now: () => nowMs,
    });

    const zstdRes = await client.fetch("/api/zstd");
    expect(zstdRes.status).toBe(200);
    expect(zstdRes.headers.get("content-encoding")).toBeNull();
    expect(zstdRes.headers.get("content-length")).toBeNull();
    expect(zstdRes.headers.get("etag")).toBe('W/"z1"');
    expect(await zstdRes.text()).toBe(stateJson);

    const gzipRes = await client.fetch("/api/gzip");
    expect(gzipRes.status).toBe(200);
    expect(gzipRes.headers.get("content-encoding")).toBeNull();
    expect(gzipRes.headers.get("content-length")).toBeNull();
    expect(await gzipRes.text()).toBe(gzipJson);

    const sseRes = await client.fetch("/api/live", { headers: { Accept: "text/event-stream" } });
    const iter = sseRes.asyncIterable()[Symbol.asyncIterator]();
    const first = await iter.next();
    expect(first.done).toBe(false);
    if (first.done) throw new Error("Expected first SSE chunk");
    expect(utf8Decode(first.value)).toBe("data: first\n\n");
    sendSecondSseChunk!();
    const second = await iter.next();
    expect(second.done).toBe(false);
    if (second.done) throw new Error("Expected second SSE chunk");
    expect(utf8Decode(second.value)).toBe("data: second\n\n");
    const done = await iter.next();
    expect(done.done).toBe(true);

    expect(seenAcceptEncodings).toEqual(["zstd, gzip", "zstd, gzip", "zstd, gzip"]);
    expect(getConnectCryptoProvider()).toBeNull();
    expect(spies.chacha20Poly1305Encrypt).toHaveBeenCalled();
    expect(spies.chacha20Poly1305Decrypt).toHaveBeenCalled();
    expect(spies.x25519Dh).toHaveBeenCalled();
    expect(spies.x25519PublicKey).toHaveBeenCalled();
    expect(spies.sha256).toHaveBeenCalled();
    expect(spies.hmacSha256).toHaveBeenCalled();
    expect(spies.decompressZstd).toHaveBeenCalledTimes(1);
    expect(spies.decompressGzip).toHaveBeenCalledTimes(1);
    client.close();
  });

  it("wires module-level provider into Noise_IK 0-RTT SealedSessionClient interoperating with pure-JS server", async () => {
    const nowMs = 1_800_000_000_000;
    const relayDomain = "relay.example";
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const deviceKey = generateEd25519Key();
    const { provider, spies } = createSpiedProvider();
    setConnectCryptoProvider(provider);

    const payload = JSON.stringify({ mode: "ik-0rtt", values: Array.from({ length: 50 }, (_, i) => i) });
    const compressed = new Uint8Array(zstdCompressSync(utf8Encode(payload)));
    const seenHeaders: string[] = [];

    const server = wirePureJsServer({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain,
      nowMs,
      speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK],
      replayCache: new ReplayCache(),
      onHttp: async (reqText, stream) => {
        const match = /^accept-encoding:\s*(.+)$/im.exec(reqText);
        seenHeaders.push(match?.[1]?.trim() ?? "");
        const head = `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: zstd\r\nContent-Length: ${compressed.length}\r\n\r\n`;
        await stream.write(concatBytes(utf8Encode(head), compressed));
        stream.closeWrite();
      },
    });

    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs, undefined, null),
      pinnedKey: machineKey.publicKey,
      pinnedStaticKey: server.machineStatic.publicKey,
      listedVersions: [SEALED_VERSION_XX, SEALED_VERSION_IK],
      webSocketFactory: server.factory,
      webTransportFactory: null,
      now: () => nowMs,
    });

    const res = await client.fetch("/api/state");
    expect(res.status).toBe(200);
    expect(res.headers.get("content-encoding")).toBeNull();
    expect(res.headers.get("content-length")).toBeNull();
    expect(await res.json()).toEqual(JSON.parse(payload));
    expect(seenHeaders).toEqual(["zstd, gzip"]);

    expect(spies.chacha20Poly1305Encrypt).toHaveBeenCalled();
    expect(spies.chacha20Poly1305Decrypt).toHaveBeenCalled();
    expect(spies.x25519Dh).toHaveBeenCalled();
    expect(spies.x25519PublicKey).toHaveBeenCalled();
    expect(spies.sha256).toHaveBeenCalled();
    expect(spies.hmacSha256).toHaveBeenCalled();
    expect(spies.decompressZstd).toHaveBeenCalledTimes(1);
    client.close();
  });

  it("handles Accept-Encoding negotiation, chunked/empty/corrupt zstd, no-body, and streaming gzip fallback", async () => {
    expect(acceptingGzip().get("accept-encoding")).toBe("gzip");
    expect(acceptingGzip({ Range: "bytes=0-10" }).has("accept-encoding")).toBe(false);
    expect(acceptingGzip({ "Accept-Encoding": "identity" }).get("accept-encoding")).toBe("identity");

    const { provider: noZstdProvider } = createSpiedProvider({ withZstd: false });
    setConnectCryptoProvider(noZstdProvider);
    expect(acceptingGzip().get("accept-encoding")).toBe("gzip");

    const { provider, spies } = createSpiedProvider();
    setConnectCryptoProvider(provider);
    expect(acceptingGzip().get("accept-encoding")).toBe("zstd, gzip");
    expect(acceptingGzip(undefined, null).get("accept-encoding")).toBe("gzip");
    expect(acceptingGzip({ "Accept-Encoding": "gzip" }).get("accept-encoding")).toBe("gzip");
    expect(acceptingGzip({ Range: "bytes=0-4" }).has("accept-encoding")).toBe(false);

    // Chunked zstd response split across multiple chunks.
    const plainText = "Chunked zstd payload repeated across chunks. ".repeat(20);
    const zstdFrame = new Uint8Array(zstdCompressSync(utf8Encode(plainText)));
    const mid = Math.floor(zstdFrame.length / 2);
    const p1 = zstdFrame.subarray(0, mid);
    const p2 = zstdFrame.subarray(mid);
    const chunked = concatBytes(
      utf8Encode(`${p1.length.toString(16)}\r\n`),
      p1,
      utf8Encode(`\r\n${p2.length.toString(16)}\r\n`),
      p2,
      utf8Encode("\r\n0\r\n\r\n"),
    );
    const chunkedRes = await runHttpPair(async (_req, s) => {
      await s.write(utf8Encode("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Encoding: zstd\r\n\r\n"));
      await s.write(chunked);
      s.closeWrite();
    }, {});
    expect(chunkedRes.headers.get("content-encoding")).toBeNull();
    expect(await chunkedRes.text()).toBe(plainText);

    // Valid empty zstd frame decodes to zero bytes.
    const emptyZstd = new Uint8Array(zstdCompressSync(new Uint8Array(0)));
    const emptyRes = await runHttpPair(async (_req, s) => {
      const head = `HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nContent-Length: ${emptyZstd.length}\r\n\r\n`;
      await s.write(concatBytes(utf8Encode(head), emptyZstd));
      s.closeWrite();
    }, {});
    expect(await emptyRes.bytes()).toEqual(new Uint8Array(0));

    // Corrupt zstd frame rejected by node:zlib wraps cleanly in Http1Error.
    const corrupt = new Uint8Array([0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x05, 0x01, 0x00, 0x00, 0xff]);
    const corruptRes = await runHttpPair(async (_req, s) => {
      const head = `HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nContent-Length: ${corrupt.length}\r\n\r\n`;
      await s.write(concatBytes(utf8Encode(head), corrupt));
      s.closeWrite();
    }, {});
    await expect(corruptRes.text()).rejects.toThrow(Http1Error);

    // Empty wire body with Content-Encoding: zstd rejects cleanly with Http1Error.
    const emptyWireRes = await runHttpPair(async (_req, s) => {
      await s.write(utf8Encode("HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nContent-Length: 0\r\n\r\n"));
      s.closeWrite();
    }, {});
    await expect(emptyWireRes.bytes()).rejects.toThrow(Http1Error);

    // Provider error on a truncated zstd frame (as libzstd / fzstd raise) wraps cleanly in Http1Error.
    const truncated = zstdFrame.subarray(0, Math.max(1, Math.floor(zstdFrame.length / 2)));
    const truncProvider: ConnectCryptoProvider = {
      ...provider,
      decompressZstd: () => {
        throw new Error("unexpected EOF");
      },
    };
    const truncatedRes = await runHttpPair(
      async (_req, s) => {
        const head = `HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nContent-Length: ${truncated.length}\r\n\r\n`;
        await s.write(concatBytes(utf8Encode(head), truncated));
        s.closeWrite();
      },
      { cryptoProvider: truncProvider },
    );
    await expect(truncatedRes.text()).rejects.toThrow(Http1Error);

    // Content-Encoding: zstd without a decompressor rejects with Http1Error.
    await expect(
      runHttpPair(
        async (_req, s) => {
          const head = `HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nContent-Length: ${zstdFrame.length}\r\n\r\n`;
          await s.write(concatBytes(utf8Encode(head), zstdFrame));
          s.closeWrite();
        },
        { cryptoProvider: null },
      ),
    ).rejects.toThrow(Http1Error);

    // HEAD and 204 with Content-Encoding: zstd succeed even without a zstd decompressor.
    const headRes = await runHttpPair(
      async (_req, s) => {
        await s.write(utf8Encode("HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nContent-Length: 42\r\n\r\n"));
        s.closeWrite();
      },
      { method: "HEAD", cryptoProvider: null },
    );
    expect(headRes.status).toBe(200);
    expect(await headRes.bytes()).toEqual(new Uint8Array(0));
    expect(headRes.headers.get("content-encoding")).toBe("zstd");

    const noContentRes = await runHttpPair(
      async (_req, s) => {
        await s.write(utf8Encode("HTTP/1.1 204 No Content\r\nContent-Encoding: zstd\r\n\r\n"));
        s.closeWrite();
      },
      { cryptoProvider: null },
    );
    expect(noContentRes.status).toBe(204);
    expect(await noContentRes.bytes()).toEqual(new Uint8Array(0));

    // SSE with Content-Encoding: gzip streams via fflate rather than buffered provider.decompressGzip.
    const sseGz = new Uint8Array(gzipSync(utf8Encode("data: hello-sse\n\n")));
    const sseGzRes = await runHttpPair(async (_req, s) => {
      const head = `HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: gzip\r\nContent-Length: ${sseGz.length}\r\n\r\n`;
      await s.write(concatBytes(utf8Encode(head), sseGz));
      s.closeWrite();
    }, {});
    expect(await sseGzRes.text()).toBe("data: hello-sse\n\n");
    expect(spies.decompressGzip).not.toHaveBeenCalled();

    // When provider is unset, gzip still streams cleanly via fflate.
    resetConnectCryptoProvider();
    const fallbackGz = new Uint8Array(gzipSync(utf8Encode("pure-js gzip fallback")));
    const fallbackGzRes = await runHttpPair(async (_req, s) => {
      const head = `HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: ${fallbackGz.length}\r\n\r\n`;
      await s.write(concatBytes(utf8Encode(head), fallbackGz));
      s.closeWrite();
    }, {});
    expect(await fallbackGzRes.text()).toBe("pure-js gzip fallback");
  });

  it("decompresses X-OpenSecond-Zstd-Dict: v1 responses, strips dict headers, and fails cleanly when unsupported", async () => {
    const payload = JSON.stringify({ seq: 99, reset: false, hasMore: false, rooms: [{ id: 1, name: "Main" }] });
    const compressed = new Uint8Array(zstdCompressSync(utf8Encode(payload), withDict(SYNC_DICT_V1_BYTES)));
    const decompressZstdWithDict = vi.fn((data: Uint8Array, dict: Uint8Array) => new Uint8Array(zstdDecompressSync(data, withDict(dict))));
    const { provider } = createSpiedProvider();
    provider.decompressZstdWithDict = decompressZstdWithDict;
    setConnectCryptoProvider(provider);

    const res = await runHttpPair(async (_req, s) => {
      const head =
        `HTTP/1.1 200 OK\r\n` +
        `Content-Type: application/json\r\n` +
        `Content-Encoding: zstd\r\n` +
        `X-OpenSecond-Zstd-Dict: ${SYNC_DICT_V1_VERSION}\r\n` +
        `Content-Length: ${compressed.length}\r\n\r\n`;
      await s.write(concatBytes(utf8Encode(head), compressed));
      s.closeWrite();
    }, {});
    expect(res.status).toBe(200);
    expect(res.headers.get("content-encoding")).toBeNull();
    expect(res.headers.get("content-length")).toBeNull();
    expect(res.headers.get(SYNC_ZSTD_DICT_HEADER)).toBeNull();
    expect(await res.text()).toBe(payload);
    expect(decompressZstdWithDict).toHaveBeenCalledOnce();
    expect(decompressZstdWithDict).toHaveBeenCalledWith(compressed, SYNC_DICT_V1_BYTES);

    // Unknown dictionary version throws a clear Http1Error.
    await expect(
      runHttpPair(async (_req, s) => {
        const head = `HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nX-OpenSecond-Zstd-Dict: v2\r\nContent-Length: ${compressed.length}\r\n\r\n`;
        await s.write(concatBytes(utf8Encode(head), compressed));
        s.closeWrite();
      }, {}),
    ).rejects.toThrow(Http1Error);

    // Missing dict decompressor throws a clear Http1Error even when plain decompressZstd exists.
    const { provider: plainOnly } = createSpiedProvider({ withZstd: true });
    await expect(
      runHttpPair(
        async (_req, s) => {
          const head = `HTTP/1.1 200 OK\r\nContent-Encoding: zstd\r\nX-OpenSecond-Zstd-Dict: v1\r\nContent-Length: ${compressed.length}\r\n\r\n`;
          await s.write(concatBytes(utf8Encode(head), compressed));
          s.closeWrite();
        },
        { cryptoProvider: plainOnly },
      ),
    ).rejects.toThrow(/dictionary zstd decompressor/);
  });
});
