import {
  encodeBase64Url,
  encodeWtFrame,
  generateEd25519Key,
  generateStaticKey,
  machineIdOf,
  MachinePairing,
  MachineSession,
  SEALED_VERSION_IK,
  SEALED_VERSION_XX,
  SealedSessionClient,
  utf8Decode,
  utf8Encode,
  WT_FRAME_CONTROL,
  WT_FRAME_DATA,
  WtFrameDecoder,
  YamuxSession,
  codeHashOfTyped,
  type WebSocketLike,
} from "@opensecond/connect";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SecureStorage } from "@/api/auth";
import { createServerAddress } from "@/api/server";
import { createDeviceKeyStore } from "./deviceKey";
import { createMobileTransport } from "./mobileTransport";
import {
  createNativeQuicWebTransportFactory,
  decodeBase64ToBytes,
  getNativeQuicBridge,
  getNativeQuicWebTransportFactory,
  isNativeQuicAvailable,
  NATIVE_QUIC_ALPN,
  registerNativeQuicBridge,
  resetNativeQuicBridge,
  type NativeQuicBridge,
  type NativeQuicEventMap,
  type NativeQuicSubscription,
} from "./nativeQuic";
import { createRelayStore } from "./relayStore";

function createMemoryStorage(): SecureStorage {
  const map = new Map<string, string>();
  return {
    getItem: (k) => Promise.resolve(map.get(k) ?? null),
    setItem: (k, v) => {
      map.set(k, v);
      return Promise.resolve();
    },
    deleteItem: (k) => {
      map.delete(k);
      return Promise.resolve();
    },
  };
}

class MockNativeQuicBridge implements NativeQuicBridge {
  supported: boolean;
  openSessionCalls: { url: string; options?: unknown }[] = [];
  closedSessions: { sessionId: string; closeCode?: number; reason?: string }[] = [];
  closedStreams: { sessionId: string; streamId: string }[] = [];
  private listenerSeq = 0;
  private listeners = new Map<keyof NativeQuicEventMap, Map<number, (...args: never[]) => void>>();
  private streamSeq = 0;
  private sessionSeq = 0;
  onOpenSession?: (url: string, sessionId: string) => Promise<void> | void;
  onOpenStream?: (sessionId: string, streamId: string) => Promise<void> | void;
  onWriteStream?: (sessionId: string, streamId: string, data: Uint8Array) => Promise<void> | void;
  shouldThrowOnIsSupported = false;

  constructor(supported = true) {
    this.supported = supported;
  }

  isSupported(): boolean {
    if (this.shouldThrowOnIsSupported) {
      throw new Error("native check failed");
    }
    return this.supported;
  }

  getAlpnProtocols(): string[] {
    return [NATIVE_QUIC_ALPN];
  }

  async openSession(url: string, options?: unknown): Promise<string> {
    this.openSessionCalls.push({ url, options });
    const id = `sess-${++this.sessionSeq}`;
    if (this.onOpenSession) {
      await this.onOpenSession(url, id);
    }
    return id;
  }

  async openBidirectionalStream(sessionId: string): Promise<string> {
    const id = `stream-${++this.streamSeq}`;
    if (this.onOpenStream) {
      await this.onOpenStream(sessionId, id);
    }
    return id;
  }

  async writeStream(sessionId: string, streamId: string, data: Uint8Array): Promise<void> {
    if (this.onWriteStream) {
      await this.onWriteStream(sessionId, streamId, data);
    }
  }

  async closeStream(sessionId: string, streamId: string): Promise<void> {
    this.closedStreams.push({ sessionId, streamId });
  }

  async closeSession(sessionId: string, closeCode?: number, reason?: string): Promise<void> {
    this.closedSessions.push({ sessionId, closeCode, reason });
  }

