import { concatBytes, readU16be, readU32be, u16be, u32be } from "./bytes";

export const YAMUX_VERSION = 0;
export const YAMUX_HEADER_LEN = 12;
export const YAMUX_WINDOW = 262_144;
export const YAMUX_MAX_STREAMS = 64;

export const YamuxFrameType = {
  Data: 0,
  WindowUpdate: 1,
  Ping: 2,
  GoAway: 3,
} as const;

export type YamuxFrameTypeValue = (typeof YamuxFrameType)[keyof typeof YamuxFrameType];

export const YamuxFlag = {
  SYN: 1,
  ACK: 2,
  FIN: 4,
  RST: 8,
} as const;

export const YamuxGoAwayCode = {
  Normal: 0,
  ProtocolError: 1,
  InternalError: 2,
} as const;

export type YamuxGoAwayCodeValue = (typeof YamuxGoAwayCode)[keyof typeof YamuxGoAwayCode];

export interface YamuxFrame {
  version: number;
  type: YamuxFrameTypeValue;
  flags: number;
  streamId: number;
  length: number;
  data: Uint8Array;
}

export class YamuxError extends Error {
  readonly code: "protocol" | "max_streams" | "closed" | "reset";

  constructor(code: "protocol" | "max_streams" | "closed" | "reset", message: string) {
    super(message);
    this.name = "YamuxError";
    this.code = code;
  }
}

export function encodeYamuxHeader(type: YamuxFrameTypeValue, flags: number, streamId: number, length: number): Uint8Array {
  const header = new Uint8Array(YAMUX_HEADER_LEN);
  header[0] = YAMUX_VERSION;
  header[1] = type;
  header.set(u16be(flags), 2);
  header.set(u32be(streamId), 4);
  header.set(u32be(length), 8);
  return header;
}

export function encodeYamuxFrame(frame: Omit<YamuxFrame, "version">): Uint8Array {
  if (frame.type === YamuxFrameType.Data) {
    const header = encodeYamuxHeader(frame.type, frame.flags, frame.streamId, frame.data.length);
    return frame.data.length === 0 ? header : concatBytes(header, frame.data);
  }
  return encodeYamuxHeader(frame.type, frame.flags, frame.streamId, frame.length);
}

/** Parses as many complete yamux frames as available from `buffer`, returning `{ frames, remainder }`. */
export function parseYamuxFrames(buffer: Uint8Array): { frames: YamuxFrame[]; remainder: Uint8Array } {
  const frames: YamuxFrame[] = [];
  let offset = 0;
  while (offset + YAMUX_HEADER_LEN <= buffer.length) {
    const version = buffer[offset]!;
    if (version !== YAMUX_VERSION) {
      throw new YamuxError("protocol", `Unsupported yamux version ${version}`);
    }
    const type = buffer[offset + 1]!;
    if (type > YamuxFrameType.GoAway) {
      throw new YamuxError("protocol", `Unknown yamux frame type ${type}`);
    }
    const flags = readU16be(buffer, offset + 2);
    const streamId = readU32be(buffer, offset + 4);
    const length = readU32be(buffer, offset + 8);
    if (type === YamuxFrameType.Data) {
      if (offset + YAMUX_HEADER_LEN + length > buffer.length) break;
      const data = buffer.subarray(offset + YAMUX_HEADER_LEN, offset + YAMUX_HEADER_LEN + length);
      frames.push({ version, type, flags, streamId, length, data: new Uint8Array(data) });
      offset += YAMUX_HEADER_LEN + length;
    } else {
      frames.push({ version, type: type as YamuxFrameTypeValue, flags, streamId, length, data: new Uint8Array(0) });
      offset += YAMUX_HEADER_LEN;
    }
  }
  return { frames, remainder: new Uint8Array(buffer.subarray(offset)) };
}

interface Waiter<T> {
  resolve: (value: T) => void;
  reject: (err: Error) => void;
}

