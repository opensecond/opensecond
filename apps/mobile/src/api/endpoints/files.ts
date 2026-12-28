import { createFilesClient, type FileUploadOptions } from "@opensecond/client-api/endpoints/files";
import type { OpenSecondHttp } from "../http";

export type UploadOptions = FileUploadOptions;

export function fileEndpoints(http: OpenSecondHttp) {
  const client = createFilesClient(http);
  return {
    /**
     * Uploads a file on the device (`file` URI). Uses resumable `POST /api/uploads/chunks` for files above the
     * threshold when random-access slicing is available, falling back cleanly to `POST /api/uploads` on older servers.
     */
    upload: client.uploadFileUri,
    /** Speech to text through the server (it holds the key); `words` helps it spell names. */
    transcribe: client.transcribeFileUri,
    /** A server file's bytes (/uploads/…, /api/artifacts/<id>, …/thumb). */
    bytes: client.fetchBytes,
    /** A URL a player streams by itself, the session in its address. */
    url: client.fileUrl,
    /** An image source with the session in its header. */
    source: client.fileSource,
  };
}
