import { concatBytes, type RandomBytes } from "../bytes";
import type { ConnectCryptoProvider } from "../cryptoProvider";
import type { StaticKeyHandle } from "../signature";
import { sealedPrologue } from "../statements";
import { RecordCipher } from "./cipher";
import { EARLY_DATA_MAX } from "./device";
import { Extensions } from "./extensions";
import {
  encodeFrame,
  FrameInbox,
  HANDSHAKE_FRAME_MAX,
  HANDSHAKE_FRAME_MIN,
  IK_HANDSHAKE_FRAME_MAX,
  IK_HANDSHAKE_FRAME_MIN,
  RECORD_FRAME_MAX,
  RECORD_FRAME_MIN,
} from "./frame";
import { Hello, HelloError } from "./hello";
import { decodeIkClientPayload, IkPayloadError } from "./ik";
import { NoiseError, NoiseIkResponder, NoiseResponder } from "./noise";
import { encodeDevicePreamble, encodeRefusal, SEALED_SPEAKS, SEALED_VERSION_IK, tryDecodeDevicePreamble } from "./preamble";
import type { ReplayCache, ReplayRejection } from "./replay";
import {
  type AcceptKind,
  CloseCode,
  type CloseCodeValue,
  makeCloseReason,
  MAX_DATA,
  RecordError,
  type RelayTicket,
  type SealedRecord,
} from "./record";

const MESSAGE1_LEN = 32;

export interface MachineConfig {
  staticKey: StaticKeyHandle;
  machineId: string;
  relayHost: string;
  speaks?: readonly number[];
  replayCache?: ReplayCache;
  fixedEphemeral?: Uint8Array;
  random?: RandomBytes;
  cryptoProvider?: ConnectCryptoProvider | null;
}

export type MachineDecision =
  { type: "accept"; kind: AcceptKind; ticket?: RelayTicket | null } | { type: "refuse"; code: CloseCodeValue; reason?: string };

export type MachineEvent =
  | { type: "declined" }
  | { type: "hello"; deviceKey: Uint8Array; handshakeHash: Uint8Array }
  | { type: "early_data_0rtt"; data: Uint8Array; rejected: ReplayRejection | null }
  | { type: "data"; data: Uint8Array }
  | { type: "pong"; bytes: Uint8Array }
  | { type: "closed"; code: CloseCodeValue; reason: string };

export type MachineErrorKind = "cut" | "statement" | "protocol";

export class MachineSessionError extends Error {
  readonly kind: MachineErrorKind;

  constructor(kind: MachineErrorKind, message: string) {
    super(message);
    this.name = "MachineSessionError";
    this.kind = kind;
  }
}

type State = "preamble" | "message1" | "message3" | "deciding" | "open" | "closed";

/** Machine-side (responder) Noise XX + framed records state machine for vectors and loopback integration tests. */
export class MachineSession {
  private readonly config: {
    staticKey: StaticKeyHandle;
    machineId: string;
    relayHost: string;
    speaks: readonly number[];
    replayCache?: ReplayCache;
    fixedEphemeral?: Uint8Array;
    random?: RandomBytes;
    cryptoProvider?: ConnectCryptoProvider | null;
  };
  private state: State = "preamble";
  private offeredVersion = 0;
  private handshake: NoiseResponder | null = null;
  private cipher: RecordCipher | null = null;
  private readonly inbox = new FrameInbox();
  private outputChunks: Uint8Array[] = [];
  private readonly events: MachineEvent[] = [];
  private readonly early: Uint8Array[] = [];
  private ikEarly: { data: Uint8Array; rejected: ReplayRejection | null } | null = null;
  private earlyBytes = 0;
  private handshakeHashValue: Uint8Array | null = null;
  private deviceKeyValue: Uint8Array | null = null;
  private readonly helloBytes: Uint8Array;

  constructor(config: MachineConfig) {
    this.config = {
      staticKey: config.staticKey,
      machineId: config.machineId,
      relayHost: config.relayHost,
      speaks: config.speaks ?? SEALED_SPEAKS,
      replayCache: config.replayCache,
      fixedEphemeral: config.fixedEphemeral,
      random: config.random,
      cryptoProvider: config.cryptoProvider,
    };
    this.helloBytes = Hello.fromStaticKey(config.staticKey, new Extensions()).encode();
  }

