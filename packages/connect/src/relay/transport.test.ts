import { gzipSync } from "fflate/browser";
import { describe, expect, it, vi } from "vitest";
import { concatBytes, utf8Decode, utf8Encode } from "../bytes";
import { decodeBase64Url, encodeBase64Url } from "../encoding";
import { executeHttp1OverStream } from "../http1";
import { machineIdOf } from "../machineId";
import { MachineSession } from "../sealed/machine";
import { MachinePairing } from "../sealed/pairing";
import { encodeRefusal, SEALED_VERSION_IK, SEALED_VERSION_XX } from "../sealed/preamble";
import { CloseCode, decodeRelayTicket, type RelayTicket } from "../sealed/record";
import { isSafe0RttRequest, ReplayCache } from "../sealed/replay";
import { generateEd25519Key, generateStaticKey, signEd25519, staticKeyFromSecret } from "../signature";
import { codeHashOfTyped, relayTicketStatement } from "../statements";
import { YamuxSession, type YamuxStream } from "../yamux";
import {
  AccountPairError,
  MemoryTicketStore,
  PAIR_ACCOUNT_PATH,
  SealedSessionClient,
  type WebSocketFactory,
  type WebSocketLike,
} from "./transport";
import { encodeWtFrame, WT_FRAME_CONTROL, WT_FRAME_DATA, WtFrameDecoder } from "./webtransport";

class MockWebSocket implements WebSocketLike {
  binaryType = "arraybuffer";
  readyState = 0;
  onopen: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: { data: string | Uint8Array | ArrayBuffer }) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;
  onclose: ((ev: { code: number; reason?: string }) => void) | null = null;

  private readonly onClientSend: (ws: MockWebSocket, data: string | Uint8Array | ArrayBuffer) => void;
  private readonly onClientClose: (ws: MockWebSocket, code?: number, reason?: string) => void;

  constructor(
    onClientSend: (ws: MockWebSocket, data: string | Uint8Array | ArrayBuffer) => void,
    onClientClose: (ws: MockWebSocket, code?: number, reason?: string) => void,
  ) {
    this.onClientSend = onClientSend;
    this.onClientClose = onClientClose;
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
    this.onClientClose(this, code, reason);
    this.onclose?.({ code, reason });
  }

  deliverFromServer(data: string | Uint8Array): void {
    if (this.readyState !== 1) return;
    this.onmessage?.({ data });
  }
}

function makeTicket(machineSeed: Uint8Array, machineId: string, relayDomain: string, nowMs: number): RelayTicket {
  const id = new Uint8Array(16).fill(9);
  const expires = nowMs + 86_400_000;
  const sig = signEd25519(machineSeed, relayTicketStatement({ machineId, relayDomain, ticket: id, expiresMs: expires }));
  return { id, expires, signature: sig };
}

function wireMachineServer(options: {
  machineSeed: Uint8Array;
  machineId: string;
  relayDomain: string;
  nowMs: number;
  acceptKind?: "device" | "pairing";
  ticket?: RelayTicket | null;
  deferDecide?: boolean;
  dropPings?: boolean;
  onTextControl?: (text: string) => void;
  onEarlyData?: (bytes: Uint8Array) => void;
  onHttp?: (reqText: string, stream: YamuxStream, sessionInfo: { pairing: boolean }) => Promise<void>;
}) {
  const sockets: MockWebSocket[] = [];
  const ticketsSeen: string[] = [];
  const pendingDecides: (() => void)[] = [];
  let pingsSeen = 0;

  const factory = () => {
    const machineStatic = generateStaticKey(options.machineSeed, "machine", options.nowMs);
    const machine = new MachineSession({
      staticKey: machineStatic,
      machineId: options.machineId,
      relayHost: options.relayDomain,
      speaks: [1],
    });
    let decidedPairing = options.acceptKind === "pairing";
    let accepted = false;
    let firstFrame = true;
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
          const reqText = utf8Decode(req);
          if (options.onHttp) {
            await options.onHttp(reqText, stream, { pairing: decidedPairing });
          } else {
            const payload = utf8Encode(JSON.stringify({ ok: true, path: reqText.split(" ")[1] }));
            await stream.write(concatBytes(utf8Encode(`HTTP/1.1 200 OK\r\nContent-Length: ${payload.length}\r\n\r\n`), payload));
            stream.closeWrite();
          }
        })().catch(() => {
          stream.reset();
        });
      },
    });

    const decideNow = () => {
      decidedPairing = options.acceptKind === "pairing";
      machine.decide({
        type: "accept",
        kind: decidedPairing ? "pairing" : "device",
        ticket: options.ticket ?? null,
      });
      accepted = true;
      const out = machine.takeOutput();
      if (out.length > 0) ws.deliverFromServer(out);
      while (true) {
        const ev = machine.pollEvent();
        if (!ev) break;
        if (ev.type === "data") {
          options.onEarlyData?.(ev.data);
          yamux.receive(ev.data);
        }
      }
    };

    const ws = new MockWebSocket(
      (_sock, data) => {
        if (typeof data === "string") {
          options.onTextControl?.(data);
          if (firstFrame) {
            ticketsSeen.push(data);
            firstFrame = false;
          }
          return;
        }
        firstFrame = false;
        const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
        machine
          .receive(bytes, options.nowMs)
          .then(() => {
            if (options.dropPings) {
              const rawOut = machine.takeOutput();
              // Suppress pong outputs only once session is open so handshake succeeds.
              if (rawOut.length > 0 && !accepted) {
                ws.deliverFromServer(rawOut);
              } else if (rawOut.length > 0) {
                pingsSeen += 1;
              }
            } else {
              const hsOut = machine.takeOutput();
              if (hsOut.length > 0) ws.deliverFromServer(hsOut);
            }
            while (true) {
              const ev = machine.pollEvent();
              if (!ev) break;
              if (ev.type === "hello") {
                if (options.deferDecide) {
                  pendingDecides.push(decideNow);
                } else {
                  decideNow();
                }
              } else if (ev.type === "data") {
                yamux.receive(ev.data);
              }
            }
          })
          .catch(() => {});
      },
      () => {
        yamux.closeAll();
      },
    );
    sockets.push(ws);
    return ws;
  };

  return {
    factory,
    sockets,
    ticketsSeen,
    flushDecides: () => {
      while (pendingDecides.length > 0) pendingDecides.shift()!();
    },
    getPingsDropped: () => pingsSeen,
  };
}