  addListener<K extends keyof NativeQuicEventMap>(eventName: K, listener: NativeQuicEventMap[K]): NativeQuicSubscription {
    const id = ++this.listenerSeq;
    let map = this.listeners.get(eventName);
    if (!map) {
      map = new Map();
      this.listeners.set(eventName, map);
    }
    map.set(id, listener as (...args: never[]) => void);
    return {
      remove: () => {
        map?.delete(id);
      },
    };
  }

  emit<K extends keyof NativeQuicEventMap>(eventName: K, event: Parameters<NativeQuicEventMap[K]>[0]): void {
    const map = this.listeners.get(eventName);
    if (!map) return;
    for (const listener of Array.from(map.values())) {
      (listener as (payload: Parameters<NativeQuicEventMap[K]>[0]) => void)(event);
    }
  }

  listenerCount(): number {
    let total = 0;
    for (const map of this.listeners.values()) total += map.size;
    return total;
  }
}

function createSealedQuicRig(options: { pairingCode?: string; account?: { status: number; error?: string } } = {}) {
  const relayDomain = "relay.example.test";
  const nowMs = Date.now();
  const machineIdentity = generateEd25519Key();
  const machineId = machineIdOf(machineIdentity.publicKey);
  const deviceIdentity = generateEd25519Key();
  const deviceStatic = generateStaticKey(deviceIdentity.seed, "device", nowMs + 86_400_000);
  const bridge = new MockNativeQuicBridge(true);
  const streamHandlers = new Map<string, (data: Uint8Array) => Promise<void>>();
  const isPairing = options.pairingCode !== undefined || options.account !== undefined;

  bridge.onOpenStream = (sessionId, streamId) => {
    const decoder = new WtFrameDecoder();
    const machine = new MachineSession({
      staticKey: generateStaticKey(machineIdentity.seed, "machine", nowMs + 86_400_000),
      machineId,
      relayHost: relayDomain,
      speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK],
    });
    let pairing: MachinePairing | null = null;
    const emitBytes = (payload: Uint8Array) => {
      const frame = encodeWtFrame(WT_FRAME_DATA, payload);
      bridge.emit("onStreamData", {
        sessionId,
        streamId,
        dataBase64: Buffer.from(frame).toString("base64"),
      });
    };

    const yamux = new YamuxSession({
      side: "server",
      onOutput: (bytes) => {
        machine.send(bytes);
        const out = machine.takeOutput();
        if (out.length > 0) emitBytes(out);
      },
      onIncomingStream: (stream) => {
        const task = (async () => {
          const reqText = utf8Decode(await stream.readAll());
          const [head, body] = reqText.split("\r\n\r\n");
          const reqPath = (head ?? "").split(" ")[1] ?? "/";
          if (reqPath === "/api/auth/pair/sealed/start" && options.pairingCode) {
            const parsed = JSON.parse(body ?? "{}") as { shares: string[] };
            const shares = parsed.shares.map((s) => Uint8Array.from(Buffer.from(s, "base64url")));
            const res = MachinePairing.answer(
              machineId,
              machine.handshakeHash()!,
              [shares[0]!, shares[1]!, shares[2]!, shares[3]!],
              [codeHashOfTyped(options.pairingCode)],
            );
            pairing = res.pairing;
            const payload = JSON.stringify({
              ok: true,
              status: 200,
              shares: res.answer.shares.map(encodeBase64Url),
              confirms: res.answer.confirms.map(encodeBase64Url),
            });
            await stream.write(
              utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n${payload}`),
            );
            stream.closeWrite();
            return;
          }
          if (reqPath === "/api/auth/pair/sealed/finish" && pairing) {
            const parsed = JSON.parse(body ?? "{}") as { slot: number; confirm: string };
            const ok = pairing.verifyFinish(parsed.slot, Uint8Array.from(Buffer.from(parsed.confirm, "base64url")));
            expect(ok).toBe(true);
            const payload = JSON.stringify({
              ok: true,
              status: 200,
              access: "sealed-acc-quic",
              refresh: "sealed-ref-quic",
              device: 12,
              expires: new Date(nowMs + 3_600_000).toISOString(),
              machine: { id: machineId, publicKey: encodeBase64Url(machineIdentity.publicKey) },
            });
            await stream.write(
              utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n${payload}`),
            );
            stream.closeWrite();
            return;
          }
          if (reqPath === "/api/auth/pair/sealed/account" && options.account) {
            const payload =
              options.account.status === 200
                ? JSON.stringify({
                    device: {
                      ok: true,
                      status: 200,
                      access: "account-acc-quic",
                      refresh: "account-ref-quic",
                      device: 21,
                      expires: new Date(nowMs + 3_600_000).toISOString(),
                      machine: { id: machineId, publicKey: encodeBase64Url(machineIdentity.publicKey) },
                    },
                  })
                : JSON.stringify({ ok: false, status: options.account.status, error: options.account.error ?? "rejected" });
            await stream.write(
              utf8Encode(
                `HTTP/1.1 ${options.account.status} ${options.account.status === 200 ? "OK" : "Refused"}\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n${payload}`,
              ),
            );
            stream.closeWrite();
            return;
          }
          const payload = JSON.stringify({ ok: true, via: "quic", path: reqPath });
          await stream.write(
            utf8Encode(
              `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\nConnection: close\r\n\r\n${payload}`,
            ),
          );
          stream.closeWrite();
        })();
        task.catch(() => {});
      },
    });

    streamHandlers.set(streamId, async (chunk) => {
      for (const frame of decoder.push(chunk)) {
        if (frame.kind === WT_FRAME_CONTROL) continue;
        if (frame.kind === WT_FRAME_DATA) {
          await machine.receive(frame.payload, nowMs);
          while (true) {
            const ev = machine.pollEvent();
            if (!ev) break;
            if (ev.type === "hello") {
              machine.decide({ type: "accept", kind: isPairing ? "pairing" : "device" });
            } else if (ev.type === "data") {
              yamux.receive(ev.data);
            }
          }
          const out = machine.takeOutput();
          if (out.length > 0) emitBytes(out);
        }
      }
    });
  };

  bridge.onWriteStream = async (_sessionId, streamId, data) => {
    const handler = streamHandlers.get(streamId);
    if (handler) await handler(data);
  };

  const wsFactory = () => {
    const machine = new MachineSession({
      staticKey: generateStaticKey(machineIdentity.seed, "machine", nowMs + 86_400_000),
      machineId,
      relayHost: relayDomain,
      speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK],
    });
    let pairing: MachinePairing | null = null;
    const ws: WebSocketLike & { readyState: number } = {
      readyState: 0,
      binaryType: "arraybuffer",
      onopen: null,
      onmessage: null,
      onerror: null,
      onclose: null,
      send(data) {
        if (typeof data === "string") return;
        const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
        machine
          .receive(bytes, nowMs)
          .then(() => {
            while (true) {
              const ev = machine.pollEvent();
              if (!ev) break;
              if (ev.type === "hello") machine.decide({ type: "accept", kind: isPairing ? "pairing" : "device" });
              else if (ev.type === "data") yamux.receive(ev.data);
            }
            const out = machine.takeOutput();
            if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
          })
          .catch(() => {});
      },
      close() {
        ws.readyState = 3;
      },
    };
    const yamux = new YamuxSession({
      side: "server",
      onOutput: (bytes) => {
        machine.send(bytes);
        const out = machine.takeOutput();
        if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
      },
      onIncomingStream: (stream) => {
        const task = (async () => {
          const reqText = utf8Decode(await stream.readAll());
          const [head, body] = reqText.split("\r\n\r\n");
          const reqPath = (head ?? "").split(" ")[1] ?? "/";
          if (reqPath === "/api/auth/pair/sealed/start" && options.pairingCode) {
            const parsed = JSON.parse(body ?? "{}") as { shares: string[] };
            const shares = parsed.shares.map((s) => Uint8Array.from(Buffer.from(s, "base64url")));
            const res = MachinePairing.answer(
              machineId,
              machine.handshakeHash()!,
              [shares[0]!, shares[1]!, shares[2]!, shares[3]!],
              [codeHashOfTyped(options.pairingCode)],
            );
            pairing = res.pairing;
            const payload = JSON.stringify({
              ok: true,
              status: 200,
              shares: res.answer.shares.map(encodeBase64Url),
              confirms: res.answer.confirms.map(encodeBase64Url),
            });
            await stream.write(
              utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n${payload}`),
            );
            stream.closeWrite();
            return;
          }
          if (reqPath === "/api/auth/pair/sealed/finish" && pairing) {
            const parsed = JSON.parse(body ?? "{}") as { slot: number; confirm: string };
            const ok = pairing.verifyFinish(parsed.slot, Uint8Array.from(Buffer.from(parsed.confirm, "base64url")));
            expect(ok).toBe(true);
            const payload = JSON.stringify({
              ok: true,
              status: 200,
              access: "sealed-acc-ws",
              refresh: "sealed-ref-ws",
              device: 12,
              expires: new Date(nowMs + 3_600_000).toISOString(),
              machine: { id: machineId, publicKey: encodeBase64Url(machineIdentity.publicKey) },
            });
            await stream.write(
              utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n${payload}`),
            );
            stream.closeWrite();
            return;
          }
          const payload = JSON.stringify({ ok: true, via: "websocket", path: reqPath });
          await stream.write(
            utf8Encode(
              `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\nConnection: close\r\n\r\n${payload}`,
            ),
          );
          stream.closeWrite();
        })();
        task.catch(() => {});
      },
    });
    queueMicrotask(() => {
      ws.readyState = 1;
      ws.onopen?.({});
    });
    return ws;
  };

  return { relayDomain, nowMs, machineIdentity, machineId, deviceStatic, bridge, wsFactory };
}

