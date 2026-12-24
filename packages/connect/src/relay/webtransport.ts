import { concatBytes, readU32be, u32be, utf8Decode, utf8Encode } from "../bytes";
import { parseRelayUrl } from "../hosts";
import type { WebSocketCloseEventLike, WebSocketLike, WebSocketMessageEventLike } from "./transport";

/** WebTransport frame kinds matching `crates/opensecond-relay/src/quic.rs`. */
export const WT_FRAME_CONTROL = 0x01;
export const WT_FRAME_DATA = 0x02;
export const WT_FRAME_PING = 0x03;
export const WT_FRAME_PONG = 0x04;
export const WT_MAX_FRAME_LEN = 65_536;

export interface WebTransportReadableStreamLike {
  getReader(): {
    read(): Promise<{ value?: Uint8Array; done: boolean }>;
    cancel(reason?: unknown): Promise<void>;
    releaseLock(): void;
  };
}

export interface WebTransportWritableStreamLike {
  getWriter(): {
    write(chunk: Uint8Array): Promise<void>;
    close(): Promise<void>;
    abort(reason?: unknown): Promise<void>;
    releaseLock(): void;
  };
}

export interface WebTransportBidirectionalStreamLike {
  readable: WebTransportReadableStreamLike;
  writable: WebTransportWritableStreamLike;
}

/** Minimal W3C WebTransport interface safe without DOM-only global assumptions (Hermes, Node, Web). */
export interface WebTransportLike {
  readonly ready: Promise<void>;
  readonly closed: Promise<{ closeCode?: number; reason?: string } | void>;
  createBidirectionalStream(): Promise<WebTransportBidirectionalStreamLike>;
  close(closeInfo?: { closeCode?: number; reason?: string }): void;
}

export type WebTransportFactory = (url: string) => WebTransportLike;

export function isWebTransportAvailable(factory?: WebTransportFactory | null): boolean {
  if (factory === null) return false;
  if (typeof factory === "function") return true;
  const Wt = (globalThis as { WebTransport?: unknown }).WebTransport;
  return typeof Wt === "function";
}

export function defaultWebTransportFactory(url: string): WebTransportLike {
  const Wt = (globalThis as { WebTransport?: new (u: string) => WebTransportLike }).WebTransport;
  if (typeof Wt !== "function") {
    throw new Error("globalThis.WebTransport is unavailable");
  }
  return new Wt(url);
}

/** Converts a `wss://` or `https://` relay URL to an `https://` WebTransport URL (`null` for plaintext `ws://`/`http://`). */
export function toWebTransportUrl(relayUrl: string): string | null {
  const parsed = parseRelayUrl(relayUrl);
  if (!parsed) return null;
  if (parsed.url.startsWith("ws://") || parsed.url.startsWith("http://")) return null;
  return `https://${parsed.host}/v1/sealed/${parsed.machineId}`;
}

/** Encodes one WebTransport application frame: `[kind: u8][length: u32be][payload]`. */
export function encodeWtFrame(kind: number, payload: Uint8Array): Uint8Array {
  if (payload.length > WT_MAX_FRAME_LEN) {
    throw new Error(`WebTransport frame exceeds ${WT_MAX_FRAME_LEN} bytes`);
  }
  const head = new Uint8Array(5);
  head[0] = kind & 0xff;
  head.set(u32be(payload.length), 1);
  return concatBytes(head, payload);
}

/** Incremental decoder for `[kind: u8][length: u32be][payload]` WebTransport frames. */
export class WtFrameDecoder {
  private buffer: Uint8Array = new Uint8Array(0);

  push(chunk: Uint8Array): { kind: number; payload: Uint8Array }[] {
    if (chunk.length === 0) return [];
    this.buffer = this.buffer.length === 0 ? new Uint8Array(chunk) : concatBytes(this.buffer, chunk);
    const frames: { kind: number; payload: Uint8Array }[] = [];
    let offset = 0;
    while (this.buffer.length - offset >= 5) {
      const kind = this.buffer[offset]!;
      const len = readU32be(this.buffer, offset + 1);
      if (len > WT_MAX_FRAME_LEN) {
        throw new Error(`WebTransport frame length exceeds ${WT_MAX_FRAME_LEN}`);
      }
      if (this.buffer.length - offset < 5 + len) break;
      frames.push({
        kind,
        payload: new Uint8Array(this.buffer.subarray(offset + 5, offset + 5 + len)),
      });
      offset += 5 + len;
    }
    if (offset > 0) {
      this.buffer = new Uint8Array(this.buffer.subarray(offset));
    }
    return frames;
  }
}

/**
 * Adapts a single WebTransport bidirectional stream into the `WebSocketLike` contract used by
 * `SealedSessionClient`, preserving framed control/data/ping/pong semantics.
 */
