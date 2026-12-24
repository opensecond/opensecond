import { concatBytes, constantTimeEqual, type RandomBytes } from "../bytes";
import type { ConnectCryptoProvider } from "../cryptoProvider";
import { machineIdOf } from "../machineId";
import type { StaticKeyHandle } from "../signature";
import { sealedPrologue } from "../statements";
import { RecordCipher } from "./cipher";
import { Extensions } from "./extensions";
import { encodeFrame, FrameInbox, HANDSHAKE_FRAME_MAX, HANDSHAKE_FRAME_MIN, RECORD_FRAME_MAX, RECORD_FRAME_MIN } from "./frame";
import { Hello, HelloError } from "./hello";
import { encodeIkClientPayload } from "./ik";
import { NoiseError, NoiseIkInitiator, NoiseInitiator } from "./noise";
import { encodeDevicePreamble, SEALED_SPEAKS, SEALED_VERSION_IK, tryDecodeMachinePreamble } from "./preamble";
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

/** Maximum framed bytes of early data sent after message 3 before receiving `accept`. */
export const EARLY_DATA_MAX = 8192;

export interface DeviceConfig {
  staticKey: StaticKeyHandle;
  machineId: string;
  relayHost: string;
  pinned?: Uint8Array | null;
  version?: number;
  fixedEphemeral?: Uint8Array;
  random?: RandomBytes;
  cryptoProvider?: ConnectCryptoProvider | null;
}

export interface IkDeviceConfig extends DeviceConfig {
  pinnedStaticKey: Uint8Array;
  clientTimeMs: number;
  earlyData?: Uint8Array;
}

export type DeviceErrorKind = "version" | "handshake" | "machine_key" | "statement" | "refused" | "cut" | "protocol";

export class DeviceSessionError extends Error {
  readonly kind: DeviceErrorKind;
  readonly clock: boolean;
  readonly closeQueued: boolean;

  constructor(kind: DeviceErrorKind, message: string, options?: { clock?: boolean; closeQueued?: boolean }) {
    super(message);
    this.name = "DeviceSessionError";
    this.kind = kind;
    this.clock = options?.clock ?? false;
    this.closeQueued = options?.closeQueued ?? false;
  }
}

export type DeviceEvent =
  | { type: "refused"; versions: number[] }
  | { type: "accepted"; kind: AcceptKind; ticket: RelayTicket | null }
  | { type: "data"; data: Uint8Array }
  | { type: "pong"; bytes: Uint8Array }
  | { type: "closed"; code: CloseCodeValue; reason: string };

type State = "preamble" | "message2" | "accept" | "open" | "closed";

/** Device-side (initiator) Noise XX / Noise IK + framed records state machine with zero I/O side effects. */
export class DeviceSession {
  private readonly config: Required<Pick<DeviceConfig, "staticKey" | "machineId" | "relayHost" | "version">> & {
    pinned: Uint8Array | null;
  };
  private state: State = "preamble";
  private openKindValue: AcceptKind | null = null;
  private handshake: NoiseInitiator | null;
  private ikHandshake: NoiseIkInitiator | null = null;
  private readonly isIkMode: boolean;
  private readonly pinnedRemoteStatic: Uint8Array | null;
  private cipher: RecordCipher | null = null;
  private readonly inbox = new FrameInbox();
  private outputChunks: Uint8Array[] = [];
  private readonly events: DeviceEvent[] = [];
  private readonly held: Uint8Array[] = [];
  private earlyLeft = EARLY_DATA_MAX;
  private handshakeHashValue: Uint8Array | null = null;
  private machineKeyValue: Uint8Array | null = null;
  private machineStaticKeyValue: Uint8Array | null = null;
  private machineStaticExpiresValue: number | null = null;
  private readonly helloBytes: Uint8Array;