describe("nativeQuic bridge and WebTransport adapter", () => {
  afterEach(() => {
    resetNativeQuicBridge();
    delete (globalThis as { expo?: unknown }).expo;
  });

  it("returns null cleanly in Node/Expo Go or when unsupported/throwing", () => {
    expect(getNativeQuicBridge()).toBeNull();
    expect(isNativeQuicAvailable()).toBe(false);
    expect(getNativeQuicWebTransportFactory()).toBeNull();

    const unsupported = new MockNativeQuicBridge(false);
    registerNativeQuicBridge(unsupported);
    expect(isNativeQuicAvailable()).toBe(false);
    expect(getNativeQuicWebTransportFactory()).toBeNull();

    const throwing = new MockNativeQuicBridge(true);
    throwing.shouldThrowOnIsSupported = true;
    registerNativeQuicBridge(throwing);
    expect(isNativeQuicAvailable()).toBe(false);
    expect(getNativeQuicWebTransportFactory()).toBeNull();
  });

  it("discovers globalThis.expo.modules.OpenSecondNativeQuic without importing Expo", () => {
    const bridge = new MockNativeQuicBridge(true);
    (globalThis as { expo?: { modules?: Record<string, unknown> } }).expo = {
      modules: { OpenSecondNativeQuic: bridge },
    };
    expect(getNativeQuicBridge()).toBe(bridge);
    expect(isNativeQuicAvailable()).toBe(true);
    expect(getNativeQuicWebTransportFactory()).not.toBeNull();
  });

  it("decodes base64 safely without Buffer/atob", () => {
    expect(decodeBase64ToBytes("")).toEqual(new Uint8Array(0));
    expect(utf8Decode(decodeBase64ToBytes(Buffer.from("opensecond-quic").toString("base64")))).toBe("opensecond-quic");
    expect(() => decodeBase64ToBytes("abc")).toThrow(/base64/);
    expect(() => decodeBase64ToBytes("ab!d")).toThrow(/base64/);
  });

  it("handles WebTransport stream lifecycle, locks, FIFO ordering, base64/Uint8Array chunks, and idempotent close", async () => {
    const bridge = new MockNativeQuicBridge(true);
    const written: Uint8Array[] = [];
    bridge.onWriteStream = (_s, _st, data) => {
      written.push(data);
    };

    const factory = createNativeQuicWebTransportFactory(bridge);
    const wt = factory("https://relay.example.test/v1/sealed/m1");
    await wt.ready;
    expect(bridge.openSessionCalls).toEqual([
      { url: "https://relay.example.test/v1/sealed/m1", options: { alpn: [NATIVE_QUIC_ALPN], enableMigration: true } },
    ]);

    const stream = await wt.createBidirectionalStream();
    const reader = stream.readable.getReader();
    expect(() => stream.readable.getReader()).toThrow(/locked/);
    const writer = stream.writable.getWriter();
    expect(() => stream.writable.getWriter()).toThrow(/locked/);

    await writer.write(new Uint8Array([1, 2]));
    await writer.write(new Uint8Array([3, 4]));
    expect(written).toEqual([new Uint8Array([1, 2]), new Uint8Array([3, 4])]);

    // Queue chunk before read and deliver another chunk while read is pending.
    bridge.emit("onStreamData", { sessionId: "sess-1", streamId: "stream-1", dataBase64: Buffer.from([10, 20]).toString("base64") });
    expect(await reader.read()).toEqual({ value: new Uint8Array([10, 20]), done: false });

    const pendingRead = reader.read();
    bridge.emit("onStreamData", { sessionId: "sess-1", streamId: "stream-1", data: new Uint8Array([30, 40]) });
    expect(await pendingRead).toEqual({ value: new Uint8Array([30, 40]), done: false });

    bridge.emit("onStreamClosed", { sessionId: "sess-1", streamId: "stream-1" });
    expect(await reader.read()).toEqual({ done: true });

    reader.releaseLock();
    writer.releaseLock();

    wt.close({ closeCode: 1000, reason: "done" });
    wt.close({ closeCode: 1001, reason: "duplicate" });
    expect(await wt.closed).toEqual({ closeCode: 1000, reason: "done" });
    expect(bridge.closedSessions).toHaveLength(2);
    expect(bridge.listenerCount()).toBe(0);
  });

  it("rejects non-https URLs and openSession failures cleanly without unhandled rejections", async () => {
    const bridge = new MockNativeQuicBridge(true);
    bridge.onOpenSession = () => {
      throw new Error("UDP blocked");
    };
    const factory = createNativeQuicWebTransportFactory(bridge);

    const insecure = factory("http://relay.example.test/v1/sealed/m1");
    await expect(insecure.ready).rejects.toThrow(/https:\/\//);
    expect((await insecure.closed)?.closeCode).toBe(1006);

    const failed = factory("https://relay.example.test/v1/sealed/m1");
    await expect(failed.ready).rejects.toThrow(/UDP blocked/);
    expect((await failed.closed)?.closeCode).toBe(1006);
    expect(bridge.listenerCount()).toBe(0);
  });

  it("drives SealedSessionClient and createMobileTransport over native QUIC without dialing WebSocket", async () => {
    const rig = createSealedQuicRig();
    const relayUrl = `wss://${rig.relayDomain}/v1/sealed/${rig.machineId}`;
    const wsSpy = vi.fn(rig.wsFactory);

    const directClient = new SealedSessionClient({
      relayUrl,
      getStaticKey: () => rig.deviceStatic,
      pinnedKey: rig.machineIdentity.publicKey,
      webTransportFactory: createNativeQuicWebTransportFactory(rig.bridge),
      webSocketFactory: wsSpy,
      now: () => rig.nowMs,
    });
    const directRes = await directClient.fetch("/api/health");
    expect(directRes.status).toBe(200);
    expect(await directRes.json()).toEqual({ ok: true, via: "quic", path: "/api/health" });
    expect(directClient.getTransportKind()).toBe("webtransport");
    expect(wsSpy).not.toHaveBeenCalled();
    directClient.close();

    // Verify RouteManager -> SealedSessionClient wiring inside createMobileTransport.
    const rig2 = createSealedQuicRig();
    registerNativeQuicBridge(rig2.bridge);
    const storage = createMemoryStorage();
    const relayStore = createRelayStore(storage, "test");
    await relayStore.saveRelayPin(
      rig2.machineId,
      rig2.machineIdentity.publicKey,
      `wss://${rig2.relayDomain}/v1/sealed/${rig2.machineId}`,
      [],
    );
    const serverAddress = createServerAddress(storage);
    await serverAddress.save(`https://${rig2.relayDomain}`);
    const transportWsSpy = vi.fn(rig2.wsFactory);

    const transport = createMobileTransport({
      serverAddress,
      nativeFetch: () => Promise.reject(new Error("direct offline")),
      nativeUploadFile: () => Promise.reject(new Error("direct offline")),
      deviceKeyStore: createDeviceKeyStore(storage),
      relayStore,
      webSocketFactory: transportWsSpy,
      now: () => rig2.nowMs,
    });
    const res = await transport.fetch(`https://${rig2.relayDomain}/api/sync?since=0`, { method: "GET" });
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ ok: true, via: "quic", path: "/api/sync?since=0" });
    expect(transportWsSpy).not.toHaveBeenCalled();
    await transport.reset();
  });

  it("falls back seamlessly to WebSocket in createMobileTransport when native QUIC fails or is unavailable", async () => {
    const rig = createSealedQuicRig();
    rig.bridge.onOpenSession = () => Promise.reject(new Error("QUIC handshake failed"));
    registerNativeQuicBridge(rig.bridge);

    const storage = createMemoryStorage();
    const relayStore = createRelayStore(storage, "fallback");
    await relayStore.saveRelayPin(rig.machineId, rig.machineIdentity.publicKey, `wss://${rig.relayDomain}/v1/sealed/${rig.machineId}`, []);
    const serverAddress = createServerAddress(storage);
    await serverAddress.save(`https://${rig.relayDomain}`);
    const wsSpy = vi.fn(rig.wsFactory);

    const transport = createMobileTransport({
      serverAddress,
      nativeFetch: () => Promise.reject(new Error("direct offline")),
      nativeUploadFile: () => Promise.reject(new Error("direct offline")),
      deviceKeyStore: createDeviceKeyStore(storage),
      relayStore,
      webSocketFactory: wsSpy,
      now: () => rig.nowMs,
    });
    const res = await transport.fetch(`https://${rig.relayDomain}/api/health`, { method: "GET" });
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ ok: true, via: "websocket", path: "/api/health" });
    expect(rig.bridge.openSessionCalls).toHaveLength(1);
    expect(wsSpy).toHaveBeenCalledTimes(1);
    await transport.reset();

    // Unavailable native bridge (null) goes straight to WebSocket.
    resetNativeQuicBridge();
    const storage2 = createMemoryStorage();
    const relayStore2 = createRelayStore(storage2, "fallback-2");
    await relayStore2.saveRelayPin(rig.machineId, rig.machineIdentity.publicKey, `wss://${rig.relayDomain}/v1/sealed/${rig.machineId}`, []);
    const serverAddress2 = createServerAddress(storage2);
    await serverAddress2.save(`https://${rig.relayDomain}`);
    const wsSpy2 = vi.fn(rig.wsFactory);
    const transport2 = createMobileTransport({
      serverAddress: serverAddress2,
      nativeFetch: () => Promise.reject(new Error("direct offline")),
      nativeUploadFile: () => Promise.reject(new Error("direct offline")),
      deviceKeyStore: createDeviceKeyStore(storage2),
      relayStore: relayStore2,
      webSocketFactory: wsSpy2,
      now: () => rig.nowMs,
    });
    const res2 = await transport2.fetch(`https://${rig.relayDomain}/api/health`, { method: "GET" });
    expect(res2.status).toBe(200);
    expect(await res2.json()).toEqual({ ok: true, via: "websocket", path: "/api/health" });
    expect(wsSpy2).toHaveBeenCalledTimes(1);
    await transport2.reset();
  });

  it("wires webTransportFactory into pairSealed and pairAccount with WebSocket fallback", async () => {
    const code = "1234-5678";
    const rig = createSealedQuicRig({ pairingCode: code });
    registerNativeQuicBridge(rig.bridge);

    const storage = createMemoryStorage();
    const relayStore = createRelayStore(storage, "pair");
    const serverAddress = createServerAddress(storage);
    const wsSpy = vi.fn(rig.wsFactory);
    const transport = createMobileTransport({
      serverAddress,
      nativeFetch: () => Promise.reject(new Error("direct offline")),
      nativeUploadFile: () => Promise.reject(new Error("direct offline")),
      deviceKeyStore: createDeviceKeyStore(storage),
      relayStore,
      webSocketFactory: wsSpy,
      now: () => rig.nowMs,
    });

    const paired = await transport.pairSealed({
      relayUrl: `wss://${rig.relayDomain}/v1/sealed/${rig.machineId}`,
      code,
      install: "inst-1",
      name: "Phone",
      model: "iPhone",
    });
    expect(paired.tokens).toMatchObject({ ok: true, access: "sealed-acc-quic" });
    expect(wsSpy).not.toHaveBeenCalled();

    // Account pairing uses native QUIC when available.
    const acctRig = createSealedQuicRig({ account: { status: 200 } });
    registerNativeQuicBridge(acctRig.bridge);
    const acctStorage = createMemoryStorage();
    const acctWsSpy = vi.fn(acctRig.wsFactory);
    const acctTransport = createMobileTransport({
      serverAddress: createServerAddress(acctStorage),
      nativeFetch: () => Promise.reject(new Error("direct offline")),
      nativeUploadFile: () => Promise.reject(new Error("direct offline")),
      deviceKeyStore: createDeviceKeyStore(acctStorage),
      relayStore: createRelayStore(acctStorage, "acct"),
      webSocketFactory: acctWsSpy,
      now: () => acctRig.nowMs,
    });
    const acctPaired = await acctTransport.pairAccount({
      relayUrl: `wss://${acctRig.relayDomain}/v1/sealed/${acctRig.machineId}`,
      machineId: acctRig.machineId,
      publicKey: encodeBase64Url(acctRig.machineIdentity.publicKey),
      accountToken: "acct-tok",
      install: "inst-2",
      name: "Phone",
      model: "iPhone",
    });
    expect(acctPaired.tokens).toMatchObject({ ok: true, access: "account-acc-quic" });
    expect(acctWsSpy).not.toHaveBeenCalled();

    // Fallback to WebSocket when QUIC fails during pairSealed.
    const fbRig = createSealedQuicRig({ pairingCode: code });
    fbRig.bridge.onOpenSession = () => Promise.reject(new Error("UDP blocked"));
    registerNativeQuicBridge(fbRig.bridge);
    const fbStorage = createMemoryStorage();
    const fbWsSpy = vi.fn(fbRig.wsFactory);
    const fbTransport = createMobileTransport({
      serverAddress: createServerAddress(fbStorage),
      nativeFetch: () => Promise.reject(new Error("direct offline")),
      nativeUploadFile: () => Promise.reject(new Error("direct offline")),
      deviceKeyStore: createDeviceKeyStore(fbStorage),
      relayStore: createRelayStore(fbStorage, "fb"),
      webSocketFactory: fbWsSpy,
      now: () => fbRig.nowMs,
    });
    const fbPaired = await fbTransport.pairSealed({
      relayUrl: `wss://${fbRig.relayDomain}/v1/sealed/${fbRig.machineId}`,
      code,
      install: "inst-3",
      name: "Phone",
      model: "iPhone",
    });
    expect(fbPaired.tokens).toMatchObject({ ok: true, access: "sealed-acc-ws" });
    expect(fbWsSpy).toHaveBeenCalledTimes(1);
    await transport.reset();
    await acctTransport.reset();
    await fbTransport.reset();
  });
});