/** Bidirectional flow-controlled Yamux multiplexed stream. */
export class YamuxStream {
  readonly id: number;
  private readonly session: YamuxSession;
  private sendWindow = YAMUX_WINDOW;
  private recvWindow = YAMUX_WINDOW;
  private unackedConsumed = 0;
  private pendingSyn: boolean;
  private pendingAck: boolean;
  private localClosed = false;
  private remoteClosed = false;
  private resetFlag = false;
  private readonly readQueue: Uint8Array[] = [];
  private readWaiters: Waiter<Uint8Array | null>[] = [];
  private windowWaiters: Waiter<void>[] = [];
  private onCloseCallback: (() => void) | null = null;

  constructor(session: YamuxSession, id: number, options: { pendingSyn: boolean; pendingAck: boolean; onClose?: () => void }) {
    this.session = session;
    this.id = id;
    this.pendingSyn = options.pendingSyn;
    this.pendingAck = options.pendingAck;
    this.onCloseCallback = options.onClose ?? null;
  }

  isOpen(): boolean {
    return !this.resetFlag && !(this.localClosed && this.remoteClosed);
  }

  private consumeFlags(): number {
    let flags = 0;
    if (this.pendingSyn) {
      flags |= YamuxFlag.SYN;
      this.pendingSyn = false;
    }
    if (this.pendingAck) {
      flags |= YamuxFlag.ACK;
      this.pendingAck = false;
    }
    return flags;
  }

  /** Writes bytes onto the stream, respecting peer receive window credit. */
  async write(bytes: Uint8Array): Promise<void> {
    if (this.resetFlag) throw new YamuxError("reset", `Stream ${this.id} was reset`);
    if (this.localClosed) throw new YamuxError("closed", `Stream ${this.id} is half-closed local`);
    if (bytes.length === 0) {
      if (this.pendingSyn || this.pendingAck) {
        this.session.emitFrame({
          type: YamuxFrameType.WindowUpdate,
          flags: this.consumeFlags(),
          streamId: this.id,
          length: 0,
          data: new Uint8Array(0),
        });
      }
      return;
    }

    let offset = 0;
    while (offset < bytes.length) {
      if (this.resetFlag) throw new YamuxError("reset", `Stream ${this.id} was reset`);
      if (this.localClosed) throw new YamuxError("closed", `Stream ${this.id} closed while writing`);
      if (this.sendWindow <= 0) {
        await new Promise<void>((resolve, reject) => {
          this.windowWaiters.push({ resolve, reject });
        });
        continue;
      }
      const allowed = Math.min(this.sendWindow, bytes.length - offset, 65_536);
      const chunk = bytes.subarray(offset, offset + allowed);
      this.sendWindow -= allowed;
      offset += allowed;
      this.session.emitFrame({
        type: YamuxFrameType.Data,
        flags: this.consumeFlags(),
        streamId: this.id,
        length: chunk.length,
        data: chunk,
      });
    }
  }

  /** Marks the local write side closed without emitting a FIN frame (FIN rode in 0-RTT early data). */
  markWriteClosed(): void {
    this.localClosed = true;
  }

  /** Half-closes the local write side by sending a `FIN` frame. */
  closeWrite(): void {
    if (this.localClosed || this.resetFlag) return;
    this.localClosed = true;
    this.rejectWindowWaiters(new YamuxError("closed", "Stream write half closed"));
    this.session.emitFrame({
      type: YamuxFrameType.Data,
      flags: this.consumeFlags() | YamuxFlag.FIN,
      streamId: this.id,
      length: 0,
      data: new Uint8Array(0),
    });
    this.maybeNotifyClosed();
  }

  /** Abruptly terminates the stream with `RST`. */
  reset(): void {
    // A stream closed both ways is already over: there is nothing to cut.
    if (this.resetFlag || (this.localClosed && this.remoteClosed)) return;
    this.resetFlag = true;
    this.localClosed = true;
    this.remoteClosed = true;
    this.session.emitFrame({
      type: YamuxFrameType.Data,
      flags: this.consumeFlags() | YamuxFlag.RST,
      streamId: this.id,
      length: 0,
      data: new Uint8Array(0),
    });
    const err = new YamuxError("reset", `Stream ${this.id} reset locally`);
    this.rejectReadWaiters(err);
    this.rejectWindowWaiters(err);
    this.maybeNotifyClosed();
  }

