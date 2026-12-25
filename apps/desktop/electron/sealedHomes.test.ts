// @vitest-environment node
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  codeHashOfTyped,
  createRelayStore,
  encodeBase64Url,
  generateEd25519Key,
  generateStaticKey,
  machineIdOf,
  MachinePairing,
  MachineSession,
  probeStatement,
  signEd25519,
  utf8Decode,
  utf8Encode,
  YamuxSession,
  type WebSocketLike,
  type YamuxStream,
} from "@opensecond/connect";
import { afterEach, describe, expect, it } from "vitest";
import { CredentialStore, normalizeServerKey, vaultStorage } from "./credentials.ts";
import { handleHomeRequest, SealedHomes, sealedPairSession } from "./sealedHomes.ts";
import { sealedHomeUrl } from "../src/shared/sealedHome.ts";

const RELAY_DOMAIN = "relay.example.com";
const CODE = "ABCD-EFGH";

interface FakeHome {
  seed: Uint8Array;
  publicKey: Uint8Array;
  machineId: string;
  relayUrl: string;
  dials: number;
  /** Request lines the Home answered over the relay, as `METHOD /path`. */
  seen: string[];
  /** Streams of the event-stream endpoint the app cut (reset). */
  resets: number;
  /** Device keys that paired: a session from one is a device's, any other a pairing. */
  pairedKeys: Set<string>;
  /** The account pairings the Home was sent, and how it answers one: 200 for the token `good`, else this status. */
  accountJoins: Record<string, unknown>[];
  accountRefusal: number;
  factory: (url: string) => WebSocketLike;
}

function json(stream: YamuxStream, body: unknown, status = 200): Promise<void> {
  const payload = JSON.stringify(body);
  return stream
    .write(
      utf8Encode(
        `HTTP/1.1 ${status} OK\r\nContent-Type: application/json\r\nContent-Length: ${utf8Encode(payload).length}\r\n\r\n${payload}`,
      ),
    )
    .then(() => stream.closeWrite());
}

function chunk(text: string): Uint8Array {
  const bytes = utf8Encode(text);
  return utf8Encode(`${bytes.length.toString(16)}\r\n${text}\r\n`);
}