  hasOutput(): boolean {
    return this.outputChunks.length > 0;
  }

  takeOutput(): Uint8Array {
    if (this.outputChunks.length === 0) return new Uint8Array(0);
    const out = concatBytes(...this.outputChunks);
    this.outputChunks = [];
    return out;
  }

  pollEvent(): MachineEvent | null {
    return this.events.shift() ?? null;
  }

  handshakeHash(): Uint8Array | null {
    return this.handshakeHashValue ? new Uint8Array(this.handshakeHashValue) : null;
  }

  deviceKey(): Uint8Array | null {
    return this.deviceKeyValue ? new Uint8Array(this.deviceKeyValue) : null;
  }

  isClosed(): boolean {
    return this.state === "closed";
  }

  async receive(bytes: Uint8Array, nowMs: number): Promise<void> {
    if (this.state === "closed") return;
    this.inbox.push(bytes);
    try {
      await this.step(nowMs);
    } catch (err) {
      this.state = "closed";
      this.inbox.clear();
      this.early.length = 0;
      this.ikEarly = null;
      throw err;
    }
  }

  private async step(nowMs: number): Promise<void> {
    while (true) {
      if (this.state === "preamble") {
        const res = tryDecodeDevicePreamble(this.inbox.unread());
        if (res.status === "incomplete") return;
        if (res.status === "invalid") {
          throw new MachineSessionError("cut", "invalid device preamble");
        }
        this.inbox.take(res.consumed);
        if (!this.config.speaks.includes(res.version)) {
          this.outputChunks.push(encodeRefusal(this.config.speaks));
          this.events.push({ type: "declined" });
          this.state = "closed";
          this.inbox.clear();
          return;
        }
        this.offeredVersion = res.version;
        this.state = "message1";
        continue;
      }

      if (this.state === "message1") {
        let frame: Uint8Array | null;
        try {
          frame =
            this.offeredVersion === SEALED_VERSION_IK
              ? this.inbox.readFrame(IK_HANDSHAKE_FRAME_MIN, IK_HANDSHAKE_FRAME_MAX)
              : this.inbox.readFrame(HANDSHAKE_FRAME_MIN, HANDSHAKE_FRAME_MAX);
        } catch {
          throw new MachineSessionError("cut", "invalid handshake frame length");
        }
        if (!frame) return;
        if (this.offeredVersion === SEALED_VERSION_IK) {
          await this.readIkMessage1(frame, nowMs);
        } else {
          await this.readMessage1(frame);
        }
        continue;
      }

      if (this.state === "message3") {
        let frame: Uint8Array | null;
        try {
          frame = this.inbox.readFrame(HANDSHAKE_FRAME_MIN, HANDSHAKE_FRAME_MAX);
        } catch {
          throw new MachineSessionError("cut", "invalid handshake frame length");
        }
        if (!frame) return;
        this.readMessage3(frame, nowMs);
        continue;
      }

      if (this.state === "deciding" || this.state === "open") {
        let frame: Uint8Array | null;
        try {
          frame = this.inbox.readFrame(RECORD_FRAME_MIN, RECORD_FRAME_MAX);
        } catch {
          throw new MachineSessionError("cut", "invalid record frame length");
        }
        if (!frame) return;
        this.readRecord(frame);
        continue;
      }

      return;
    }
  }

  private async readMessage1(frame: Uint8Array): Promise<void> {
    if (frame.length !== MESSAGE1_LEN) {
      throw new MachineSessionError("cut", "message 1 must be 32 bytes");
    }
    const prologue = sealedPrologue(this.config.machineId, "relay", this.config.relayHost);
    const responder = new NoiseResponder({
      prologue,
      staticKey: this.config.staticKey,
      ephemeralSecret: this.config.fixedEphemeral,
      random: this.config.random,
      cryptoProvider: this.config.cryptoProvider,
    });
    try {
      responder.readMessage1(frame);
    } catch (err) {
      throw new MachineSessionError("cut", err instanceof Error ? err.message : "invalid message 1");
    }
    const msg2 = await responder.writeMessage2(this.helloBytes).catch((err) => {
      throw new MachineSessionError("cut", err instanceof Error ? err.message : "failed message 2");
    });
    this.outputChunks.push(encodeDevicePreamble(this.offeredVersion), encodeFrame(msg2));
    this.handshake = responder;
    this.state = "message3";
  }

