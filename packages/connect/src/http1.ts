import { Gunzip } from "fflate/browser";
import { concatBytes, utf8Decode, utf8DecodeStrict, utf8Encode } from "./bytes";
import { resolveDecompressionProvider, type ConnectDecompressionProvider } from "./cryptoProvider";
import { SYNC_DICT_V1_BYTES, SYNC_DICT_V1_VERSION, SYNC_ZSTD_DICT_HEADER } from "./syncDictV1";
import type { YamuxStream } from "./yamux";

const MAX_HEADER_BYTES = 64 * 1024;
const textDecoder = new TextDecoder();

/** Request headers as the Fetch API takes them, named here so the package type-checks without the DOM library. */
export type HeaderInit = Headers | Record<string, string> | [string, string][];

/** Lightweight case-insensitive HTTP header container safe on Hermes, Web, and Node. */
export class SealedHeaders {
  private readonly entriesList: [string, string][] = [];

  constructor(init?: HeaderInit | SealedHeaders | readonly [string, string][]) {
    if (!init) return;
    if (init instanceof SealedHeaders) {
      for (const [k, v] of init.entries()) this.append(k, v);
      return;
    }
    if (Array.isArray(init)) {
      for (const pair of init) {
        if (Array.isArray(pair) && pair.length >= 2) this.append(String(pair[0]), String(pair[1]));
      }
      return;
    }
    if (typeof Headers !== "undefined" && init instanceof Headers) {
      init.forEach((value, key) => {
        this.append(key, value);
      });
      return;
    }
    for (const [k, v] of Object.entries(init as Record<string, string>)) {
      this.append(k, v);
    }
  }

  append(name: string, value: string): void {
    this.entriesList.push([name, value]);
  }

  set(name: string, value: string): void {
    const lower = name.toLowerCase();
    for (let i = this.entriesList.length - 1; i >= 0; i -= 1) {
      if (this.entriesList[i]![0].toLowerCase() === lower) {
        this.entriesList.splice(i, 1);
      }
    }
    this.entriesList.push([name, value]);
  }

  delete(name: string): void {
    const lower = name.toLowerCase();
    for (let i = this.entriesList.length - 1; i >= 0; i -= 1) {
      if (this.entriesList[i]![0].toLowerCase() === lower) this.entriesList.splice(i, 1);
    }
  }

  has(name: string): boolean {
    const lower = name.toLowerCase();
    return this.entriesList.some(([k]) => k.toLowerCase() === lower);
  }

  get(name: string): string | null {
    const lower = name.toLowerCase();
    const matches: string[] = [];
    for (const [k, v] of this.entriesList) {
      if (k.toLowerCase() === lower) matches.push(v);
    }
    return matches.length === 0 ? null : matches.join(", ");
  }

  getAll(name: string): string[] {
    const lower = name.toLowerCase();
    return this.entriesList.filter(([k]) => k.toLowerCase() === lower).map(([, v]) => v);
  }

  *entries(): IterableIterator<[string, string]> {
    for (const [k, v] of this.entriesList) yield [k.toLowerCase(), v];
  }

  /** Raw preserving original casing (useful for formatting outgoing requests identically to Rust vectors). */
  rawEntries(): readonly [string, string][] {
    return this.entriesList;
  }

  forEach(cb: (value: string, key: string) => void): void {
    for (const [k, v] of this.entries()) cb(v, k);
  }

  [Symbol.iterator](): IterableIterator<[string, string]> {
    return this.entries();
  }
}

export interface Http1RequestOptions {
  method: string;
  target: string;
  host: string;
  headers?: HeaderInit | SealedHeaders | readonly [string, string][];
  body?: Uint8Array | string | null;
}

export class Http1Error extends Error {
  constructor(message: string) {
    super(message);
    this.name = "Http1Error";
  }
}

function encodeRequestBody(body: Uint8Array | string | null | undefined): Uint8Array | null {
  if (body === null || body === undefined) return null;
  return typeof body === "string" ? utf8Encode(body) : body;
}