/** A Home behind a relay: a real machine-side sealed session, yamux, CPace pairing and a few HTTP answers. */
function fakeHome(): FakeHome {
  const { seed, publicKey } = generateEd25519Key();
  const machineId = machineIdOf(publicKey);
  const home: FakeHome = {
    seed,
    publicKey,
    machineId,
    relayUrl: `wss://${RELAY_DOMAIN}/v1/sealed/${machineId}`,
    dials: 0,
    seen: [],
    resets: 0,
    pairedKeys: new Set<string>(),
    accountJoins: [],
    accountRefusal: 403,
    factory: () => {
      throw new Error("unset");
    },
  };
  home.factory = (url: string): WebSocketLike => {
    expect(url).toBe(home.relayUrl);
    home.dials += 1;
    const nowMs = Date.now();
    const machine = new MachineSession({
      staticKey: generateStaticKey(seed, "machine", nowMs),
      machineId,
      relayHost: RELAY_DOMAIN,
    });
    let pairing: MachinePairing | null = null;
    let deviceKey = "";

    const flush = () => {
      const out = machine.takeOutput();
      if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
    };

    const yamux = new YamuxSession({
      side: "server",
      onOutput: (bytes) => {
        machine.send(bytes);
        flush();
      },
      onIncomingStream: (stream) => {
        (async () => {
          // The request head, then (for a body) the rest: the client half-closes after writing.
          const raw = utf8Decode(await stream.readAll());
          const [head, ...rest] = raw.split("\r\n\r\n");
          const body = rest.join("\r\n\r\n");
          const [method, target] = head!.split(" ");
          home.seen.push(`${method} ${target}`);
          const headers = head!.split("\r\n").slice(1);
          const auth = headers.find((h) => h.toLowerCase().startsWith("authorization:"));

          if (target === "/api/auth/pair/sealed/start") {
            const parsed = JSON.parse(body) as { shares: string[] };
            const shares = parsed.shares.map((s) => Uint8Array.from(Buffer.from(s, "base64url")));
            const res = MachinePairing.answer(
              machineId,
              machine.handshakeHash()!,
              [shares[0]!, shares[1]!, shares[2]!, shares[3]!],
              [codeHashOfTyped(CODE)],
            );
            pairing = res.pairing;
            await json(stream, {
              ok: true,
              shares: res.answer.shares.map(encodeBase64Url),
              confirms: res.answer.confirms.map(encodeBase64Url),
            });
            return;
          }
          if (target === "/api/auth/pair/sealed/finish") {
            const parsed = JSON.parse(body) as { slot: number; confirm: string; install: string; name: string; model: string };
            const ok = pairing?.verifyFinish(parsed.slot, Uint8Array.from(Buffer.from(parsed.confirm, "base64url"))) ?? false;
            if (!ok) {
              await json(stream, { ok: false, error: "That code isn't right." }, 401);
              return;
            }
            home.pairedKeys.add(deviceKey);
            expect(parsed.model).toBe("desktop");
            expect(parsed.install).toMatch(/^[A-Za-z0-9_-]{22}$/);
            await json(stream, {
              ok: true,
              access: "sealed-access",
              refresh: "sealed-refresh",
              device: 12,
              expires: "2030-01-01T00:00:00Z",
              machine: { id: machineId, publicKey: encodeBase64Url(publicKey) },
            });
            return;
          }
          if (target === "/api/auth/pair/sealed/account") {
            const parsed = JSON.parse(body) as Record<string, unknown>;
            home.accountJoins.push(parsed);
            if (parsed.accountToken !== "good") {
              await json(stream, { ok: false, error: "This Home belongs to another account." }, home.accountRefusal);
              return;
            }
            home.pairedKeys.add(deviceKey);
            await json(stream, {
              device: {
                ok: true,
                access: "account-access",
                refresh: "account-refresh",
                device: 14,
                expires: "2030-01-01T00:00:00Z",
                machine: { id: machineId, publicKey: encodeBase64Url(publicKey) },
              },
            });
            return;
          }
          if (target === "/api/connect") {
            await json(stream, {
              id: machineId,
              publicKey: encodeBase64Url(publicKey),
              name: "Home",
              sealed: [1],
              routes: [{ kind: "relay", url: home.relayUrl, label: null, up: true }],
            });
            return;
          }
          if (target?.startsWith("/api/state")) {
            await json(stream, { room: 1, auth: auth ?? null, via: "relay" });
            return;
          }
          if (target === "/api/uploads") {
            await json(stream, { ok: true, size: utf8Encode(body).length, text: body });
            return;
          }
          if (target === "/api/files/blob") {
            const bytes = new Uint8Array(70_000).map((_, i) => i % 251);
            await stream.write(
              utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: ${bytes.length}\r\n\r\n`),
            );
            await stream.write(bytes);
            stream.closeWrite();
            return;
          }
          if (target?.startsWith("/api/live")) {
            await stream.write(utf8Encode("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n"));
            await stream.write(chunk('event: state\ndata: {"n":1}\n\n'));
            await stream.write(chunk('event: state\ndata: {"n":2}\n\n'));
            // An event stream stays open until the app leaves it, which resets the stream.
            while (stream.isOpen()) await new Promise((resolve) => setTimeout(resolve, 5));
            home.resets += 1;
            return;
          }
          await json(stream, { ok: false }, 404);
        })().catch(() => {
          stream.reset();
        });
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
        machine
          .receive(bytes, nowMs)
          .then(() => {
            flush();
            while (true) {
              const ev = machine.pollEvent();
              if (!ev) break;
              if (ev.type === "hello") {
                deviceKey = encodeBase64Url(ev.deviceKey);
                machine.decide({ type: "accept", kind: home.pairedKeys.has(deviceKey) ? "device" : "pairing", ticket: null });
                flush();
              } else if (ev.type === "data") {
                yamux.receive(ev.data);
              }
            }
          })
          .catch(() => undefined);
      },
      close() {
        ws.readyState = 3;
        yamux.closeAll();
      },
    };
    queueMicrotask(() => {
      ws.readyState = 1;
      ws.onopen?.({});
    });
    return ws;
  };
  return home;
}

function tempVault(): CredentialStore {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "eh-homes-"));
  return new CredentialStore(path.join(dir, "vault.json"), {
    isAvailable: () => true,
    encrypt: (plain) => Buffer.from(`enc:${plain}`, "utf8"),
    decrypt: (buf) => buf.toString("utf8").replace(/^enc:/, ""),
  });
}

const offline: typeof fetch = () => Promise.reject(new TypeError("offline"));

const opened: SealedHomes[] = [];
afterEach(() => {
  for (const homes of opened.splice(0)) homes.close();
});

function homesFor(vault: CredentialStore, home: FakeHome, fetchImpl: typeof fetch = offline): SealedHomes {
  const homes = new SealedHomes({
    storage: vaultStorage(vault),
    webSocketFactory: home.factory,
    fetchImpl,
    directHeadStartMs: 10,
    probeTimeoutMs: 200,
  });
  opened.push(homes);
  return homes;
}

function appRequest(machineId: string, pathAndQuery: string, init: RequestInit = {}): Request {
  return new Request(`${sealedHomeUrl(machineId)}${pathAndQuery}`, init);
}

async function readEvents(
  body: ReadableStream<Uint8Array>,
  count: number,
): Promise<{ text: string; reader: ReadableStreamDefaultReader<Uint8Array> }> {
  const reader = body.getReader();
  let text = "";
  while ((text.match(/\n\n/g) ?? []).length < count) {
    const step = await reader.read();
    if (step.done) break;
    text += new TextDecoder().decode(step.value);
  }
  return { text, reader };
}

describe("SealedHomes: Desktop's sealed relay client", () => {
  it("pairs by code over CPace, keeps the pin in the vault, and carries JSON, events, uploads and downloads", async () => {
    const vault = tempVault();
    const home = fakeHome();
    const homes = homesFor(vault, home);

    const paired = await homes.pair({ relayUrl: home.relayUrl, code: ` ${CODE} `, name: "OpenSecond Desktop", model: "desktop" });
    expect(paired.machineId).toBe(home.machineId);
    const session = sealedPairSession(paired.machineId, paired.tokens, new Date("2030-01-01T00:00:00Z"));
    expect(session).toMatchObject({
      serverUrl: `opensecond-home://${home.machineId}`,
      accessToken: "sealed-access",
      refreshToken: "sealed-refresh",
      deviceId: 12,
      machineId: home.machineId,
    });

    // The device key, the install id and the Home's pin live in the vault as secrets, never as servers.
    expect(vault.listServers()).toEqual([]);
    expect(vault.getSecret("opensecond.device.identity.v1")).toMatch(/^[A-Za-z0-9_-]{43}$/);
    expect(JSON.parse(vault.getSecret(`connect.home.${home.machineId}.v1`)!)).toMatchObject({
      machineId: home.machineId,
      pinnedKeyB64: encodeBase64Url(home.publicKey),
    });
    expect(await homes.isPaired(home.machineId)).toBe(true);

    // A plain JSON call, through the protocol handler the app window uses.
    const state = await handleHomeRequest(
      homes,
      appRequest(home.machineId, "/api/state?room=1", { headers: { Authorization: "Bearer sealed-access" } }),
    );
    expect(state.status).toBe(200);
    expect(state.headers.get("access-control-allow-origin")).toBe("*");
    expect(await state.json()).toEqual({ room: 1, auth: "authorization: Bearer sealed-access", via: "relay" });
    expect(homes.routeKind(home.machineId)).toBe("relay");

    // An upload's bytes arrive whole.
    const upload = await handleHomeRequest(
      homes,
      appRequest(home.machineId, "/api/uploads", { method: "POST", body: "hello from desktop", headers: { "Content-Type": "text/plain" } }),
    );
    expect(await upload.json()).toEqual({ ok: true, size: 18, text: "hello from desktop" });

    // A download larger than one relay frame arrives whole.
    const download = await handleHomeRequest(homes, appRequest(home.machineId, "/api/files/blob"));
    const bytes = new Uint8Array(await download.arrayBuffer());
    expect(bytes.length).toBe(70_000);
    expect(bytes[69_999]).toBe(69_999 % 251);

    // An event stream: events as they come, and leaving it resets the stream on the Home.
    const live = await handleHomeRequest(homes, appRequest(home.machineId, "/api/live?room=1&v=3"));
    expect(live.headers.get("content-type")).toBe("text/event-stream");
    expect(live.headers.get("transfer-encoding")).toBeNull();
    const { text, reader } = await readEvents(live.body!, 2);
    expect(text).toContain('data: {"n":1}');
    expect(text).toContain('data: {"n":2}');
    await reader.cancel();
    await expect.poll(() => home.resets).toBe(1);

    // Every call rode the one sealed session.
    expect(home.dials).toBe(2); // the pairing session, then the device session
  });

  it("says a wrong code is wrong and keeps nothing", async () => {
    const vault = tempVault();
    const home = fakeHome();
    const homes = homesFor(vault, home);
    await expect(
      homes.pair({ relayUrl: home.relayUrl, code: "WXYZ-WXYZ", name: "OpenSecond Desktop", model: "desktop" }),
    ).rejects.toThrow();
    expect(await homes.isPaired(home.machineId)).toBe(false);
    const res = await handleHomeRequest(homes, appRequest(home.machineId, "/api/state"));
    expect(res.status).toBe(503);
  });

  it("pairs on the account with no code, sends no runner, and keeps the pin", async () => {
    const vault = tempVault();
    const home = fakeHome();
    const homes = homesFor(vault, home);
    const listed = {
      id: home.machineId,
      publicKey: encodeBase64Url(home.publicKey),
      name: "Studio",
      relayUrl: home.relayUrl,
      connected: true,
      lastSeen: null,
      linkedAt: 1,
      role: "home",
    };
    const session = await homes.pairAccountSession(listed, "good");
    expect(session).toMatchObject({
      serverUrl: `opensecond-home://${home.machineId}`,
      accessToken: "account-access",
      refreshToken: "account-refresh",
      deviceId: 14,
      machineId: home.machineId,
    });
    expect(home.accountJoins).toHaveLength(1);
    expect(home.accountJoins[0]).toMatchObject({ accountToken: "good", name: "OpenSecond Desktop", model: "desktop" });
    expect(home.accountJoins[0]).not.toHaveProperty("runner");
    expect(await homes.isPaired(home.machineId)).toBe(true);
    // The token is kept nowhere.
    expect(JSON.stringify(vault.getSecret(`connect.home.${home.machineId}.v1`))).not.toContain("good");
    const state = await handleHomeRequest(homes, appRequest(home.machineId, "/api/state", { headers: { Authorization: "Bearer x" } }));
    expect(state.status).toBe(200);
  });

  it.each([403, 404, 401, 503])("throws the Home's %i on a refused account pairing, and keeps nothing", async (status) => {
    const vault = tempVault();
    const home = fakeHome();
    home.accountRefusal = status;
    const homes = homesFor(vault, home);
    const failure = (await homes
      .pairWithAccount({
        relayUrl: home.relayUrl,
        machineId: home.machineId,
        publicKey: encodeBase64Url(home.publicKey),
        accountToken: "another",
        name: "OpenSecond Desktop",
        model: "desktop",
      })
      .catch((err: unknown) => err)) as { status?: number; message?: string };
    expect(failure.status).toBe(status);
    expect(failure.message).toBe("This Home belongs to another account.");
    expect(await homes.isPaired(home.machineId)).toBe(false);
  });

  it("dials nothing for a key that isn't the Home's", async () => {
    const vault = tempVault();
    const home = fakeHome();
    const homes = homesFor(vault, home);
    await expect(
      homes.pairWithAccount({
        relayUrl: home.relayUrl,
        machineId: home.machineId,
        publicKey: encodeBase64Url(generateEd25519Key().publicKey),
        accountToken: "good",
        name: "OpenSecond Desktop",
        model: "desktop",
      }),
    ).rejects.toThrow(/key for this Home doesn't match/);
    expect(home.dials).toBe(0);
  });

  it("races a direct route first and stays on it when the Home proves itself there", async () => {
    const vault = tempVault();
    const home = fakeHome();
    const direct = "http://192.168.1.10:18990";
    const calls: string[] = [];
    const fetchImpl: typeof fetch = (input) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      calls.push(url.pathname);
      if (url.pathname === "/api/connect/probe") {
        const nonce = Uint8Array.from(Buffer.from(url.searchParams.get("nonce")!, "base64url"));
        const kind = url.searchParams.get("kind")!;
        const local = "192.168.1.10:18990";
        const host = "192.168.1.10:18990";
        const signature = signEd25519(home.seed, probeStatement({ nonce, machineId: home.machineId, kind, via: "direct", local, host }));
        return Promise.resolve(
          Response.json({
            id: home.machineId,
            publicKey: encodeBase64Url(home.publicKey),
            via: "direct",
            local,
            host,
            signature: encodeBase64Url(signature),
          }),
        );
      }
      return Promise.resolve(Response.json({ via: "direct", path: url.pathname }, { headers: { "Content-Encoding": "identity" } }));
    };
    const homes = homesFor(vault, home, fetchImpl);
    const session = await homes.pairSession({ relayUrl: home.relayUrl, code: CODE, directUrls: [direct] });
    expect(session).toMatchObject({
      serverUrl: `opensecond-home://${home.machineId}`,
      accessToken: "sealed-access",
      machineId: home.machineId,
    });

    const res = await handleHomeRequest(homes, appRequest(home.machineId, "/api/state"));
    expect(await res.json()).toEqual({ via: "direct", path: "/api/state" });
    expect(res.headers.get("content-encoding")).toBeNull();
    expect(homes.routeKind(home.machineId)).toBe("direct");
    expect(calls).toContain("/api/connect/probe");
  });

  it("answers the app window's preflight itself", async () => {
    const homes = homesFor(tempVault(), fakeHome());
    const res = await handleHomeRequest(homes, appRequest("a".repeat(32), "/api/state", { method: "OPTIONS" }));
    expect(res.status).toBe(204);
    expect(res.headers.get("access-control-allow-headers")).toContain("Authorization");
  });

  it("prefers regional gatewayUrl on account pairing and migrates paired Homes via syncMachineRelay and failover", async () => {
    const vault = tempVault();
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const defaultUrl = `wss://relay.example/v1/sealed/${machineId}`;
    const euGateway = "https://eu-central.relay.example";
    const euUrl = `wss://eu-central.relay.example/v1/sealed/${machineId}`;
    const dialed: string[] = [];
    let defaultDown = false;
    let nextSessionKind: "pairing" | "device" = "pairing";

    const webSocketFactory = (url: string) => {
      dialed.push(url);
      const kind = nextSessionKind;
      nextSessionKind = "device";
      if (defaultDown && url === defaultUrl) {
        const broken: Omit<WebSocketLike, "readyState"> & { readyState: number } = {
          binaryType: "arraybuffer",
          readyState: 0,
          onopen: null,
          onmessage: null,
          onerror: null,
          onclose: null,
          send() {},
          close() {
            broken.readyState = 3;
          },
        };
        queueMicrotask(() => {
          broken.readyState = 3;
          broken.onclose?.({ code: 1006, reason: "offline" });
        });
        return broken;
      }
      const relayHost = new URL(url).hostname;
      const nowMs = Date.now();
      const machine = new MachineSession({
        staticKey: generateStaticKey(machineKey.seed, "machine", nowMs),
        machineId,
        relayHost,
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
            const raw = new TextDecoder().decode(await stream.readAll());
            const body = JSON.stringify({
              ok: true,
              relayHost,
              device: {
                ok: true,
                status: 200,
                access: "regional-access",
                refresh: "regional-refresh",
                device: 22,
                machine: { id: machineId, publicKey: encodeBase64Url(machineKey.publicKey) },
              },
              seenPair: raw.includes("/api/auth/pair/sealed/account"),
            });
            const bytes = new TextEncoder().encode(body);
            await stream.write(
              new TextEncoder().encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${bytes.length}\r\n\r\n`),
            );
            await stream.write(bytes);
            stream.closeWrite();
          })().catch(() => stream.reset());
        },
      });
      const ws: Omit<WebSocketLike, "readyState"> & { readyState: number } = {
        binaryType: "arraybuffer",
        readyState: 0,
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
              const out = machine.takeOutput();
              if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
              while (true) {
                const ev = machine.pollEvent();
                if (!ev) break;
                if (ev.type === "hello") {
                  machine.decide({ type: "accept", kind, ticket: null });
                  const out2 = machine.takeOutput();
                  if (out2.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out2 });
                } else if (ev.type === "data") {
                  yamux.receive(ev.data);
                }
              }
            })
            .catch(() => undefined);
        },
        close() {
          ws.readyState = 3;
          yamux.closeAll();
        },
      };
      queueMicrotask(() => {
        ws.readyState = 1;
        ws.onopen?.({});
      });
      return ws;
    };

    const homes = new SealedHomes({
      storage: vaultStorage(vault),
      webSocketFactory,
      resolveRelayUrl: (id) => Promise.resolve(id === machineId ? euUrl : null),
    });
    const session = await homes.pairAccountSession(
      {
        id: machineId,
        publicKey: encodeBase64Url(machineKey.publicKey),
        name: "Studio",
        relayUrl: defaultUrl,
        gatewayUrl: euGateway,
        region: "eu-central",
        connected: true,
        lastSeen: null,
        linkedAt: 1,
        role: "home",
      },
      "tok",
    );
    expect(session.machineId).toBe(machineId);
    expect(dialed[0]).toBe(euUrl);

    // Move stored route back to default, simulate default failure, and verify automatic failover to eu-central.
    await homes.syncMachineRelay({
      id: machineId,
      publicKey: encodeBase64Url(machineKey.publicKey),
      name: "Studio",
      relayUrl: defaultUrl,
      connected: true,
      lastSeen: null,
      linkedAt: 1,
      role: "home",
    });
    defaultDown = true;
    const res = await handleHomeRequest(homes, appRequest(machineId, "/api/state"));
    expect(res.status).toBe(200);
    expect(await res.json()).toMatchObject({ relayHost: "eu-central.relay.example" });
    expect(dialed).toContain(euUrl);
    homes.close();
  });

  it("maps relay 4503 offline to HTTP 503 home_offline and timeout errors to HTTP 504 timeout", async () => {
    const vault = tempVault();
    const storage = vaultStorage(vault);
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const relayUrl = `wss://relay.example/v1/sealed/${machineId}`;
    const store = createRelayStore(storage, `connect.home.${machineId}.v1`);
    await store.saveRelayPin(machineId, machineKey.publicKey, relayUrl, []);

    const makeClosingWs = (code: number, reason: string) => () => {
      let readyState = 0;
      const ws: WebSocketLike = {
        binaryType: "arraybuffer",
        get readyState() {
          return readyState;
        },
        onopen: null,
        onmessage: null,
        onerror: null,
        onclose: null,
        send: () => {},
        close: () => {
          readyState = 3;
        },
      };
      queueMicrotask(() => {
        readyState = 3;
        ws.onclose?.({ code, reason });
      });
      return ws;
    };

    const offlineHomes = new SealedHomes({
      storage,
      fetchImpl: () => Promise.reject(new Error("unused")),
      webSocketFactory: makeClosingWs(4503, "reason=offline"),
    });
    opened.push(offlineHomes);
    const offlineRes = await handleHomeRequest(offlineHomes, appRequest(machineId, "/api/state"));
    expect(offlineRes.status).toBe(503);
    expect(await offlineRes.json()).toMatchObject({ ok: false, code: "home_offline" });

    const timeoutHomes = new SealedHomes({
      storage,
      fetchImpl: () => Promise.reject(new Error("unused")),
      webSocketFactory: makeClosingWs(4410, "reason=timeout"),
    });
    opened.push(timeoutHomes);
    const timeoutRes = await handleHomeRequest(timeoutHomes, appRequest(machineId, "/api/state"));
    expect(timeoutRes.status).toBe(504);
    expect(await timeoutRes.json()).toMatchObject({ ok: false, code: "timeout" });
  });
});

describe("CredentialStore: sealed Homes and the last server", () => {
  it("keys a sealed Home by its scheme and machine id, and keeps secrets and the last server out of the server list", () => {
    const vault = tempVault();
    const id = "b".repeat(32);
    expect(normalizeServerKey(`opensecond-home://${id}/`)).toBe(`opensecond-home://${id}`);
    vault.setSession({ serverUrl: `opensecond-home://${id}`, accessToken: "a", machineId: id });
    vault.setSecret("connect.install.v1", "install");
    vault.setLastServer(`opensecond-home://${id}/`);
    expect(vault.listServers()).toEqual([`opensecond-home://${id}`]);
    expect(vault.getSession(`opensecond-home://${id}`)?.accessToken).toBe("a");
    expect(vault.getLastServer()).toBe(`opensecond-home://${id}`);
    expect(vault.getSecret("connect.install.v1")).toBe("install");

    // Secrets are encrypted like the sessions.
    const raw = fs.readFileSync((vault as unknown as { vaultPath: string }).vaultPath, "utf8");
    expect(raw).not.toContain('install"');
    vault.setLastServer(null);
    vault.clearSecret("connect.install.v1");
    expect(vault.getLastServer()).toBeNull();
    expect(vault.getSecret("connect.install.v1")).toBeNull();
  });
});
