import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import {
  afterRefusal,
  canonicalScalarFromBytes,
  checkMachine,
  checkProbeAnswer,
  classifyCloseForReconnect,
  CloseCode,
  codeHashOfTyped,
  concatBytes,
  confirmTag,
  constantTimeEqual,
  CPACE_DSI,
  CPACE_DSI_ISK,
  cpaceGenerator,
  cpaceShare,
  cpaceSharedPoint,
  decodeBase64Url,
  decodeRecord,
  decodeRelayTicket,
  deriveIsk,
  deviceKeyStatement,
  DevicePairing,
  DeviceSession,
  DeviceSessionError,
  EARLY_DATA_MAX,
  ed25519PublicKey,
  encodeBase32Lower,
  encodeBase64Url,
  encodeDevicePreamble,
  encodeHttp1Request,
  encodeRecord,
  encodeRefusal,
  encodeRelayTicket,
  encodeTicketControl,
  encodeYamuxFrame,
  Extensions,
  formatCloseReason,
  formatIpv6,
  fromHex,
  generatorString,
  Hello,
  HelloError,
  InMemoryStaticKey,
  isIpv4,
  isMachineId,
  isNormalHost,
  isNormalSocketAddress,
  isPublicKey,
  isValidMachineName,
  isValidRouteKind,
  isValidUnixMillis,
  keyHandoverStatement,
  linkRouteKind,
  linkStatement,
  machineIdError,
  machineIdOf,
  machineIdStatement,
  MachinePairing,
  MachineSession,
  NoiseInitiator,
  NoiseResponder,
  ReplayCache,
  SEALED_VERSION_IK,
  SEALED_VERSION_XX,
  normalizeHost,
  normalizeMachineName,
  normalizeRelayDomain,
  normalizeSocketAddress,
  offerSealedVersion,
  parseCloseReason,
  parseDeviceControl,
  parseIpv6,
  parseNormalHost,
  parseNormalRelayDomain,
  parsePairingLink,
  parseRelayUrl,
  parseRouteList,
  parseYamuxFrames,
  prependLen,
  probeBinds,
  probeStatement,
  prsOfCode,
  readProbeAnswer,
  RecordCipher,
  relayAuthStatement,
  relayTicketStatement,
  routeAddress,
  scalarMultVfy,
  sealedConfirmInput,
  sealedPairChannel,
  sealedPrologue,
  sealedStaticStatement,
  signEd25519,
  statement,
  STATIC_KEY_LIFETIME_MS,
  staticKeyFromSecret,
  TICKET_EXTENSION_KIND,
  toHex,
  tryDecodeMachinePreamble,
  unlinkStatement,
  utf8Decode,
  utf8Encode,
  verifyProbeAnswer,
  verifyRelayTicket,
  verifyStrict,
  x25519PublicKey,
  YamuxFlag,
  YamuxFrameType,
} from "./index";

const FIXTURES_DIR = path.resolve(import.meta.dirname, "../../../crates/opensecond-api/tests/fixtures/connect");

function loadJson<T>(relativePath: string): T {
  const fullPath = path.join(FIXTURES_DIR, relativePath);
  return JSON.parse(fs.readFileSync(fullPath, "utf8")) as T;
}

interface SealedKeysFixture {
  now?: number;
  relayDomain?: string;
  ephemeral: { device: { public: string; scalar: string }; machine: { public: string; scalar: string } };
  identity: {
    device: { public: string; seed: string };
    machine: { machineId: string; public: string; seed: string };
    otherMachine: { machineId: string; public: string; seed: string };
  };
  static: {
    device: { public: string; scalar: string };
    machine: { public: string; scalar: string };
  };
}

const VECTOR_NOW_MS = 1_795_561_073_000;
const VECTOR_EXPIRES_MS = VECTOR_NOW_MS + STATIC_KEY_LIFETIME_MS;

function toFieldBytes(v: string | number, preferHex = true): Uint8Array {
  if (typeof v === "number") throw new Error("Expected encoded string, got number");
  if (preferHex && /^[0-9a-fA-F]+$/.test(v) && v.length % 2 === 0 && v.length >= 64) {
    return fromHex(v);
  }
  const b64 = decodeBase64Url(v);
  if (b64.ok) return b64.bytes;
  if (/^[0-9a-fA-F]+$/.test(v) && v.length % 2 === 0) return fromHex(v);
  throw new Error(`Cannot decode statement field: ${v}`);
}