export type Http1ExecuteOptions = Http1RequestOptions & {
  url?: string;
  cryptoProvider?: ConnectDecompressionProvider | null;
};

export interface Http1ReadResponseOptions {
  method: string;
  target: string;
  url?: string;
  cryptoProvider?: ConnectDecompressionProvider | null;
}

/**
 * `init` asking for a compressed answer (`zstd, gzip` when a zstd decompressor is registered, otherwise `gzip`).
 * Left as it is when the caller names an encoding itself, or asks for a byte range (which counts the plain bytes).
 */
export function acceptingGzip(
  init?: HeaderInit | SealedHeaders | readonly [string, string][],
  cryptoProvider?: ConnectDecompressionProvider | null,
): SealedHeaders {
  const headers = new SealedHeaders(init);
  if (!headers.has("accept-encoding") && !headers.has("range")) {
    const provider = resolveDecompressionProvider(cryptoProvider);
    headers.set("Accept-Encoding", provider?.decompressZstd ? "zstd, gzip" : "gzip");
  }
  return headers;
}

/** Encodes a single HTTP/1.1 request head (with `Host` and `Connection: close`) + optional body bytes. */
export function encodeHttp1Request(options: Http1RequestOptions): Uint8Array {
  const method = options.method.toUpperCase();
  const target = options.target.startsWith("/") ? options.target : `/${options.target}`;
  if (/[\r\n\0]/.test(method) || /[\r\n\0\s]/.test(target) || /[\r\n\0]/.test(options.host)) {
    throw new Http1Error("Invalid HTTP/1.1 request line or Host header");
  }

  const headers = new SealedHeaders(options.headers);
  const bodyBytes = encodeRequestBody(options.body);
  const lines: string[] = [`${method} ${target} HTTP/1.1`, `Host: ${options.host}`];

  let hasContentLength = false;
  for (const [rawName, rawValue] of headers.rawEntries()) {
    if (/[\r\n\0:]/.test(rawName) || /[\r\n\0]/.test(rawValue)) {
      throw new Http1Error(`Invalid header ${rawName}`);
    }
    const lower = rawName.toLowerCase();
    if (lower === "host" || lower === "connection" || lower === "transfer-encoding") {
      continue;
    }
    if (lower === "content-length") hasContentLength = true;
    lines.push(`${rawName}: ${rawValue}`);
  }

  if (bodyBytes && !hasContentLength) {
    lines.push(`Content-Length: ${bodyBytes.length}`);
  }
  lines.push("Connection: close", "", "");
  const head = utf8Encode(lines.join("\r\n"));
  return bodyBytes && bodyBytes.length > 0 ? concatBytes(head, bodyBytes) : head;
}

function indexOfDoubleCrlf(buf: Uint8Array): number {
  for (let i = 0; i + 3 < buf.length; i += 1) {
    if (buf[i] === 13 && buf[i + 1] === 10 && buf[i + 2] === 13 && buf[i + 3] === 10) {
      return i;
    }
  }
  return -1;
}

function indexOfCrlf(buf: Uint8Array, start = 0): number {
  for (let i = start; i + 1 < buf.length; i += 1) {
    if (buf[i] === 13 && buf[i + 1] === 10) {
      return i;
    }
  }
  return -1;
}

function parseHead(headBytes: Uint8Array): { status: number; statusText: string; headers: SealedHeaders } {
  const raw = utf8DecodeStrict(headBytes);
  if (raw === null) throw new Http1Error("HTTP response header is not valid UTF-8");
  const lines = raw.split("\r\n");
  const statusLine = lines.shift();
  if (!statusLine) throw new Http1Error("Empty HTTP status line");
  const match = /^HTTP\/1\.[01] (\d{3})(?: (.*))?$/.exec(statusLine);
  if (!match) throw new Http1Error(`Invalid HTTP status line: ${statusLine}`);
  const status = Number(match[1]);
  const statusText = match[2] ?? "";
  const headers = new SealedHeaders();
  for (const line of lines) {
    const colon = line.indexOf(":");
    if (colon <= 0) throw new Http1Error(`Malformed HTTP header line: ${line}`);
    const name = line.slice(0, colon).trim();
    const value = line.slice(colon + 1).trim();
    headers.append(name, value);
  }
  return { status, statusText, headers };
}