describe("SealedSessionClient relay transport", () => {
  it("completes handshake, stores signed ticket, presents ticket on reconnect, and serves multiplexed HTTP", async () => {
    const nowMs = 1_795_561_073_000;
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const relayDomain = "relay.example";
    const ticket = makeTicket(machineKey.seed, machineId, relayDomain, nowMs);
    const ticketStore = new MemoryTicketStore();

    const server = wireMachineServer({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain,
      nowMs,
      ticket,
    });

    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      pinnedKey: machineKey.publicKey,
      ticketStore,
      webSocketFactory: server.factory,
      now: () => nowMs,
    });

    const res = await client.fetch("/api/status", { headers: { Authorization: "Bearer t1" } });
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ ok: true, path: "/api/status" });
    expect(ticketStore.get(machineId, relayDomain, nowMs)).not.toBeNull();
    expect(server.ticketsSeen.length).toBe(0);

    client.close();

    // Second client presents saved ticket as the first WebSocket text frame.
    const client2 = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      pinnedKey: machineKey.publicKey,
      ticketStore,
      webSocketFactory: server.factory,
      now: () => nowMs,
    });
    const res2 = await client2.fetch("/api/second");
    expect(res2.status).toBe(200);
    expect(server.ticketsSeen.length).toBe(1);
    const parsedTicket = JSON.parse(server.ticketsSeen[0]!) as { type?: string };
    expect(parsedTicket.type).toBe("ticket");
    client2.close();
  });

  it("asks the machine for gzip and reads the answer unzipped", async () => {
    const nowMs = 1_800_000_000_000;
    const key = generateEd25519Key();
    const machineId = machineIdOf(key.publicKey);
    const plain = JSON.stringify({ text: "The same words again and again. ".repeat(2_000) });
    const zipped = gzipSync(utf8Encode(plain));
    const asked: string[] = [];
    const server = wireMachineServer({
      machineSeed: key.seed,
      machineId,
      relayDomain: "relay.example",
      nowMs,
      onHttp: async (reqText, stream) => {
        const takesGzip = /^accept-encoding: .*gzip/im.test(reqText);
        asked.push(takesGzip ? "gzip" : "plain");
        const body = takesGzip ? zipped : utf8Encode(plain);
        const encoding = takesGzip ? "Content-Encoding: gzip\r\n" : "";
        await stream.write(concatBytes(utf8Encode(`HTTP/1.1 200 OK\r\n${encoding}Content-Length: ${body.length}\r\n\r\n`), body));
        stream.closeWrite();
      },
    });
    const client = new SealedSessionClient({
      relayUrl: `wss://relay.example/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(generateEd25519Key().seed, "device", nowMs),
      webSocketFactory: server.factory,
      now: () => nowMs,
    });
    expect(await (await client.fetch("/api/state")).text()).toBe(plain);
    const whole = await client.fetch("/api/state", { headers: { "Accept-Encoding": "identity" } });
    expect(await whole.text()).toBe(plain);
    expect(asked).toEqual(["gzip", "plain"]);
    client.close();
  });

  it("handles drain control message with seamless background handoff", async () => {
    const nowMs = 1_795_561_073_000;
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const server = wireMachineServer({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain: "relay.example",
      nowMs,
    });

    const client = new SealedSessionClient({
      relayUrl: `wss://relay.example/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      pinnedKey: machineKey.publicKey,
      webSocketFactory: server.factory,
      now: () => nowMs,
    });

    await client.connect();
    expect(server.sockets.length).toBe(1);
    server.sockets[0]!.deliverFromServer(JSON.stringify({ type: "drain", within: 0 }));

    await new Promise((r) => setTimeout(r, 20));
    expect(server.sockets.length).toBe(2);

    const res = await client.fetch("/api/after-drain");
    expect(res.status).toBe(200);
    client.close();
  });

  it("rejects pairing acceptance on normal device sessions (sessions.json rule 4)", async () => {
    const nowMs = 1_795_561_073_000;
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const server = wireMachineServer({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain: "relay.example",
      nowMs,
      acceptKind: "pairing",
    });

    const client = new SealedSessionClient({
      relayUrl: `wss://relay.example/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      pinnedKey: machineKey.publicKey,
      webSocketFactory: server.factory,
      now: () => nowMs,
    });

    await expect(client.connect()).rejects.toThrow(/Expected device session/);
    client.close();
  });

  it("tracks keepalive pongs and tears down a zombie link on pong timeout", async () => {
    vi.useFakeTimers();
    try {
      let nowMs = 1_795_561_073_000;
      const machineKey = generateEd25519Key();
      const deviceKey = generateEd25519Key();
      const machineId = machineIdOf(machineKey.publicKey);
      const statuses: boolean[] = [];
      const aliveServer = wireMachineServer({
        machineSeed: machineKey.seed,
        machineId,
        relayDomain: "relay.example",
        nowMs,
      });

      const aliveClient = new SealedSessionClient({
        relayUrl: `wss://relay.example/v1/sealed/${machineId}`,
        getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
        pinnedKey: machineKey.publicKey,
        webSocketFactory: aliveServer.factory,
        now: () => nowMs,
        keepaliveMs: 100,
        pongTimeoutMs: 50,
        onStatusChange: (connected) => statuses.push(connected),
      });

      await aliveClient.connect();
      const initialPong = aliveClient.getLastPongAt();
      expect(await aliveClient.probeLiveness(100)).toBe(true);
      nowMs += 120;
      await vi.advanceTimersByTimeAsync(120);
      expect(aliveClient.isConnected()).toBe(true);
      expect(aliveClient.getLastPongAt()).toBeGreaterThanOrEqual(initialPong);
      aliveClient.close();

      const zombieStatuses: boolean[] = [];
      const zombieServer = wireMachineServer({
        machineSeed: machineKey.seed,
        machineId,
        relayDomain: "relay.example",
        nowMs,
        dropPings: true,
      });
      const zombieClient = new SealedSessionClient({
        relayUrl: `wss://relay.example/v1/sealed/${machineId}`,
        getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
        pinnedKey: machineKey.publicKey,
        webSocketFactory: zombieServer.factory,
        now: () => nowMs,
        keepaliveMs: 100,
        pongTimeoutMs: 50,
        onStatusChange: (connected) => zombieStatuses.push(connected),
      });
      await zombieClient.connect();
      expect(zombieClient.isConnected()).toBe(true);
      nowMs += 110;
      await vi.advanceTimersByTimeAsync(110);
      expect(zombieClient.isConnected()).toBe(true);
      nowMs += 60;
      await vi.advanceTimersByTimeAsync(60);
      expect(zombieClient.isConnected()).toBe(false);
      expect(zombieStatuses).toContain(false);
      zombieClient.close();
    } finally {
      vi.useRealTimers();
    }
  });

  it("probeLiveness tears down a dead socket and starts immediate reconnect", async () => {
    const nowMs = 1_795_561_073_000;
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const server = wireMachineServer({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain: "relay.example",
      nowMs,
      dropPings: true,
    });
    const client = new SealedSessionClient({
      relayUrl: `wss://relay.example/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      pinnedKey: machineKey.publicKey,
      webSocketFactory: server.factory,
      now: () => nowMs,
    });
    await client.connect();
    expect(server.sockets).toHaveLength(1);
    const alive = await client.probeLiveness(40);
    expect(alive).toBe(false);
    expect(server.sockets[0]!.readyState).toBe(3);
    await new Promise((r) => setTimeout(r, 20));
    expect(server.sockets.length).toBeGreaterThanOrEqual(2);
    client.close();
  });

  it("sends HTTP requests in Noise XX EARLY_DATA before accept arrives and saves the ticket on accept", async () => {
    const nowMs = 1_795_561_073_000;
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const relayDomain = "relay.example";
    const ticket = makeTicket(machineKey.seed, machineId, relayDomain, nowMs);
    const ticketStore = new MemoryTicketStore();
    const earlyChunks: Uint8Array[] = [];

    const server = wireMachineServer({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain,
      nowMs,
      ticket,
      deferDecide: true,
      onEarlyData: (bytes) => earlyChunks.push(bytes),
    });

    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      pinnedKey: machineKey.publicKey,
      ticketStore,
      webSocketFactory: server.factory,
      now: () => nowMs,
    });

    // fetch() proceeds as soon as msg3 is sent, without blocking on server accept.
    const resPromise = client.fetch("/api/early");
    for (let i = 0; i < 50 && earlyChunks.length === 0; i++) {
      await new Promise((r) => setTimeout(r, 2));
    }
    expect(earlyChunks.length).toBe(0); // Not delivered until server decides accept.
    expect(client.isConnected()).toBe(true);

    // Server now accepts and replays buffered early data into yamux.
    server.flushDecides();
    const res = await resPromise;
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ ok: true, path: "/api/early" });
    expect(earlyChunks.length).toBeGreaterThan(0);
    expect(ticketStore.get(machineId, relayDomain, nowMs)).toEqual(ticket);
    client.close();
  });

  it("rejects in-flight early-data fetch cleanly if server accepts pairing instead of device", async () => {
    const nowMs = 1_795_561_073_000;
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const server = wireMachineServer({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain: "relay.example",
      nowMs,
      acceptKind: "pairing",
      deferDecide: true,
    });
    const client = new SealedSessionClient({
      relayUrl: `wss://relay.example/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      pinnedKey: machineKey.publicKey,
      webSocketFactory: server.factory,
      now: () => nowMs,
    });
    const resPromise = client.fetch("/api/early-rejected");
    await new Promise((r) => setTimeout(r, 20));
    server.flushDecides();
    await expect(resPromise).rejects.toThrow();
    expect(client.isConnected()).toBe(false);
    client.close();
  });

  it("completes 4-slot CPace sealed pairing end-to-end and saves ticket & pin", async () => {
    const nowMs = 1_795_561_073_000;
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const relayDomain = "relay.example";
    const ticket = makeTicket(machineKey.seed, machineId, relayDomain, nowMs);
    const pairingCode = "ABCD-EFGH";
    const ticketStore = new MemoryTicketStore();

    const factory = () => {
      const machineStatic = generateStaticKey(machineKey.seed, "machine", nowMs);
      const machine = new MachineSession({ staticKey: machineStatic, machineId, relayHost: relayDomain });
      let mp: MachinePairing | null = null;
      const yamux = new YamuxSession({
        side: "server",
        onOutput: (b) => {
          machine.send(b);
          const o = machine.takeOutput();
          if (o.length > 0) ws.deliverFromServer(o);
        },
        onIncomingStream: (stream) => {
          (async () => {
            const reqText = utf8Decode(await stream.readAll());
            const [head, body] = reqText.split("\r\n\r\n");
            const reqPath = head!.split(" ")[1];
            const json = JSON.parse(body!) as Record<string, unknown>;
            if (reqPath === "/api/auth/pair/sealed/start") {
              const shares = (json.shares as string[]).map((s) => {
                const dec = decodeBase64Url(s, 32);
                if (!dec.ok) throw new Error("bad share");
                return dec.bytes;
              });
              const res = MachinePairing.answer(
                machineId,
                machine.handshakeHash()!,
                [shares[0]!, shares[1]!, shares[2]!, shares[3]!],
                [codeHashOfTyped("QRST-UVWX"), codeHashOfTyped(pairingCode)],
              );
              mp = res.pairing;
              const resp = JSON.stringify({
                ok: true,
                status: 200,
                shares: res.answer.shares.map(encodeBase64Url),
                confirms: res.answer.confirms.map(encodeBase64Url),
              });
              await stream.write(
                utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${resp.length}\r\n\r\n${resp}`),
              );
              stream.closeWrite();
            } else if (reqPath === "/api/auth/pair/sealed/finish") {
              const confirmDec = decodeBase64Url(String(json.confirm), 32);
              if (!confirmDec.ok) throw new Error("bad confirm");
              expect(mp!.verifyFinish(Number(json.slot), confirmDec.bytes)).toBe(true);
              const resp = JSON.stringify({
                ok: true,
                status: 200,
                access: "acc-1",
                refresh: "ref-1",
                device: 7,
                expires: new Date(nowMs + 3_600_000).toISOString(),
                machine: { id: machineId, publicKey: encodeBase64Url(machineKey.publicKey) },
                ticket: {
                  id: encodeBase64Url(ticket.id),
                  expires: ticket.expires,
                  signature: encodeBase64Url(ticket.signature),
                },
              });
              await stream.write(
                utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${resp.length}\r\n\r\n${resp}`),
              );
              stream.closeWrite();
            }
          })().catch(() => {
            stream.reset();
          });
        },
      });
      const ws = new MockWebSocket(
        (_s, d) => {
          const bytes = typeof d === "string" ? utf8Encode(d) : d instanceof Uint8Array ? d : new Uint8Array(d);
          machine
            .receive(bytes, nowMs)
            .then(() => {
              const out = machine.takeOutput();
              if (out.length > 0) ws.deliverFromServer(out);
              while (true) {
                const ev = machine.pollEvent();
                if (!ev) break;
                if (ev.type === "hello") {
                  machine.decide({ type: "accept", kind: "pairing" });
                  const o = machine.takeOutput();
                  if (o.length > 0) ws.deliverFromServer(o);
                } else if (ev.type === "data") {
                  yamux.receive(ev.data);
                }
              }
            })
            .catch(() => {});
        },
        () => yamux.closeAll(),
      );
      return ws;
    };

    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      ticketStore,
      webSocketFactory: factory,
      now: () => nowMs,
    });

    const result = await client.pair({ code: "abcd efgh", install: "inst-1", name: "Phone", model: "mobile" });
    expect(result.tokens.access).toBe("acc-1");
    expect(result.machine.id).toBe(machineId);
    expect(ticketStore.get(machineId, relayDomain, nowMs)).toEqual(ticket);
    expect(encodeBase64Url(client.getPinnedKey()!)).toBe(encodeBase64Url(machineKey.publicKey));
    expect(CloseCode.Normal).toBe(0);
    expect(encodeRefusal([1]).length).toBe(7);
    expect(decodeRelayTicket).toBeDefined();
    expect(executeHttp1OverStream).toBeDefined();
    client.close();
  });
});

