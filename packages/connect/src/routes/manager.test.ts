import { vi } from "vitest";
import { describe, expect, it } from "vitest";
import { utf8Decode, utf8Encode } from "../bytes";
import { decodeBase64Url, encodeBase64Url } from "../encoding";
import { gatewayBaseToRelayUrl, resolveMachineRelayUrl } from "../hosts";
import { machineIdOf } from "../machineId";
import { parseRouteList } from "../probe";
import { type WebSocketLike } from "../relay/transport";
import { MachineSession } from "../sealed/machine";
import { SEALED_VERSION_IK, SEALED_VERSION_XX } from "../sealed/preamble";
import { generateEd25519Key, generateStaticKey, signEd25519, staticKeyFromSecret } from "../signature";
import { probeStatement } from "../statements";
import { createRelayStore, type KeyValueStorage } from "../stores";
import { YamuxSession } from "../yamux";
import { KnownRoutes, routeEntriesFromUrls } from "./known";
import { RouteManager } from "./manager";
import { isPlainHttpRoutePermitted } from "./network";
import { probeDirectRoute } from "./race";
import { RttEstimator } from "../rtt";

function buildSignedProbeAnswer(seed: Uint8Array, publicKey: Uint8Array, urlStr: string, routeUrl: string) {
  const u = new URL(urlStr);
  const nonceB64 = u.searchParams.get("nonce")!;
  const kind = u.searchParams.get("kind")!;
  const nonceDec = decodeBase64Url(nonceB64, 32);
  if (!nonceDec.ok) throw new Error("bad nonce");
  const machineId = machineIdOf(publicKey);
  const routeParsed = new URL(routeUrl);
  const via = "direct";
  const local = `${routeParsed.hostname}:${routeParsed.port || (routeParsed.protocol === "https:" ? 443 : 80)}`;
  const host = routeParsed.host;
  const sig = signEd25519(seed, probeStatement({ nonce: nonceDec.bytes, machineId, kind, via, local, host }));
  return {
    id: machineId,
    publicKey: encodeBase64Url(publicKey),
    via,
    local,
    host,
    signature: encodeBase64Url(sig),
  };
}