class AsyncByteQueue {
  private readonly chunks: Uint8Array[] = [];
  private done = false;
  private error: Error | null = null;
  private waiter: { resolve: (res: IteratorResult<Uint8Array>) => void; reject: (err: Error) => void } | null = null;

  push(chunk: Uint8Array): void {
    if (chunk.length === 0 || this.done || this.error) return;
    if (this.waiter) {
      const w = this.waiter;
      this.waiter = null;
      w.resolve({ value: chunk, done: false });
      return;
    }
    this.chunks.push(chunk);
  }

  finish(): void {
    if (this.done) return;
    this.done = true;
    if (this.waiter) {
      const w = this.waiter;
      this.waiter = null;
      w.resolve({ value: undefined, done: true } as unknown as IteratorResult<Uint8Array>);
    }
  }

  fail(err: Error): void {
    if (this.done || this.error) return;
    this.error = err;
    if (this.waiter) {
      const w = this.waiter;
      this.waiter = null;
      w.reject(err);
    }
  }

  [Symbol.asyncIterator](): AsyncIterableIterator<Uint8Array> {
    const next = (): Promise<IteratorResult<Uint8Array>> => {
      if (this.chunks.length > 0) {
        return Promise.resolve({ value: this.chunks.shift()!, done: false });
      }
      if (this.error) return Promise.reject(this.error);
      if (this.done) return Promise.resolve({ value: undefined as unknown as Uint8Array, done: true });
      return new Promise<IteratorResult<Uint8Array>>((resolve, reject) => {
        this.waiter = { resolve, reject };
      });
    };
    return {
      next,
      [Symbol.asyncIterator]() {
        return this;
      },
    };
  }
}

/** HTTP/1.1 response compatible with Web Response consumers and React Native Hermes. */
export class SealedResponse {
  readonly status: number;
  readonly statusText: string;
  readonly ok: boolean;
  readonly headers: SealedHeaders;
  readonly url: string;
  private readonly iterable: AsyncIterable<Uint8Array>;
  private cachedBody: ReadableStream<Uint8Array> | null | undefined = undefined;
  private consumed = false;
  private bufferedPromise: Promise<Uint8Array> | null = null;

  constructor(options: { status: number; statusText: string; headers: SealedHeaders; url: string; iterable: AsyncIterable<Uint8Array> }) {
    this.status = options.status;
    this.statusText = options.statusText;
    this.ok = options.status >= 200 && options.status < 300;
    this.headers = options.headers;
    this.url = options.url;
    this.iterable = options.iterable;
  }

  get body(): ReadableStream<Uint8Array> | null {
    if (this.cachedBody !== undefined) return this.cachedBody;
    if (typeof ReadableStream !== "function") {
      this.cachedBody = null;
      return null;
    }
    const iter = this.iterable[Symbol.asyncIterator]();
    this.cachedBody = new ReadableStream<Uint8Array>({
      async pull(controller) {
        const step = await iter.next();
        if (step.done) {
          controller.close();
        } else {
          controller.enqueue(step.value);
        }
      },
      async cancel() {
        await iter.return?.();
      },
    });
    return this.cachedBody;
  }

  asyncIterable(): AsyncIterable<Uint8Array> {
    return this.iterable;
  }

  bytes(): Promise<Uint8Array> {
    if (this.bufferedPromise) return this.bufferedPromise;
    if (this.consumed) return Promise.reject(new Error("Body already consumed"));
    this.consumed = true;
    this.bufferedPromise = (async () => {
      const parts: Uint8Array[] = [];
      for await (const chunk of this.iterable) {
        parts.push(chunk);
      }
      return concatBytes(...parts);
    })();
    return this.bufferedPromise;
  }

  async arrayBuffer(): Promise<ArrayBuffer> {
    const raw = await this.bytes();
    const copy = new Uint8Array(raw.byteLength);
    copy.set(raw);
    return copy.buffer;
  }