  /** Reads the next chunk from the stream, returning `null` on clean remote `FIN` EOF. */
  async read(): Promise<Uint8Array | null> {
    if (this.readQueue.length > 0) {
      const chunk = this.readQueue.shift()!;
      this.creditConsumed(chunk.length);
      return chunk;
    }
    if (this.resetFlag) {
      throw new YamuxError("reset", `Stream ${this.id} was reset`);
    }
    if (this.remoteClosed) {
      return null;
    }
    return new Promise<Uint8Array | null>((resolve, reject) => {
      this.readWaiters.push({ resolve, reject });
    });
  }

  /** Reads all remaining bytes until EOF up to `maxBytes`. */
  async readAll(maxBytes = 32 * 1024 * 1024): Promise<Uint8Array> {
    const chunks: Uint8Array[] = [];
    let total = 0;
    while (true) {
      const chunk = await this.read();
      if (!chunk) break;
      total += chunk.length;
      if (total > maxBytes) throw new YamuxError("protocol", "Stream response exceeded size limit");
      chunks.push(chunk);
    }
    return concatBytes(...chunks);
  }

  private creditConsumed(n: number): void {
    if (this.remoteClosed || this.resetFlag || n === 0) return;
    this.unackedConsumed += n;
    if (this.unackedConsumed >= Math.floor(YAMUX_WINDOW / 2)) {
      const delta = this.unackedConsumed;
      this.unackedConsumed = 0;
      this.recvWindow += delta;
      this.session.emitFrame({
        type: YamuxFrameType.WindowUpdate,
        flags: this.consumeFlags(),
        streamId: this.id,
        length: delta,
        data: new Uint8Array(0),
      });
    }
  }

  /** @internal */
  deliverData(bytes: Uint8Array): void {
    if (this.remoteClosed || this.resetFlag) {
      throw new YamuxError("protocol", `Data on closed remote stream ${this.id}`);
    }
    if (bytes.length > this.recvWindow) {
      throw new YamuxError("protocol", `Stream ${this.id} receive window exceeded`);
    }
    if (bytes.length === 0) return;
    this.recvWindow -= bytes.length;
    const waiter = this.readWaiters.shift();
    if (waiter) {
      waiter.resolve(bytes);
      this.creditConsumed(bytes.length);
    } else {
      this.readQueue.push(bytes);
    }
  }

  /** @internal */
  deliverWindowUpdate(delta: number): void {
    if (delta === 0) return;
    this.sendWindow += delta;
    while (this.sendWindow > 0 && this.windowWaiters.length > 0) {
      const waiter = this.windowWaiters.shift()!;
      waiter.resolve();
    }
  }

  /** @internal */
  deliverAck(): void {
    this.pendingAck = false;
  }

  /** @internal */
  deliverFin(): void {
    if (this.remoteClosed) return;
    this.remoteClosed = true;
    while (this.readWaiters.length > 0) {
      this.readWaiters.shift()!.resolve(null);
    }
    this.maybeNotifyClosed();
  }

  /** @internal */
  deliverReset(reason = "Stream reset by peer"): void {
    if (this.resetFlag) return;
    this.resetFlag = true;
    this.localClosed = true;
    this.remoteClosed = true;
    const err = new YamuxError("reset", reason);
    this.rejectReadWaiters(err);
    this.rejectWindowWaiters(err);
    this.maybeNotifyClosed();
  }

  private rejectReadWaiters(err: Error): void {
    while (this.readWaiters.length > 0) {
      this.readWaiters.shift()!.reject(err);
    }
  }

  private rejectWindowWaiters(err: Error): void {
    while (this.windowWaiters.length > 0) {
      this.windowWaiters.shift()!.reject(err);
    }
  }

  private maybeNotifyClosed(): void {
    if ((this.localClosed && this.remoteClosed) || this.resetFlag) {
      this.onCloseCallback?.();
      this.onCloseCallback = null;
    }
  }
}

