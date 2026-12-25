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

function valueOrString(val: string): string {
  return val;
}