  async text(): Promise<string> {
    const raw = await this.bytes();
    return utf8Decode(raw);
  }

  async json(): Promise<unknown> {
    return JSON.parse(await this.text());
  }
}

type DecompressionMode = "none" | "gzip" | "zstd" | "zstd-dict-v1";

function createBufferedDecompressingSink(
  decompress: (data: Uint8Array) => Uint8Array,
  label: string,
  queue: AsyncByteQueue,
): { push(chunk: Uint8Array): void; end(): void } {
  const parts: Uint8Array[] = [];
  return {
    push: (chunk) => {
      if (chunk.length > 0) parts.push(new Uint8Array(chunk));
    },
    end: () => {
      try {
        const input = parts.length === 0 ? new Uint8Array(0) : parts.length === 1 ? parts[0]! : concatBytes(...parts);
        const plain = decompress(input);
        if (plain.length > 0) queue.push(new Uint8Array(plain));
        queue.finish();
      } catch (err) {
        queue.fail(err instanceof Http1Error ? err : new Http1Error(err instanceof Error ? `Failed to ${label}: ${err.message}` : label));
      }
    },
  };
}

function createDecompressingSink(
  mode: DecompressionMode,
  isEventStream: boolean,
  provider: ConnectDecompressionProvider | null,
  queue: AsyncByteQueue,
): { push(chunk: Uint8Array): void; end(): void } {
  if (mode === "none") {
    return {
      push: (chunk) => queue.push(chunk),
      end: () => queue.finish(),
    };
  }
  if (mode === "zstd-dict-v1") {
    const decompressZstdWithDict = provider?.decompressZstdWithDict;
    if (!decompressZstdWithDict) {
      throw new Http1Error("Received Content-Encoding: zstd with dictionary without a dictionary zstd decompressor");
    }
    return createBufferedDecompressingSink(
      (data) => decompressZstdWithDict(data, SYNC_DICT_V1_BYTES),
      "decompress dictionary zstd HTTP response",
      queue,
    );
  }
  if (mode === "zstd") {
    const decompressZstd = provider?.decompressZstd;
    if (!decompressZstd) {
      throw new Http1Error("Received Content-Encoding: zstd without a zstd decompressor");
    }
    return createBufferedDecompressingSink(decompressZstd, "decompress zstd HTTP response", queue);
  }
  if (!isEventStream && provider?.decompressGzip) {
    return createBufferedDecompressingSink(provider.decompressGzip, "gunzip HTTP response", queue);
  }
  const gunzip = new Gunzip((chunk, final) => {
    if (chunk.length > 0) queue.push(new Uint8Array(chunk));
    if (final) queue.finish();
  });
  return {
    push: (chunk) => {
      try {
        gunzip.push(chunk, false);
      } catch (err) {
        queue.fail(err instanceof Error ? err : new Http1Error("Failed to gunzip HTTP response"));
      }
    },
    end: () => {
      try {
        gunzip.push(new Uint8Array(0), true);
        queue.finish();
      } catch (err) {
        queue.fail(err instanceof Error ? err : new Http1Error("Truncated gzip stream"));
      }
    },
  };
}

/** Sends one HTTP/1.1 request over a newly opened `YamuxStream` and returns a `SealedResponse`. */
export async function executeHttp1OverStream(stream: YamuxStream, options: Http1ExecuteOptions): Promise<SealedResponse> {
  const reqBytes = encodeHttp1Request(options);
  await stream.write(reqBytes);
  stream.closeWrite();
  return await readHttp1ResponseFromStream(stream, options);
}

