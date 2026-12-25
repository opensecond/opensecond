import { zstdCompressSync } from "node:zlib";
import {
  codeHashOfTyped,
  encodeBase64Url,
  generateEd25519Key,
  generateStaticKey,
  machineIdOf,
  MachinePairing,
  MachineSession,
  parsePairingLink,
  probeStatement,
  ReplayCache,
  SEALED_VERSION_IK,
  SEALED_VERSION_XX,
  signEd25519,
  staticKeyFromSecret,
  utf8Decode,
  utf8Encode,
  YamuxSession,
  type WebSocketLike,
} from "@opensecond/connect";
import { describe, expect, it, vi } from "vitest";
import { AuthSession, type SecureStorage } from "@/api/auth";
import { memoryFileSliceSource } from "@/api/chunkedUpload";
import { timeoutSignal, type Fetch, type UploadFile } from "@/api/fetch";
import { createServerAddress } from "@/api/server";
import { createConnectionStore } from "@/state/connection";
import { createSessionStore } from "@/state/session";
import { createDeviceKeyStore } from "./deviceKey";
import { createMobileTransport, maybeCompressPostRequest, ZSTD_REQUEST_MIN_BYTES } from "./mobileTransport";
import { createJsCryptoBackend } from "./nativeCrypto";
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

function buildProbeResponse(seed: Uint8Array, publicKey: Uint8Array, requestUrl: string, routeUrl: string): Response {
  const url = new URL(requestUrl);
  const nonceB64 = url.searchParams.get("nonce")!;
  const kind = url.searchParams.get("kind")!;
  const nonce = Uint8Array.from(Buffer.from(nonceB64, "base64url"));
  const machineId = machineIdOf(publicKey);
  const parsedRoute = new URL(routeUrl);
  const via = "direct";
  const local = `${parsedRoute.hostname}:${parsedRoute.port || (parsedRoute.protocol === "https:" ? 443 : 80)}`;
  const host = parsedRoute.host;
  const sig = signEd25519(seed, probeStatement({ nonce, machineId, kind, via, local, host }));
  return new Response(
    JSON.stringify({
      id: machineId,
      publicKey: encodeBase64Url(publicKey),
      via,
      local,
      host,
      signature: encodeBase64Url(sig),
    }),
    { status: 200, headers: { "Content-Type": "application/json" } },
  );
}