  constructor(
    config: DeviceConfig,
    ikInit?: { handshake: NoiseIkInitiator; remoteStatic: Uint8Array; flight1: Uint8Array; earlyLen: number },
  ) {
    const version = config.version ?? SEALED_SPEAKS[0]!;
    this.config = {
      staticKey: config.staticKey,
      machineId: config.machineId,
      relayHost: config.relayHost,
      pinned: config.pinned ?? null,
      version,
    };
    this.helloBytes = Hello.fromStaticKey(config.staticKey, new Extensions()).encode();
    if (ikInit) {
      this.handshake = null;
      this.ikHandshake = ikInit.handshake;
      this.isIkMode = true;
      this.pinnedRemoteStatic = new Uint8Array(ikInit.remoteStatic);
      this.earlyLeft = Math.max(0, EARLY_DATA_MAX - ikInit.earlyLen);
      this.outputChunks.push(encodeDevicePreamble(version), encodeFrame(ikInit.flight1));
      return;
    }
    this.isIkMode = false;
    this.pinnedRemoteStatic = null;
    const prologue = sealedPrologue(config.machineId, "relay", config.relayHost);
    this.handshake = new NoiseInitiator({
      prologue,
      staticKey: config.staticKey,
      ephemeralSecret: config.fixedEphemeral,
      random: config.random,
      cryptoProvider: config.cryptoProvider,
    });
    const msg1 = this.handshake.writeMessage1(new Uint8Array(0));
    this.outputChunks.push(encodeDevicePreamble(version), encodeFrame(msg1));
  }

  /** Creates a `Noise_IK` (version 2) 0-RTT device session against a pinned machine X25519 static key. */
  static async createIk(config: IkDeviceConfig): Promise<DeviceSession> {
    const version = config.version ?? SEALED_VERSION_IK;
    if (version !== SEALED_VERSION_IK) {
      throw new DeviceSessionError("version", "Noise_IK requires version 2");
    }
    const earlyData = config.earlyData ?? new Uint8Array(0);
    if (earlyData.length > EARLY_DATA_MAX) {
      throw new DeviceSessionError("protocol", "Noise_IK early data exceeds 8,192 bytes");
    }
    const prologue = sealedPrologue(config.machineId, "relay", config.relayHost);
    const ik = new NoiseIkInitiator({
      prologue,
      staticKey: config.staticKey,
      remoteStatic: config.pinnedStaticKey,
      ephemeralSecret: config.fixedEphemeral,
      random: config.random,
      cryptoProvider: config.cryptoProvider,
    });
    const payload = encodeIkClientPayload({
      clientTimeMs: config.clientTimeMs,
      hello: Hello.fromStaticKey(config.staticKey, new Extensions()),
      earlyData,
    });
    const flight1 = await ik.writeMessage1(payload);
    return new DeviceSession(
      { ...config, version },
      { handshake: ik, remoteStatic: config.pinnedStaticKey, flight1, earlyLen: earlyData.length },
    );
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

  pollEvent(): DeviceEvent | null {
    return this.events.shift() ?? null;
  }

  handshakeHash(): Uint8Array | null {
    return this.handshakeHashValue ? new Uint8Array(this.handshakeHashValue) : null;
  }

  machineKey(): Uint8Array | null {
    return this.machineKeyValue ? new Uint8Array(this.machineKeyValue) : null;
  }

  machineStaticKey(): Uint8Array | null {
    return this.machineStaticKeyValue ? new Uint8Array(this.machineStaticKeyValue) : null;
  }

  machineStaticExpiresMs(): number | null {
    return this.machineStaticExpiresValue;
  }

  isIk(): boolean {
    return this.isIkMode;
  }

  version(): number {
    return this.config.version;
  }

  openKind(): AcceptKind | null {
    return this.openKindValue;
  }

  canSendEarlyData(): boolean {
    return this.state === "accept" || this.state === "open";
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
      this.held.length = 0;
      throw err;
    }
  }

  private async step(nowMs: number): Promise<void> {
    while (true) {
      if (this.state === "preamble") {
        const res = tryDecodeMachinePreamble(this.inbox.unread(), this.config.version);
        if (res.status === "incomplete") return;
        if (res.status === "invalid") {
          throw new DeviceSessionError("protocol", "invalid machine preamble");
        }
        this.inbox.take(res.consumed);
        if (res.preamble.kind === "speaks") {
          this.state = "message2";
          continue;
        }
        this.events.push({ type: "refused", versions: res.preamble.versions });
        this.state = "closed";
        this.inbox.clear();
        return;
      }

      if (this.state === "message2") {
        let frame: Uint8Array | null;
        try {
          frame = this.inbox.readFrame(HANDSHAKE_FRAME_MIN, HANDSHAKE_FRAME_MAX);
        } catch {
          throw new DeviceSessionError("protocol", "invalid handshake frame length");
        }
        if (!frame) return;
        await this.readMessage2(frame, nowMs);
        continue;
      }

      if (this.state === "accept" || this.state === "open") {
        let frame: Uint8Array | null;
        try {
          frame = this.inbox.readFrame(RECORD_FRAME_MIN, RECORD_FRAME_MAX);
        } catch {
          throw new DeviceSessionError("protocol", "invalid record frame length");
        }
        if (!frame) return;
        this.readRecord(frame);
        continue;
      }

      return;
    }
  }