/** Reads an HTTP/1.1 response from an already-written yamux stream (e.g. a pre-sent 0-RTT stream). */
export async function readHttp1ResponseFromStream(stream: YamuxStream, options: Http1ReadResponseOptions): Promise<SealedResponse> {
  let buffer: Uint8Array = new Uint8Array(0);
  let status = 0;
  let statusText = "";
  let headers = new SealedHeaders();

  // Read headers, looping past informational 1xx responses other than 101.
  while (true) {
    const endIdx = indexOfDoubleCrlf(buffer);
    if (endIdx !== -1) {
      const parsed = parseHead(buffer.subarray(0, endIdx));
      buffer = new Uint8Array(buffer.subarray(endIdx + 4));
      if (parsed.status >= 100 && parsed.status < 200 && parsed.status !== 101) {
        continue;
      }
      status = parsed.status;
      statusText = parsed.statusText;
      headers = parsed.headers;
      break;
    }
    if (buffer.length > MAX_HEADER_BYTES) {
      throw new Http1Error("HTTP response headers exceeded 64 KiB");
    }
    const next = await stream.read();
    if (!next) {
      throw new Http1Error("Unexpected EOF before end of HTTP response headers");
    }
    buffer = concatBytes(buffer, next);
  }

  const queue = new AsyncByteQueue();
  const methodUpper = options.method.toUpperCase();
  const noBody = methodUpper === "HEAD" || status === 204 || status === 304 || (status >= 100 && status < 200);
  const te = headers.get("transfer-encoding")?.toLowerCase() ?? "";
  const isChunked = te.split(",").some((part) => part.trim() === "chunked");
  const encoding = headers.get("content-encoding")?.toLowerCase().trim() ?? "";
  const isGzip = encoding === "gzip" || encoding === "x-gzip";
  const isZstd = encoding === "zstd";
  const zstdDictVersion = headers.get(SYNC_ZSTD_DICT_HEADER)?.trim() ?? "";
  let mode: DecompressionMode = isZstd ? "zstd" : isGzip ? "gzip" : "none";
  const contentType = headers.get("content-type")?.toLowerCase() ?? "";
  const isEventStream = contentType.includes("text/event-stream");
  const provider = resolveDecompressionProvider(options.cryptoProvider);

  if (isZstd && !noBody) {
    if (zstdDictVersion !== "") {
      if (zstdDictVersion !== SYNC_DICT_V1_VERSION) {
        throw new Http1Error(`Unsupported ${SYNC_ZSTD_DICT_HEADER} version: ${zstdDictVersion}`);
      }
      if (!provider?.decompressZstdWithDict) {
        throw new Http1Error("Received Content-Encoding: zstd with dictionary without a dictionary zstd decompressor");
      }
      mode = "zstd-dict-v1";
    } else if (!provider?.decompressZstd) {
      throw new Http1Error("Received Content-Encoding: zstd without a zstd decompressor");
    }
  }

  if (noBody) {
    queue.finish();
  } else if (isChunked) {
    const sink = createDecompressingSink(mode, isEventStream, provider, queue);
    pumpChunkedBody(stream, buffer, sink, queue).catch((err) => {
      queue.fail(err instanceof Error ? err : new Http1Error("Chunked body error"));
    });
  } else {
    const clValues = headers.getAll("content-length");
    if (clValues.length > 0) {
      const first = clValues[0]!.trim();
      if (!/^\d+$/.test(first) || clValues.some((v) => v.trim() !== first)) {
        throw new Http1Error("Invalid or conflicting Content-Length header");
      }
      const totalLen = Number(first);
      const sink = createDecompressingSink(mode, isEventStream, provider, queue);
      pumpFixedLengthBody(stream, buffer, totalLen, sink, queue).catch((err) => {
        queue.fail(err instanceof Error ? err : new Http1Error("Fixed body error"));
      });
    } else {
      const sink = createDecompressingSink(mode, isEventStream, provider, queue);
      pumpCloseDelimitedBody(stream, buffer, sink, queue).catch((err) => {
        queue.fail(err instanceof Error ? err : new Http1Error("Stream body error"));
      });
    }
  }

  if ((isGzip || isZstd) && !noBody) {
    // They describe the bytes on the wire, not the ones the caller reads (as fetch has it).
    headers.delete("content-encoding");
    headers.delete("content-length");
    if (isZstd && zstdDictVersion !== "") {
      headers.delete(SYNC_ZSTD_DICT_HEADER);
    }
  }

  return new SealedResponse({
    status,
    statusText,
    headers,
    url: options.url ?? options.target,
    iterable: queue,
  });
}

