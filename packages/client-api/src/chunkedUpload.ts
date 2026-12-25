import type { ChatFile, UploadChunkConflict, UploadChunkReply, UploadChunkStatus } from "@opensecond/api-types";
import { ApiError } from "./errors";

/** Files strictly larger than this threshold stream via resumable `POST /api/uploads/chunks`. */
export const CHUNK_UPLOAD_THRESHOLD_BYTES = 128 * 1024;
/** Default chunk size on Wi-Fi / LAN connections. */
export const DEFAULT_UPLOAD_CHUNK_BYTES = 128 * 1024;
/** Smaller chunk size for cellular and relayed connections to recover quickly on drops. */
export const CELLULAR_UPLOAD_CHUNK_BYTES = 64 * 1024;
export const MAX_CHUNK_RETRIES = 4;
export const MAX_CONFLICT_RETRIES = 8;

/** Random-access byte slice reader for streaming files without loading them wholly into memory. */
export interface FileSliceSource {
  readonly size: number;
  readSlice(offset: number, length: number): Promise<Uint8Array>;
  close?(): Promise<void> | void;
}

export type OpenFileSliceSource = (fileUri: string) => Promise<FileSliceSource | null>;

export interface ChunkRequestContext {
  uploadId?: string;
  name: string;
  offset: number;
  complete: boolean;
  body: Uint8Array<ArrayBuffer>;
  signal?: AbortSignal;
}

export interface ChunkedUploadParams {
  source: FileSliceSource;
  name: string;
  sendChunk: (ctx: ChunkRequestContext) => Promise<Response>;
  getStatus: (uploadId: string, signal?: AbortSignal) => Promise<Response>;
  chunkBytes?: number;
  maxRetries?: number;
  maxConflicts?: number;
  retryDelayMs?: (attempt: number) => number;
  signal?: AbortSignal;
  onProgress?: (fraction: number) => void;
}

export type ChunkedUploadOutcome = { kind: "uploaded"; file: ChatFile; response: Response } | { kind: "unsupported"; status: 404 | 405 };

function defaultRetryDelayMs(attempt: number): number {
  return Math.min(250 * 2 ** (attempt - 1), 4_000);
}

function abortErrorFromSignal(signal?: AbortSignal): Error {
  const reason: unknown = signal?.reason;
  if (reason instanceof Error) return reason;
  const err = new Error(typeof reason === "string" && reason ? reason : "Upload aborted");
  err.name = "AbortError";
  return err;
}