  private async readMessage2(frame: Uint8Array, nowMs: number): Promise<void> {
    if (this.isIkMode) {
      const ik = this.ikHandshake;
      this.ikHandshake = null;
      if (!ik || !this.pinnedRemoteStatic) {
        throw new DeviceSessionError("protocol", "missing Noise_IK handshake state");
      }
      let result: Awaited<ReturnType<NoiseIkInitiator["readMessage2Async"]>>;
      try {
        result = await ik.readMessage2Async(frame);
      } catch (err) {
        if (err instanceof NoiseError) throw new DeviceSessionError("handshake", err.message);
        throw err;
      }
      let hello: Hello;
      try {
        hello = Hello.parse(result.payload);
      } catch (err) {
        if (err instanceof HelloError) {
          if (err.kind === "key") throw new DeviceSessionError("machine_key", err.message);
          if (err.kind === "expires") throw new DeviceSessionError("statement", err.message, { clock: true });
          throw new DeviceSessionError("protocol", err.message);
        }
        throw err;
      }
      if (machineIdOf(hello.identity) !== this.config.machineId) {
        throw new DeviceSessionError("machine_key", "machine identity does not match expected id");
      }
      if (this.config.pinned && !constantTimeEqual(this.config.pinned, hello.identity)) {
        throw new DeviceSessionError("machine_key", "machine identity does not match pinned key");
      }
      const stmt = hello.check("machine", this.pinnedRemoteStatic, nowMs);
      if (!stmt.ok) {
        throw new DeviceSessionError("statement", "machine static statement rejected", {
          clock: stmt.error === "window",
        });
      }
      this.cipher = new RecordCipher(result.transport.send, result.transport.receive, nowMs);
      this.handshakeHashValue = result.transport.handshakeHash;
      this.machineKeyValue = hello.identity;
      this.machineStaticKeyValue = new Uint8Array(this.pinnedRemoteStatic);
      this.machineStaticExpiresValue = hello.expires;
      this.state = "accept";
      this.flushHeld();
      return;
    }

    const hs = this.handshake;
    this.handshake = null;
    if (!hs) throw new DeviceSessionError("protocol", "missing handshake state");

    let payload: Uint8Array;
    try {
      payload = hs.readMessage2(frame);
    } catch (err) {
      if (err instanceof NoiseError) throw new DeviceSessionError("handshake", err.message);
      throw err;
    }

    let hello: Hello;
    try {
      hello = Hello.parse(payload);
    } catch (err) {
      if (err instanceof HelloError) {
        if (err.kind === "key") throw new DeviceSessionError("machine_key", err.message);
        if (err.kind === "expires") throw new DeviceSessionError("statement", err.message, { clock: true });
        throw new DeviceSessionError("protocol", err.message);
      }
      throw err;
    }

    if (machineIdOf(hello.identity) !== this.config.machineId) {
      throw new DeviceSessionError("machine_key", "machine identity does not match expected id");
    }
    if (this.config.pinned && !constantTimeEqual(this.config.pinned, hello.identity)) {
      throw new DeviceSessionError("machine_key", "machine identity does not match pinned key");
    }

    const remoteStatic = hs.getRemoteStatic();
    if (!remoteStatic) {
      throw new DeviceSessionError("handshake", "missing remote static key");
    }
    const stmt = hello.check("machine", remoteStatic, nowMs);
    if (!stmt.ok) {
      throw new DeviceSessionError("statement", "machine static statement rejected", {
        clock: stmt.error === "window",
      });
    }

    const msg3 = await hs.writeMessage3(this.helloBytes).catch((err) => {
      throw new DeviceSessionError("handshake", err instanceof Error ? err.message : "handshake failed");
    });

    this.outputChunks.push(encodeFrame(msg3.message));
    this.cipher = new RecordCipher(msg3.transport.send, msg3.transport.receive, nowMs);
    this.handshakeHashValue = msg3.transport.handshakeHash;
    this.machineKeyValue = hello.identity;
    this.machineStaticKeyValue = new Uint8Array(remoteStatic);
    this.machineStaticExpiresValue = hello.expires;
    this.state = "accept";
    this.flushHeld();
  }