/** A machine that takes a pairing session and answers the account path with `answer`; it records what it was sent. */
function accountMachine(options: {
  machineSeed: Uint8Array;
  machineId: string;
  relayDomain: string;
  nowMs: number;
  answer: (body: Record<string, unknown>) => { status: number; body: string };
}) {
  const seen: { path: string; body: Record<string, unknown> }[] = [];
  const sockets: MockWebSocket[] = [];
  const factory = () => {
    const machineStatic = generateStaticKey(options.machineSeed, "machine", options.nowMs);
    const machine = new MachineSession({ staticKey: machineStatic, machineId: options.machineId, relayHost: options.relayDomain });
    const yamux = new YamuxSession({
      side: "server",
      onOutput: (b) => {
        machine.send(b);
        const o = machine.takeOutput();
        if (o.length > 0) ws.deliverFromServer(o);
      },
      onIncomingStream: (stream) => {
        (async () => {
          const reqText = utf8Decode(await stream.readAll());
          const [head, body] = reqText.split("\r\n\r\n");
          const path = head!.split(" ")[1]!;
          const json = body ? (JSON.parse(body) as Record<string, unknown>) : {};
          seen.push({ path, body: json });
          const reply = path === PAIR_ACCOUNT_PATH ? options.answer(json) : { status: 200, body: JSON.stringify({ ok: true }) };
          const text = reply.status === 200 ? "OK" : "Refused";
          const bytes = utf8Encode(reply.body);
          await stream.write(
            concatBytes(
              utf8Encode(`HTTP/1.1 ${reply.status} ${text}\r\nContent-Type: application/json\r\nContent-Length: ${bytes.length}\r\n\r\n`),
              bytes,
            ),
          );
          stream.closeWrite();
        })().catch(() => {
          stream.reset();
        });
      },
    });
    const ws = new MockWebSocket(
      (_s, d) => {
        const bytes = typeof d === "string" ? utf8Encode(d) : d instanceof Uint8Array ? d : new Uint8Array(d);
        machine
          .receive(bytes, options.nowMs)
          .then(() => {
            const out = machine.takeOutput();
            if (out.length > 0) ws.deliverFromServer(out);
            while (true) {
              const ev = machine.pollEvent();
              if (!ev) break;
              if (ev.type === "hello") {
                machine.decide({ type: "accept", kind: "pairing" });
                const o = machine.takeOutput();
                if (o.length > 0) ws.deliverFromServer(o);
              } else if (ev.type === "data") {
                yamux.receive(ev.data);
              }
            }
          })
          .catch(() => {});
      },
      () => yamux.closeAll(),
    );
    sockets.push(ws);
    return ws;
  };
  return { factory, seen, sockets };
}