  private async readIkMessage1(frame: Uint8Array, nowMs: number): Promise<void> {
    if (frame.length < IK_HANDSHAKE_FRAME_MIN) {
      throw new MachineSessionError("cut", "Noise_IK flight 1 too short");
    }
    const prologue = sealedPrologue(this.config.machineId, "relay", this.config.relayHost);
    const responder = new NoiseIkResponder({
      prologue,
      staticKey: this.config.staticKey,
      ephemeralSecret: this.config.fixedEphemeral,
      random: this.config.random,
      cryptoProvider: this.config.cryptoProvider,
    });
    let flight1: Awaited<ReturnType<NoiseIkResponder["readMessage1"]>>;
    try {
      flight1 = await responder.readMessage1(frame);
    } catch (err) {
      throw new MachineSessionError("cut", err instanceof Error ? err.message : "invalid Noise_IK flight 1");
    }

    const finishFlight2 = () => {
      const f2 = responder.writeMessage2(this.helloBytes);
      this.outputChunks.push(encodeDevicePreamble(this.offeredVersion), encodeFrame(f2.message));
      this.cipher = new RecordCipher(f2.transport.send, f2.transport.receive, nowMs);
      this.handshakeHashValue = f2.transport.handshakeHash;
      return f2.transport;
    };

    let parsed: ReturnType<typeof decodeIkClientPayload>;
    try {
      parsed = decodeIkClientPayload(flight1.payload);
    } catch (err) {
      finishFlight2();
      if (err instanceof IkPayloadError && err.kind === "timestamp") {
        throw this.refuseNow(CloseCode.Statement, "statement");
      }
      if (err instanceof HelloError && (err.kind === "key" || err.kind === "expires")) {
        throw this.refuseNow(CloseCode.Statement, "statement");
      }
      throw this.refuseNow(CloseCode.Protocol, "protocol");
    }

    const stmt = parsed.hello.check("device", flight1.remoteStatic, nowMs);
    if (!stmt.ok) {
      finishFlight2();
      throw this.refuseNow(CloseCode.Statement, "statement");
    }

    const rejected: ReplayRejection | null = this.config.replayCache
      ? this.config.replayCache.checkAndRecord(flight1.remoteStatic, flight1.remoteEphemeral, parsed.clientTimeMs, nowMs)
      : "unconfigured";

    if (parsed.earlyData.length === 0 && rejected !== null) {
      throw new MachineSessionError("cut", `Noise_IK flight 1 rejected: ${rejected}`);
    }

    const transport = finishFlight2();
    if (parsed.earlyData.length > 0) {
      this.ikEarly = { data: parsed.earlyData, rejected };
    }
    this.deviceKeyValue = parsed.hello.identity;
    this.state = "deciding";
    this.events.push({ type: "hello", deviceKey: parsed.hello.identity, handshakeHash: transport.handshakeHash });
  }

  private readMessage3(frame: Uint8Array, nowMs: number): void {
    const hs = this.handshake;
    this.handshake = null;
    if (!hs) throw new MachineSessionError("cut", "missing handshake");

    let msg3: ReturnType<NoiseResponder["readMessage3"]>;
    try {
      msg3 = hs.readMessage3(frame);
    } catch (err) {
      if (err instanceof NoiseError) throw new MachineSessionError("cut", err.message);
      throw err;
    }

    this.cipher = new RecordCipher(msg3.transport.send, msg3.transport.receive, nowMs);
    this.handshakeHashValue = msg3.transport.handshakeHash;

    let hello: Hello;
    try {
      hello = Hello.parse(msg3.payload);
    } catch (err) {
      if (err instanceof HelloError && (err.kind === "key" || err.kind === "expires")) {
        throw this.refuseNow(CloseCode.Statement, "statement");
      }
      throw this.refuseNow(CloseCode.Protocol, "protocol");
    }

    const stmt = hello.check("device", msg3.transport.remoteStatic, nowMs);
    if (!stmt.ok) {
      throw this.refuseNow(CloseCode.Statement, "statement");
    }

    this.deviceKeyValue = hello.identity;
    this.state = "deciding";
    this.events.push({ type: "hello", deviceKey: hello.identity, handshakeHash: msg3.transport.handshakeHash });
  }

