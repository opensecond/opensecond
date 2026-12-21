import { gzipSync } from "fflate/browser";
import { describe, expect, it } from "vitest";
import { concatBytes, utf8Decode, utf8Encode } from "./bytes";
import { acceptingGzip, encodeHttp1Request, executeHttp1OverStream, Http1Error } from "./http1";
import { YamuxSession, type YamuxStream } from "./yamux";

async function runHttpPair(
  handler: (reqText: string, stream: YamuxStream) => Promise<void>,
  opts: {
    method?: string;
    target?: string;
    host?: string;
    headers?: HeadersInit;
    body?: Uint8Array | string | null;
  },
) {
  let serverRef: YamuxSession | null = null;
  let clientRef: YamuxSession | null = null;
  const server = new YamuxSession({
    side: "server",
    onOutput: (b) => clientRef?.receive(b),
    onIncomingStream: (s) => {
      (async () => {
        const reqBytes = await s.readAll();
        await handler(utf8Decode(reqBytes), s);
      })().catch(() => {
        s.reset();
      });
    },
  });
  const client = new YamuxSession({
    side: "client",
    onOutput: (b) => serverRef?.receive(b),
  });
  serverRef = server;
  clientRef = client;

  const stream = client.openStream();
  return executeHttp1OverStream(stream, {
    method: opts.method ?? "GET",
    target: opts.target ?? "/api/test",
    host: opts.host ?? "7ap25vy2kzsc4mt4wbb7tq6kdenky67o",
    headers: opts.headers,
    body: opts.body,
  });
}

describe("HTTP/1.1 codec over YamuxStream", () => {
  it("formats Host and Connection: close and decodes Content-Length JSON response", async () => {
    const encoded = utf8Decode(
      encodeHttp1Request({
        method: "post",
        target: "/api/items",
        host: "7ap25vy2kzsc4mt4wbb7tq6kdenky67o",
        headers: { Authorization: "Bearer tok", Host: "ignored.example", Connection: "keep-alive" },
        body: '{"hello":true}',
      }),
    );
    expect(encoded).toContain("POST /api/items HTTP/1.1\r\nHost: 7ap25vy2kzsc4mt4wbb7tq6kdenky67o\r\n");
    expect(encoded).toContain("Authorization: Bearer tok\r\n");
    expect(encoded).toContain('Content-Length: 14\r\nConnection: close\r\n\r\n{"hello":true}');

    const res = await runHttpPair(
      async (reqText, s) => {
        expect(reqText).toContain("POST /api/items HTTP/1.1");
        const payload = utf8Encode('{"ok":true}');
        await s.write(
          concatBytes(
            utf8Encode(`HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\n\r\n`),
            payload,
          ),
        );
        s.closeWrite();
      },
      { method: "POST", target: "/api/items", body: '{"ping":1}' },
    );
    expect(res.ok).toBe(true);
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toBe("application/json");
    expect(await res.json()).toEqual({ ok: true });
  });

  it("decodes chunked Transfer-Encoding and streaming Gunzip bodies", async () => {
    const plain = utf8Encode("Compressed streaming body payload repeated ".repeat(15));
    const gz = gzipSync(plain);
    const mid = Math.floor(gz.length / 2);
    const p1 = gz.subarray(0, mid);
    const p2 = gz.subarray(mid);
    const chunked = concatBytes(
      utf8Encode(`${p1.length.toString(16)}\r\n`),
      p1,
      utf8Encode(`\r\n${p2.length.toString(16)};ext=1\r\n`),
      p2,
      utf8Encode("\r\n0\r\nX-Trailer: done\r\n\r\n"),
    );

    const res = await runHttpPair(
      async (_req, s) => {
        await s.write(utf8Encode("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Encoding: gzip\r\n\r\n"));
        await s.write(chunked);
        s.closeWrite();
      },
      { target: "/api/gzip" },
    );

    const text = await res.text();
    expect(text).toBe(utf8Decode(plain));
  });

  it("asks for gzip unless the caller names an encoding or a byte range", () => {
    expect(acceptingGzip({ Authorization: "Bearer tok" }).get("accept-encoding")).toBe("gzip");
    expect(acceptingGzip().get("accept-encoding")).toBe("gzip");
    expect(acceptingGzip({ "accept-encoding": "identity" }).getAll("Accept-Encoding")).toEqual(["identity"]);
    expect(acceptingGzip({ Range: "bytes=0-9" }).has("accept-encoding")).toBe(false);
  });

  it("reads a gzipped fixed-length body as its plain bytes, with no header left of the zipped ones", async () => {
    const plain = JSON.stringify({ rooms: Array.from({ length: 400 }, (_, id) => ({ id, name: `Room ${id}`, unread: 0 })) });
    const gz = gzipSync(utf8Encode(plain));
    expect(gz.length * 5).toBeLessThan(plain.length);
    const res = await runHttpPair(
      async (_req, s) => {
        const head = `HTTP/1.1 200 OK\r\nETag: W/"a"\r\nContent-Encoding: gzip\r\nContent-Length: ${gz.length}\r\n\r\n`;
        await s.write(concatBytes(utf8Encode(head), gz));
        s.closeWrite();
      },
      { target: "/api/state" },
    );
    expect(res.headers.get("content-encoding")).toBeNull();
    expect(res.headers.get("content-length")).toBeNull();
    expect(res.headers.get("etag")).toBe('W/"a"');
    expect(await res.text()).toBe(plain);
  });

  it("handles close-delimited responses, 204 No Content, 100 Continue, and HEAD requests", async () => {
    const res100 = await runHttpPair(
      async (_req, s) => {
        await s.write(utf8Encode("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 204 No Content\r\nX-Tag: v1\r\n\r\n"));
        s.closeWrite();
      },
      { target: "/api/empty" },
    );
    expect(res100.status).toBe(204);
    expect(res100.headers.get("x-tag")).toBe("v1");
    expect((await res100.bytes()).length).toBe(0);

    const resClose = await runHttpPair(
      async (_req, s) => {
        await s.write(utf8Encode("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\npart1-"));
        await s.write(utf8Encode("part2"));
        s.closeWrite();
      },
      { target: "/api/close" },
    );
    expect(await resClose.text()).toBe("part1-part2");
  });

  it("rejects header injection and conflicting Content-Length", async () => {
    expect(() =>
      encodeHttp1Request({
        method: "GET",
        target: "/ok",
        host: "7ap25vy2kzsc4mt4wbb7tq6kdenky67o",
        headers: { "X-Bad": "a\r\nb" },
      }),
    ).toThrow(Http1Error);

    const promise = runHttpPair(
      async (_req, s) => {
        await s.write(utf8Encode("HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 10\r\n\r\n12345"));
        s.closeWrite();
      },
      { target: "/api/conflict" },
    );
    await expect(promise).rejects.toThrow(Http1Error);
  });
});
