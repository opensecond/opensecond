// License: PolyForm-Noncommercial-1.0.0

import type { ChatFile, TranscribeReply, UploadChunkStatus, UploadReply } from "@opensecond/api-types";
import { CHUNK_UPLOAD_THRESHOLD_BYTES, uploadFileChunked } from "../chunkedUpload";
import { ApiError, reasonOf } from "../errors";
import { readJson, type Query } from "../fetch";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by upload, chunk status, transcription, and stored-file download helpers. */
export type FilesHttp = Pick<OpenSecondHttp, "baseUrl" | "openFileSlice" | "get" | "send" | "json" | "fileUrl" | "fileSource">;

/** Options controlling resumable device-URI uploads. */
export interface FileUploadOptions {
  signal?: AbortSignal;
  chunkBytes?: number;
  thresholdBytes?: number;
  retryDelayMs?: (attempt: number) => number;
}

/** Options controlling raw in-memory byte uploads. */
export interface FileBytesUploadOptions {
  contentType?: string;
  signal?: AbortSignal;
  timeoutMs?: number;
}

/** Options controlling raw in-memory audio transcription requests. */
export interface FileTranscribeOptions {
  words?: string[];
  contentType?: string;
  signal?: AbortSignal;
  timeoutMs?: number;
}

/** Optional thumbnail resize parameters supported by `GET /uploads/{path}`. */
export interface FileThumbnailQuery {
  w?: number;
  fmt?: "auto" | "webp" | "jpeg" | (string & {});
}

/** Options controlling binary file downloads (`fetchBytes`). */
export interface FileDownloadOptions {
  query?: FileThumbnailQuery;
  signal?: AbortSignal;
  timeoutMs?: number;
}

/** Route for single-shot raw uploads (`POST /api/uploads?name=`). */
export const UPLOADS_PATH = "/api/uploads";

/** Route for resumable chunked uploads (`POST /api/uploads/chunks`). */
export const UPLOADS_CHUNKS_PATH = "/api/uploads/chunks";

/** Route prefix serving stored chat uploads (`GET /uploads/{path}`). */
export const FILES_PATH_PREFIX = "/uploads/";

/** Route for speech-to-text transcription (`POST /api/transcribe`). */
export const TRANSCRIBE_PATH = "/api/transcribe";

/** Timeout used for whole-file uploads. */
export const FILES_UPLOAD_TIMEOUT_MS = 600_000;

/** Timeout used for individual resumable upload chunks. */
export const FILES_CHUNK_TIMEOUT_MS = 60_000;

/** Timeout used for checking resumable upload status offsets. */
export const FILES_CHUNK_STATUS_TIMEOUT_MS = 15_000;

/** Timeout used for audio transcription requests. */
export const FILES_TRANSCRIBE_TIMEOUT_MS = 60_000;

/** Timeout used for downloading stored uploads or artifacts. */
export const FILES_DOWNLOAD_TIMEOUT_MS = 60_000;

/** Path helper for `GET /api/uploads/chunks/{upload_id}`. */
export function uploadChunkStatusPath(uploadId: string): string {
  return `${UPLOADS_CHUNKS_PATH}/${encodeURIComponent(uploadId)}`;
}

/** Path helper for `GET /uploads/{path}`. */
export function uploadedFilePath(storedName: string): string {
  return `${FILES_PATH_PREFIX}${encodeURIComponent(storedName)}`;
}

/** Path helper for `GET /api/artifacts/{id}`. */
export function artifactPath(id: number): string {
  return `/api/artifacts/${encodeURIComponent(String(id))}`;
}

/** Path helper for `GET /api/artifacts/{id}/thumb`. */
export function artifactThumbPath(id: number): string {
  return `${artifactPath(id)}/thumb`;
}

function toBodyInit(data: Uint8Array | ArrayBuffer | Blob): BodyInit {
  return data instanceof Uint8Array ? new Uint8Array(data) : data;
}

function inferAudioContentType(data: Uint8Array | ArrayBuffer | Blob, name: string, explicit?: string): string {
  if (explicit) return explicit;
  if (typeof Blob !== "undefined" && data instanceof Blob && data.type) return data.type;
  const lower = name.toLowerCase();
  if (lower.endsWith(".wav")) return "audio/wav";
  if (lower.endsWith(".mp3")) return "audio/mpeg";
  if (lower.endsWith(".m4a")) return "audio/mp4";
  if (lower.endsWith(".ogg")) return "audio/ogg";
  return "audio/webm";
}

function buildTranscribeQuery(name: string, words: string[]): Query {
  return words.length > 0 ? { name, words: words.join(", ") } : { name };
}

function buildThumbnailQuery(query?: FileThumbnailQuery): Query | undefined {
  if (!query) return undefined;
  const params: Query = {};
  if (query.w !== undefined) params.w = query.w;
  if (query.fmt !== undefined) params.fmt = query.fmt;
  return Object.keys(params).length > 0 ? params : undefined;
}

async function ensureOk(response: Response): Promise<Response> {
  if (response.ok) return response;
  const body = await readJson(response);
  throw new ApiError(response.status, reasonOf(body) ?? `HTTP ${response.status}`, body);
}