async function pumpFixedLengthBody(
  stream: YamuxStream,
  initial: Uint8Array,
  expectedLength: number,
  sink: { push(chunk: Uint8Array): void; end(): void },
  queue: AsyncByteQueue,
): Promise<void> {
  try {
    let remaining = expectedLength;
    if (initial.length > 0) {
      const take = initial.subarray(0, Math.min(initial.length, remaining));
      sink.push(take);
      remaining -= take.length;
    }
    while (remaining > 0) {
      const chunk = await stream.read();
      if (!chunk) {
        queue.fail(new Http1Error(`Truncated HTTP body: missing ${remaining} bytes`));
        return;
      }
      const take = chunk.subarray(0, Math.min(chunk.length, remaining));
      sink.push(take);
      remaining -= take.length;
    }
    sink.end();
  } catch (err) {
    queue.fail(err instanceof Error ? err : new Http1Error("Failed reading HTTP response body"));
  }
}

async function pumpCloseDelimitedBody(
  stream: YamuxStream,
  initial: Uint8Array,
  sink: { push(chunk: Uint8Array): void; end(): void },
  queue: AsyncByteQueue,
): Promise<void> {
  try {
    if (initial.length > 0) sink.push(initial);
    while (true) {
      const chunk = await stream.read();
      if (!chunk) break;
      sink.push(chunk);
    }
    sink.end();
  } catch (err) {
    queue.fail(err instanceof Error ? err : new Http1Error("Failed reading HTTP response body"));
  }
}

async function pumpChunkedBody(
  stream: YamuxStream,
  initial: Uint8Array,
  sink: { push(chunk: Uint8Array): void; end(): void },
  queue: AsyncByteQueue,
): Promise<void> {
  let buf: Uint8Array = initial;
  const fill = async (): Promise<boolean> => {
    const chunk = await stream.read();
    if (!chunk) return false;
    buf = buf.length === 0 ? chunk : concatBytes(buf, chunk);
    return true;
  };
  try {
    while (true) {
      let lineEnd = indexOfCrlf(buf, 0);
      while (lineEnd === -1) {
        if (!(await fill())) {
          queue.fail(new Http1Error("Unexpected EOF reading chunked size"));
          return;
        }
        lineEnd = indexOfCrlf(buf, 0);
      }
      const sizeLine = textDecoder.decode(buf.subarray(0, lineEnd));
      const sizeHex = sizeLine.split(";")[0]!.trim();
      if (!/^[0-9a-fA-F]+$/.test(sizeHex)) {
        queue.fail(new Http1Error(`Invalid chunk size: ${sizeLine}`));
        return;
      }
      const chunkSize = Number.parseInt(sizeHex, 16);
      buf = new Uint8Array(buf.subarray(lineEnd + 2));

      if (chunkSize === 0) {
        // Consume trailer headers ending with empty line (\r\n).
        while (true) {
          if (buf.length >= 2 && buf[0] === 13 && buf[1] === 10) {
            sink.end();
            return;
          }
          const trailerIdx = indexOfDoubleCrlf(buf);
          if (trailerIdx !== -1) {
            sink.end();
            return;
          }
          if (!(await fill())) {
            sink.end();
            return;
          }
        }
      }

      while (buf.length < chunkSize + 2) {
        if (!(await fill())) {
          queue.fail(new Http1Error("Unexpected EOF inside HTTP chunk payload"));
          return;
        }
      }
      sink.push(buf.subarray(0, chunkSize));
      if (buf[chunkSize] !== 13 || buf[chunkSize + 1] !== 10) {
        queue.fail(new Http1Error("Missing CRLF after HTTP chunk"));
        return;
      }
      buf = new Uint8Array(buf.subarray(chunkSize + 2));
    }
  } catch (err) {
    queue.fail(err instanceof Error ? err : new Http1Error("Failed reading chunked HTTP body"));
  }
}