function createRelayMockFactory(options: {
  machineSeed: Uint8Array;
  machineId: string;
  relayDomain: string;
  machinePublicKey: Uint8Array;
  pairingCode?: string;
  /** A Home that takes account pairing: it answers the account path with this status (and its sentence when not 200). */
  account?: { status: number; error?: string; seen?: Record<string, unknown>[] };
  onDial?: () => void;
}) {
  return (): WebSocketLike => {
    options.onDial?.();
    const nowMs = Date.now();
    const machine = new MachineSession({
      staticKey: generateStaticKey(options.machineSeed, "machine", nowMs),
      machineId: options.machineId,
      relayHost: options.relayDomain,
    });
    let pairing: MachinePairing | null = null;
    const isPairingSession = options.pairingCode !== undefined || options.account !== undefined;

    const yamux = new YamuxSession({
      side: "server",
      onOutput: (bytes) => {
        machine.send(bytes);
        const out = machine.takeOutput();
        if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
      },
      onIncomingStream: (stream) => {
        (async () => {
          const reqText = utf8Decode(await stream.readAll());
          const [head, body] = reqText.split("\r\n\r\n");
          const [method, reqPath] = head!.split(" ");
          if (reqPath === "/api/connect") {
            const payload = JSON.stringify({
              id: options.machineId,
              publicKey: encodeBase64Url(options.machinePublicKey),
              name: "Home",
              sealed: [1],
              routes: [
                { kind: "lan", url: "http://192.168.1.10:18990", label: null, up: true },
                { kind: "relay", url: `wss://${options.relayDomain}/v1/sealed/${options.machineId}`, label: null, up: true },
              ],
            });
            await stream.write(
              utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n${payload}`),
            );
            stream.closeWrite();
            return;
          }
          if (reqPath === "/api/auth/pair/sealed/start" && options.pairingCode) {
            const parsed = JSON.parse(body!) as { shares: string[] };
            const shares = parsed.shares.map((s) => Uint8Array.from(Buffer.from(s, "base64url")));
            const res = MachinePairing.answer(
              options.machineId,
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
          if (reqPath === "/api/auth/pair/sealed/account" && options.account) {
            options.account.seen?.push(JSON.parse(body!) as Record<string, unknown>);
            const { status, error } = options.account;
            const payload =
              status === 200
                ? JSON.stringify({
                    device: {
                      ok: true,
                      status: 200,
                      access: "account-acc",
                      refresh: "account-ref",
                      device: 21,
                      expires: new Date(nowMs + 3_600_000).toISOString(),
                      machine: { id: options.machineId, publicKey: encodeBase64Url(options.machinePublicKey) },
                    },
                  })
                : JSON.stringify({ ok: false, status, error });
            await stream.write(
              utf8Encode(
                `HTTP/1.1 ${status} ${status === 200 ? "OK" : "Refused"}\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n${payload}`,
              ),
            );
            stream.closeWrite();
            return;
          }
          if (reqPath === "/api/auth/pair/sealed/finish" && pairing) {
            const parsed = JSON.parse(body!) as { slot: number; confirm: string };
            const ok = pairing.verifyFinish(parsed.slot, Uint8Array.from(Buffer.from(parsed.confirm, "base64url")));
            expect(ok).toBe(true);
            const payload = JSON.stringify({
              ok: true,
              status: 200,
              access: "sealed-acc",
              refresh: "sealed-ref",
              device: 12,
              expires: new Date(nowMs + 3_600_000).toISOString(),
              machine: { id: options.machineId, publicKey: encodeBase64Url(options.machinePublicKey) },
            });
            await stream.write(
              utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n${payload}`),
            );
            stream.closeWrite();
            return;
          }
          const payload = JSON.stringify({ method, path: reqPath, bodySize: body?.length ?? 0, via: "relay" });
          await stream.write(
            utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n${payload}`),
          );
          stream.closeWrite();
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
            const out = machine.takeOutput();
            if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
            while (true) {
              const ev = machine.pollEvent();
              if (!ev) break;
              if (ev.type === "hello") {
                machine.decide({ type: "accept", kind: isPairingSession ? "pairing" : "device", ticket: null });
                const o = machine.takeOutput();
                if (o.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: o });
              } else if (ev.type === "data") {
                yamux.receive(ev.data);
              }
            }
          })
          .catch(() => {});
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
}

describe("mobileTransport", () => {
  it("passes directly to nativeFetch when relay config is absent or request targets fallback server", async () => {
    const storage = createMemoryStorage();
    const serverAddress = createServerAddress(storage);
    await serverAddress.save("http://192.168.1.10:18990");

    const nativeCalls: string[] = [];
    const nativeFetch: Fetch = (url) => {
      nativeCalls.push(url);
      return Promise.resolve(new Response('{"direct":true}', { status: 200 }));
    };
    const nativeUploadFile: UploadFile = () => Promise.resolve(new Response('{"uploaded":true}', { status: 200 }));

    const transport = createMobileTransport({
      serverAddress,
      nativeFetch,
      nativeUploadFile,
      deviceKeyStore: createDeviceKeyStore(storage),
      relayStore: createRelayStore(storage),
    });

    const r1 = await transport.fetch("http://192.168.1.10:18990/api/state", { method: "GET" });
    expect(await r1.json()).toEqual({ direct: true });
    const r2 = await transport.fetch("https://fallback.example/api/state", { method: "GET" });
    expect(await r2.json()).toEqual({ direct: true });
    expect(nativeCalls).toEqual(["http://192.168.1.10:18990/api/state", "https://fallback.example/api/state"]);
    await transport.reset();
  });

  it("races LAN vs encrypted relay, fails over off Wi-Fi, uploads via relay, and switches back on Wi-Fi", async () => {
    const storage = createMemoryStorage();
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const lanUrl = "http://192.168.1.10:18990";
    const relayUrl = `wss://relay.example/v1/sealed/${machineId}`;

    const serverAddress = createServerAddress(storage);
    await serverAddress.save(lanUrl);

    const relayStore = createRelayStore(storage);
    await relayStore.saveRouteList(
      {
        id: machineId,
        publicKey: machineKey.publicKey,
        publicKeyB64: encodeBase64Url(machineKey.publicKey),
        name: "Home",
        sealed: [1],
        routes: [
          { kind: "lan", url: lanUrl, label: null, up: true },
          { kind: "relay", url: relayUrl, label: null, up: true },
        ],
      },
      [lanUrl],
    );

    const connectionStore = createConnectionStore();
    let lanOnline = true;
    let relayDials = 0;

    const nativeFetch: Fetch = (url) => {
      if (!lanOnline) return Promise.reject(new Error("ECONNREFUSED"));
      if (url.includes("/api/connect/probe")) {
        return Promise.resolve(buildProbeResponse(machineKey.seed, machineKey.publicKey, url, lanUrl));
      }
      return Promise.resolve(new Response(JSON.stringify({ via: "direct", url }), { status: 200 }));
    };

    const transport = createMobileTransport({
      serverAddress,
      nativeFetch,
      nativeUploadFile: () => Promise.reject(new Error("direct upload unreachable")),
      readFileBytes: () => Promise.resolve(utf8Encode("file-bytes-payload")),
      deviceKeyStore: createDeviceKeyStore(storage),
      relayStore,
      directHeadStartMs: 25,
      probeTimeoutMs: 50,
      webSocketFactory: createRelayMockFactory({
        machineSeed: machineKey.seed,
        machineId,
        relayDomain: "relay.example",
        machinePublicKey: machineKey.publicKey,
        onDial: () => {
          relayDials += 1;
        },
      }),
      onRouteChange: (kind) => connectionStore.getState().setRouteKind(kind),
    });

    // On Wi-Fi: direct LAN wins with 0 relay dials.
    const directRes = await transport.fetch(`${lanUrl}/api/state`, { method: "GET" });
    expect(await directRes.json()).toMatchObject({ via: "direct" });
    expect(connectionStore.getState().routeKind).toBe("direct");
    expect(relayDials).toBe(0);

    // Off Wi-Fi: direct throws -> seamless failover onto encrypted relay.
    lanOnline = false;
    const relayRes = await transport.fetch(`${lanUrl}/api/items`, { method: "GET" });
    expect(await relayRes.json()).toMatchObject({ via: "relay", path: "/api/items" });
    expect(connectionStore.getState().routeKind).toBe("relay");
    expect(relayDials).toBe(1);

    // File upload while on relay streams bytes through sealed session.
    const onProgress = vi.fn();
    const uploadRes = await transport.uploadFile("file:///tmp/photo.png", `${lanUrl}/uploads`, {
      headers: { Authorization: "Bearer tok" },
      onProgress,
    });
    expect(await uploadRes.json()).toMatchObject({ via: "relay", bodySize: 18 });
    expect(onProgress).toHaveBeenCalledWith(1);

    // Rejoin Wi-Fi: networkChanged triggers direct probe and moves back to LAN.
    lanOnline = true;
    expect(await transport.networkChanged()).toBe(true);
    expect(connectionStore.getState().routeKind).toBe("direct");

    const backToDirect = await transport.fetch(`${lanUrl}/api/state`, { method: "GET" });
    expect(await backToDirect.json()).toMatchObject({ via: "direct" });
    await transport.reset();
    expect(connectionStore.getState().routeKind).toBeNull();
  });

  it("pairs over a relay-only pairing link via sealed CPace and saves tokens & pinned machine", async () => {
    const storage = createMemoryStorage();
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const serverAddress = createServerAddress(storage);
    const deviceKeyStore = createDeviceKeyStore(storage);
    const relayStore = createRelayStore(storage);

    const transport = createMobileTransport({
      serverAddress,
      nativeFetch: () => Promise.reject(new Error("direct offline")),
      nativeUploadFile: () => Promise.reject(new Error("direct offline")),
      deviceKeyStore,
      relayStore,
      webSocketFactory: createRelayMockFactory({
        machineSeed: machineKey.seed,
        machineId,
        relayDomain: "relay.example",
        machinePublicKey: machineKey.publicKey,
        pairingCode: "ABCD-EFGH",
      }),
    });

    const auth = new AuthSession({
      baseUrl: () => serverAddress.url ?? "http://server.invalid",
      fetch: transport.fetch,
      storage,
      newId: () => "install-id-1",
    });

    const noopApi = {
      auth: { status: () => Promise.resolve({ mode: "enforce", signedIn: true }) },
      state: { reset: () => {} },
    };
    const session = createSessionStore({
      auth,
      api: noopApi as unknown as Parameters<typeof createSessionStore>[0]["api"],
      address: serverAddress,
      device: { name: "Phone", model: "mobile" },
      reach: () => Promise.resolve("none"),
      sealedPair: (opts) => transport.pairSealed(opts),
      onSignOut: () => transport.reset(),
    });

    const parsedLink = parsePairingLink(
      `https://opensecond.ai/pair#id=${machineId}&code=ABCD-EFGH&route=${encodeURIComponent(`wss://relay.example/v1/sealed/${machineId}`)}`,
    );
    expect(parsedLink.ok).toBe(true);
    if (!parsedLink.ok) return;

    const ok = await session.getState().pairLink(parsedLink.link);
    expect(session.getState().pairError).toBeNull();
    expect(ok).toBe(true);
    expect(session.getState().status).toBe("signedIn");
    expect(session.getState().machineId).toBe(machineId);
    expect(serverAddress.url).toBe("https://relay.example");
    expect(relayStore.hasRelayRoute()).toBe(true);
    await transport.reset();
  });

  it("syncs regional relayUrl updates and fails over via resolveRelayUrl", async () => {
    const storage = createMemoryStorage();
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const serverAddress = createServerAddress(storage);
    const defaultUrl = `wss://relay.example/v1/sealed/${machineId}`;
    const euUrl = `wss://eu-central.relay.example/v1/sealed/${machineId}`;
    await serverAddress.save("https://relay.example");
    const deviceKeyStore = createDeviceKeyStore(storage);
    const relayStore = createRelayStore(storage);
    await relayStore.saveRelayPin(machineId, machineKey.publicKey, defaultUrl, []);

    const dialed: string[] = [];
    let defaultDown = false;
    const defaultFactory = createRelayMockFactory({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain: "relay.example",
      machinePublicKey: machineKey.publicKey,
    });
    const euFactory = createRelayMockFactory({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain: "eu-central.relay.example",
      machinePublicKey: machineKey.publicKey,
    });

    const transport = createMobileTransport({
      serverAddress,
      nativeFetch: () => Promise.reject(new Error("direct offline")),
      nativeUploadFile: () => Promise.reject(new Error("direct offline")),
      deviceKeyStore,
      relayStore,
      resolveRelayUrl: (id) => Promise.resolve(id === machineId ? euUrl : null),
      webSocketFactory: (url) => {
        dialed.push(url);
        if (defaultDown && url === defaultUrl) {
          const broken = {
            binaryType: "arraybuffer",
            readyState: 0,
            onopen: null as (() => void) | null,
            onmessage: null,
            onerror: null,
            onclose: null as ((ev: { code: number; reason?: string }) => void) | null,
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
        return url === euUrl ? euFactory() : defaultFactory();
      },
    });

    // Explicit sync migrates to eu-central immediately.
    expect(await transport.syncRelayUrl(machineId, euUrl)).toBe(true);
    const euRes = await transport.fetch("https://relay.example/api/state", { method: "GET" });
    expect(euRes.status).toBe(200);
    expect(dialed[0]).toBe(euUrl);

    // Move back to default, simulate default failure, and verify failover back to eu-central.
    expect(await transport.syncRelayUrl(machineId, defaultUrl)).toBe(true);
    defaultDown = true;
    const failoverRes = await transport.fetch("https://relay.example/api/state", { method: "GET" });
    expect(failoverRes.status).toBe(200);
    expect(dialed).toContain(euUrl);
    await transport.reset();
  });

  it("never probes https://<relay-host> as a direct route and distinguishes timeout aborts from user cancellations", async () => {
    const storage = createMemoryStorage();
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const serverAddress = createServerAddress(storage);
    const relayUrl = `wss://relay.example/v1/sealed/${machineId}`;
    await serverAddress.save("https://relay.example");

    const relayStore = createRelayStore(storage);
    await relayStore.saveRelayPin(machineId, machineKey.publicKey, relayUrl, []);
    const coldRelayStore = createRelayStore(storage);

    const nativeUrls: string[] = [];
    const relayFactory = createRelayMockFactory({
      machineSeed: machineKey.seed,
      machineId,
      relayDomain: "relay.example",
      machinePublicKey: machineKey.publicKey,
    });
    const transport = createMobileTransport({
      serverAddress,
      nativeFetch: (url) => {
        nativeUrls.push(url);
        return Promise.reject(new Error("direct should not be probed"));
      },
      nativeUploadFile: () => Promise.reject(new Error("unused")),
      deviceKeyStore: createDeviceKeyStore(storage),
      relayStore: coldRelayStore,
      webSocketFactory: relayFactory,
    });

    expect(transport.isRelayPrimary()).toBe(false); // before load
    const okRes = await transport.fetch("https://relay.example/api/state", { method: "GET" });
    expect(okRes.status).toBe(200);
    expect(transport.isRelayPrimary()).toBe(true);
    expect(nativeUrls).toEqual([]);
    expect(await transport.onForeground()).toBe(true);

    // Explicit caller abort keeps the relay route connected.
    const userAbort = new AbortController();
    userAbort.abort();
    await expect(transport.fetch("https://relay.example/api/state", { signal: userAbort.signal })).rejects.toThrow();
    expect(transport.getRouteKind()).toBe("relay");

    // Timeout abort reports relay failure instead of leaving a zombie socket marked connected.
    const limit = timeoutSignal(1);
    await new Promise((r) => setTimeout(r, 10));
    await expect(transport.fetch("https://relay.example/api/state", { signal: limit.signal })).rejects.toThrow();
    limit.done();
    expect(transport.getRouteKind()).toBeNull();
    await transport.reset();
  });

  it("throws RelayCloseError(4503) instead of falling back to plain HTTP when the relay reports Home offline", async () => {
    const storage = createMemoryStorage();
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const serverAddress = createServerAddress(storage);
    const relayUrl = `wss://relay.example/v1/sealed/${machineId}`;
    await serverAddress.save("https://relay.example");

    const relayStore = createRelayStore(storage);
    await relayStore.saveRelayPin(machineId, machineKey.publicKey, relayUrl, []);
    const coldRelayStore = createRelayStore(storage);

    const nativeUrls: string[] = [];
    const offlineFactory = () => {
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
        ws.onclose?.({ code: 4503, reason: "reason=offline" });
      });
      return ws;
    };
    const transport = createMobileTransport({
      serverAddress,
      nativeFetch: (url) => {
        nativeUrls.push(url);
        return Promise.reject(new Error("nativeFetch must not be called for relay 4503"));
      },
      nativeUploadFile: () => Promise.reject(new Error("unused")),
      deviceKeyStore: createDeviceKeyStore(storage),
      relayStore: coldRelayStore,
      webSocketFactory: offlineFactory,
    });

    await expect(transport.fetch("https://relay.example/api/state", { method: "GET" })).rejects.toMatchObject({
      name: "RelayCloseError",
      code: 4503,
      reasonText: "reason=offline",
    });
    expect(nativeUrls).toEqual([]);
    await transport.reset();
  });

  describe("pairing on the account, with no code", () => {
    function setupAccount(account: { status: number; error?: string }) {
      const storage = createMemoryStorage();
      const machineKey = generateEd25519Key();
      const machineId = machineIdOf(machineKey.publicKey);
      const serverAddress = createServerAddress(storage);
      const relayStore = createRelayStore(storage);
      const seen: Record<string, unknown>[] = [];
      let dials = 0;
      const transport = createMobileTransport({
        serverAddress,
        nativeFetch: () => Promise.reject(new Error("direct offline")),
        nativeUploadFile: () => Promise.reject(new Error("direct offline")),
        deviceKeyStore: createDeviceKeyStore(storage),
        relayStore,
        webSocketFactory: createRelayMockFactory({
          machineSeed: machineKey.seed,
          machineId,
          relayDomain: "relay.example",
          machinePublicKey: machineKey.publicKey,
          account: { ...account, seen },
          onDial: () => {
            dials += 1;
          },
        }),
      });
      const auth = new AuthSession({
        baseUrl: () => serverAddress.url ?? "http://server.invalid",
        fetch: transport.fetch,
        storage,
        newId: () => "install-id-1",
      });
      const noopApi = {
        auth: { status: () => Promise.resolve({ mode: "enforce", signedIn: true }) },
        state: { reset: () => {} },
      };
      const session = createSessionStore({
        auth,
        api: noopApi as unknown as Parameters<typeof createSessionStore>[0]["api"],
        address: serverAddress,
        device: { name: "Phone", model: "mobile" },
        reach: () => Promise.resolve("none"),
        accountPair: (opts) => transport.pairAccount(opts),
        onSignOut: () => transport.reset(),
      });
      const home = {
        id: machineId,
        name: "Desk",
        relayUrl: `wss://relay.example/v1/sealed/${machineId}`,
        publicKey: encodeBase64Url(machineKey.publicKey),
      };
      return { transport, session, serverAddress, relayStore, seen, home, dials: () => dials };
    }

    it("signs the phone in to its Home with a fresh account token and no code", async () => {
      const { transport, session, serverAddress, relayStore, seen, home } = setupAccount({ status: 200 });
      const token = vi.fn(() => Promise.resolve("fresh-account-token"));
      expect(await session.getState().pairAccount(home, token)).toBe("paired");
      expect(token).toHaveBeenCalledTimes(1);
      expect(seen).toEqual([{ accountToken: "fresh-account-token", install: "install-id-1", name: "Phone", model: "mobile" }]);
      expect(session.getState()).toMatchObject({ status: "signedIn", machineId: home.id, pin: null, pairError: null, pairing: false });
      expect(serverAddress.url).toBe("https://relay.example");
      expect(relayStore.hasRelayRoute()).toBe(true);
      await transport.reset();
    });

    it.each([403, 404])("falls back to a code, pinned to the Home, when an older Home answers %i", async (status) => {
      const { transport, session, serverAddress, relayStore, home } = setupAccount({
        status,
        error: "Link this computer to your account as a Device of this Home, then join.",
      });
      expect(await session.getState().pairAccount(home, () => Promise.resolve("t"))).toBe("code");
      expect(session.getState()).toMatchObject({ status: "starting", pin: { id: home.id, name: "Desk" }, pairing: false });
      expect(session.getState().pairError).toMatch(/older version.*code or QR code/);
      expect(serverAddress.url).toBeNull();
      expect(relayStore.hasRelayRoute()).toBe(false);
      await transport.reset();
    });

    it.each([
      [401, "Your account sign-in has expired. Sign in again, then connect."],
      [503, "Your account can't be checked right now. Try again in a minute."],
    ])("says why on a %i, without asking for a code", async (status, error) => {
      const { transport, session, home } = setupAccount({ status, error });
      expect(await session.getState().pairAccount(home, () => Promise.resolve("t"))).toBe("failed");
      expect(session.getState()).toMatchObject({ pin: null, pairError: error, pairing: false });
      await transport.reset();
    });

    it("asks the account again when it has no token, and dials nothing", async () => {
      const { transport, session, home, dials } = setupAccount({ status: 200 });
      expect(await session.getState().pairAccount(home, () => Promise.resolve(null))).toBe("failed");
      expect(session.getState().pairError).toBe("Sign in to your account again.");
      expect(dials()).toBe(0);
      await transport.reset();
    });

    it("dials nothing for a key or a relay route that isn't the Home's, and falls back to a code", async () => {
      const { transport, session, home, dials } = setupAccount({ status: 200 });
      const other = encodeBase64Url(generateEd25519Key().publicKey);
      expect(await session.getState().pairAccount({ ...home, publicKey: other }, () => Promise.resolve("t"))).toBe("code");
      expect(session.getState().pairError).toMatch(/key for that Home doesn't match/);
      const elsewhere = `wss://relay.example/v1/sealed/${machineIdOf(generateEd25519Key().publicKey)}`;
      expect(await session.getState().pairAccount({ ...home, relayUrl: elsewhere }, () => Promise.resolve("t"))).toBe("code");
      expect(dials()).toBe(0);
      await transport.reset();
    });
  });

  describe("Noise_IK 0-RTT persistence, zstd POST compression, and chunked relay uploads", () => {
    it("persists server X25519 static key, uses Noise_IK 0-RTT on cold start, and re-pins after rotation", async () => {
      const storage = createMemoryStorage();
      const machineKey = generateEd25519Key();
      const machineId = machineIdOf(machineKey.publicKey);
      const relayUrl = `wss://relay.example/v1/sealed/${machineId}`;
      const nowMs = Date.now();
      let activeSeed = new Uint8Array(32).fill(0x31);
      const offered: number[] = [];
      const replayCache = new ReplayCache();

      const makeFactory = () => (): WebSocketLike => {
        const machine = new MachineSession({
          staticKey: staticKeyFromSecret(machineKey.seed, "machine", activeSeed, nowMs + 86_400_000),
          machineId,
          relayHost: "relay.example",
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
              const body = utf8Encode(JSON.stringify({ ok: true }));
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
            if (bytes.length >= 5 && bytes[0] === 0x65 && bytes[1] === 0x6d) offered.push(bytes[4]!);
            machine
              .receive(bytes, nowMs)
              .then(() => {
                while (true) {
                  const ev = machine.pollEvent();
                  if (!ev) break;
                  if (ev.type === "hello") machine.decide({ type: "accept", kind: "device" });
                  else if (ev.type === "early_data_0rtt" || ev.type === "data") yamux.receive(ev.data);
                }
                const out = machine.takeOutput();
                if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
              })
              .catch(() => {
                ws.readyState = 3;
                ws.onclose?.({ code: 4499, reason: "reason=reset" });
              });
          },
          close() {
            ws.readyState = 3;
          },
        };
        queueMicrotask(() => {
          ws.readyState = 1;
          ws.onopen?.({});
        });
        return ws;
      };

      const serverAddress = createServerAddress(storage);
      await serverAddress.save("https://relay.example");
      const firstStore = createRelayStore(storage);
      await firstStore.saveRouteList({
        id: machineId,
        publicKey: machineKey.publicKey,
        publicKeyB64: encodeBase64Url(machineKey.publicKey),
        name: "Home",
        sealed: [SEALED_VERSION_XX, SEALED_VERSION_IK],
        routes: [{ kind: "relay", url: relayUrl, label: null, up: true }],
      });

      const firstStaticPub = staticKeyFromSecret(machineKey.seed, "machine", activeSeed, nowMs + 86_400_000).publicKey;
      const t1 = createMobileTransport({
        serverAddress,
        nativeFetch: () => Promise.reject(new Error("offline")),
        nativeUploadFile: () => Promise.reject(new Error("offline")),
        deviceKeyStore: createDeviceKeyStore(storage),
        relayStore: firstStore,
        now: () => nowMs,
        webSocketFactory: makeFactory(),
      });
      expect((await t1.fetch("https://relay.example/api/health", { method: "GET" })).status).toBe(200);
      await Promise.resolve();
      await Promise.resolve();
      expect(firstStore.getPinnedStaticKey(nowMs, machineId)).toEqual(firstStaticPub);
      t1.foreground(false);

      // Cold start reuses persisted static key for Noise_IK 0-RTT.
      offered.length = 0;
      const coldStore = createRelayStore(storage);
      const t2 = createMobileTransport({
        serverAddress,
        nativeFetch: () => Promise.reject(new Error("offline")),
        nativeUploadFile: () => Promise.reject(new Error("offline")),
        deviceKeyStore: createDeviceKeyStore(storage),
        relayStore: coldStore,
        now: () => nowMs,
        webSocketFactory: makeFactory(),
      });
      expect((await t2.fetch("https://relay.example/api/sync?since=0", { method: "GET" })).status).toBe(200);
      expect(offered).toEqual([SEALED_VERSION_IK]);

      // Server rotates X25519 static key -> cold start 3 falls back IK -> XX and persists new static key.
      activeSeed = new Uint8Array(32).fill(0x57);
      const rotatedStaticPub = staticKeyFromSecret(machineKey.seed, "machine", activeSeed, nowMs + 86_400_000).publicKey;
      offered.length = 0;
      const thirdStore = createRelayStore(storage);
      const t3 = createMobileTransport({
        serverAddress,
        nativeFetch: () => Promise.reject(new Error("offline")),
        nativeUploadFile: () => Promise.reject(new Error("offline")),
        deviceKeyStore: createDeviceKeyStore(storage),
        relayStore: thirdStore,
        now: () => nowMs,
        webSocketFactory: makeFactory(),
      });
      expect((await t3.fetch("https://relay.example/api/sync?since=0", { method: "GET" })).status).toBe(200);
      expect(offered).toEqual([SEALED_VERSION_IK, SEALED_VERSION_XX]);
      await Promise.resolve();
      await Promise.resolve();
      expect(thirdStore.getPinnedStaticKey(nowMs, machineId)).toEqual(rotatedStaticPub);
      await t3.reset();
    });

    it("compresses large JSON POST bodies with zstd when beneficial and retries uncompressed on 415", async () => {
      const jsCrypto = createJsCryptoBackend();
      const nativeZstd = (d: Uint8Array) => new Uint8Array(zstdCompressSync(d));
      const bigJson = JSON.stringify({ text: "a".repeat(ZSTD_REQUEST_MIN_BYTES + 2048) });
      const smallJson = JSON.stringify({ text: "hello" });

      // Pure-JS raw-block encoder doesn't shrink JSON, so compression must be skipped cleanly.
      expect(
        maybeCompressPostRequest({ method: "POST", headers: { "Content-Type": "application/json" }, body: bigJson }, (d) =>
          jsCrypto.compressZstd(d),
        ).compressed,
      ).toBe(false);

      const compressed = maybeCompressPostRequest(
        { method: "POST", headers: { "Content-Type": "application/json" }, body: bigJson },
        nativeZstd,
      );
      expect(compressed.compressed).toBe(true);
      expect(new Headers(compressed.init.headers).get("content-encoding")).toBe("zstd");
      const rawBody = compressed.init.body as Uint8Array;
      expect(rawBody.byteLength).toBeLessThan(utf8Encode(bigJson).byteLength);
      expect(utf8Decode(jsCrypto.decompressZstd(rawBody))).toBe(bigJson);

      // Small JSON, binary uploads, pre-encoded requests, throwing/incompressible compressors stay untouched.
      expect(
        maybeCompressPostRequest({ method: "POST", headers: { "Content-Type": "application/json" }, body: smallJson }, nativeZstd)
          .compressed,
      ).toBe(false);
      expect(
        maybeCompressPostRequest(
          { method: "POST", headers: { "Content-Type": "application/octet-stream" }, body: new Uint8Array(8192) },
          nativeZstd,
        ).compressed,
      ).toBe(false);
      expect(
        maybeCompressPostRequest(
          { method: "POST", headers: { "Content-Type": "application/json", "Content-Encoding": "gzip" }, body: bigJson },
          nativeZstd,
        ).compressed,
      ).toBe(false);
      expect(
        maybeCompressPostRequest({ method: "POST", headers: { "Content-Type": "application/json" }, body: bigJson }, () => {
          throw new Error("native zstd unavailable");
        }).compressed,
      ).toBe(false);
      expect(
        maybeCompressPostRequest(
          { method: "POST", headers: { "Content-Type": "application/json" }, body: bigJson },
          (d) => new Uint8Array(d.byteLength),
        ).compressed,
      ).toBe(false);

      // Older server returning 415 triggers one uncompressed retry and skips zstd on subsequent POSTs.
      const storage = createMemoryStorage();
      const serverAddress = createServerAddress(storage);
      await serverAddress.save("http://192.168.1.10:18990");
      const encodingsSeen: (string | null)[] = [];
      const transport = createMobileTransport({
        serverAddress,
        nativeFetch: (_url, init) => {
          const enc = new Headers(init.headers).get("content-encoding");
          encodingsSeen.push(enc);
          if (enc === "zstd") return Promise.resolve(new Response("unsupported", { status: 415 }));
          return Promise.resolve(new Response('{"ok":true}', { status: 200 }));
        },
        nativeUploadFile: () => Promise.reject(new Error("unused")),
        deviceKeyStore: createDeviceKeyStore(storage),
        relayStore: createRelayStore(storage),
        compressZstd: nativeZstd,
      });

      const r1 = await transport.fetch("http://192.168.1.10:18990/api/talk", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: bigJson,
      });
      expect(r1.status).toBe(200);
      const r2 = await transport.fetch("http://192.168.1.10:18990/api/talk", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: bigJson,
      });
      expect(r2.status).toBe(200);
      expect(encodingsSeen).toEqual(["zstd", null, null]);
      await transport.reset();
    });

    it("streams chunked uploads over sealed relay with per-chunk progress and preserves ChatFile metadata", async () => {
      const storage = createMemoryStorage();
      const machineKey = generateEd25519Key();
      const machineId = machineIdOf(machineKey.publicKey);
      const lanUrl = "http://192.168.1.10:18990";
      const relayUrl = `wss://relay.example/v1/sealed/${machineId}`;
      const serverAddress = createServerAddress(storage);
      await serverAddress.save(lanUrl);
      const relayStore = createRelayStore(storage);
      await relayStore.saveRelayPin(machineId, machineKey.publicKey, relayUrl, []);

      const payload = new Uint8Array(192 * 1024);
      for (let i = 0; i < payload.length; i += 1) payload[i] = i & 0xff;
      const storedParts: Uint8Array[] = [];
      const storedMeta = {
        name: "photo.jpg",
        url: "/uploads/xyz-photo.jpg",
        kind: "image",
        path: "/srv/xyz-photo.jpg",
        width: 1920,
        height: 1280,
        thumbhash: "1QcSHQRnh493V4dIh4eXh1h4kJUI",
      };

      const relayFactory = (): WebSocketLike => {
        const nowMs = Date.now();
        const machine = new MachineSession({
          staticKey: generateStaticKey(machineKey.seed, "machine", nowMs),
          machineId,
          relayHost: "relay.example",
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
              const raw = await stream.readAll();
              const sep = raw.findIndex((b, idx) => b === 13 && raw[idx + 1] === 10 && raw[idx + 2] === 13 && raw[idx + 3] === 10);
              const head = utf8Decode(raw.subarray(0, sep));
              const body = raw.subarray(sep + 4);
              const [, target = "/"] = head.split(" ");
              const parsed = new URL(`http://machine${target}`);
              if (parsed.pathname === "/api/uploads/chunks") {
                const offset = Number(parsed.searchParams.get("offset") ?? "0");
                const complete = parsed.searchParams.get("complete") === "true";
                const receivedBefore = storedParts.reduce((s, p) => s + p.byteLength, 0);
                if (offset !== receivedBefore) {
                  const errBody = utf8Encode(
                    JSON.stringify({ ok: false, error: "mismatch", uploadId: "relay-up-1", receivedBytes: receivedBefore }),
                  );
                  await stream.write(
                    utf8Encode(
                      `HTTP/1.1 409 Conflict\r\nContent-Type: application/json\r\nContent-Length: ${errBody.byteLength}\r\nConnection: close\r\n\r\n`,
                    ),
                  );
                  await stream.write(errBody);
                  stream.closeWrite();
                  return;
                }
                storedParts.push(body);
                const receivedAfter = receivedBefore + body.byteLength;
                const respBody = utf8Encode(
                  JSON.stringify({
                    ok: true,
                    uploadId: "relay-up-1",
                    receivedBytes: receivedAfter,
                    ...(complete ? { file: storedMeta } : {}),
                  }),
                );
                await stream.write(
                  utf8Encode(
                    `HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${respBody.byteLength}\r\nConnection: close\r\n\r\n`,
                  ),
                );
                await stream.write(respBody);
                stream.closeWrite();
                return;
              }
              const notFound = utf8Encode('{"error":"not found"}');
              await stream.write(
                utf8Encode(
                  `HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: ${notFound.byteLength}\r\nConnection: close\r\n\r\n`,
                ),
              );
              await stream.write(notFound);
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
                if (out.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: out });
              })
              .catch(() => {});
          },
          close() {
            ws.readyState = 3;
          },
        };
        queueMicrotask(() => {
          ws.readyState = 1;
          ws.onopen?.({});
        });
        return ws;
      };

      const transport = createMobileTransport({
        serverAddress,
        nativeFetch: () => Promise.reject(new Error("direct offline")),
        nativeUploadFile: () => Promise.reject(new Error("direct offline")),
        openFileSliceSource: async () => memoryFileSliceSource(payload),
        uploadChunkBytes: 64 * 1024,
        uploadRetryDelayMs: () => 0,
        deviceKeyStore: createDeviceKeyStore(storage),
        relayStore,
        webSocketFactory: relayFactory,
      });

      const progress: number[] = [];
      const res = await transport.uploadFile("file:///photo.jpg", `${lanUrl}/api/uploads?name=photo.jpg`, {
        headers: { Authorization: "Bearer tok" },
        onProgress: (f) => progress.push(Number(f.toFixed(2))),
      });
      expect(res.status).toBe(200);
      expect(await res.json()).toEqual({ ok: true, file: storedMeta });
      expect(progress).toEqual([0.33, 0.67, 1]);
      expect(storedParts.reduce((s, p) => s + p.byteLength, 0)).toBe(payload.byteLength);
      await transport.reset();
    });
  });
});