export interface YamuxSessionOptions {
  side: "client" | "server";
  maxStreams?: number;
  onOutput?: (bytes: Uint8Array) => void;
  onIncomingStream?: (stream: YamuxStream) => void;
  onGoAway?: (code: YamuxGoAwayCodeValue) => void;
  onPingPong?: (opaque: number) => void;
}

/** Yamux v0 multiplexer (`client` odd IDs, `server` even IDs). */
export class YamuxSession {
  readonly side: "client" | "server";
  readonly maxStreams: number;
  private nextStreamId: number;
  private readonly streams = new Map<number, YamuxStream>();
  private incomingBuffer: Uint8Array = new Uint8Array(0);
  private goAwaySent = false;
  private goAwayReceived = false;
  private closed = false;
  private nextPingId = 1;
  private outputQueue: Uint8Array[] = [];
  private onOutput?: (bytes: Uint8Array) => void;
  private onIncomingStream?: (stream: YamuxStream) => void;
  private onGoAway?: (code: YamuxGoAwayCodeValue) => void;
  private onPingPong?: (opaque: number) => void;

  constructor(options: YamuxSessionOptions) {
    this.side = options.side;
    this.maxStreams = options.maxStreams ?? YAMUX_MAX_STREAMS;
    this.nextStreamId = options.side === "client" ? 1 : 2;
    this.onOutput = options.onOutput;
    this.onIncomingStream = options.onIncomingStream;
    this.onGoAway = options.onGoAway;
    this.onPingPong = options.onPingPong;
  }

  activeStreamCount(): number {
    return this.streams.size;
  }

  isGoAway(): boolean {
    return this.goAwayReceived || this.goAwaySent;
  }

  isClosed(): boolean {
    return this.closed;
  }

  /** Drains buffered encoded output bytes when `onOutput` callback wasn't configured. */
  takeOutput(): Uint8Array {
    if (this.outputQueue.length === 0) return new Uint8Array(0);
    const out = concatBytes(...this.outputQueue);
    this.outputQueue = [];
    return out;
  }

  /** @internal */
  emitFrame(frame: Omit<YamuxFrame, "version">): void {
    const encoded = encodeYamuxFrame(frame);
    if (this.onOutput) {
      this.onOutput(encoded);
    } else {
      this.outputQueue.push(encoded);
    }
  }

  /** Opens a new outbound stream, throwing `YamuxError("max_streams" | "closed")` if unavailable. */
  openStream(): YamuxStream {
    if (this.closed || this.goAwaySent || this.goAwayReceived) {
      throw new YamuxError("closed", "Cannot open yamux stream after GoAway or close");
    }
    if (this.streams.size >= this.maxStreams) {
      throw new YamuxError("max_streams", `Reached maximum ${this.maxStreams} concurrent streams`);
    }
    const id = this.nextStreamId;
    this.nextStreamId += 2;
    const stream = new YamuxStream(this, id, {
      pendingSyn: true,
      pendingAck: false,
      onClose: () => {
        this.streams.delete(id);
      },
    });
    this.streams.set(id, stream);
    return stream;
  }

  /** Registers an already-transmitted outbound stream (e.g. `Noise_IK` 0-RTT early-data stream 1). */
  adoptPreSentStream(id: number): YamuxStream {
    this.nextStreamId = Math.max(this.nextStreamId, id + 2);
    const stream = new YamuxStream(this, id, {
      pendingSyn: false,
      pendingAck: false,
      onClose: () => {
        this.streams.delete(id);
      },
    });
    stream.markWriteClosed();
    this.streams.set(id, stream);
    return stream;
  }

  /** Sends a yamux `Ping(SYN)` frame and returns the opaque identifier. */
  ping(opaque = this.nextPingId++): number {
    if (!this.closed) {
      this.emitFrame({
        type: YamuxFrameType.Ping,
        flags: YamuxFlag.SYN,
        streamId: 0,
        length: opaque >>> 0,
        data: new Uint8Array(0),
      });
    }
    return opaque >>> 0;
  }