class WebTransportStreamSocket implements WebSocketLike {
  binaryType = "arraybuffer";
  private readyStateValue = 1; // OPEN
  onopen: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: WebSocketMessageEventLike) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;
  onclose: ((ev: WebSocketCloseEventLike) => void) | null = null;
  private readonly writer: ReturnType<WebTransportWritableStreamLike["getWriter"]>;
  private readonly reader: ReturnType<WebTransportReadableStreamLike["getReader"]>;
  private readonly decoder = new WtFrameDecoder();
  private writeChain: Promise<void> = Promise.resolve();
  private closed = false;

  constructor(stream: WebTransportBidirectionalStreamLike) {
    this.writer = stream.writable.getWriter();
    this.reader = stream.readable.getReader();
    this.pumpReads().catch((err) => {
      this.finishClose(1006, err instanceof Error ? err.message : "webtransport read error");
    });
  }

  get readyState(): number {
    return this.readyStateValue;
  }

  send(data: string | Uint8Array | ArrayBuffer): void {
    if (this.closed || this.readyStateValue !== 1) return;
    let frame: Uint8Array;
    if (typeof data === "string") {
      frame = encodeWtFrame(WT_FRAME_CONTROL, utf8Encode(data));
    } else if (data instanceof Uint8Array) {
      frame = encodeWtFrame(WT_FRAME_DATA, data);
    } else {
      frame = encodeWtFrame(WT_FRAME_DATA, new Uint8Array(data));
    }
    this.writeChain = this.writeChain
      .then(() => this.writer.write(frame))
      .catch((err) => {
        this.finishClose(1006, err instanceof Error ? err.message : "webtransport write error");
      });
  }

  close(code = 1000, reason = ""): void {
    if (this.closed) return;
    this.finishClose(code, reason);
    this.writeChain = this.writeChain.then(() => this.writer.close()).catch(() => {});
    this.reader.cancel(reason).catch(() => {});
  }

  private async pumpReads(): Promise<void> {
    while (!this.closed) {
      const { value, done } = await this.reader.read();
      if (done) {
        this.finishClose(1000, "stream ended");
        return;
      }
      if (!value || value.length === 0) continue;
      const frames = this.decoder.push(value);
      for (const frame of frames) {
        if (frame.kind === WT_FRAME_DATA) {
          this.onmessage?.({ data: frame.payload });
        } else if (frame.kind === WT_FRAME_CONTROL) {
          const text = utf8Decode(frame.payload);
          try {
            const parsed = JSON.parse(text) as { type?: unknown; code?: unknown; reason?: unknown };
            if (parsed.type === "close") {
              const closeCode = typeof parsed.code === "number" ? parsed.code : 1000;
              const closeReason = typeof parsed.reason === "string" ? parsed.reason : "";
              this.finishClose(closeCode, closeReason);
              return;
            }
          } catch {
            // Pass through to DeviceControl parser.
          }
          this.onmessage?.({ data: text });
        } else if (frame.kind === WT_FRAME_PING) {
          const pong = encodeWtFrame(WT_FRAME_PONG, frame.payload);
          this.writeChain = this.writeChain.then(() => this.writer.write(pong)).catch(() => {});
        }
      }
    }
  }

  private finishClose(code: number, reason: string): void {
    if (this.closed) return;
    this.closed = true;
    this.readyStateValue = 3; // CLOSED
    this.onclose?.({ code, reason });
  }
}

/**
 * Wraps one HTTP/3 WebTransport connection so multiple logical device streams (for example RPC
 * and SSE) multiplex over independent QUIC bidirectional streams without head-of-line blocking.
 */
export class WebTransportRelaySession {
  private readonly wt: WebTransportLike;
  private closedValue = false;

  private constructor(wt: WebTransportLike) {
    this.wt = wt;
    wt.closed
      .then(() => {
        this.closedValue = true;
      })
      .catch(() => {
        this.closedValue = true;
      });
  }

  static async connect(url: string, factory?: WebTransportFactory): Promise<WebTransportRelaySession> {
    const create = factory ?? defaultWebTransportFactory;
    const wt = create(url);
    await wt.ready;
    return new WebTransportRelaySession(wt);
  }

  isClosed(): boolean {
    return this.closedValue;
  }

  async openStreamSocket(): Promise<WebSocketLike> {
    if (this.closedValue) {
      throw new Error("WebTransport session is closed");
    }
    const stream = await this.wt.createBidirectionalStream();
    return new WebTransportStreamSocket(stream);
  }

  close(code = 0, reason = ""): void {
    if (this.closedValue) return;
    this.closedValue = true;
    try {
      this.wt.close({ closeCode: code, reason });
    } catch {
      // Ignore close error on already closed transport.
    }
  }
}
