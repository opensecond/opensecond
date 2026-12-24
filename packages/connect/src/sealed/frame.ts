import { concatBytes, readU16be, u16be } from "../bytes";

export const HANDSHAKE_FRAME_MIN = 32;
export const HANDSHAKE_FRAME_MAX = 4096;
export const IK_HANDSHAKE_FRAME_MIN = 96;
export const IK_HANDSHAKE_FRAME_MAX = 12_288;
export const RECORD_FRAME_MIN = 19;
export const RECORD_FRAME_MAX = 16_400;

export class FrameError extends Error {
  readonly length: number;

  constructor(length: number) {
    super(`a frame of ${length} bytes is out of range`);
    this.name = "FrameError";
    this.length = length;
  }
}

/** Encodes `body` as `[u16be length][body]`. */
export function encodeFrame(body: Uint8Array): Uint8Array {
  if (body.length > 0xffff) throw new FrameError(body.length);
  return concatBytes(u16be(body.length), body);
}

/** Incremental stream reader for length-prefixed frames and raw byte preambles. */
export class FrameInbox {
  private buffer: Uint8Array = new Uint8Array(0);
  private start = 0;

  push(bytes: Uint8Array): void {
    if (bytes.length === 0) return;
    if (this.start === this.buffer.length) {
      this.buffer = new Uint8Array(bytes);
      this.start = 0;
      return;
    }
    if (this.start > 64 * 1024) {
      this.buffer = concatBytes(this.buffer.subarray(this.start), bytes);
      this.start = 0;
      return;
    }
    this.buffer = concatBytes(this.buffer.subarray(this.start), bytes);
    this.start = 0;
  }

  unread(): Uint8Array {
    return this.buffer.subarray(this.start);
  }

  isEmpty(): boolean {
    return this.start >= this.buffer.length;
  }

  peek(n: number): Uint8Array | null {
    const avail = this.buffer.length - this.start;
    if (avail < n) return null;
    return this.buffer.subarray(this.start, this.start + n);
  }

  take(n: number): Uint8Array | null {
    const avail = this.buffer.length - this.start;
    if (avail < n) return null;
    const out = this.buffer.subarray(this.start, this.start + n);
    this.start += n;
    return out;
  }

  readFrame(minLen: number, maxLen: number): Uint8Array | null {
    const head = this.peek(2);
    if (!head) return null;
    const length = readU16be(head, 0);
    if (length < minLen || length > maxLen) {
      throw new FrameError(length);
    }
    if (this.buffer.length - this.start < 2 + length) {
      return null;
    }
    this.start += 2;
    return this.take(length)!;
  }

  clear(): void {
    this.buffer = new Uint8Array(0);
    this.start = 0;
  }
}