/** Creates a typed client facade bound to `http` covering uploads, resumable chunks, transcription, artifacts, and stored files. */
export function createFilesClient(http: FilesHttp) {
  const unsupportedChunkOrigins = new Set<string>();

  return {
    /**
     * Uploads a device file URI, using resumable `POST /api/uploads/chunks` when random-access slicing is available
     * and the file exceeds `thresholdBytes`, with clean fallback to `POST /api/uploads` on `404`/`405`.
     */
    uploadFileUri: async (
      fileUri: string,
      name: string,
      onProgress?: (fraction: number) => void,
      options?: FileUploadOptions,
    ): Promise<ChatFile> => {
      const origin = http.baseUrl;
      if (http.openFileSlice && !unsupportedChunkOrigins.has(origin)) {
        const source = await http.openFileSlice(fileUri);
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
              http.send(UPLOADS_CHUNKS_PATH, {
                method: "POST",
                query: {
                  ...(uploadId ? { uploadId } : {}),
                  name: chunkName,
                  offset,
                  complete: complete ? "true" : "false",
                },
                body,
                contentType: "application/octet-stream",
                timeoutMs: FILES_CHUNK_TIMEOUT_MS,
                signal,
              }),
            getStatus: (uploadId, signal) =>
              http.send(uploadChunkStatusPath(uploadId), {
                method: "GET",
                timeoutMs: FILES_CHUNK_STATUS_TIMEOUT_MS,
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

      const reply = await http.json<UploadReply>(UPLOADS_PATH, {
        query: { name },
        file: fileUri,
        timeoutMs: FILES_UPLOAD_TIMEOUT_MS,
        onProgress,
        ...(options?.signal ? { signal: options.signal } : {}),
        skipChunked: true,
      });
      if (!reply?.file) throw new ApiError(200, "Upload not stored", reply);
      return reply.file;
    },
    /** POST /api/uploads: uploads raw in-memory bytes (`Uint8Array`, `ArrayBuffer`, or `Blob`). */
    uploadBytes: async (data: Uint8Array | ArrayBuffer | Blob, name: string, options?: FileBytesUploadOptions): Promise<ChatFile> => {
      const reply = await http.json<UploadReply>(UPLOADS_PATH, {
        query: { name },
        body: toBodyInit(data),
        contentType: options?.contentType ?? "application/octet-stream",
        timeoutMs: options?.timeoutMs ?? FILES_UPLOAD_TIMEOUT_MS,
        ...(options?.signal ? { signal: options.signal } : {}),
      });
      if (!reply?.file) throw new ApiError(200, "Upload not stored", reply);
      return reply.file;
    },
    /** GET /api/uploads/chunks/{upload_id}: reads the durable byte offset for a resumable upload session. */
    getChunkStatus: (uploadId: string, signal?: AbortSignal): Promise<UploadChunkStatus> =>
      http.get<UploadChunkStatus>(
        uploadChunkStatusPath(uploadId),
        undefined,
        signal ? { signal, timeoutMs: FILES_CHUNK_STATUS_TIMEOUT_MS } : { timeoutMs: FILES_CHUNK_STATUS_TIMEOUT_MS },
      ),
    /** POST /api/transcribe: transcribes an audio recording referenced by device file URI. */
    transcribeFileUri: async (audioUri: string, name: string, words: string[] = [], signal?: AbortSignal): Promise<string> => {
      const reply = await http.json<TranscribeReply>(TRANSCRIBE_PATH, {
        query: buildTranscribeQuery(name, words),
        file: audioUri,
        timeoutMs: FILES_TRANSCRIBE_TIMEOUT_MS,
        ...(signal ? { signal } : {}),
      });
      return reply?.text ?? "";
    },
    /** POST /api/transcribe: transcribes raw in-memory audio bytes with MIME inference. */
    transcribeBytes: async (data: Uint8Array | ArrayBuffer | Blob, name: string, options?: FileTranscribeOptions): Promise<string> => {
      const words = options?.words ?? [];
      const reply = await http.json<TranscribeReply>(TRANSCRIBE_PATH, {
        query: buildTranscribeQuery(name, words),
        body: toBodyInit(data),
        contentType: inferAudioContentType(data, name, options?.contentType),
        timeoutMs: options?.timeoutMs ?? FILES_TRANSCRIBE_TIMEOUT_MS,
        ...(options?.signal ? { signal: options.signal } : {}),
      });
      return reply?.text ?? "";
    },
    /** Fetches raw bytes for a server file or artifact path, optionally passing resize query parameters. */
    fetchBytes: async (path: string, options?: FileDownloadOptions): Promise<ArrayBuffer> => {
      const response = await http.send(path, {
        method: "GET",
        query: buildThumbnailQuery(options?.query),
        timeoutMs: options?.timeoutMs ?? FILES_DOWNLOAD_TIMEOUT_MS,
        ...(options?.signal ? { signal: options.signal } : {}),
      });
      await ensureOk(response);
      return response.arrayBuffer();
    },
    /** Fetches UTF-8 text content for a server file or artifact path. */
    fetchText: async (path: string, signal?: AbortSignal): Promise<string> => {
      const response = await http.send(path, {
        method: "GET",
        timeoutMs: FILES_DOWNLOAD_TIMEOUT_MS,
        ...(signal ? { signal } : {}),
      });
      await ensureOk(response);
      return response.text();
    },
    /** Returns a tokenized URL for media players that cannot attach Authorization headers. */
    fileUrl: (path: string): string => http.fileUrl(path),
    /** Returns an image source descriptor carrying the current Authorization header. */
    fileSource: (path: string): { uri: string; headers: Record<string, string> } => http.fileSource(path),
  };
}

export type FilesClient = ReturnType<typeof createFilesClient>;