function sleepAbortable(ms: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) return Promise.reject(abortErrorFromSignal(signal));
  if (ms <= 0) return Promise.resolve();
  return new Promise<void>((resolve, reject) => {
    const onAbort = () => {
      clearTimeout(timer);
      reject(abortErrorFromSignal(signal));
    };
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

function isTransientStatus(status: number): boolean {
  return status === 408 || status === 429 || status === 502 || status === 503 || status === 504;
}

async function readJsonSafe(response: Response): Promise<unknown> {
  try {
    return await response.json();
  } catch {
    return null;
  }
}

function reasonOfBody(body: unknown, fallback: string): string {
  if (typeof body === "object" && body !== null && typeof (body as { error?: unknown }).error === "string") {
    const msg = (body as { error: string }).error.trim();
    if (msg.length > 0) return msg;
  }
  return fallback;
}

function isRetryableError(err: unknown, signal?: AbortSignal): boolean {
  if (signal?.aborted) return false;
  if (err instanceof ApiError) {
    if (err.status === 0 || isTransientStatus(err.status)) return true;
    return false;
  }
  return true;
}

/** Wraps an in-memory byte buffer as a `FileSliceSource`. */
export function memoryFileSliceSource(bytes: Uint8Array): FileSliceSource {
  return {
    size: bytes.byteLength,
    readSlice: (offset, length) => {
      const start = Math.max(0, Math.min(offset, bytes.byteLength));
      const end = Math.max(start, Math.min(start + length, bytes.byteLength));
      return Promise.resolve(bytes.slice(start, end));
    },
  };
}

/**
 * Streams a file sequentially through `POST /api/uploads/chunks` with per-chunk progress updates,
 * automatic `409 Conflict` offset reconciliation, `GET /api/uploads/chunks/{upload_id}` resume on
 * transient drops, and clean `404`/`405` fallback signalling for older servers.
 */
export async function uploadFileChunked(params: ChunkedUploadParams): Promise<ChunkedUploadOutcome> {
  const { source, name, sendChunk, getStatus, signal, onProgress } = params;
  const totalBytes = source.size;
  const chunkBytes = Math.max(1, params.chunkBytes ?? DEFAULT_UPLOAD_CHUNK_BYTES);
  const maxRetries = params.maxRetries ?? MAX_CHUNK_RETRIES;
  const maxConflicts = params.maxConflicts ?? MAX_CONFLICT_RETRIES;
  const retryDelayMs = params.retryDelayMs ?? defaultRetryDelayMs;

  let uploadId: string | undefined;
  let offset = 0;
  let consecutiveErrors = 0;
  let conflicts = 0;

  try {
    while (true) {
      if (signal?.aborted) throw abortErrorFromSignal(signal);

      const end = Math.min(offset + chunkBytes, totalBytes);
      const sliceLen = Math.max(0, end - offset);
      const complete = end >= totalBytes;
      const rawSlice = sliceLen > 0 ? await source.readSlice(offset, sliceLen) : new Uint8Array(0);
      const body = new Uint8Array(rawSlice);

      let response: Response;
      try {
        response = await sendChunk({ uploadId, name, offset, complete, body, signal });
      } catch (err) {
        if (!isRetryableError(err, signal)) throw err;
        consecutiveErrors += 1;
        if (consecutiveErrors > maxRetries) throw err;
        await sleepAbortable(retryDelayMs(consecutiveErrors), signal);
        if (uploadId) {
          const reconciled = await reconcileOffset(uploadId, totalBytes, getStatus, signal);
          if (reconciled === "expired") {
            uploadId = undefined;
            offset = 0;
          } else if (reconciled !== null) {
            offset = reconciled;
            onProgress?.(totalBytes > 0 ? Math.min(offset / totalBytes, 0.99) : 0);
          }
        }
        continue;
      }

      if (response.status === 405 || (response.status === 404 && uploadId === undefined)) {
        return { kind: "unsupported", status: response.status };
      }

      if (response.status === 409) {
        const bodyJson = (await readJsonSafe(response)) as Partial<UploadChunkConflict> | null;
        conflicts += 1;
        if (conflicts > maxConflicts) {
          throw new ApiError(409, reasonOfBody(bodyJson, "Chunk offset conflict limit reached"), bodyJson);
        }
        if (
          typeof bodyJson?.receivedBytes === "number" &&
          Number.isFinite(bodyJson.receivedBytes) &&
          bodyJson.receivedBytes >= 0 &&
          bodyJson.receivedBytes <= totalBytes
        ) {
          if (typeof bodyJson.uploadId === "string" && bodyJson.uploadId.length > 0) {
            uploadId = bodyJson.uploadId;
          }
          offset = bodyJson.receivedBytes;
          consecutiveErrors = 0;
          onProgress?.(totalBytes > 0 ? Math.min(offset / totalBytes, 0.99) : 0);
          continue;
        }
        throw new ApiError(409, reasonOfBody(bodyJson, "Chunk offset conflict"), bodyJson);
      }

      if (isTransientStatus(response.status)) {
        const errorBody = await readJsonSafe(response);
        const err = new ApiError(response.status, reasonOfBody(errorBody, `HTTP ${response.status}`), errorBody);
        consecutiveErrors += 1;
        if (consecutiveErrors > maxRetries) throw err;
        await sleepAbortable(retryDelayMs(consecutiveErrors), signal);
        if (uploadId) {
          const reconciled = await reconcileOffset(uploadId, totalBytes, getStatus, signal);
          if (reconciled === "expired") {
            uploadId = undefined;
            offset = 0;
          } else if (reconciled !== null) {
            offset = reconciled;
            onProgress?.(totalBytes > 0 ? Math.min(offset / totalBytes, 0.99) : 0);
          }
        }
        continue;
      }

      const payload = await readJsonSafe(response);
      if (!response.ok) {
        throw new ApiError(response.status, reasonOfBody(payload, `HTTP ${response.status}`), payload);
      }

      const reply = payload as Partial<UploadChunkReply> | null;
      if (!reply || reply.ok === false || typeof reply.uploadId !== "string" || reply.uploadId.length === 0) {
        throw new ApiError(response.status, reasonOfBody(payload, "Invalid chunk upload response"), payload);
      }
      uploadId = reply.uploadId;

      if (complete && reply.file) {
        onProgress?.(1);
        const wrapped = new Response(JSON.stringify({ ok: true, file: reply.file }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
        return { kind: "uploaded", file: reply.file, response: wrapped };
      }

      const nextOffset =
        typeof reply.receivedBytes === "number" && Number.isFinite(reply.receivedBytes) ? reply.receivedBytes : offset + body.byteLength;
      if (body.byteLength > 0 && nextOffset <= offset && !reply.file) {
        throw new ApiError(response.status, "Upload stalled without advancing offset", payload);
      }
      offset = Math.min(nextOffset, totalBytes);
      consecutiveErrors = 0;
      onProgress?.(totalBytes > 0 ? Math.min(offset / totalBytes, 1) : 1);

      if (complete && !reply.file) {
        throw new ApiError(response.status, "Upload not stored", payload);
      }
    }
  } finally {
    await source.close?.();
  }
}

async function reconcileOffset(
  uploadId: string,
  totalBytes: number,
  getStatus: (id: string, signal?: AbortSignal) => Promise<Response>,
  signal?: AbortSignal,
): Promise<number | "expired" | null> {
  try {
    const statusRes = await getStatus(uploadId, signal);
    if (statusRes.status === 404) return "expired";
    if (!statusRes.ok) return null;
    const status = (await readJsonSafe(statusRes)) as Partial<UploadChunkStatus> | null;
    if (
      typeof status?.receivedBytes === "number" &&
      Number.isFinite(status.receivedBytes) &&
      status.receivedBytes >= 0 &&
      status.receivedBytes <= totalBytes
    ) {
      return status.receivedBytes;
    }
    return null;
  } catch {
    return null;
  }
}