describe("SealedSessionClient account pairing", () => {
  const nowMs = 1_795_561_073_000;
  const relayDomain = "relay.example";

  function setup(
    answer: (
      body: Record<string, unknown>,
      machine: { id: string; publicKey: string; ticket: RelayTicket },
    ) => {
      status: number;
      body: string;
    },
  ) {
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const ticket = makeTicket(machineKey.seed, machineId, relayDomain, nowMs);
    const ticketStore = new MemoryTicketStore();
    const server = accountMachine({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain,
      nowMs,
      answer: (body) => answer(body, { id: machineId, publicKey: encodeBase64Url(machineKey.publicKey), ticket }),
    });
    const pinned: Uint8Array[] = [];
    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      pinnedKey: machineKey.publicKey,
      ticketStore,
      webSocketFactory: server.factory,
      now: () => nowMs,
      onPinnedKey: (key) => pinned.push(key),
    });
    return { client, server, machineId, machineKey, ticket, ticketStore, pinned };
  }

  function grant(machine: { id: string; publicKey: string; ticket: RelayTicket }): string {
    return JSON.stringify({
      device: {
        ok: true,
        status: 200,
        access: "acc-account",
        refresh: "ref-account",
        device: 11,
        expires: new Date(nowMs + 3_600_000).toISOString(),
        machine: { id: machine.id, publicKey: machine.publicKey },
        ticket: {
          id: encodeBase64Url(machine.ticket.id),
          expires: machine.ticket.expires,
          signature: encodeBase64Url(machine.ticket.signature),
        },
      },
    });
  }

  it("pairs with the account token and no code or runner, keeping the ticket and the session", async () => {
    const { client, server, machineId, machineKey, ticket, ticketStore, pinned } = setup((_body, machine) => ({
      status: 200,
      body: grant(machine),
    }));
    const result = await client.pairWithAccount({ accountToken: "fresh-token", install: "inst-1", name: "Phone", model: "ios" });
    expect(result.tokens.access).toBe("acc-account");
    expect(result.tokens.refresh).toBe("ref-account");
    expect(result.machine).toEqual({ id: machineId, publicKey: encodeBase64Url(machineKey.publicKey) });
    expect(encodeBase64Url(result.machineKeyBytes)).toBe(encodeBase64Url(machineKey.publicKey));
    expect(result.ticket).toEqual(ticket);
    expect(ticketStore.get(machineId, relayDomain, nowMs)).toEqual(ticket);
    expect(pinned).toHaveLength(1);
    expect(server.seen[0]).toEqual({
      path: PAIR_ACCOUNT_PATH,
      body: { accountToken: "fresh-token", install: "inst-1", name: "Phone", model: "ios" },
    });
    expect("runner" in server.seen[0]!.body).toBe(false);
    // The pairing session became this client's session: the next request goes inside it, with no new socket.
    expect(client.isConnected()).toBe(true);
    const res = await client.fetch("/api/auth/status");
    expect(res.status).toBe(200);
    expect(server.seen[1]?.path).toBe("/api/auth/status");
    expect(server.sockets).toHaveLength(1);
    client.close();
  });

  it.each([
    [401, "Your account sign-in has expired. Sign in again, then connect.", false],
    [403, "This Home belongs to another account.", true],
    [404, "This computer isn't linked to an account, so it can't be joined that way.", true],
    [503, "Your account can't be checked right now. Try again in a minute.", false],
  ])("turns a %i into an AccountPairError with the Home's sentence", async (status, error, wantsCode) => {
    const { client, ticketStore, machineId, pinned } = setup(() => ({
      status,
      body: JSON.stringify({ ok: false, status, error }),
    }));
    const failure = await client
      .pairWithAccount({ accountToken: "t", install: "", name: "Phone", model: "ios" })
      .then(() => null)
      .catch((err: unknown) => err);
    expect(failure).toBeInstanceOf(AccountPairError);
    expect((failure as AccountPairError).status).toBe(status);
    expect((failure as AccountPairError).message).toBe(error);
    expect((failure as AccountPairError).wantsCode).toBe(wantsCode);
    expect(ticketStore.get(machineId, relayDomain, nowMs)).toBeNull();
    expect(pinned).toHaveLength(0);
    expect(client.isConnected()).toBe(false);
    client.close();
  });

  it("keeps the status of a refusal with no JSON body, as an older Home answers", async () => {
    const { client } = setup(() => ({ status: 404, body: "" }));
    const failure = (await client
      .pairWithAccount({ accountToken: "t", install: "", name: "Phone", model: "ios" })
      .catch((err: unknown) => err)) as AccountPairError;
    expect(failure).toBeInstanceOf(AccountPairError);
    expect(failure.status).toBe(404);
    expect(failure.wantsCode).toBe(true);
    client.close();
  });

  it("refuses an answer whose machine isn't the session's", async () => {
    const other = generateEd25519Key();
    const { client, ticketStore, machineId, pinned } = setup((_body, machine) => ({
      status: 200,
      body: grant({ ...machine, publicKey: encodeBase64Url(other.publicKey) }),
    }));
    await expect(client.pairWithAccount({ accountToken: "t", install: "", name: "Phone", model: "ios" })).rejects.toThrow(
      /did not match session key/,
    );
    expect(ticketStore.get(machineId, relayDomain, nowMs)).toBeNull();
    expect(pinned).toHaveLength(0);
    expect(client.isConnected()).toBe(false);
    client.close();
  });

  it("refuses an answer for another machine id", async () => {
    const { client } = setup((_body, machine) => ({
      status: 200,
      body: grant({ ...machine, id: machineIdOf(generateEd25519Key().publicKey) }),
    }));
    await expect(client.pairWithAccount({ accountToken: "t", install: "", name: "Phone", model: "ios" })).rejects.toThrow(
      /did not match session key/,
    );
    client.close();
  });
});