  /** Sends `GoAway` and stops opening new streams while allowing active streams to finish. */
  goAway(code: YamuxGoAwayCodeValue = YamuxGoAwayCode.Normal): void {
    if (this.goAwaySent || this.closed) return;
    this.goAwaySent = true;
    this.emitFrame({
      type: YamuxFrameType.GoAway,
      flags: 0,
      streamId: 0,
      length: code,
      data: new Uint8Array(0),
    });
  }

  /** Feeds raw decrypted bytes from the inner stream into the yamux parser and dispatches frames. */
  receive(bytes: Uint8Array): void {
    if (this.closed || bytes.length === 0) return;
    this.incomingBuffer = this.incomingBuffer.length === 0 ? new Uint8Array(bytes) : concatBytes(this.incomingBuffer, bytes);
    let parsed: { frames: YamuxFrame[]; remainder: Uint8Array };
    try {
      parsed = parseYamuxFrames(this.incomingBuffer);
    } catch (err) {
      this.goAway(YamuxGoAwayCode.ProtocolError);
      this.closeAll("Yamux protocol error");
      throw err;
    }
    this.incomingBuffer = parsed.remainder;
    for (const frame of parsed.frames) {
      this.handleFrame(frame);
    }
  }

  private handleFrame(frame: YamuxFrame): void {
    if (frame.type === YamuxFrameType.Ping) {
      if ((frame.flags & YamuxFlag.SYN) !== 0) {
        this.emitFrame({
          type: YamuxFrameType.Ping,
          flags: YamuxFlag.ACK,
          streamId: 0,
          length: frame.length,
          data: new Uint8Array(0),
        });
      } else if ((frame.flags & YamuxFlag.ACK) !== 0) {
        this.onPingPong?.(frame.length);
      }
      return;
    }

    if (frame.type === YamuxFrameType.GoAway) {
      this.goAwayReceived = true;
      const code = frame.length === 0 || frame.length === 1 || frame.length === 2 ? frame.length : YamuxGoAwayCode.ProtocolError;
      this.onGoAway?.(code);
      return;
    }

    if (frame.streamId === 0) {
      this.goAway(YamuxGoAwayCode.ProtocolError);
      return;
    }

    let stream = this.streams.get(frame.streamId);
    if ((frame.flags & YamuxFlag.SYN) !== 0) {
      const expectedRemoteParity = this.side === "client" ? 0 : 1;
      if (frame.streamId % 2 !== expectedRemoteParity || stream !== undefined) {
        this.goAway(YamuxGoAwayCode.ProtocolError);
        return;
      }
      if (this.streams.size >= this.maxStreams) {
        this.emitFrame({
          type: YamuxFrameType.WindowUpdate,
          flags: YamuxFlag.RST,
          streamId: frame.streamId,
          length: 0,
          data: new Uint8Array(0),
        });
        return;
      }
      stream = new YamuxStream(this, frame.streamId, {
        pendingSyn: false,
        pendingAck: true,
        onClose: () => {
          this.streams.delete(frame.streamId);
        },
      });
      this.streams.set(frame.streamId, stream);
      this.onIncomingStream?.(stream);
    }

    if (!stream) {
      return;
    }

    if ((frame.flags & YamuxFlag.ACK) !== 0) {
      stream.deliverAck();
    }

    if (frame.type === YamuxFrameType.Data) {
      if (frame.data.length > 0) {
        try {
          stream.deliverData(frame.data);
        } catch {
          stream.reset();
          this.streams.delete(frame.streamId);
          return;
        }
      }
    } else if (frame.type === YamuxFrameType.WindowUpdate) {
      stream.deliverWindowUpdate(frame.length);
    }

    if ((frame.flags & YamuxFlag.RST) !== 0) {
      stream.deliverReset();
      this.streams.delete(frame.streamId);
      return;
    }

    if ((frame.flags & YamuxFlag.FIN) !== 0) {
      stream.deliverFin();
    }
  }

  /** Closes the multiplexer and resets all open streams. */
  closeAll(reason = "Yamux session closed"): void {
    if (this.closed) return;
    this.closed = true;
    const all = Array.from(this.streams.values());
    this.streams.clear();
    for (const stream of all) {
      stream.deliverReset(reason);
    }
  }
}
