/** One server-sent event: its `event:` name ("message" when none), its data lines joined, its `id:`. */
export interface SseMessage {
  event: string;
  data: string;
  id?: string;
}

export interface ParseSseOptions {
  /** Called for every chunk read, including comment pings. */
  onChunk?: () => void;
  /** Ends reading even if the underlying fetch ignores abort. */
  signal?: AbortSignal;
}

/**
 * Reads a `text/event-stream` body as messages following WHATWG SSE line rules: LF, CRLF, or CR
 * line endings, `:` comments (server pings), multi-line `data:` joined with "\n", and dispatching
 * a message only when its blank line arrives.
 */
export async function* parseSse(body: ReadableStream<Uint8Array>, options: ParseSseOptions = {}): AsyncGenerator<SseMessage> {
  const reader = body.getReader();
  const stop = () => {
    void reader.cancel().catch(() => undefined);
  };
  if (options.signal?.aborted) stop();
  options.signal?.addEventListener("abort", stop);

  const decoder = new TextDecoder();
  let buffer = "";
  let event = "";
  let data: string[] = [];
  let id: string | undefined;

  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (!done) options.onChunk?.();
      buffer += done ? decoder.decode() : decoder.decode(value, { stream: true });

      for (;;) {
        const end = buffer.search(/\r\n|\r|\n/);
        // A lone CR at the end may be the first half of a CRLF still on its way.
        if (end < 0 || (end === buffer.length - 1 && buffer[end] === "\r" && !done)) break;
        const line = buffer.slice(0, end);
        buffer = buffer.slice(end + (buffer.startsWith("\r\n", end) ? 2 : 1));

        if (line === "") {
          if (data.length > 0) {
            yield {
              event: event || "message",
              data: data.join("\n"),
              ...(id === undefined ? {} : { id }),
            };
          }
          event = "";
          data = [];
          continue;
        }
        if (line.startsWith(":")) continue;

        const colon = line.indexOf(":");
        const field = colon < 0 ? line : line.slice(0, colon);
        const raw = colon < 0 ? "" : line.slice(colon + 1);
        const val = raw.startsWith(" ") ? raw.slice(1) : raw;

        if (field === "data") data.push(val);
        else if (field === "event") event = valueOrString(val);
        else if (field === "id") id = val;
      }

      if (done) return;
    }
  } finally {
    options.signal?.removeEventListener("abort", stop);
    reader.releaseLock();
  }
}

/** SSE `event:` name for a compressed frame emitted when `?sseCompress=zstd` is active. */
export const ZSTD_SSE_EVENT = "zstd";

/** Function that decompresses a raw Zstandard frame into plain bytes. */
export type ZstdDecompressor = (data: Uint8Array) => Uint8Array;

const utf8Decoder = new TextDecoder();

const BASE64_TABLE = new Int16Array(128).fill(-1);
for (let i = 0; i < 26; i += 1) {
  BASE64_TABLE[65 + i] = i; // A-Z
  BASE64_TABLE[97 + i] = 26 + i; // a-z
}
for (let i = 0; i < 10; i += 1) {
  BASE64_TABLE[48 + i] = 52 + i; // 0-9
}
BASE64_TABLE[43] = 62; // +
BASE64_TABLE[47] = 63; // /

/** Pure-JS RFC 4648 standard Base64 decoder safe for Hermes, browsers, and Node (no `Buffer` or `atob`). */
function decodeBase64Standard(input: string): Uint8Array | null {
  let clean = "";
  for (let i = 0; i < input.length; i += 1) {
    const ch = input.charCodeAt(i);
    if (ch === 32 || ch === 9 || ch === 10 || ch === 13) continue;
    clean += input[i]!;
  }
  const len = clean.length;
  if (len === 0 || len % 4 === 1) return null;

  const firstPad = clean.indexOf("=");
  let padCount = 0;
  if (firstPad !== -1) {
    if (len % 4 !== 0) return null;
    padCount = len - firstPad;
    if (padCount > 2) return null;
    if (padCount === 2 && clean[len - 1] !== "=") return null;
  }

  const dataLen = len - padCount;
  const outLen = Math.floor((dataLen * 3) / 4);
  const out = new Uint8Array(outLen);
  let buffer = 0;
  let bits = 0;
  let offset = 0;

  for (let i = 0; i < dataLen; i += 1) {
    const code = clean.charCodeAt(i);
    const val = code < 128 ? BASE64_TABLE[code]! : -1;
    if (val < 0) return null;
    buffer = (buffer << 6) | val;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      if (offset < outLen) {
        out[offset] = (buffer >>> bits) & 0xff;
        offset += 1;
      }
      buffer &= (1 << bits) - 1;
    }
  }
  if (buffer !== 0) return null;
  return out;
}

/**
 * Unwraps a compressed SSE envelope (`event: zstd`) carrying `{ event, encoding: "zstd", data }`.
 * Non-`zstd` messages are returned unchanged; malformed frames or missing decompressors return `null`.
 */
export function unwrapCompressedSseFrame(message: SseMessage, decompressZstd?: ZstdDecompressor): SseMessage | null {
  if (message.event !== ZSTD_SSE_EVENT) return message;
  if (typeof decompressZstd !== "function") return null;

  try {
    const parsed: unknown = JSON.parse(message.data);
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return null;
    const envelope = parsed as { event?: unknown; encoding?: unknown; data?: unknown };
    if (envelope.encoding !== "zstd") return null;
    if (typeof envelope.event !== "string" || envelope.event.length === 0 || envelope.event === ZSTD_SSE_EVENT) return null;
    if (typeof envelope.data !== "string") return null;

    const compressed = decodeBase64Standard(envelope.data);
    if (!compressed || compressed.length === 0) return null;

    const plainBytes = decompressZstd(compressed);
    if (!(plainBytes instanceof Uint8Array)) return null;

    const decodedJson = utf8Decoder.decode(plainBytes);
    return {
      event: envelope.event,
      data: decodedJson,
      ...(message.id === undefined ? {} : { id: message.id }),
    };
  } catch {
    return null;
  }
}

function valueOrString(val: string): string {
  return val;
}
