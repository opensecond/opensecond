import { CHUNK_UPLOAD_THRESHOLD_BYTES, uploadFileChunked } from "../chunkedUpload";
import { ApiError } from "../errors";
import type { OpenSecondHttp } from "../http";
import type { ChatFile } from "../types";

export interface UploadOptions {
  signal?: AbortSignal;
  chunkBytes?: number;
  thresholdBytes?: number;
  retryDelayMs?: (attempt: number) => number;
}

export function fileEndpoints(http: OpenSecondHttp) {
  const unsupportedChunkOrigins = new Set<string>();

  return {
    /**
     * Uploads a file on the device (`file` URI). Uses resumable `POST /api/uploads/chunks` for files above the
     * threshold when random-access slicing is available, falling back cleanly to `POST /api/uploads` on older servers.
     */
    async upload(file: string, name: string, onProgress?: (fraction: number) => void, options?: UploadOptions): Promise<ChatFile> {
      const origin = http.baseUrl;
      if (http.openFileSlice && !unsupportedChunkOrigins.has(origin)) {
        const source = await http.openFileSlice(file);
        const threshold = options?.thresholdBytes ?? CHUNK_UPLOAD_THRESHOLD_BYTES;
        if (source !== null && source.size > threshold) {
          const outcome = await uploadFileChunked({
            source,
            name,
            chunkBytes: options?.chunkBytes,
            retryDelayMs: options?.retryDelayMs,
            signal: options?.signal,
            onProgress,
            sendChunk: ({ uploadId, name: chunkName, offset, complete, body, signal }) =>
              http.send("/api/uploads/chunks", {
                method: "POST",
                query: {
                  ...(uploadId ? { uploadId } : {}),
                  name: chunkName,
                  offset,
                  complete: complete ? "true" : "false",
                },
                body,
                contentType: "application/octet-stream",
                timeoutMs: 60_000,
                signal,
              }),
            getStatus: (uploadId, signal) =>
              http.send(`/api/uploads/chunks/${encodeURIComponent(uploadId)}`, {
                method: "GET",
                timeoutMs: 15_000,
                signal,
              }),
          });
          if (outcome.kind === "uploaded") {
            return outcome.file;
          }
          unsupportedChunkOrigins.add(origin);
        } else {
          await source?.close?.();
        }
      }

      const reply = await http.json<{ ok?: boolean; file?: ChatFile }>("/api/uploads", {
        query: { name },
        file,
        timeoutMs: 600_000,
        onProgress,
        signal: options?.signal,
        skipChunked: true,
      });
      if (!reply.file) throw new ApiError(200, "Upload not stored");
      return reply.file;
    },
    /** Speech to text through the server (it holds the key); `words` helps it spell names. */
    async transcribe(audio: string, name: string, words: string[] = []): Promise<string> {
      const reply = await http.json<{ text?: string }>("/api/transcribe", {
        query: { name, words: words.join(", ") },
        file: audio,
        timeoutMs: 60_000,
      });
      return reply.text ?? "";
    },
    /** A server file's bytes (/uploads/…, /api/artifacts/<id>, …/thumb). */
    async bytes(path: string): Promise<ArrayBuffer> {
      const response = await http.send(path, { timeoutMs: 60_000 });
      if (!response.ok) throw new ApiError(response.status, `HTTP ${response.status}`);
      return response.arrayBuffer();
    },
    /** A URL a player streams by itself, the session in its address. */
    url: (path: string) => http.fileUrl(path),
    /** An image source with the session in its header. */
    source: (path: string) => http.fileSource(path),
  };
}