  private readRecord(frame: Uint8Array): void {
    const cipher = this.cipher;
    if (!cipher) throw new DeviceSessionError("protocol", "missing transport cipher");

    let record: SealedRecord;
    try {
      record = cipher.open(frame);
    } catch (err) {
      if (err instanceof RecordError) {
        throw this.protocolClose();
      }
      throw new DeviceSessionError("protocol", err instanceof Error ? err.message : "record decrypt failed");
    }

    if (record.type === "close") {
      this.events.push({ type: "closed", code: record.code, reason: record.reason });
      this.state = "closed";
      this.openKindValue = null;
      this.inbox.clear();
      this.held.length = 0;
      return;
    }

    if (this.state === "accept" && record.type === "accept") {
      this.state = "open";
      this.openKindValue = record.kind;
      this.events.push({ type: "accepted", kind: record.kind, ticket: record.ticket });
      if (record.kind === "device") {
        this.flushHeld();
      } else {
        this.held.length = 0;
      }
      return;
    }

    if (this.state === "open" && record.type === "data") {
      this.events.push({ type: "data", data: record.data });
      return;
    }

    if (record.type === "ping") {
      this.seal({ type: "pong", bytes: record.bytes });
      return;
    }
    if (record.type === "pong") {
      this.events.push({ type: "pong", bytes: record.bytes });
      return;
    }
    if (record.type === "rekey" || record.type === "padding" || record.type === "ignored") {
      return;
    }

    throw this.protocolClose();
  }

  private protocolClose(): DeviceSessionError {
    let closeQueued = false;
    try {
      this.seal({ type: "close", ...makeCloseReason(CloseCode.Protocol, "") });
      closeQueued = true;
    } catch {
      closeQueued = false;
    }
    return new DeviceSessionError("protocol", "the sealed session broke its protocol", { closeQueued });
  }

  private seal(record: SealedRecord): void {
    if (!this.cipher) throw new DeviceSessionError("protocol", "missing transport cipher");
    try {
      this.outputChunks.push(this.cipher.seal(record));
    } catch (err) {
      throw new DeviceSessionError("protocol", err instanceof Error ? err.message : "seal failed");
    }
  }

  private flushHeld(): void {
    while (this.held.length > 0) {
      const next = this.held[0]!;
      if (this.state === "accept") {
        const framedLen = next.length + 3 + 16 + 2;
        if (framedLen > this.earlyLeft) return;
        this.earlyLeft -= framedLen;
      } else if (this.state !== "open") {
        return;
      }
      this.held.shift();
      this.seal({ type: "data", data: next });
    }
  }

  send(bytes: Uint8Array): void {
    if (this.state === "closed") return;
    for (let offset = 0; offset < bytes.length; offset += MAX_DATA) {
      this.held.push(bytes.subarray(offset, Math.min(offset + MAX_DATA, bytes.length)));
    }
    this.flushHeld();
  }

  ping(bytes: Uint8Array): void {
    if (bytes.length !== 8) throw new Error("Ping payload must be 8 bytes");
    if (!this.cipher || this.state === "closed") return;
    this.seal({ type: "ping", bytes });
  }

  tick(nowMs: number): void {
    if (!this.cipher || this.state === "closed") return;
    try {
      const frame = this.cipher.tick(nowMs);
      if (frame) this.outputChunks.push(frame);
    } catch (err) {
      throw new DeviceSessionError("protocol", err instanceof Error ? err.message : "rekey tick failed");
    }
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
    this.openKindValue = null;
    this.held.length = 0;
  }

  endOfStream(): void {
    const prev = this.state;
    this.state = "closed";
    this.openKindValue = null;
    if (prev === "closed") return;
    if (!this.inbox.isEmpty()) {
      throw new DeviceSessionError("protocol", "stream ended inside an incomplete frame");
    }
    if (prev === "open") {
      throw new DeviceSessionError("cut", "the sealed session was cut");
    }
    throw new DeviceSessionError("refused", "the machine refused the sealed session or closed it early");
  }

  /** Seals an arbitrary plaintext frame directly (for contract vector tests). */
  sealRawPlaintext(plaintext: Uint8Array): void {
    if (!this.cipher) throw new Error("Cipher not initialized");
    this.outputChunks.push(this.cipher.sealPlaintext(plaintext));
  }
}