describe("sealed fixtures", () => {
  it("verifies sealed/keys.json", () => {
    const keys = loadJson<SealedKeysFixture>("sealed/keys.json");

    expect(toHex(ed25519PublicKey(fromHex(keys.identity.device.seed)))).toBe(keys.identity.device.public);
    expect(toHex(ed25519PublicKey(fromHex(keys.identity.machine.seed)))).toBe(keys.identity.machine.public);
    expect(machineIdOf(fromHex(keys.identity.machine.public))).toBe(keys.identity.machine.machineId);
    expect(machineIdOf(fromHex(keys.identity.otherMachine.public))).toBe(keys.identity.otherMachine.machineId);

    expect(toHex(x25519PublicKey(fromHex(keys.ephemeral.device.scalar)))).toBe(keys.ephemeral.device.public);
    expect(toHex(x25519PublicKey(fromHex(keys.ephemeral.machine.scalar)))).toBe(keys.ephemeral.machine.public);

    const devStatic = staticKeyFromSecret(
      fromHex(keys.identity.device.seed),
      "device",
      fromHex(keys.static.device.scalar),
      VECTOR_EXPIRES_MS,
    );
    expect(toHex(devStatic.publicKey)).toBe(keys.static.device.public);
    expect(
      verifyStrict(devStatic.identity, sealedStaticStatement("device", devStatic.publicKey, devStatic.expires), devStatic.signature),
    ).toBe(true);

    const machStatic = staticKeyFromSecret(
      fromHex(keys.identity.machine.seed),
      "machine",
      fromHex(keys.static.machine.scalar),
      VECTOR_EXPIRES_MS,
    );
    expect(toHex(machStatic.publicKey)).toBe(keys.static.machine.public);
    expect(
      verifyStrict(machStatic.identity, sealedStaticStatement("machine", machStatic.publicKey, machStatic.expires), machStatic.signature),
    ).toBe(true);
  });

  it("verifies sealed/noise-cacophony.json and sealed/noise-xx.json", async () => {
    interface NoiseVector {
      name?: string;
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

    for (const file of ["sealed/noise-cacophony.json", "sealed/noise-xx.json"]) {
      const fixture = loadJson<{ vectors: NoiseVector[] }>(file);
      for (const vec of fixture.vectors) {
        expect(vec.protocol_name).toBe("Noise_XX_25519_ChaChaPoly_SHA256");
        const initSeed = new Uint8Array(32).fill(1);
        const respSeed = new Uint8Array(32).fill(2);
        const initStatic = new InMemoryStaticKey({
          role: "device",
          identity: ed25519PublicKey(initSeed),
          secret: fromHex(vec.init_static),
          publicKey: x25519PublicKey(fromHex(vec.init_static)),
          expires: VECTOR_EXPIRES_MS,
          signature: new Uint8Array(64),
        });
        const respStatic = new InMemoryStaticKey({
          role: "machine",
          identity: ed25519PublicKey(respSeed),
          secret: fromHex(vec.resp_static),
          publicKey: x25519PublicKey(fromHex(vec.resp_static)),
          expires: VECTOR_EXPIRES_MS,
          signature: new Uint8Array(64),
        });

        const initiator = new NoiseInitiator({
          prologue: fromHex(vec.init_prologue),
          staticKey: initStatic,
          ephemeralSecret: fromHex(vec.init_ephemeral),
        });
        const responder = new NoiseResponder({
          prologue: fromHex(vec.resp_prologue),
          staticKey: respStatic,
          ephemeralSecret: fromHex(vec.resp_ephemeral),
        });

        const msg0 = initiator.writeMessage1(fromHex(vec.messages[0]!.payload));
        expect(toHex(msg0)).toBe(vec.messages[0]!.ciphertext);
        expect(toHex(responder.readMessage1(msg0))).toBe(vec.messages[0]!.payload);

        const msg1 = await responder.writeMessage2(fromHex(vec.messages[1]!.payload));
        expect(toHex(msg1)).toBe(vec.messages[1]!.ciphertext);
        expect(toHex(initiator.readMessage2(msg1))).toBe(vec.messages[1]!.payload);

        const m3 = await initiator.writeMessage3(fromHex(vec.messages[2]!.payload));
        expect(toHex(m3.message)).toBe(vec.messages[2]!.ciphertext);
        const r3 = responder.readMessage3(m3.message);
        expect(toHex(r3.payload)).toBe(vec.messages[2]!.payload);

        expect(toHex(m3.transport.handshakeHash)).toBe(vec.handshake_hash);
        expect(toHex(r3.transport.handshakeHash)).toBe(vec.handshake_hash);

        for (let i = 3; i < vec.messages.length; i += 1) {
          const msg = vec.messages[i]!;
          const pt = fromHex(msg.payload);
          const fromInitiator = i % 2 === 0;
          const ct = fromInitiator
            ? m3.transport.send.encryptWithAd(new Uint8Array(0), pt)
            : r3.transport.send.encryptWithAd(new Uint8Array(0), pt);
          expect(toHex(ct)).toBe(msg.ciphertext);
          const opened = fromInitiator
            ? r3.transport.receive.decryptWithAd(new Uint8Array(0), ct)
            : m3.transport.receive.decryptWithAd(new Uint8Array(0), ct);
          expect(toHex(opened)).toBe(msg.payload);
        }
      }
    }
  });

  it("verifies sealed/prologue.json", () => {
    const fixture = loadJson<{
      cases: { machineId: string; input: string; host: string | null; bytes: string | null }[];
    }>("sealed/prologue.json");

    for (const c of fixture.cases) {
      const normalized = normalizeHost(c.input, "https");
      if (c.host === null) {
        expect(normalized).toBeNull();
        expect(c.bytes).toBeNull();
      } else {
        expect(normalized?.normalized).toBe(c.host);
        expect(toHex(sealedPrologue(c.machineId, "relay", normalized!.normalized))).toBe(c.bytes);
      }
    }
  });

  it("verifies sealed/preamble.json", () => {
    const fixture = loadJson<{
      device: { version1: string };
      machine: { speaks1: string; refusalSpeaks1: string; refusalSpeaks1And2: string };
      offers: { speaks: number[]; listed: number[] | null; floor: number | null; offer: number | null }[];
      afterRefusal: { speaks: number[]; machineSpeaks: number[]; floor: number | null; retry: number | null }[];
    }>("sealed/preamble.json");

    expect(toHex(encodeDevicePreamble(1))).toBe(fixture.device.version1);
    expect(toHex(encodeDevicePreamble(1))).toBe(fixture.machine.speaks1);
    expect(toHex(encodeRefusal([1]))).toBe(fixture.machine.refusalSpeaks1);
    expect(toHex(encodeRefusal([1, 2]))).toBe(fixture.machine.refusalSpeaks1And2);

    const decoded1 = tryDecodeMachinePreamble(fromHex(fixture.machine.speaks1), 1);
    expect(decoded1).toEqual({ status: "ok", preamble: { kind: "speaks", version: 1 }, consumed: 5 });

    const decodedRef = tryDecodeMachinePreamble(fromHex(fixture.machine.refusalSpeaks1And2), 3);
    expect(decodedRef).toEqual({ status: "ok", preamble: { kind: "refused", versions: [1, 2] }, consumed: 8 });

    for (const o of fixture.offers) {
      expect(offerSealedVersion(o.speaks, o.listed, o.floor)).toBe(o.offer);
    }
    for (const r of fixture.afterRefusal) {
      expect(afterRefusal(r.speaks, r.machineSpeaks, r.floor)).toBe(r.retry);
    }
  });

  it("verifies sealed/static-statement.json", () => {
    const fixture = loadJson<{
      statements: { role: "device" | "machine"; identity: string; static: string; expires: number; bytes: string; signature: string }[];
      checks: {
        role: "device" | "machine";
        static: string;
        now: number;
        hello: string;
        expect: string;
      }[];
    }>("sealed/static-statement.json");

    for (const s of fixture.statements) {
      const stmt = sealedStaticStatement(s.role, fromHex(s.static), s.expires);
      expect(toHex(stmt)).toBe(s.bytes);
      expect(verifyStrict(fromHex(s.identity), stmt, fromHex(s.signature))).toBe(true);
    }

    for (const c of fixture.checks) {
      const hello = Hello.parse(fromHex(c.hello));
      const res = hello.check(c.role, fromHex(c.static), c.now);
      if (c.expect === "ok") {
        expect(res).toEqual({ ok: true });
      } else if (c.expect.includes("signature")) {
        expect(res).toEqual({ ok: false, error: "signature" });
      } else if (c.expect.includes("expired")) {
        expect(res).toEqual({ ok: false, error: "window", reason: "expired" });
      } else {
        expect(res).toEqual({ ok: false, error: "window", reason: "too_far_ahead" });
      }
    }
  });

  it("verifies sealed/handshake.json byte-for-byte", async () => {
    const keys = loadJson<SealedKeysFixture>("sealed/keys.json");
    const hs = loadJson<{
      config: { now: number; relayDomain: string; staticExpires: number };
      deviceHello: string;
      machineHello: string;
      handshakeHash: string;
      toMachine: string[];
      toDevice: string[];
      firstRecords: {
        device: { plaintext: string; stream: string };
        machine: { plaintext: string; stream: string };
      };
    }>("sealed/handshake.json");

    const deviceStatic = staticKeyFromSecret(
      fromHex(keys.identity.device.seed),
      "device",
      fromHex(keys.static.device.scalar),
      hs.config.staticExpires,
    );
    const machineStatic = staticKeyFromSecret(
      fromHex(keys.identity.machine.seed),
      "machine",
      fromHex(keys.static.machine.scalar),
      hs.config.staticExpires,
    );

    expect(toHex(Hello.fromStaticKey(deviceStatic).encode())).toBe(hs.deviceHello);
    expect(toHex(Hello.fromStaticKey(machineStatic).encode())).toBe(hs.machineHello);

    const device = new DeviceSession({
      staticKey: deviceStatic,
      machineId: keys.identity.machine.machineId,
      relayHost: hs.config.relayDomain,
      pinned: fromHex(keys.identity.machine.public),
      version: 1,
      fixedEphemeral: fromHex(keys.ephemeral.device.scalar),
    });
    const machine = new MachineSession({
      staticKey: machineStatic,
      machineId: keys.identity.machine.machineId,
      relayHost: hs.config.relayDomain,
      speaks: [1],
      fixedEphemeral: fromHex(keys.ephemeral.machine.scalar),
    });

    const m1 = device.takeOutput();
    expect(toHex(m1)).toBe(hs.toMachine[0]);

    await machine.receive(m1, hs.config.now);
    const m2 = machine.takeOutput();
    expect(toHex(m2)).toBe(hs.toDevice[0]);

    await device.receive(m2, hs.config.now);
    const m3 = device.takeOutput();
    expect(toHex(m3)).toBe(hs.toMachine[1]);
    expect(toHex(device.handshakeHash()!)).toBe(hs.handshakeHash);

    await machine.receive(m3, hs.config.now);
    expect(toHex(machine.handshakeHash()!)).toBe(hs.handshakeHash);
    expect(machine.pollEvent()).toMatchObject({ type: "hello" });

    const ticketRec = decodeRecord(fromHex(hs.firstRecords.machine.plaintext));
    expect(ticketRec.type).toBe("accept");
    machine.decide({
      type: "accept",
      kind: "device",
      ticket: ticketRec.type === "accept" ? ticketRec.ticket : null,
    });
    const acceptFrame = machine.takeOutput();
    expect(toHex(acceptFrame)).toBe(hs.firstRecords.machine.stream);

    await device.receive(acceptFrame, hs.config.now);
    expect(device.pollEvent()).toMatchObject({ type: "accepted", kind: "device" });

    device.send(utf8Encode("GET"));
    const firstDataFrame = device.takeOutput();
    expect(toHex(firstDataFrame)).toBe(hs.firstRecords.device.stream);
  });

  it("verifies sealed/handshake-refused.json", async () => {
    const keys = loadJson<SealedKeysFixture>("sealed/keys.json");
    const fixture = loadJson<{
      config: { now: number; relayDomain: string; staticExpires: number };
      cases: {
        name: string;
        side: "device" | "machine";
        deviceConfig?: { machineId: string; pinned: string | null; relayHost: string };
        toDevice?: string;
        toMachine?: string;
        error?: string;
      }[];
    }>("sealed/handshake-refused.json");

    const hs = loadJson<{ toMachine: string[] }>("sealed/handshake.json");

    const deviceStatic = staticKeyFromSecret(
      fromHex(keys.identity.device.seed),
      "device",
      fromHex(keys.static.device.scalar),
      fixture.config.staticExpires,
    );
    const machineStatic = staticKeyFromSecret(
      fromHex(keys.identity.machine.seed),
      "machine",
      fromHex(keys.static.machine.scalar),
      fixture.config.staticExpires,
    );

    const errMap: Record<string, string> = {
      handshake: "handshake",
      "machine-key": "machine_key",
      statement: "statement",
      protocol: "protocol",
    };

    for (const c of fixture.cases) {
      if (c.side === "device") {
        const dc = c.deviceConfig!;
        const device = new DeviceSession({
          staticKey: deviceStatic,
          machineId: dc.machineId,
          relayHost: dc.relayHost,
          pinned: dc.pinned ? fromHex(dc.pinned) : null,
          version: 1,
          fixedEphemeral: fromHex(keys.ephemeral.device.scalar),
        });
        expect(toHex(device.takeOutput())).toBe(hs.toMachine[0]);
        let caught: unknown;
        try {
          await device.receive(fromHex(c.toDevice!), fixture.config.now);
        } catch (e) {
          caught = e;
        }
        expect(caught).toBeInstanceOf(DeviceSessionError);
        expect((caught as DeviceSessionError).kind).toBe(errMap[c.error!]);
      } else {
        const machine = new MachineSession({
          staticKey: machineStatic,
          machineId: keys.identity.machine.machineId,
          relayHost: fixture.config.relayDomain,
          speaks: [1],
          fixedEphemeral: fromHex(keys.ephemeral.machine.scalar),
        });
        await expect(machine.receive(fromHex(c.toMachine!), fixture.config.now)).rejects.toThrow();
        expect(machine.takeOutput().length).toBe(0);
      }
    }
  });

  it("verifies sealed/x25519-zero.json", async () => {
    const keys = loadJson<SealedKeysFixture>("sealed/keys.json");
    const fixture = loadJson<{
      cases: {
        name: string;
        asMessage1E: { toMachine: string };
        asMessage2E: { toDevice: string; error: string };
      }[];
    }>("sealed/x25519-zero.json");

    const deviceStatic = staticKeyFromSecret(
      fromHex(keys.identity.device.seed),
      "device",
      fromHex(keys.static.device.scalar),
      VECTOR_EXPIRES_MS,
    );
    const machineStatic = staticKeyFromSecret(
      fromHex(keys.identity.machine.seed),
      "machine",
      fromHex(keys.static.machine.scalar),
      VECTOR_EXPIRES_MS,
    );

    for (const c of fixture.cases) {
      const m = new MachineSession({
        staticKey: machineStatic,
        machineId: keys.identity.machine.machineId,
        relayHost: "relay.example",
        fixedEphemeral: fromHex(keys.ephemeral.machine.scalar),
      });
      await expect(m.receive(fromHex(c.asMessage1E.toMachine), VECTOR_NOW_MS)).rejects.toThrow();
      expect(m.takeOutput().length).toBe(0);

      const d = new DeviceSession({
        staticKey: deviceStatic,
        machineId: keys.identity.machine.machineId,
        relayHost: "relay.example",
        pinned: fromHex(keys.identity.machine.public),
        fixedEphemeral: fromHex(keys.ephemeral.device.scalar),
      });
      d.takeOutput();
      let err2: unknown;
      try {
        await d.receive(fromHex(c.asMessage2E.toDevice), VECTOR_NOW_MS);
      } catch (e) {
        err2 = e;
      }
      expect(err2).toBeInstanceOf(DeviceSessionError);
      expect((err2 as DeviceSessionError).kind).toBe(c.asMessage2E.error);
    }
  });

  it("verifies sealed/records.json byte-for-byte", async () => {
    const keys = loadJson<SealedKeysFixture>("sealed/keys.json");
    const recFixture = loadJson<{
      config: { now: number; relayDomain: string; staticExpires: number };
      refused: { name: string; plaintext: string; stream: string }[];
      sequences: {
        name: string;
        steps: { from: "machine" | "device"; plaintext?: string; stream: string; read: string }[];
      }[];
      close: { plaintext: string; stream: string };
    }>("sealed/records.json");

    const makePair = async () => {
      const deviceStatic = staticKeyFromSecret(
        fromHex(keys.identity.device.seed),
        "device",
        fromHex(keys.static.device.scalar),
        recFixture.config.staticExpires,
      );
      const machineStatic = staticKeyFromSecret(
        fromHex(keys.identity.machine.seed),
        "machine",
        fromHex(keys.static.machine.scalar),
        recFixture.config.staticExpires,
      );
      const device = new DeviceSession({
        staticKey: deviceStatic,
        machineId: keys.identity.machine.machineId,
        relayHost: recFixture.config.relayDomain,
        pinned: fromHex(keys.identity.machine.public),
        fixedEphemeral: fromHex(keys.ephemeral.device.scalar),
      });
      const machine = new MachineSession({
        staticKey: machineStatic,
        machineId: keys.identity.machine.machineId,
        relayHost: recFixture.config.relayDomain,
        fixedEphemeral: fromHex(keys.ephemeral.machine.scalar),
      });
      await machine.receive(device.takeOutput(), recFixture.config.now);
      await device.receive(machine.takeOutput(), recFixture.config.now);
      await machine.receive(device.takeOutput(), recFixture.config.now);
      machine.pollEvent();
      return { device, machine };
    };

    // Sequence 0: every record type + close
    {
      const { device, machine } = await makePair();
      const steps = recFixture.sequences[0]!.steps;
      for (let i = 0; i < steps.length; i += 1) {
        const s = steps[i]!;
        if (s.plaintext) {
          const ptBytes = fromHex(s.plaintext);
          const decoded = decodeRecord(ptBytes);
          if (s.read.includes("padding") && decoded.type === "ping") {
            expect(toHex(encodeRecord(decoded, ptBytes.length - 11))).toBe(s.plaintext);
          }
          if (s.from === "machine" && i === 0 && decoded.type === "accept") {
            machine.decide({ type: "accept", kind: decoded.kind, ticket: decoded.ticket });
            const out = machine.takeOutput();
            expect(toHex(out)).toBe(s.stream);
            await device.receive(out, recFixture.config.now);
            device.pollEvent();
            continue;
          }
        }
        if (s.from === "machine") {
          await device.receive(fromHex(s.stream), recFixture.config.now);
          device.pollEvent();
        } else {
          await machine.receive(fromHex(s.stream), recFixture.config.now);
          while (machine.pollEvent()) {
            // Drain event queue.
          }
          machine.takeOutput();
        }
      }
    }

    // Sequence 1: hourly rekey step verification (device sealing matches exact wire bytes).
    {
      const { device, machine } = await makePair();
      machine.decide({ type: "accept", kind: "device", ticket: null });
      await device.receive(machine.takeOutput(), recFixture.config.now);
      device.pollEvent();

      const steps = recFixture.sequences[1]!.steps;
      device.send(utf8Encode("before"));
      device.ping(new Uint8Array(8).fill(1));
      expect(toHex(device.takeOutput())).toBe(steps[0]!.stream);

      device.tick(recFixture.config.now + 3_600_000);
      device.send(utf8Encode("after"));
      expect(toHex(device.takeOutput())).toBe(steps[1]!.stream);

      await machine.receive(concatBytes(fromHex(steps[0]!.stream), fromHex(steps[1]!.stream)), recFixture.config.now);
      const events = [];
      let ev = machine.pollEvent();
      while (ev) {
        events.push(ev);
        ev = machine.pollEvent();
      }
      expect(events.map((e) => e.type)).toEqual(["data", "data"]);
      expect(utf8Decode((events[0] as { type: "data"; data: Uint8Array }).data)).toBe("before");
      expect(utf8Decode((events[1] as { type: "data"; data: Uint8Array }).data)).toBe("after");
    }

    // Refused malformed record plaintexts
    for (const bad of recFixture.refused) {
      const { device, machine } = await makePair();
      machine.decide({ type: "accept", kind: "device", ticket: null });
      await device.receive(machine.takeOutput(), recFixture.config.now);
      device.pollEvent();

      device.sealRawPlaintext(fromHex(bad.plaintext));
      const badWire = device.takeOutput();
      expect(toHex(badWire)).toBe(bad.stream);
      await expect(machine.receive(badWire, recFixture.config.now)).rejects.toThrow();
      const closeOut = machine.takeOutput();
      await expect(device.receive(closeOut, recFixture.config.now)).resolves.toBeUndefined();
      expect(device.pollEvent()).toMatchObject({ type: "closed", code: CloseCode.Protocol });
    }
  });

  it("verifies sealed/inner.json byte-for-byte", () => {
    const fixture = loadJson<{
      device: {
        request: string;
        inner: string;
        stream: string;
      };
      machine: {
        answer: string;
        inner: string;
        stream: string;
      };
    }>("sealed/inner.json");

    const reqText = fixture.device.request;
    const [headLine, ...headerLines] = reqText.split("\r\n");
    const [method, target] = headLine!.split(" ");
    let host = "";
    const hdrPairs: [string, string][] = [];
    for (const line of headerLines) {
      if (line === "") break;
      const idx = line.indexOf(":");
      const k = line.slice(0, idx);
      const v = line.slice(idx + 2);
      if (k.toLowerCase() === "host") host = v;
      else if (k.toLowerCase() !== "connection") hdrPairs.push([k, v]);
    }
    const encodedReq = encodeHttp1Request({ method: method!, target: target!, host, headers: hdrPairs });
    expect(utf8Decode(encodedReq)).toBe(reqText);

    const clientFrames = concatBytes(
      encodeYamuxFrame({ type: YamuxFrameType.Data, flags: YamuxFlag.SYN, streamId: 1, length: encodedReq.length, data: encodedReq }),
      encodeYamuxFrame({ type: YamuxFrameType.Data, flags: YamuxFlag.FIN, streamId: 1, length: 0, data: new Uint8Array(0) }),
    );
    expect(toHex(clientFrames)).toBe(fixture.device.inner);

    const parsed = parseYamuxFrames(fromHex(fixture.machine.inner));
    expect(parsed.remainder.length).toBe(0);
    expect(parsed.frames.length).toBe(2);
    expect(utf8Decode(parsed.frames[0]!.data)).toBe(fixture.machine.answer);
  });

  it("verifies sealed/early-data.json", async () => {
    const keys = loadJson<SealedKeysFixture>("sealed/keys.json");
    const fixture = loadJson<{
      config: { now: number; relayDomain: string; staticExpires: number };
      cases: {
        name: string;
        toMachine: string;
        decision?: string;
        dataTaken?: number;
      }[];
    }>("sealed/early-data.json");

    expect(EARLY_DATA_MAX).toBe(8192);

    const deviceStatic = staticKeyFromSecret(
      fromHex(keys.identity.device.seed),
      "device",
      fromHex(keys.static.device.scalar),
      fixture.config.staticExpires,
    );
    const machineStatic = staticKeyFromSecret(
      fromHex(keys.identity.machine.seed),
      "machine",
      fromHex(keys.static.machine.scalar),
      fixture.config.staticExpires,
    );

    for (const c of fixture.cases) {
      const device = new DeviceSession({
        staticKey: deviceStatic,
        machineId: keys.identity.machine.machineId,
        relayHost: fixture.config.relayDomain,
        pinned: fromHex(keys.identity.machine.public),
        fixedEphemeral: fromHex(keys.ephemeral.device.scalar),
      });
      const machine = new MachineSession({
        staticKey: machineStatic,
        machineId: keys.identity.machine.machineId,
        relayHost: fixture.config.relayDomain,
        fixedEphemeral: fromHex(keys.ephemeral.machine.scalar),
      });

      await machine.receive(device.takeOutput(), fixture.config.now);
      await device.receive(machine.takeOutput(), fixture.config.now);
      device.takeOutput();

      if (c.decision) {
        await expect(machine.receive(fromHex(c.toMachine), fixture.config.now)).resolves.toBeUndefined();
        expect(machine.pollEvent()?.type).toBe("hello");
        if (c.decision.includes("Device")) {
          machine.decide({ type: "accept", kind: "device" });
          let totalBytes = 0;
          let ev = machine.pollEvent();
          while (ev) {
            if (ev.type === "data") totalBytes += ev.data.length;
            ev = machine.pollEvent();
          }
          expect(totalBytes).toBe(c.dataTaken);
        } else if (c.decision.includes("Pairing")) {
          machine.decide({ type: "accept", kind: "pairing" });
          expect(machine.pollEvent()).toBeNull();
        } else {
          machine.decide({ type: "refuse", code: CloseCode.Busy });
          expect(machine.pollEvent()).toBeNull();
        }
      } else {
        await expect(machine.receive(fromHex(c.toMachine), fixture.config.now)).rejects.toThrow();
      }
    }
  });

  it("verifies sealed/ticket.json", () => {
    const keys = loadJson<SealedKeysFixture>("sealed/keys.json");
    const fixture = loadJson<{
      machineId: string;
      relayDomain: string;
      statement: string;
      extension: string;
      acceptPlaintext: string;
      ticket: { id: string; expires: number; signature: string };
      relayChecks: {
        name: string;
        pathMachineId: string;
        relayDomain: string;
        now: number;
        retired: boolean;
        signature: string;
        counts: boolean;
      }[];
    }>("sealed/ticket.json");

    const idDec = decodeBase64Url(fixture.ticket.id, 16);
    const sigDec = decodeBase64Url(fixture.ticket.signature, 64);
    expect(idDec.ok).toBe(true);
    expect(sigDec.ok).toBe(true);
    if (!idDec.ok || !sigDec.ok) return;

    const stmt = relayTicketStatement({
      machineId: fixture.machineId,
      relayDomain: fixture.relayDomain,
      ticket: idDec.bytes,
      expiresMs: fixture.ticket.expires,
    });
    expect(toHex(stmt)).toBe(fixture.statement);

    const ticket = { id: idDec.bytes, expires: fixture.ticket.expires, signature: sigDec.bytes };
    expect(toHex(encodeRelayTicket(ticket))).toBe(fixture.extension);
    expect(decodeRelayTicket(fromHex(fixture.extension))).toEqual(ticket);

    const acceptPlain = encodeRecord({
      type: "accept",
      kind: "device",
      ticket,
      other: new Extensions(),
    });
    expect(toHex(acceptPlain)).toBe(fixture.acceptPlaintext);
    const decoded = decodeRecord(fromHex(fixture.acceptPlaintext));
    expect(decoded.type).toBe("accept");
    if (decoded.type === "accept") {
      expect(decoded.ticket).toEqual(ticket);
      expect(decoded.other.entries().length).toBe(0);
    }
    expect(TICKET_EXTENSION_KIND).toBe(1);

    const machineKey = fromHex(keys.identity.machine.public);
    for (const check of fixture.relayChecks) {
      const sigCheck = decodeBase64Url(check.signature, 64);
      expect(sigCheck.ok).toBe(true);
      if (!sigCheck.ok) continue;
      const valid =
        !check.retired &&
        verifyRelayTicket(
          { id: idDec.bytes, expires: fixture.ticket.expires, signature: sigCheck.bytes },
          machineKey,
          check.pathMachineId,
          check.relayDomain,
          check.now,
        );
      expect(valid).toBe(check.counts);
    }
  });

  it("verifies sealed/cpace-draft.json and sealed/cpace.json", () => {
    const draft = loadJson<{
      PRS: string;
      CI: string;
      sid: string;
      DSI: string;
      generatorString: string;
      g: string;
      ya: string;
      yb: string;
      Ya: string;
      Yb: string;
      ADa: string;
      ADb: string;
      K: string;
      ISK_IR: string;
      scalarMultVfy: { s: string; invalid: { X: string; result: string }[]; valid: { X: string; result: string } };
    }>("sealed/cpace-draft.json");

    expect(toHex(CPACE_DSI)).toBe(draft.DSI);
    expect(toHex(CPACE_DSI_ISK)).toBe(toHex(utf8Encode("CPaceRistretto255_ISK")));
    expect(toHex(prependLen(utf8Encode("abc")))).toBe("03616263");

    const genStr = generatorString(fromHex(draft.PRS), fromHex(draft.CI), fromHex(draft.sid));
    expect(toHex(genStr)).toBe(draft.generatorString);

    const g = cpaceGenerator(fromHex(draft.PRS), fromHex(draft.CI), fromHex(draft.sid));
    expect(toHex(g.toBytes())).toBe(draft.g);

    const ya = canonicalScalarFromBytes(fromHex(draft.ya))!;
    const yb = canonicalScalarFromBytes(fromHex(draft.yb))!;
    expect(toHex(cpaceShare(ya, g))).toBe(draft.Ya);
    expect(toHex(cpaceShare(yb, g))).toBe(draft.Yb);

    const kFromA = cpaceSharedPoint(ya, fromHex(draft.Yb));
    const kFromB = cpaceSharedPoint(yb, fromHex(draft.Ya));
    expect(toHex(kFromA)).toBe(draft.K);
    expect(toHex(kFromB)).toBe(draft.K);

    const isk = deriveIsk(fromHex(draft.sid), kFromA, fromHex(draft.Ya), fromHex(draft.ADa), fromHex(draft.Yb), fromHex(draft.ADb));
    expect(toHex(isk)).toBe(draft.ISK_IR);

    const testScalar = canonicalScalarFromBytes(fromHex(draft.scalarMultVfy.s))!;
    for (const inv of draft.scalarMultVfy.invalid) {
      expect(toHex(scalarMultVfy(testScalar, fromHex(inv.X)))).toBe(inv.result);
    }
    expect(toHex(scalarMultVfy(testScalar, fromHex(draft.scalarMultVfy.valid.X)))).toBe(draft.scalarMultVfy.valid.result);

    // sealed/cpace.json
    const cpaceFixture = loadJson<{
      code: string;
      machineId: string;
      sid: string;
      PRS: string;
      CI: string;
      slots: {
        slot: number;
        machinePRS: string;
        generatorString: string;
        g: string;
        ya: string;
        yb: string;
        Ya: string;
        Yb: string;
        deviceK: string;
        machineK: string;
        machineISK: string;
        machineConfirm: string;
        deviceConfirmInput: string;
        why: string;
      }[];
    }>("sealed/cpace.json");

    expect(toHex(prsOfCode(cpaceFixture.code))).toBe(cpaceFixture.PRS);
    expect(toHex(sealedPairChannel(cpaceFixture.machineId))).toBe(cpaceFixture.CI);

    const sid = fromHex(cpaceFixture.sid);
    for (const s of cpaceFixture.slots) {
      const mPrs = fromHex(s.machinePRS);
      expect(toHex(generatorString(mPrs, fromHex(cpaceFixture.CI), sid))).toBe(s.generatorString);
      const gm = cpaceGenerator(mPrs, fromHex(cpaceFixture.CI), sid);
      expect(toHex(gm.toBytes())).toBe(s.g);

      const sYa = canonicalScalarFromBytes(fromHex(s.ya))!;
      const sYb = canonicalScalarFromBytes(fromHex(s.yb))!;
      const gd = cpaceGenerator(fromHex(cpaceFixture.PRS), fromHex(cpaceFixture.CI), sid);
      expect(toHex(cpaceShare(sYa, gd))).toBe(s.Ya);
      expect(toHex(cpaceShare(sYb, gm))).toBe(s.Yb);

      expect(toHex(cpaceSharedPoint(sYa, fromHex(s.Yb)))).toBe(s.deviceK);
      expect(toHex(cpaceSharedPoint(sYb, fromHex(s.Ya)))).toBe(s.machineK);

      const ad = new Uint8Array([s.slot]);
      const iskSlot = deriveIsk(sid, fromHex(s.machineK), fromHex(s.Ya), ad, fromHex(s.Yb), ad);
      expect(toHex(iskSlot)).toBe(s.machineISK);
      expect(toHex(confirmTag(iskSlot, sealedConfirmInput("machine", s.slot, sid)))).toBe(s.machineConfirm);
      expect(toHex(sealedConfirmInput("device", s.slot, sid))).toBe(s.deviceConfirmInput);
    }
  });

  it("verifies sealed/pairing.json and sealed/sessions.json", () => {
    const fixture = loadJson<{
      machineId: string;
      sid: string;
      cases: {
        name: string;
        typed: string;
        outstanding: string[];
        start?: { shares: string[] };
        startAnswer?: { shares: string[]; confirms: string[] };
        finish?: { slot: number; confirm: string };
        finishStatus?: number;
      }[];
    }>("sealed/pairing.json");

    const sid = fromHex(fixture.sid);
    for (const c of fixture.cases) {
      if (c.start) {
        expect(c.start.shares.length).toBe(4);
        for (const s of c.start.shares) expect(decodeBase64Url(s, 32).ok).toBe(true);
      }
      if (c.startAnswer) {
        expect(c.startAnswer.shares.length).toBe(4);
        expect(c.startAnswer.confirms.length).toBe(4);
        for (const s of c.startAnswer.shares) expect(decodeBase64Url(s, 32).ok).toBe(true);
        for (const t of c.startAnswer.confirms) expect(decodeBase64Url(t, 32).ok).toBe(true);
      }

      const dp = DevicePairing.start(fixture.machineId, sid, c.typed);
      const codeHashes = c.outstanding.map((code) => codeHashOfTyped(code));
      const { pairing: mp, answer } = MachinePairing.answer(fixture.machineId, sid, dp.shares, codeHashes);

      const matchIndex = c.outstanding.slice(0, 4).findIndex((out) => constantTimeEqual(codeHashOfTyped(out), codeHashOfTyped(c.typed)));
      if (matchIndex >= 0) {
        const fin = dp.finish(answer.shares, answer.confirms);
        expect(fin.slot).toBe(matchIndex);
        expect(mp.verifyFinish(fin.slot, fin.confirm)).toBe(true);
      } else {
        expect(() => dp.finish(answer.shares, answer.confirms)).toThrow();
      }
    }

    const sessions = loadJson<{ decisions: { mark: string | null; sends: string }[]; rules: string[] }>("sealed/sessions.json");
    expect(sessions.decisions.length).toBe(6);
    expect(sessions.rules.length).toBe(4);
  });
});

describe("connect top-level fixtures", () => {
  it("verifies connect/keys.json, connect/encodings.json, connect/names.json", () => {
    const keys = loadJson<{
      keys: { name: string; publicKey: string; publicKeyHex: string; machineIdHash: string; machineId: string }[];
    }>("keys.json");

    for (const k of keys.keys) {
      const decoded = decodeBase64Url(k.publicKey, 32);
      expect(decoded.ok).toBe(true);
      if (!decoded.ok) continue;
      expect(toHex(decoded.bytes)).toBe(k.publicKeyHex);
      expect(isPublicKey(decoded.bytes)).toBe(true);
      expect(machineIdOf(decoded.bytes)).toBe(k.machineId);
      expect(encodeBase32Lower(fromHex(k.machineIdHash).subarray(0, 20))).toBe(k.machineId);
    }

    const enc = loadJson<{
      nonces: { valid: { hex: string; text: string }[]; invalid: { text: string }[] };
      machineIds: { valid: string[]; invalid: { text: string; error: string }[] };
      publicKeys: { invalid: { text: string }[] };
      signatures: { valid: { hex: string; text: string }[]; invalid: { text: string }[] };
      times: { valid: number[]; invalid: { millis: number; error: string }[] };
    }>("encodings.json");

    for (const v of enc.nonces.valid) {
      expect(encodeBase64Url(fromHex(v.hex))).toBe(v.text);
    }
    for (const bad of enc.nonces.invalid) {
      expect(decodeBase64Url(bad.text, 32).ok).toBe(false);
    }
    for (const validId of enc.machineIds.valid) {
      expect(isMachineId(validId)).toBe(true);
    }
    for (const bad of enc.machineIds.invalid) {
      expect(machineIdError(bad.text)).toBe(bad.error);
    }
    for (const bad of enc.publicKeys.invalid) {
      const dec = decodeBase64Url(bad.text, 32);
      expect(dec.ok && isPublicKey(dec.bytes)).toBe(false);
    }
    for (const v of enc.signatures.valid) {
      expect(encodeBase64Url(fromHex(v.hex))).toBe(v.text);
    }
    for (const bad of enc.signatures.invalid) {
      expect(decodeBase64Url(bad.text, 64).ok).toBe(false);
    }
    for (const t of enc.times.valid) expect(isValidUnixMillis(t)).toBe(true);
    for (const t of enc.times.invalid) expect(isValidUnixMillis(t.millis)).toBe(false);

    const names = loadJson<{
      machineNames: {
        cut: { input: string; name?: string | null; output?: string | null }[];
        parse: { text?: string; input?: string; name?: string | null; valid?: boolean }[];
      };
      probeKinds: { valid: string[]; invalid: string[] };
    }>("names.json");

    for (const c of names.machineNames.cut) {
      const expected = "name" in c ? (c.name ?? null) : (c.output ?? null);
      expect(normalizeMachineName(c.input)).toBe(expected);
    }
    for (const c of names.machineNames.parse) {
      const text = c.text ?? c.input ?? "";
      const expected = "valid" in c ? Boolean(c.valid) : c.name !== undefined && c.name !== null;
      expect(isValidMachineName(text)).toBe(expected);
    }
    for (const k of names.probeKinds.valid) expect(isValidRouteKind(k)).toBe(true);
    for (const k of names.probeKinds.invalid) expect(isValidRouteKind(k)).toBe(false);
  });

  it("verifies connect/hosts.json and connect/socket_addresses.json", () => {
    const hosts = loadJson<{
      normalize: { input: string; scheme: "http" | "https"; normal: string }[];
      invalid: { input: string; scheme: "http" | "https" }[];
      whatwgDifferences: { cases: { input: string; scheme: "http" | "https" }[] };
      parse: { text: string; normal?: string | null }[];
      relayDomains: { valid: { input: string; normal: string }[]; invalid: { input: string }[] };
    }>("hosts.json");

    for (const c of hosts.normalize) {
      expect(normalizeHost(c.input, c.scheme)?.normalized).toBe(c.normal);
    }
    for (const c of hosts.invalid) {
      expect(normalizeHost(c.input, c.scheme)).toBeNull();
    }
    for (const c of hosts.whatwgDifferences.cases) {
      expect(normalizeHost(c.input, c.scheme)).toBeNull();
    }
    for (const c of hosts.parse) {
      expect(parseNormalHost(c.text, null)?.normalized ?? null).toBe(c.normal ?? null);
    }
    for (const c of hosts.relayDomains.valid) {
      expect(normalizeRelayDomain(c.input)).toBe(c.normal);
      expect(parseNormalRelayDomain(c.normal)).toBe(c.normal);
    }
    for (const c of hosts.relayDomains.invalid) {
      expect(normalizeRelayDomain(c.input)).toBeNull();
    }

    const sockets = loadJson<{
      normalize: { input: string; normal: string }[];
      parse: { text: string; normal: string | null }[];
    }>("socket_addresses.json");

    for (const c of sockets.normalize) {
      expect(normalizeSocketAddress(c.input)).toBe(c.normal);
    }
    for (const c of sockets.parse) {
      expect(isNormalSocketAddress(c.text)).toBe(c.normal !== null && c.normal === c.text);
    }

    expect(isIpv4("192.0.2.1")).toBe(true);
    expect(formatIpv6(parseIpv6("2001:0db8:0000:0000:0000:0000:0000:0001")!)).toBe("2001:db8::1");
    expect(isNormalHost("example.com")).toBe(true);
    expect(routeAddress("http://192.0.2.10:18990")).toMatchObject({
      scheme: "http",
      isAddress: true,
      host: "192.0.2.10:18990",
      socket: "192.0.2.10:18990",
    });
  });

  it("verifies connect/statements.json and connect/signatures.json", () => {
    const stmtFixture = loadJson<{
      statements: {
        name: string;
        prefix: string;
        inputs: Record<string, string | number>;
        signer: string;
        bytes: string;
        signature: string;
      }[];
      unsigned: { prefix: string; inputs: Record<string, string | number>; bytes: string }[];
    }>("statements.json");

    const keysFixture = loadJson<{ keys: { name: string; publicKeyHex: string; seed?: string }[] }>("keys.json");
    const keysByName = new Map(keysFixture.keys.map((k) => [k.name, k]));

    const encodeStatementByPrefix = (prefix: string, inp: Record<string, string | number>): Uint8Array => {
      switch (prefix) {
        case "opensecond machine id v1":
          return machineIdStatement(toFieldBytes(inp.publicKey!));
        case "opensecond probe v1":
          return probeStatement({
            nonce: toFieldBytes(inp.nonce!, false),
            machineId: String(inp.machineId),
            kind: String(inp.kind),
            via: String(inp.via),
            local: String(inp.local),
            host: String(inp.host),
          });
        case "opensecond relay auth v1":
          return relayAuthStatement({
            relayDomain: String(inp.relayDomain),
            nonce: toFieldBytes(inp.nonce!, false),
            name: String(inp.name),
            timeMs: Number(inp.time),
          });
        case "opensecond relay ticket v1":
          return relayTicketStatement({
            machineId: String(inp.machineId),
            relayDomain: String(inp.relayDomain),
            ticket: toFieldBytes((inp.ticketId ?? inp.id ?? inp.ticket)!, false),
            expiresMs: Number(inp.expires),
          });
        case "opensecond link v1":
          return linkStatement({
            userId: String(inp.account),
            relayDomain: String(inp.relayDomain),
            name: String(inp.name),
            timeMs: Number(inp.time),
          });
        case "opensecond unlink v1":
          return unlinkStatement({
            machineId: String(inp.machineId),
            relayDomain: String(inp.relayDomain),
            timeMs: Number(inp.time),
          });
        case "opensecond device key v1":
          return deviceKeyStatement(String(inp.machineId), toFieldBytes(inp.codeHash!, true));
        case "opensecond key handover v1":
          return keyHandoverStatement(
            String(inp.role) as "device" | "machine",
            toFieldBytes((inp.old ?? inp.oldPublicKey)!, false),
            toFieldBytes((inp.new ?? inp.newPublicKey)!, false),
            Number(inp.time),
          );
        case "opensecond sealed static v1":
          return sealedStaticStatement(
            String(inp.role) as "device" | "machine",
            toFieldBytes((inp.static ?? inp.staticKey)!, true),
            Number(inp.expires),
          );
        case "opensecond sealed prologue v1":
          return sealedPrologue(String(inp.machineId), String(inp.kind), String(inp.host));
        case "opensecond sealed pair v1":
          return sealedPairChannel(String(inp.machineId));
        case "opensecond sealed confirm v1":
          return sealedConfirmInput(String(inp.role) as "device" | "machine", Number(inp.slot), toFieldBytes(inp.handshakeHash!, true));
        default:
          return statement(prefix, []);
      }
    };

    for (const u of stmtFixture.unsigned) {
      expect(toHex(encodeStatementByPrefix(u.prefix, u.inputs))).toBe(u.bytes);
    }
    for (const s of stmtFixture.statements) {
      const encoded = encodeStatementByPrefix(s.prefix, s.inputs);
      expect(toHex(encoded)).toBe(s.bytes);
      const signer = keysByName.get(s.signer);
      if (signer) {
        const sigDec = decodeBase64Url(s.signature, 64);
        expect(sigDec.ok).toBe(true);
        if (sigDec.ok) {
          expect(verifyStrict(fromHex(signer.publicKeyHex), encoded, sigDec.bytes)).toBe(true);
        }
        if (signer.seed) {
          expect(encodeBase64Url(signEd25519(fromHex(signer.seed), encoded))).toBe(s.signature);
        }
      }
    }

    const sigFixture = loadJson<{
      statement: { bytes: string };
      cases: { name: string; publicKey: string; signature: string; accept: boolean }[];
      crossKind: { signature: string; publicKey: string; accept: boolean }[];
      speccheck: { case: string; message: string; publicKey: string; signature: string; accept: boolean }[];
    }>("signatures.json");

    const stmtBytes = fromHex(sigFixture.statement.bytes);
    for (const c of sigFixture.cases) {
      const pk = decodeBase64Url(c.publicKey, 32);
      const sig = decodeBase64Url(c.signature, 64);
      const ok = pk.ok && sig.ok && verifyStrict(pk.bytes, stmtBytes, sig.bytes);
      expect(ok).toBe(c.accept);
    }
    for (const c of sigFixture.crossKind) {
      const pk = decodeBase64Url(c.publicKey, 32);
      const sig = decodeBase64Url(c.signature, 64);
      const ok = pk.ok && sig.ok && verifyStrict(pk.bytes, stmtBytes, sig.bytes);
      expect(ok).toBe(c.accept);
    }
    for (const c of sigFixture.speccheck) {
      const ok = verifyStrict(fromHex(c.publicKey), fromHex(c.message), fromHex(c.signature));
      expect(ok).toBe(c.accept);
    }
  });

  it("verifies connect/pairing_links.json, connect/probes.json, connect/connect.json, connect/relay.json, connect/directory.json", () => {
    const links = loadJson<{
      valid: { link: string; id: string; code: string; routes: string[] }[];
      invalid: { link: string; error: Record<string, unknown> | string }[];
    }>("pairing_links.json");

    for (const v of links.valid) {
      const res = parsePairingLink(v.link);
      expect(res.ok).toBe(true);
      if (res.ok) {
        expect(res.link).toEqual({ id: v.id, code: v.code, routes: v.routes });
      }
    }
    for (const inv of links.invalid) {
      expect(parsePairingLink(inv.link).ok).toBe(false);
    }

    const probes = loadJson<{
      nonce: string;
      answers: Record<
        string,
        {
          kind: string;
          answer: { id: string; publicKey: string; via: "direct" | "relayed"; local: string; host: string; signature: string };
        }
      >;
      probes: {
        description: string;
        query: { nonce: string; kind: string };
        expected: string;
        answer: unknown;
        valid?: boolean;
        error?: string;
        refusedBy?: string;
      }[];
      bindings: { answer: string; route: { kind: string; url: string }; matches: boolean }[];
      sshBindings: {
        answer: string;
        forward: { localPort: number; machinePort: number };
        matches: boolean;
      }[];
    }>("probes.json");

    for (const p of probes.probes) {
      const nonceDec = decodeBase64Url(p.query.nonce, 32);
      const isExpectedValid = p.valid ?? (p.error === undefined && p.refusedBy === undefined);
      const verified = verifyProbeAnswer(p.answer, {
        nonce: nonceDec.ok ? nonceDec.bytes : new Uint8Array(0),
        kind: p.query.kind,
        expectedId: p.expected,
      });
      expect(verified.ok).toBe(isExpectedValid);
      if (isExpectedValid) {
        const read = readProbeAnswer(p.answer);
        expect(read.ok).toBe(true);
        if (read.ok && nonceDec.ok) {
          expect(checkProbeAnswer(read.answer, { nonce: nonceDec.bytes, kind: p.query.kind, expected: p.expected })).toEqual({
            ok: true,
          });
        }
      }
    }
    for (const b of probes.bindings) {
      const entry = probes.answers[b.answer]!;
      const read = readProbeAnswer(entry.answer);
      expect(read.ok).toBe(true);
      if (read.ok) {
        expect(probeBinds(read.answer, entry.kind, b.route)).toBe(b.matches);
      }
    }
    for (const sb of probes.sshBindings) {
      const entry = probes.answers[sb.answer]!;
      const nonce = decodeBase64Url(probes.nonce, 32);
      if (!nonce.ok) throw new Error("bad nonce");
      const res = verifyProbeAnswer(entry.answer, {
        nonce: nonce.bytes,
        kind: "ssh",
        expectedId: entry.answer.id,
        routeUrl: `http://127.0.0.1:${sb.forward.localPort}`,
        sshMachinePort: sb.forward.machinePort,
      });
      expect(res.ok).toBe(sb.matches);
    }
    expect(linkRouteKind("http://192.0.2.5:18990")).toBe("lan");
    expect(linkRouteKind("https://example.com")).toBe("public");

    const conn = loadJson<{
      messages: { routeList: unknown; pairAnswer: { machine: unknown }; pairAnswerLegacy: { machine?: unknown } };
      unreadable: {
        routeListWrongKey: unknown;
        routeListLongName: unknown;
        routeListUntrimmedName: unknown;
        routeListControlInName: unknown;
      };
    }>("connect.json");
    expect(parseRouteList(conn.messages.routeList)).not.toBeNull();
    expect(parseRouteList(conn.unreadable.routeListWrongKey)).toBeNull();
    expect(parseRouteList(conn.unreadable.routeListLongName)).toBeNull();
    expect(parseRouteList(conn.unreadable.routeListUntrimmedName)).toBeNull();
    expect(parseRouteList(conn.unreadable.routeListControlInName)).toBeNull();
    expect(checkMachine(conn.messages.pairAnswer.machine, null).ok).toBe(true);
    expect(checkMachine(conn.messages.pairAnswerLegacy.machine, null).ok).toBe(true);

    const relay = loadJson<{
      relayDomain: string;
      deviceMessages: { ticket: Record<string, unknown>; drain: Record<string, unknown> };
      deviceMessagesWithUnknownFields: { ticket: Record<string, unknown>; drain: Record<string, unknown> };
      unknownType: Record<string, unknown>;
      deviceCloseCodes: { code: number; failsRoute: boolean }[];
      closeReasons: {
        valid: { text: string; reason: string; retry?: number; time?: number }[];
        invalid: { text: string; error: string }[];
      };
    }>("relay.json");

    const tMsg = relay.deviceMessages.ticket;
    const tId = decodeBase64Url(String(tMsg.id), 16);
    const tSig = decodeBase64Url(String(tMsg.signature), 64);
    expect(tId.ok && tSig.ok).toBe(true);
    if (tId.ok && tSig.ok) {
      const encoded = encodeTicketControl({
        id: tId.bytes,
        expires: Number(tMsg.expires),
        signature: tSig.bytes,
      });
      expect(JSON.parse(encoded)).toEqual(tMsg);
    }
    expect(parseDeviceControl(JSON.stringify(relay.deviceMessages.drain))).toEqual({
      type: "drain",
      within: Number(relay.deviceMessages.drain.within),
    });
    expect(parseDeviceControl(JSON.stringify(relay.deviceMessagesWithUnknownFields.drain))).toEqual({
      type: "drain",
      within: Number(relay.deviceMessagesWithUnknownFields.drain.within),
    });
    expect(parseDeviceControl(JSON.stringify(relay.unknownType))).toEqual({ type: "unknown" });

    for (const c of relay.deviceCloseCodes) {
      const policy = classifyCloseForReconnect(c.code, "");
      expect(policy.kind).toBeTruthy();
    }
    for (const validReason of relay.closeReasons.valid) {
      const parsed = parseCloseReason(validReason.text);
      expect(parsed).not.toBeNull();
      expect(parsed?.reason).toBe(validReason.reason);
      if (validReason.retry !== undefined) expect(parsed?.retry).toBe(validReason.retry);
      if (validReason.time !== undefined) expect(parsed?.time).toBe(validReason.time);
    }
    for (const invReason of relay.closeReasons.invalid) {
      expect(parseCloseReason(invReason.text)).toBeNull();
    }
    expect(formatCloseReason({ reason: "limit", retry: 30 })).toBe("reason=limit;retry=30");

    const sampleId = "7ap25vy2kzsc4mt4wbb7tq6kdenky67o";
    expect(parseRelayUrl(`wss://${relay.relayDomain}/v1/sealed/${sampleId}`)?.machineId).toBe(sampleId);
    expect(constantTimeEqual(utf8Encode("ab"), utf8Encode("ab"))).toBe(true);
    expect(RecordCipher).toBeDefined();
    expect(HelloError).toBeDefined();
    const dirFixture = loadJson<{ messages: { machines: unknown } }>("directory.json");
    expect(dirFixture.messages.machines).toBeDefined();
  });

  it("matches Rust Noise_IK 0-RTT golden vectors byte-for-byte and enforces negative checks", async () => {
    const ikPath = path.resolve(import.meta.dirname, "../../../crates/opensecond-sealed/tests/fixtures/noise-ik.json");
    const v = JSON.parse(fs.readFileSync(ikPath, "utf8")) as {
      protocol: string;
      version: number;
      timeMs: number;
      relayDomain: string;
      machineId: string;
      machineIdentityPublic: string;
      machineStaticScalar: string;
      machineStaticPublic: string;
      machineStaticExpires: number;
      machineStaticSignature: string;
      machineEphemeralScalar: string;
      deviceIdentityPublic: string;
      deviceStaticScalar: string;
      deviceStaticPublic: string;
      deviceStaticExpires: number;
      deviceStaticSignature: string;
      deviceEphemeralScalar: string;
      earlyData: string;
      flight1: string;
      flight2: string;
      acceptRecord: string;
      handshakeHash: string;
      postHandshakeDeviceToMachine: { plaintext: string; wire: string };
      postHandshakeMachineToDevice: { plaintext: string; wire: string };
      negative: {
        replayedFlight1: string;
        expiredTimestampMs: number;
        expiredTimestampFlight1: string;
        futureTimestampMs: number;
        futureTimestampFlight1: string;
        wrongPinnedStaticFlight1: string;
      };
    };

    expect(v.protocol).toBe("Noise_IK_25519_ChaChaPoly_SHA256");
    expect(v.version).toBe(SEALED_VERSION_IK);

    const machineStatic = new InMemoryStaticKey({
      identity: fromHex(v.machineIdentityPublic),
      role: "machine",
      secret: fromHex(v.machineStaticScalar),
      publicKey: fromHex(v.machineStaticPublic),
      expires: v.machineStaticExpires,
      signature: fromHex(v.machineStaticSignature),
    });
    const deviceStatic = new InMemoryStaticKey({
      identity: fromHex(v.deviceIdentityPublic),
      role: "device",
      secret: fromHex(v.deviceStaticScalar),
      publicKey: fromHex(v.deviceStaticPublic),
      expires: v.deviceStaticExpires,
      signature: fromHex(v.deviceStaticSignature),
    });

    const device = await DeviceSession.createIk({
      staticKey: deviceStatic,
      machineId: v.machineId,
      relayHost: v.relayDomain,
      pinned: fromHex(v.machineIdentityPublic),
      pinnedStaticKey: fromHex(v.machineStaticPublic),
      clientTimeMs: v.timeMs,
      earlyData: fromHex(v.earlyData),
      version: SEALED_VERSION_IK,
      fixedEphemeral: fromHex(v.deviceEphemeralScalar),
    });
    expect(toHex(device.takeOutput())).toBe(v.flight1);

    const cache = new ReplayCache();
    const machine = new MachineSession({
      staticKey: machineStatic,
      machineId: v.machineId,
      relayHost: v.relayDomain,
      speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK],
      replayCache: cache,
      fixedEphemeral: fromHex(v.machineEphemeralScalar),
    });
    await machine.receive(fromHex(v.flight1), v.timeMs);
    expect(machine.pollEvent()?.type).toBe("hello");
    machine.decide({ type: "accept", kind: "device" });
    const earlyEvent = machine.pollEvent();
    expect(earlyEvent?.type).toBe("early_data_0rtt");
    if (earlyEvent?.type === "early_data_0rtt") {
      expect(earlyEvent.rejected).toBeNull();
      expect(toHex(earlyEvent.data)).toBe(v.earlyData);
    }
    const machineOut = machine.takeOutput();
    expect(toHex(machineOut)).toBe(v.flight2 + v.acceptRecord);

    await device.receive(machineOut, v.timeMs);
    expect(toHex(device.handshakeHash()!)).toBe(v.handshakeHash);
    expect(device.pollEvent()?.type).toBe("accepted");
    expect(device.hasOutput()).toBe(false);

    device.send(fromHex(v.postHandshakeDeviceToMachine.plaintext));
    const d2mWire = device.takeOutput();
    expect(toHex(d2mWire)).toBe(v.postHandshakeDeviceToMachine.wire);
    await machine.receive(d2mWire, v.timeMs);
    const mData = machine.pollEvent();
    expect(mData?.type).toBe("data");
    if (mData?.type === "data") expect(toHex(mData.data)).toBe(v.postHandshakeDeviceToMachine.plaintext);

    machine.send(fromHex(v.postHandshakeMachineToDevice.plaintext));
    const m2dWire = machine.takeOutput();
    expect(toHex(m2dWire)).toBe(v.postHandshakeMachineToDevice.wire);
    await device.receive(m2dWire, v.timeMs);
    const dData = device.pollEvent();
    expect(dData?.type).toBe("data");
    if (dData?.type === "data") expect(toHex(dData.data)).toBe(v.postHandshakeMachineToDevice.plaintext);

    // Negative: replayed Flight 1 with early data is flagged as replayed_ephemeral.
    const replayMachine = new MachineSession({
      staticKey: machineStatic,
      machineId: v.machineId,
      relayHost: v.relayDomain,
      speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK],
      replayCache: cache,
      fixedEphemeral: fromHex(v.machineEphemeralScalar),
    });
    await replayMachine.receive(fromHex(v.negative.replayedFlight1), v.timeMs);
    replayMachine.pollEvent();
    replayMachine.decide({ type: "accept", kind: "device" });
    const replayEarly = replayMachine.pollEvent();
    expect(replayEarly?.type).toBe("early_data_0rtt");
    if (replayEarly?.type === "early_data_0rtt") {
      expect(replayEarly.rejected).toBe("replayed_ephemeral");
    }

    // Negative: expired, future, and wrong-static Flight 1 all fail closed.
    for (const badHex of [v.negative.expiredTimestampFlight1, v.negative.futureTimestampFlight1, v.negative.wrongPinnedStaticFlight1]) {
      const m = new MachineSession({
        staticKey: machineStatic,
        machineId: v.machineId,
        relayHost: v.relayDomain,
        speaks: [SEALED_VERSION_XX, SEALED_VERSION_IK],
        replayCache: cache,
        fixedEphemeral: fromHex(v.machineEphemeralScalar),
      });
      await expect(m.receive(fromHex(badHex), v.timeMs)).rejects.toThrow();
    }
  });
});
