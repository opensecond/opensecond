import { Directory, File, Paths } from "expo-file-system";
import * as Sharing from "expo-sharing";
import { activeServerId, api, mediaCache } from "@/services";
import { mimeForPath, type MediaCache } from "./mediaCache";

// A server file is cached persistently under its server hash in `mediaCache`, and leaves the app
// as itself: the whole original, copied under its real name for OS share and preview sheets.

export interface ExportedFile {
  uri: string;
  type: string;
  preview(options?: { title?: string }): Promise<void>;
}

export interface FileOutResponse {
  ok: boolean;
  status: number;
  headers: { get(name: string): string | null };
  arrayBuffer(): Promise<ArrayBuffer>;
}

export interface FileOutDeps {
  getServerId: () => string | null;
  mediaCache: Pick<MediaCache, "get" | "put" | "readText">;
  fetchBytes: (path: string) => Promise<ArrayBuffer>;
  fetchResponse: (path: string) => Promise<FileOutResponse>;
  exportCachedFile: (cachedUri: string, path: string, name: string) => Promise<ExportedFile>;
  writeExportFile: (bytes: Uint8Array, path: string, name: string) => Promise<ExportedFile>;
}

/** Its exported place in cache: a folder per server path, so two files with the same name stay apart. */
function cachedExportFile(path: string, name: string): File {
  const folder = new Directory(Paths.cache, "opensecond-files", path.replace(/[^A-Za-z0-9]/g, "-"));
  if (!folder.exists) folder.create({ intermediates: true });
  return new File(folder, name.replace(/\//g, "-"));
}

async function nativeExportCachedFile(cachedUri: string, path: string, name: string): Promise<File> {
  const out = cachedExportFile(path, name);
  const src = new File(cachedUri);
  if (out.exists && out.size > 0 && out.size === src.size) return out;
  if (out.exists) out.delete();
  await src.copy(out, { overwrite: true });
  return out;
}

async function nativeWriteExportFile(bytes: Uint8Array, path: string, name: string): Promise<File> {
  const out = cachedExportFile(path, name);
  out.create({ overwrite: true });
  await out.write(bytes);
  return out;
}

function sniffTextMime(path: string, text: string): string {
  const inferred = mimeForPath(path, null);
  if (inferred !== "application/octet-stream") return inferred;
  if (/^\s*(?:<!doctype\s+html|<html\b)/i.test(text)) return "text/html; charset=utf-8";
  return "text/plain; charset=utf-8";
}

/** Creates testable file read/download operations backed by `mediaCache` and authenticated transport. */
export function createFileOut(deps: FileOutDeps) {
  /** A server file's text (an HTML report or text file), reading persistent disk cache first. */
  async function readText(path: string): Promise<string> {
    const sid = deps.getServerId();
    if (sid !== null) {
      const cached = await deps.mediaCache.readText(sid, path).catch(() => null);
      if (cached !== null) return cached;
    }
    const bytes = new Uint8Array(await deps.fetchBytes(path));
    const text = new TextDecoder().decode(bytes);
    if (sid !== null && bytes.byteLength > 0) {
      const contentType = sniffTextMime(path, text);
      await deps.mediaCache.put(sid, path, bytes, { contentType }).catch(() => undefined);
    }
    return text;
  }

  /** The file here under its real name, cached in `mediaCache` and fetched over authenticated transport. */
  async function download(path: string, name: string): Promise<ExportedFile> {
    const sid = deps.getServerId();
    let cachedUri = sid !== null ? await deps.mediaCache.get(sid, path).catch(() => null) : null;
    if (!cachedUri) {
      const response = await deps.fetchResponse(path);
      if (!response.ok) {
        throw new Error(`HTTP ${response.status}`);
      }
      const bytes = new Uint8Array(await response.arrayBuffer());
      const headerMime = response.headers.get("content-type");
      const cleanHeader = headerMime?.split(";")[0]?.trim().toLowerCase() ?? "";
      const contentType = cleanHeader && cleanHeader !== "application/octet-stream" ? headerMime : mimeForPath(name, headerMime);
      const etag = response.headers.get("etag");
      if (sid !== null && bytes.byteLength > 0) {
        cachedUri = await deps.mediaCache.put(sid, path, bytes, { contentType, etag }).catch(() => null);
      }
      if (!cachedUri) {
        return deps.writeExportFile(bytes, path, name);
      }
    }
    return deps.exportCachedFile(cachedUri, path, name);
  }

  return { readText, download };
}

const defaultFileOut = createFileOut({
  getServerId: () => (typeof activeServerId === "function" ? activeServerId() : null),
  mediaCache,
  fetchBytes: (path) => api.files.bytes(path),
  fetchResponse: (path) => api.http.send(path, { timeoutMs: 120_000 }),
  exportCachedFile: nativeExportCachedFile,
  writeExportFile: nativeWriteExportFile,
});

/** The file here under its real name, fetched once over authenticated transport and kept in `mediaCache`. */
export const download = defaultFileOut.download;

/** Opens it in the app the OS picks for it (a PDF reader, a spreadsheet app). */
export async function openOutside(path: string, name: string): Promise<void> {
  const file = await download(path, name);
  await file.preview({ title: name });
}

/** The share sheet: send it on, or save it to Drive or Files. */
export async function share(path: string, name: string): Promise<void> {
  const file = await download(path, name);
  const fallbackMime = mimeForPath(name, null);
  await Sharing.shareAsync(file.uri, {
    dialogTitle: name,
    mimeType: file.type || (fallbackMime !== "application/octet-stream" ? fallbackMime : undefined),
  });
}

/** A server file's text (a report's page), reading persistent `mediaCache` first and surviving restarts offline. */
export const readText = defaultFileOut.readText;