  private refuseNow(code: CloseCodeValue, kind: MachineErrorKind): MachineSessionError {
    try {
      this.seal({ type: "close", code, reason: "" });
    } catch {
      // Ignore seal failure.
    }
    return new MachineSessionError(kind, `machine refused session (${kind})`);
  }

  private readRecord(frame: Uint8Array): void {
    const cipher = this.cipher;
    if (!cipher) throw new MachineSessionError("cut", "missing transport cipher");

    let record: SealedRecord;
    try {
      record = cipher.open(frame);
    } catch (err) {
      if (err instanceof RecordError) {
        throw this.refuseNow(CloseCode.Protocol, "protocol");
      }
      throw new MachineSessionError("cut", err instanceof Error ? err.message : "record decrypt failed");
    }

    if (this.state === "deciding") {
      this.earlyBytes += frame.length + 2;
      if (this.earlyBytes > EARLY_DATA_MAX) {
        throw this.refuseNow(CloseCode.Protocol, "protocol");
      }
      switch (record.type) {
        case "data":
          this.early.push(record.data);
          break;
        case "close":
          this.events.push({ type: "closed", code: record.code, reason: record.reason });
          this.state = "closed";
          break;
        case "rekey":
        case "padding":
        case "ignored":
        case "ping":
          break;
        case "accept":
        case "pong":
          throw this.refuseNow(CloseCode.Protocol, "protocol");
      }
      return;
    }

    switch (record.type) {
      case "data":
        this.events.push({ type: "data", data: record.data });
        break;
      case "ping":
        this.seal({ type: "pong", bytes: record.bytes });
        break;
      case "pong":
        this.events.push({ type: "pong", bytes: record.bytes });
        break;
      case "close":
        this.events.push({ type: "closed", code: record.code, reason: record.reason });
        this.state = "closed";
        this.inbox.clear();
        break;
      case "rekey":
      case "padding":
      case "ignored":
        break;
      case "accept":
        throw this.refuseNow(CloseCode.Protocol, "protocol");
    }
  }

  private seal(record: SealedRecord): void {
    if (!this.cipher) throw new MachineSessionError("protocol", "missing cipher");
    this.outputChunks.push(this.cipher.seal(record));
  }

  /** Completes admission after `MachineEvent("hello")` by emitting `accept` (flushing held early data if device) or `close`. */
  decide(decision: MachineDecision): void {
    if (this.state !== "deciding") return;
    const ikEarly = this.ikEarly;
    this.ikEarly = null;
    if (decision.type === "refuse") {
      this.seal({ type: "close", ...makeCloseReason(decision.code, decision.reason ?? "") });
      this.state = "closed";
      this.early.length = 0;
      this.inbox.clear();
      return;
    }
    this.seal({
      type: "accept",
      kind: decision.kind,
      ticket: decision.ticket ?? null,
      other: new Extensions(),
    });
    this.state = "open";
    if (decision.kind === "device") {
      if (ikEarly) {
        this.events.push({ type: "early_data_0rtt", data: ikEarly.data, rejected: ikEarly.rejected });
      }
      for (const chunk of this.early) {
        this.events.push({ type: "data", data: chunk });
      }
    }
    this.early.length = 0;
  }

  send(bytes: Uint8Array): void {
    if (this.state !== "open") return;
    for (let offset = 0; offset < bytes.length; offset += MAX_DATA) {
      this.seal({ type: "data", data: bytes.subarray(offset, Math.min(offset + MAX_DATA, bytes.length)) });
    }
  }

  ping(bytes: Uint8Array): void {
    if (bytes.length !== 8) throw new Error("Ping payload must be 8 bytes");
    if (!this.cipher || this.state === "closed") return;
    this.seal({ type: "ping", bytes });
  }

  tick(nowMs: number): void {
    if (!this.cipher || this.state === "closed") return;
    const frame = this.cipher.tick(nowMs);
    if (frame) this.outputChunks.push(frame);
  }

  close(code: CloseCodeValue = CloseCode.Normal, reason = ""): void {
    if (this.cipher && this.state !== "closed") {
      try {
        this.seal({ type: "close", ...makeCloseReason(code, reason) });
      } catch {
        // Ignore nonce exhaustion when closing.
      }
    }
    this.state = "closed";
    this.early.length = 0;
    this.ikEarly = null;
  }
}