function createRelayFactory(machineSeed: Uint8Array, machineId: string, relayDomain: string, onDial: () => void) {
  return (): WebSocketLike => {
    onDial();
    const nowMs = Date.now();
    const machine = new MachineSession({
      staticKey: generateStaticKey(machineSeed, "machine", nowMs),
      machineId,
      relayHost: relayDomain,
    });
    const yamux = new YamuxSession({
      side: "server",
      onOutput: (b) => {
        machine.send(b);
        const o = machine.takeOutput();
        if (o.length > 0 && ws.readyState === 1) ws.onmessage?.({ data: o });
      },
      onIncomingStream: (stream) => {
        (async () => {
          await stream.readAll();
          const body = utf8Encode('{"ok":true}');
          await stream.write(utf8Encode(`HTTP/1.1 200 OK\r\nContent-Length: ${body.length}\r\n\r\n`));
          await stream.write(body);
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
                machine.decide({ type: "accept", kind: "device", ticket: null });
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

describe("RouteManager & network policies", () => {
  it("enforces plain HTTP local/private/explicit policy", () => {
    expect(isPlainHttpRoutePermitted("https://public.example")).toBe(true);
    expect(isPlainHttpRoutePermitted("http://192.0.2.10:18990")).toBe(false);
    expect(isPlainHttpRoutePermitted("http://192.0.2.10:18990", true)).toBe(true);
    expect(isPlainHttpRoutePermitted("http://192.168.1.10:18990")).toBe(true);
    expect(isPlainHttpRoutePermitted("http://100.64.0.5:18990")).toBe(true);
    expect(isPlainHttpRoutePermitted("http://mybox.local:18990")).toBe(true);
  });

  it("races direct LAN ahead of relay, fails over to relay off Wi-Fi, and switches back on Wi-Fi regain", async () => {
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const lanUrl = "http://192.168.1.10:18990";
    const relayUrl = `wss://relay.example/v1/sealed/${machineId}`;

    let lanUp = true;
    let relayDialed = 0;
    const transitions: string[] = [];

    const mgr = new RouteManager({
      machineId,
      pinnedKey: machineKey.publicKey,
      initialRoutes: routeEntriesFromUrls([lanUrl, relayUrl], true),
      explicitDirectUrls: [lanUrl],
      directHeadStartMs: 25,
      probeTimeoutMs: 50,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", Date.now()),
      webSocketFactory: createRelayFactory(machineKey.seed, machineId, "relay.example", () => {
        relayDialed += 1;
      }),
      probeFetch: (url) => {
        if (!lanUp) return Promise.reject(new Error("network unreachable"));
        return Promise.resolve({
          ok: true,
          status: 200,
          json: () => Promise.resolve(buildSignedProbeAnswer(machineKey.seed, machineKey.publicKey, url, lanUrl)),
        });
      },
      onRouteChange: (kind) => {
        if (kind) transitions.push(kind);
      },
    });

    const first = await mgr.resolveRoute();
    expect(first?.type).toBe("direct");
    expect(relayDialed).toBe(0);
    expect(transitions).toEqual(["direct"]);

    // Off Wi-Fi: direct fails, automatically falls back to encrypted relay.
    lanUp = false;
    const afterFail = await mgr.reportDirectFailure(lanUrl);
    expect(afterFail?.type).toBe("relay");
    expect(relayDialed).toBe(1);
    expect(transitions).toEqual(["direct", "relay"]);

    // Execute an HTTP request over the relay fallback route.
    if (afterFail?.type === "relay") {
      const res = await afterFail.session.fetch("/api/health");
      expect(res.status).toBe(200);
      expect(utf8Decode(await res.bytes())).toBe('{"ok":true}');
    }

    // Back on Wi-Fi: networkChanged clears hold-downs and immediately switches active route back to LAN.
    lanUp = true;
    const movedBack = await mgr.networkChanged();
    expect(movedBack).toBe(true);
    expect(mgr.getRouteKind()).toBe("direct");
    expect(transitions).toEqual(["direct", "relay", "direct"]);
    mgr.close();
  });

  it("learns routes from /api/connect RouteList and skips relay if sealed is empty", () => {
    const machineKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const known = new KnownRoutes();
    const list = parseRouteList({
      id: machineId,
      publicKey: encodeBase64Url(machineKey.publicKey),
      name: "Workstation",
      sealed: [],
      routes: [
        { kind: "lan", url: "http://192.168.1.11:18990", label: null, up: true },
        { kind: "relay", url: `wss://relay.example/v1/sealed/${machineId}`, label: null, up: true },
      ],
    });
    expect(list).not.toBeNull();
    known.applyRouteList(list!);
    expect(known.directCandidates(Date.now()).length).toBe(1);
    expect(known.relayCandidates(Date.now()).length).toBe(0);
    expect(utf8Encode("ok").length).toBe(2);
  });

  it("prefers regional gatewayUrl, updates RelayStore, and switches RouteManager relay clients", async () => {
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const defaultUrl = `wss://relay.example/v1/sealed/${machineId}`;
    const euUrl = `wss://eu-central.relay.example/v1/sealed/${machineId}`;

    expect(gatewayBaseToRelayUrl("https://eu-central.relay.example/", machineId)).toBe(euUrl);
    expect(gatewayBaseToRelayUrl("http://insecure.example", machineId)).toBeNull();
    expect(resolveMachineRelayUrl({ id: machineId, relayUrl: defaultUrl, gatewayUrl: "https://eu-central.relay.example" })).toBe(euUrl);
    expect(resolveMachineRelayUrl({ id: machineId, relayUrl: defaultUrl, gatewayUrl: null })).toBe(defaultUrl);
    expect(resolveMachineRelayUrl({ id: machineId, relayUrl: "" }, "relay.example")).toBe(defaultUrl);

    const backing = new Map<string, string>();
    const storage: KeyValueStorage = {
      getItem: (k) => Promise.resolve(backing.get(k) ?? null),
      setItem: (k, v) => {
        backing.set(k, v);
        return Promise.resolve();
      },
      deleteItem: (k) => {
        backing.delete(k);
        return Promise.resolve();
      },
    };
    const store = createRelayStore(storage, "test.relay");
    await store.saveRelayPin(machineId, machineKey.publicKey, defaultUrl, ["http://192.168.1.10:18990"]);
    expect(await store.setRelayUrl(euUrl)).toBe(true);
    expect(await store.setRelayUrl(euUrl)).toBe(false);
    expect(store.getState().routes.map((r) => r.url)).toEqual(["http://192.168.1.10:18990", euUrl]);

    const dialed: string[] = [];
    const mgr = new RouteManager({
      machineId,
      pinnedKey: machineKey.publicKey,
      initialRoutes: routeEntriesFromUrls([defaultUrl], true),
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", Date.now()),
      probeFetch: () => Promise.reject(new Error("unused")),
      webSocketFactory: (url) => {
        dialed.push(url);
        const domain = new URL(url).hostname;
        return createRelayFactory(machineKey.seed, machineId, domain, () => {})();
      },
    });
    const first = await mgr.resolveRoute();
    expect(first?.type).toBe("relay");
    expect(first?.route.url).toBe(defaultUrl);

    expect(mgr.setRelayUrl(euUrl)).toBe(true);
    expect(mgr.setRelayUrl(euUrl)).toBe(false);
    const second = await mgr.resolveRoute();
    expect(second?.type).toBe("relay");
    expect(second?.route.url).toBe(euUrl);
    expect(dialed).toEqual([defaultUrl, euUrl]);
    mgr.close();
  });

  it("dials relay at t=0 on cold start, holds down aborted blackholed LAN routes, and gives recently healthy direct a 50 ms head start", async () => {
    const nowMs = Date.now();
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const lanUrl = "http://192.168.1.10:18990";
    const relayUrl = `wss://relay.example/v1/sealed/${machineId}`;
    const events: string[] = [];

    const mgr = new RouteManager({
      machineId,
      pinnedKey: machineKey.publicKey,
      initialRoutes: routeEntriesFromUrls([lanUrl, relayUrl], true),
      explicitDirectUrls: [lanUrl],
      now: () => nowMs,
      probeTimeoutMs: 5_000,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      probeFetch: (_url, init) => {
        events.push("direct");
        return new Promise((_resolve, reject) => {
          init?.signal?.addEventListener("abort", () => reject(new Error("aborted")), { once: true });
        });
      },
      webSocketFactory: createRelayFactory(machineKey.seed, machineId, "relay.example", () => {
        events.push("relay");
      }),
    });

    const winner = await mgr.resolveRoute();
    expect(winner?.type).toBe("relay");
    expect(events).toEqual(["direct", "relay"]);
    // Blackholed LAN route aborted when relay won must be held down.
    expect(mgr.known.isHeldDown(lanUrl, nowMs)).toBe(true);
    expect(await mgr.probeLiveness(100)).toBe(true);

    // A recently healthy direct route gets a 50 ms head start so it wins without dialing relay.
    events.length = 0;
    const healthyMgr = new RouteManager({
      machineId,
      pinnedKey: machineKey.publicKey,
      initialRoutes: routeEntriesFromUrls([lanUrl, relayUrl], true),
      explicitDirectUrls: [lanUrl],
      now: () => nowMs,
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", nowMs),
      probeFetch: (url) => {
        events.push("direct");
        return Promise.resolve({
          ok: true,
          status: 200,
          json: () => Promise.resolve(buildSignedProbeAnswer(machineKey.seed, machineKey.publicKey, url, lanUrl)),
        });
      },
      webSocketFactory: createRelayFactory(machineKey.seed, machineId, "relay.example", () => {
        events.push("relay");
      }),
    });
    healthyMgr.known.markSucceeded(lanUrl, nowMs);
    const directWinner = await healthyMgr.resolveRoute();
    expect(directWinner?.type).toBe("direct");
    expect(events).toEqual(["direct"]);
    expect(await healthyMgr.probeLiveness(100)).toBe(true);
    mgr.close();
    healthyMgr.close();
  });

  it("forwards pinnedStaticKey, notifies on learn and rotation clear, and adapts direct probe deadlines to RTT", async () => {
    let fakeNow = 1_795_561_073_000;
    const machineKey = generateEd25519Key();
    const deviceKey = generateEd25519Key();
    const machineId = machineIdOf(machineKey.publicKey);
    const relayUrl = `wss://relay.example/v1/sealed/${machineId}`;
    const lanUrl = "http://192.168.1.10:18990";
    const initialStatic = staticKeyFromSecret(machineKey.seed, "machine", new Uint8Array(32).fill(0x21), fakeNow + 86_400_000);
    const staleStatic = new Uint8Array(32).fill(0x88);
    const offered: number[] = [];
    const learned: Uint8Array[] = [];
    let clearedCount = 0;

    const relayFactory = (): WebSocketLike => {
      const machine = new MachineSession({
        staticKey: initialStatic,
        machineId,
        relayHost: "relay.example",
        speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK],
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
            .receive(bytes, fakeNow)
            .then(() => {
              while (true) {
                const ev = machine.pollEvent();
                if (!ev) break;
                if (ev.type === "hello") machine.decide({ type: "accept", kind: "device" });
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

    const mgr = new RouteManager({
      machineId,
      pinnedKey: machineKey.publicKey,
      pinnedStaticKey: staleStatic,
      initialSealedVersions: [SEALED_VERSION_XX, SEALED_VERSION_IK],
      initialRoutes: routeEntriesFromUrls([relayUrl], true),
      getStaticKey: () => generateStaticKey(deviceKey.seed, "device", fakeNow),
      probeFetch: () => Promise.reject(new Error("unused")),
      webSocketFactory: relayFactory,
      now: () => fakeNow,
      onMachineStaticKey: (k) => learned.push(k),
      onMachineStaticKeyCleared: () => {
        clearedCount += 1;
      },
    });

    const route = await mgr.resolveRoute();
    expect(route?.type).toBe("relay");
    expect(offered).toEqual([SEALED_VERSION_IK, SEALED_VERSION_XX]);
    expect(clearedCount).toBe(1);
    expect(learned.at(-1)).toEqual(initialStatic.publicKey);
    expect(mgr.getPinnedStaticKey()).toEqual(initialStatic.publicKey);
    mgr.close();

    // Adaptive direct probe deadline: slow-but-healthy link raises probe timeout above 5s.
    vi.useFakeTimers();
    try {
      const slowProbeMgr = new RouteManager({
        machineId,
        pinnedKey: machineKey.publicKey,
        initialRoutes: routeEntriesFromUrls([lanUrl], true),
        explicitDirectUrls: [lanUrl],
        now: () => fakeNow,
        probeFetch: (url, init) => {
          const delayMs = 2_400;
          return new Promise((resolve, reject) => {
            const t = setTimeout(() => {
              resolve({
                ok: true,
                status: 200,
                json: () => Promise.resolve(buildSignedProbeAnswer(machineKey.seed, machineKey.publicKey, url, lanUrl)),
              });
            }, delayMs);
            init?.signal?.addEventListener(
              "abort",
              () => {
                clearTimeout(t);
                reject(new Error("aborted"));
              },
              { once: true },
            );
          });
        },
      });

      const resPromise = slowProbeMgr.resolveRoute();
      fakeNow += 2_400;
      await vi.advanceTimersByTimeAsync(2_410);
      expect((await resPromise)?.type).toBe("direct");
      expect(slowProbeMgr.getRttStats().sampleCount).toBe(1);
      expect(slowProbeMgr.getAdaptiveProbeTimeoutMs()).toBe(12_000);
      slowProbeMgr.close();

      // Verify probeDirectRoute actually waits past the default 5s deadline when RTT indicates high latency.
      const estimator = new RttEstimator();
      estimator.observe(1_800);
      estimator.observe(2_200);
      const lateProbePromise = probeDirectRoute(
        { kind: "lan", url: lanUrl, label: null, up: true, explicit: true },
        {
          fetchFn: (url, init) =>
            new Promise((resolve, reject) => {
              const t = setTimeout(
                () =>
                  resolve({
                    ok: true,
                    status: 200,
                    json: () => Promise.resolve(buildSignedProbeAnswer(machineKey.seed, machineKey.publicKey, url, lanUrl)),
                  }),
                5_600,
              );
              init?.signal?.addEventListener(
                "abort",
                () => {
                  clearTimeout(t);
                  reject(new Error("aborted"));
                },
                { once: true },
              );
            }),
          expectedId: machineId,
          pinnedKey: machineKey.publicKey,
          now: () => fakeNow,
          rttEstimator: estimator,
        },
      );
      fakeNow += 5_600;
      await vi.advanceTimersByTimeAsync(5_610);
      const lateOutcome = await lateProbePromise;
      expect(lateOutcome.ok).toBe(true);
      if (lateOutcome.ok) expect(lateOutcome.rttMs).toBe(5_600);
    } finally {
      vi.useRealTimers();
    }
  });
});