describe("Wave 3B: Noise_IK 0-RTT, 425 retry, and WebTransport fallback", () => {
  const relayDomain = "relay.example";
  const nowMs = 1_795_561_073_000;

  function makeIkRig(options?: {
    speaks?: number[];
    return425Once?: boolean;
    staticKeySeed?: Uint8Array;
    onEarlyData?: (raw: Uint8Array, rejected: string | null) => void;
    onRequest?: (method: string, path: string, wasEarly: boolean) => { status: number; body: string };
  }) {
    const machineIdentity = generateEd25519Key();
    const machineId = machineIdOf(machineIdentity.publicKey);
    const machineStaticSecret = options?.staticKeySeed ?? new Uint8Array(32).fill(0x41);
    const machineStatic = staticKeyFromSecret(machineIdentity.seed, "machine", machineStaticSecret, nowMs + 86_400_000);
    const deviceIdentity = generateEd25519Key();
    const deviceStatic = staticKeyFromSecret(deviceIdentity.seed, "device", new Uint8Array(32).fill(0x52), nowMs + 86_400_000);
    const replayCache = new ReplayCache();
    const offeredVersions: number[] = [];
    const requestsSeen: { method: string; path: string; wasEarly: boolean }[] = [];
    let sent425 = false;

    const handleHttp = (stream: YamuxStream, wasEarly: boolean) => {
      const task = (async () => {
        const chunks: Uint8Array[] = [];
        while (true) {
          const chunk = await stream.read();
          if (!chunk) break;
          chunks.push(chunk);
        }
        const raw = new TextDecoder().decode(concatBytes(...chunks));
        const firstLine = raw.split("\r\n")[0] ?? "GET / HTTP/1.1";
        const [method = "GET", reqPath = "/"] = firstLine.split(" ");
        requestsSeen.push({ method, path: reqPath, wasEarly });
        let reply: { status: number; body: string };
        if (options?.return425Once && wasEarly && !sent425) {
          sent425 = true;
          reply = { status: 425, body: JSON.stringify({ error: "too early" }) };
        } else if (options?.onRequest) {
          reply = options.onRequest(method, reqPath, wasEarly);
        } else {
          reply = { status: 200, body: JSON.stringify({ ok: true, method, path: reqPath, wasEarly }) };
        }
        const bodyBytes = utf8Encode(reply.body);
        const head = utf8Encode(
          `HTTP/1.1 ${reply.status} ${reply.status === 425 ? "Too Early" : "OK"}\r\nContent-Type: application/json\r\nContent-Length: ${bodyBytes.length}\r\nConnection: close\r\n\r\n`,
        );
        await stream.write(concatBytes(head, bodyBytes));
        stream.closeWrite();
      })();
      task.catch(() => {});
    };

    const wsFactory: WebSocketFactory = () => {
      let earlyStreamIds = new Set<number>();
      let accepted = false;
      const machine = new MachineSession({
        staticKey: machineStatic,
        machineId,
        relayHost: relayDomain,
        speaks: options?.speaks ?? [SEALED_VERSION_XX, SEALED_VERSION_IK],
        replayCache,
      });
      const ws: WebSocketLike = {
        binaryType: "arraybuffer",
        readyState: 0,
        onopen: null,
        onmessage: null,
        onerror: null,
        onclose: null,
        send(data) {
          if (typeof data === "string") return;
          const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
          if (bytes.length >= 5 && bytes[0] === 0x65 && bytes[1] === 0x6d) offeredVersions.push(bytes[4]!);
          const task = (async () => {
            try {
              await machine.receive(bytes, nowMs);
            } catch {
              const out = machine.takeOutput();
              if (out.length > 0) ws.onmessage?.({ data: out });
              (ws as { readyState: number }).readyState = 3;
              ws.onclose?.({ code: 4499, reason: "reason=reset" });
              return;
            }
            while (true) {
              const ev = machine.pollEvent();
              if (!ev) break;
              if (ev.type === "declined") {
                const out = machine.takeOutput();
                if (out.length > 0) ws.onmessage?.({ data: out });
                (ws as { readyState: number }).readyState = 3;
                ws.onclose?.({ code: 1000, reason: "declined" });
                return;
              }
              if (ev.type === "hello") {
                machine.decide({ type: "accept", kind: "device" });
                accepted = true;
              } else if (ev.type === "early_data_0rtt") {
                options?.onEarlyData?.(ev.data, ev.rejected);
                earlyStreamIds = new Set([1]);
                yamux.receive(ev.data);
              } else if (ev.type === "data") {
                yamux.receive(ev.data);
              }
            }
            const out = machine.takeOutput();
            if (out.length > 0) ws.onmessage?.({ data: out });
          })();
          task.catch(() => {});
        },
        close(code = 1000, reason = "") {
          if (ws.readyState === 3) return;
          (ws as { readyState: number }).readyState = 3;
          ws.onclose?.({ code, reason });
        },
      };
      const yamux = new YamuxSession({
        side: "server",
        onOutput: (bytes) => {
          machine.send(bytes);
          const out = machine.takeOutput();
          if (out.length > 0) ws.onmessage?.({ data: out });
        },
        onIncomingStream: (stream) => {
          const isEarly = earlyStreamIds.has(stream.id);
          if (isEarly) earlyStreamIds.delete(stream.id);
          handleHttp(stream, isEarly || !accepted);
        },
      });
      queueMicrotask(() => {
        (ws as { readyState: number }).readyState = 1;
        ws.onopen?.({});
      });
      return ws;
    };

    return { machineIdentity, machineId, machineStatic, deviceStatic, offeredVersions, requestsSeen, wsFactory };
  }

  it("sends allowlisted GET /api/sync in Noise_IK 0-RTT Flight 1 and rejects mutations from 0-RTT", async () => {
    expect(isSafe0RttRequest("GET", "/api/sync?since=0")).toBe(true);
    expect(isSafe0RttRequest("GET", "/api/history?room=1")).toBe(true);
    expect(isSafe0RttRequest("GET", "/api/state")).toBe(true);
    expect(isSafe0RttRequest("GET", "/api/health")).toBe(true);
    expect(isSafe0RttRequest("POST", "/api/talk")).toBe(false);
    expect(isSafe0RttRequest("PUT", "/api/state")).toBe(false);
    expect(isSafe0RttRequest("DELETE", "/api/sync")).toBe(false);

    let earlySeen = 0;
    const rig = makeIkRig({
      onEarlyData: () => {
        earlySeen += 1;
      },
    });
    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${rig.machineId}`,
      getStaticKey: () => rig.deviceStatic,
      pinnedKey: rig.machineIdentity.publicKey,
      pinnedStaticKey: rig.machineStatic.publicKey,
      webSocketFactory: rig.wsFactory,
      webTransportFactory: null,
      now: () => nowMs,
    });
    const res = await client.fetch("/api/sync?since=0");
    expect(res.status).toBe(200);
    const body = (await res.json()) as { ok: boolean; wasEarly: boolean };
    expect(body.ok).toBe(true);
    expect(body.wasEarly).toBe(true);
    expect(earlySeen).toBe(1);
    expect(rig.offeredVersions).toEqual([SEALED_VERSION_IK]);
    client.close();

    // Mutating POST /api/talk must NEVER ride in Flight 1 early data.
    let mutationEarlySeen = 0;
    const rig2 = makeIkRig({
      onEarlyData: () => {
        mutationEarlySeen += 1;
      },
    });
    const client2 = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${rig2.machineId}`,
      getStaticKey: () => rig2.deviceStatic,
      pinnedKey: rig2.machineIdentity.publicKey,
      pinnedStaticKey: rig2.machineStatic.publicKey,
      webSocketFactory: rig2.wsFactory,
      webTransportFactory: null,
      now: () => nowMs,
    });
    const postRes = await client2.fetch("/api/talk", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ text: "hello" }),
    });
    expect(postRes.status).toBe(200);
    expect(mutationEarlySeen).toBe(0);
    expect(rig2.requestsSeen[0]?.wasEarly).toBe(false);
    client2.close();
  });

  it("retries a 425 Too Early 0-RTT response automatically at 1-RTT", async () => {
    const rig = makeIkRig({ return425Once: true });
    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${rig.machineId}`,
      getStaticKey: () => rig.deviceStatic,
      pinnedKey: rig.machineIdentity.publicKey,
      pinnedStaticKey: rig.machineStatic.publicKey,
      webSocketFactory: rig.wsFactory,
      webTransportFactory: null,
      now: () => nowMs,
    });
    const controller = new AbortController();
    const removed: string[] = [];
    const origRemove = controller.signal.removeEventListener.bind(controller.signal);
    controller.signal.removeEventListener = ((
      type: string,
      listener: EventListenerOrEventListenerObject,
      options?: EventListenerOptions | boolean,
    ) => {
      removed.push(type);
      origRemove(type, listener, options);
    }) as typeof controller.signal.removeEventListener;
    const res = await client.fetch("/api/state", { signal: controller.signal });
    expect(res.status).toBe(200);
    const body = (await res.json()) as { wasEarly: boolean };
    expect(body.wasEarly).toBe(false);
    expect(rig.requestsSeen.length).toBe(2);
    expect(rig.requestsSeen[0]?.wasEarly).toBe(true);
    expect(rig.requestsSeen[1]?.wasEarly).toBe(false);
    expect(removed).toContain("abort");
    client.close();
  });

  it("falls back cleanly from Noise_IK to Noise_XX on v1-only peers and rotated static keys", async () => {
    const v1Rig = makeIkRig({ speaks: [SEALED_VERSION_XX] });
    const v1Client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${v1Rig.machineId}`,
      getStaticKey: () => v1Rig.deviceStatic,
      pinnedKey: v1Rig.machineIdentity.publicKey,
      pinnedStaticKey: v1Rig.machineStatic.publicKey,
      webSocketFactory: v1Rig.wsFactory,
      webTransportFactory: null,
      now: () => nowMs,
    });
    const r1 = await v1Client.fetch("/api/health");
    expect(r1.status).toBe(200);
    expect(v1Rig.offeredVersions).toEqual([SEALED_VERSION_IK, SEALED_VERSION_XX]);
    v1Client.close();

    const rotatedRig = makeIkRig({ speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK] });
    const rotatedClient = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${rotatedRig.machineId}`,
      getStaticKey: () => rotatedRig.deviceStatic,
      pinnedKey: rotatedRig.machineIdentity.publicKey,
      pinnedStaticKey: new Uint8Array(32).fill(0x99),
      listedVersions: [SEALED_VERSION_XX, SEALED_VERSION_IK],
      webSocketFactory: rotatedRig.wsFactory,
      webTransportFactory: null,
      now: () => nowMs,
    });
    const r2 = await rotatedClient.fetch("/api/health");
    expect(r2.status).toBe(200);
    expect(rotatedRig.offeredVersions).toEqual([SEALED_VERSION_IK, SEALED_VERSION_XX]);
    expect(rotatedClient.getPinnedStaticKey()).toEqual(rotatedRig.machineStatic.publicKey);
    rotatedClient.close();
  });

  it("negotiates WebTransport with independent RPC/SSE streams and falls back to WebSocket on error or Hermes", async () => {
    const rig = makeIkRig();
    let wtStreamsOpened = 0;

    const makeStreamPair = () => {
      const decoder = new WtFrameDecoder();
      let serverController: ReadableStreamDefaultController<Uint8Array> | null = null;
      const clientReadable = new ReadableStream<Uint8Array>({
        start(ctrl) {
          serverController = ctrl;
        },
      });
      const machine = new MachineSession({
        staticKey: rig.machineStatic,
        machineId: rig.machineId,
        relayHost: relayDomain,
        speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK],
      });
      const yamux = new YamuxSession({
        side: "server",
        onOutput: (bytes) => {
          machine.send(bytes);
          const out = machine.takeOutput();
          if (out.length > 0) serverController?.enqueue(encodeWtFrame(WT_FRAME_DATA, out));
        },
        onIncomingStream: (stream) => {
          const task = (async () => {
            const chunks: Uint8Array[] = [];
            while (true) {
              const c = await stream.read();
              if (!c) break;
              chunks.push(c);
            }
            const reqText = new TextDecoder().decode(concatBytes(...chunks));
            const target = reqText.split(" ")[1] ?? "/";
            const body = utf8Encode(JSON.stringify({ stream: wtStreamsOpened, target }));
            const head = utf8Encode(
              `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n`,
            );
            await stream.write(concatBytes(head, body));
            stream.closeWrite();
          })();
          task.catch(() => {});
        },
      });

      const writable = new WritableStream<Uint8Array>({
        async write(chunk) {
          for (const frame of decoder.push(chunk)) {
            if (frame.kind === WT_FRAME_CONTROL) continue;
            if (frame.kind === WT_FRAME_DATA) {
              await machine.receive(frame.payload, nowMs);
              while (true) {
                const ev = machine.pollEvent();
                if (!ev) break;
                if (ev.type === "hello") machine.decide({ type: "accept", kind: "device" });
                else if (ev.type === "data") yamux.receive(ev.data);
              }
              const out = machine.takeOutput();
              if (out.length > 0) serverController?.enqueue(encodeWtFrame(WT_FRAME_DATA, out));
            }
          }
        },
      });
      return { readable: clientReadable, writable };
    };

    const wtClient = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${rig.machineId}`,
      getStaticKey: () => rig.deviceStatic,
      pinnedKey: rig.machineIdentity.publicKey,
      webTransportFactory: () => ({
        ready: Promise.resolve(),
        closed: new Promise(() => {}),
        createBidirectionalStream: () => {
          wtStreamsOpened += 1;
          return Promise.resolve(makeStreamPair());
        },
        close: () => {},
      }),
      webSocketFactory: () => {
        throw new Error("should not fall back to WS when WT works");
      },
      now: () => nowMs,
    });
    const rpcRes = await wtClient.fetch("/api/state");
    expect(rpcRes.status).toBe(200);
    const sseRes = await wtClient.fetch("/api/live?v=5&scope=home", { headers: { Accept: "text/event-stream" } });
    expect(sseRes.status).toBe(200);
    expect(wtClient.getTransportKind()).toBe("webtransport");
    expect(wtStreamsOpened).toBe(2);
    wtClient.close();

    // WebTransport failure degrades seamlessly to HTTP/1.1 WebSocket.
    const fbRig = makeIkRig();
    const kinds: string[] = [];
    const fbClient = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${fbRig.machineId}`,
      getStaticKey: () => fbRig.deviceStatic,
      pinnedKey: fbRig.machineIdentity.publicKey,
      webTransportFactory: () => ({
        ready: Promise.reject(new Error("UDP blocked")),
        closed: Promise.resolve(),
        createBidirectionalStream: () => Promise.reject(new Error("UDP blocked")),
        close: () => {},
      }),
      webSocketFactory: fbRig.wsFactory,
      onTransportKind: (k) => kinds.push(k),
      now: () => nowMs,
    });
    const fbRes = await fbClient.fetch("/api/health");
    expect(fbRes.status).toBe(200);
    expect(kinds).toEqual(["websocket"]);
    expect(fbClient.getTransportKind()).toBe("websocket");
    fbClient.close();

    // Missing globalThis.WebTransport (Hermes runtime) uses WebSocket directly.
    const hermesRig = makeIkRig();
    const hermesClient = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${hermesRig.machineId}`,
      getStaticKey: () => hermesRig.deviceStatic,
      pinnedKey: hermesRig.machineIdentity.publicKey,
      webSocketFactory: hermesRig.wsFactory,
      now: () => nowMs,
    });
    const hermesRes = await hermesClient.fetch("/api/health");
    expect(hermesRes.status).toBe(200);
    expect(hermesClient.getTransportKind()).toBe("websocket");
    hermesClient.close();
  });

  it("clears stale static key and falls back to Noise_XX even after a previous Noise_IK session on the same client", async () => {
    let activeSeed = new Uint8Array(32).fill(0x41);
    const machineIdentity = generateEd25519Key();
    const machineId = machineIdOf(machineIdentity.publicKey);
    const deviceIdentity = generateEd25519Key();
    const deviceStatic = staticKeyFromSecret(deviceIdentity.seed, "device", new Uint8Array(32).fill(0x52), nowMs + 86_400_000);
    const replayCache = new ReplayCache();
    const offeredVersions: number[] = [];
    const clearedCalls: number[] = [];
    const learnedKeys: Uint8Array[] = [];

    const firstStatic = staticKeyFromSecret(machineIdentity.seed, "machine", activeSeed, nowMs + 86_400_000);

    const wsFactory: WebSocketFactory = () => {
      const currentStatic = staticKeyFromSecret(machineIdentity.seed, "machine", activeSeed, nowMs + 86_400_000);
      const machine = new MachineSession({
        staticKey: currentStatic,
        machineId,
        relayHost: relayDomain,
        speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK],
        replayCache,
      });
      const yamux = new YamuxSession({
        side: "server",
        onOutput: (bytes) => {
          machine.send(bytes);
          const out = machine.takeOutput();
          if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
        },
        onIncomingStream: (stream) => {
          (async () => {
            await stream.readAll();
            const body = utf8Encode('{"ok":true}');
            await stream.write(
              utf8Encode(
                `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n`,
              ),
            );
            await stream.write(body);
            stream.closeWrite();
          })().catch(() => stream.reset());
        },
      });
      const ws: WebSocketLike & { readyState: number } = {
        binaryType: "arraybuffer",
        readyState: 0,
        onopen: null,
        onmessage: null,
        onerror: null,
        onclose: null,
        send(data) {
          if (typeof data === "string") return;
          const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
          if (bytes.length >= 5 && bytes[0] === 0x65 && bytes[1] === 0x6d) offeredVersions.push(bytes[4]!);
          machine
            .receive(bytes, nowMs)
            .then(() => {
              while (true) {
                const ev = machine.pollEvent();
                if (!ev) break;
                if (ev.type === "hello") {
                  machine.decide({ type: "accept", kind: "device" });
                } else if (ev.type === "early_data_0rtt") {
                  yamux.receive(ev.data);
                } else if (ev.type === "data") {
                  yamux.receive(ev.data);
                }
              }
              const out = machine.takeOutput();
              if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
            })
            .catch(() => {
              ws.readyState = 3;
              ws.onclose?.({ code: 4499, reason: "reason=reset" });
            });
        },
        close(code = 1000, reason = "") {
          if (ws.readyState === 3) return;
          ws.readyState = 3;
          ws.onclose?.({ code, reason });
        },
      };
      queueMicrotask(() => {
        ws.readyState = 1;
        ws.onopen?.({});
      });
      return ws;
    };

    const client = new SealedSessionClient({
      relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
      getStaticKey: () => deviceStatic,
      pinnedKey: machineIdentity.publicKey,
      pinnedStaticKey: firstStatic.publicKey,
      listedVersions: [SEALED_VERSION_XX, SEALED_VERSION_IK],
      webSocketFactory: wsFactory,
      webTransportFactory: null,
      now: () => nowMs,
      onMachineStaticKey: (k) => learnedKeys.push(k),
      onMachineStaticKeyCleared: () => clearedCalls.push(1),
    });

    // First session establishes Noise_IK.
    expect((await client.fetch("/api/health")).status).toBe(200);
    expect(offeredVersions).toEqual([SEALED_VERSION_IK]);

    // Rotate server X25519 static key and force-disconnect the active socket.
    activeSeed = new Uint8Array(32).fill(0x73);
    const rotatedStatic = staticKeyFromSecret(machineIdentity.seed, "machine", activeSeed, nowMs + 86_400_000);
    // Drop the active socket by simulating a peer reset so the next fetch must re-handshake.
    const dropClient = client as unknown as { current: { ws: WebSocketLike } | null };
    dropClient.current?.ws.close(1006, "network drop");

    // Next request must fall back cleanly from IK -> XX (never deadlocked at floorVersion=2), clear, and re-learn.
    expect((await client.fetch("/api/health")).status).toBe(200);
    expect(offeredVersions.slice(-2)).toEqual([SEALED_VERSION_IK, SEALED_VERSION_XX]);
    expect(clearedCalls.length).toBeGreaterThanOrEqual(1);
    expect(learnedKeys.at(-1)).toEqual(rotatedStatic.publicKey);
    expect(client.getPinnedStaticKey()).toEqual(rotatedStatic.publicKey);
    client.close();
  });

  it("adapts liveness probe and pong timeouts upward on high-RTT jittery links and bounds dead-socket teardown", async () => {
    vi.useFakeTimers();
    try {
      let fakeNow = 1_795_561_073_000;
      const machineIdentity = generateEd25519Key();
      const machineId = machineIdOf(machineIdentity.publicKey);
      const deviceIdentity = generateEd25519Key();
      const machineStatic = generateStaticKey(machineIdentity.seed, "machine", fakeNow);
      const deviceStatic = generateStaticKey(deviceIdentity.seed, "device", fakeNow);

      const delays = [1_200, 1_600, 1_900, 2_200, 2_600, 2_500, 2_900];
      let pingIndex = 0;
      let dropPings = false;
      const sockets: MockWebSocket[] = [];

      const delayedFactory: WebSocketFactory = () => {
        const machine = new MachineSession({
          staticKey: machineStatic,
          machineId,
          relayHost: relayDomain,
          speaks: [SEALED_VERSION_XX],
        });
        let accepted = false;
        const ws = new MockWebSocket(
          (_sock, data) => {
            if (typeof data === "string") return;
            const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
            machine
              .receive(bytes, fakeNow)
              .then(() => {
                let decidedNow = false;
                while (true) {
                  const ev = machine.pollEvent();
                  if (!ev) break;
                  if (ev.type === "hello") {
                    machine.decide({ type: "accept", kind: "device" });
                    decidedNow = true;
                    accepted = true;
                  }
                }
                const out = machine.takeOutput();
                if (out.length === 0) return;
                // Only delay post-accept ping/pong frames; handshake frames settle in 20ms.
                const isPostAcceptRecord = accepted && !decidedNow;
                if (isPostAcceptRecord && dropPings) return;
                const delay = isPostAcceptRecord ? (delays[pingIndex++ % delays.length] ?? 2_000) : 20;
                setTimeout(() => {
                  ws.deliverFromServer(out);
                }, delay);
              })
              .catch(() => {});
          },
          () => {},
        );
        sockets.push(ws);
        return ws;
      };

      const client = new SealedSessionClient({
        relayUrl: `wss://${relayDomain}/v1/sealed/${machineId}`,
        getStaticKey: () => deviceStatic,
        pinnedKey: machineIdentity.publicKey,
        webSocketFactory: delayedFactory,
        webTransportFactory: null,
        now: () => fakeNow,
      });

      const connectPromise = client.connect();
      fakeNow += 20;
      await vi.advanceTimersByTimeAsync(25);
      fakeNow += 20;
      await vi.advanceTimersByTimeAsync(25);
      await connectPromise;

      // Feed several high-RTT / high-jitter ping/pong round trips (bufferbloat simulation).
      for (let i = 0; i < 6; i += 1) {
        const delay = delays[i]!;
        const probePromise = client.probeLiveness();
        fakeNow += delay;
        await vi.advanceTimersByTimeAsync(delay + 10);
        expect(await probePromise).toBe(true);
      }

      const stats = client.getRttStats();
      expect(stats.sampleCount).toBeGreaterThanOrEqual(6);
      expect(stats.srttMs!).toBeGreaterThan(800);
      expect(stats.jitterMs!).toBeGreaterThan(200);
      const adaptiveLiveness = client.getAdaptiveLivenessTimeoutMs();
      expect(adaptiveLiveness).toBeGreaterThan(3_500);
      expect(adaptiveLiveness).toBeLessThanOrEqual(12_000);
      expect(client.getAdaptivePongTimeoutMs()).toBeGreaterThan(4_000);
      expect(client.getAdaptivePongTimeoutMs()).toBeLessThanOrEqual(12_000);

      // A 2.9s delayed pong MUST succeed instead of causing a false reconnect loop at 1.5s/2.5s.
      const slowProbe = client.probeLiveness();
      fakeNow += 2_900;
      await vi.advanceTimersByTimeAsync(2_910);
      expect(await slowProbe).toBe(true);
      expect(client.isConnected()).toBe(true);

      // A truly blackholed socket MUST still tear down at the bounded adaptive deadline (<= 12s).
      dropPings = true;
      const deadDeadline = client.getAdaptiveLivenessTimeoutMs();
      expect(deadDeadline).toBeLessThanOrEqual(12_000);
      const deadProbe = client.probeLiveness();
      fakeNow += deadDeadline;
      await vi.advanceTimersByTimeAsync(deadDeadline + 10);
      expect(await deadProbe).toBe(false);
      expect(sockets[0]!.readyState).toBe(3);

      client.close();
    } finally {
      vi.useRealTimers();
    }
  });
});
