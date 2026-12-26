import type { ChatFile } from "@/api";
import { extensionOf, viewerKind } from "@/features/files/files";
import type { CompressPhotoResult } from "./mediaCompress";

// What you attach, from the picker to the server: its name (the picker's, or one made up from its type), its kind, and
// where each upload stands.

export interface Picked {
  uri: string;
  name?: string | null;
  mimeType?: string | null;
  /** Skip photo resizing and compression when the caller explicitly asks for the original file. */
  original?: boolean;
}

const fromMime: Record<string, string> = {
  "image/jpeg": "jpg",
  "image/png": "png",
  "image/heic": "heic",
  "image/webp": "webp",
  "image/gif": "gif",
  "video/mp4": "mp4",
  "video/quicktime": "mov",
  "application/pdf": "pdf",
};

export function uploadKind(p: Picked): ChatFile["kind"] {
  const mime = p.mimeType ?? "";
  if (mime.startsWith("image/")) return "image";
  if (mime.startsWith("video/")) return "video";
  const byName = viewerKind(p.name ?? p.uri);
  return byName === "image" || byName === "video" ? byName : "file";
}

/** The picker's name; else "photo-<seconds>.jpg" and the like, from its type or its address. */
export function uploadName(p: Picked, now: number): string {
  const given = p.name?.trim();
  if (given) return given.replace(/\//g, "-");
  const kind = uploadKind(p);
  const ext =
    fromMime[p.mimeType ?? ""] ??
    (extensionOf(p.uri.split(/[?#]/)[0] ?? "") || (kind === "image" ? "jpg" : kind === "video" ? "mp4" : "bin"));
  return `${kind === "image" ? "photo" : kind === "video" ? "video" : "file"}-${Math.floor(now / 1000)}.${ext}`;
}

/** OpenSecond takes files up to this size; a bigger one is refused on the phone, before it starts going up. */
export const maxUploadBytes = 500 * 1024 * 1024;

/** Why a file can't go up, or null when it can. */
export function uploadRefusal(size: number): string | null {
  return size > maxUploadBytes ? "Over 500 MB: too big to send" : null;
}

/** Why an upload failed, in the server's words when it gave some (too large, not stored, signed out). */
export const uploadFailure = (cause: unknown): string | undefined => (cause instanceof Error && cause.message ? cause.message : undefined);

/** A picker that didn't open or failed while picking: the line shown above the message box. */
export function pickFailure(what: "photos" | "files", cause: unknown): string {
  const why = uploadFailure(cause);
  return `Couldn't open the ${what}${why ? `: ${why}` : "."}`;
}

export interface Upload {
  id: string;
  name: string;
  kind: ChatFile["kind"];
  /** The phone's copy: its thumbnail while it goes up (a big video or photo's smaller copy once made). */
  uri: string;
  /** Original MIME type from the picker, when known. */
  mimeType?: string | null;
  /** Skip photo downscaling/compression when explicitly requested. */
  original?: boolean;
  /** A big video or photo is made smaller first (compressing), then goes up (sending). */
  status: "compressing" | "sending" | "sent" | "failed";
  /** How far the step it's in has come, 0 to 1, when the step says. */
  progress?: number;
  /** A video's first frame, as a picture. */
  thumb?: string;
  file?: ChatFile;
  /** Why it failed, when it's known. */
  error?: string;
}

export type UploadAction =
  | { type: "add"; uploads: Upload[] }
  | { type: "progress"; id: string; progress: number }
  | { type: "compressed"; id: string; uri: string; name: string }
  | { type: "thumb"; id: string; thumb: string }
  | { type: "sent"; id: string; file: ChatFile }
  | { type: "failed"; id: string; error?: string }
  | { type: "remove"; id: string }
  | { type: "clear" };

export function uploadsReducer(state: Upload[], action: UploadAction): Upload[] {
  switch (action.type) {
    case "add":
      return [...state, ...action.uploads];
    case "progress":
      return state.map((u) => (u.id === action.id ? { ...u, progress: action.progress } : u));
    case "compressed":
      return state.map((u) => (u.id === action.id ? { ...u, status: "sending", uri: action.uri, name: action.name, progress: 0 } : u));
    case "thumb":
      return state.map((u) => (u.id === action.id ? { ...u, thumb: action.thumb } : u));
    case "sent":
      return state.map((u) => (u.id === action.id ? { ...u, status: "sent", file: action.file } : u));
    case "failed":
      return state.map((u) => (u.id === action.id ? { ...u, status: "failed", error: action.error } : u));
    case "remove":
      return state.filter((u) => u.id !== action.id);
    case "clear":
      return [];
  }
}

/** What goes with the message: the files the server has. Nothing while one is still going up. */
export function readyFiles(uploads: readonly Upload[]): { files: ChatFile[]; sending: boolean } {
  return {
    files: uploads.flatMap((u) => (u.status === "sent" && u.file ? [u.file] : [])),
    sending: uploads.some((u) => u.status === "sending" || u.status === "compressing"),
  };
}

/** A video over this size is made smaller on the phone before it goes up: a phone's own recording runs to tens of MB a minute. */
export const compressAboveBytes = 16 * 1024 * 1024;

export const shouldCompress = (kind: ChatFile["kind"], size: number): boolean => kind === "video" && size > compressAboveBytes;

/** What sending one upload needs from the phone: the compressor, the file's size, the upload, and whether it was removed. */
export interface SendDeps {
  compress: (uri: string, onProgress: (fraction: number) => void) => Promise<string>;
  compressPhoto?: (u: Upload, size: number) => Promise<CompressPhotoResult>;
  sizeOf: (uri: string) => number | null;
  upload: (uri: string, name: string, onProgress: (fraction: number) => void) => Promise<ChatFile>;
  removed: (id: string) => boolean;
  onUploaded?: (uploaded: { localUri: string; name: string; file: ChatFile; mimeType?: string | null }) => Promise<void> | void;
}

/** Progress as whole percents: the native side reports far more often than the strip can show. */
function reporter(dispatch: (action: UploadAction) => void, id: string) {
  let shown = -1;
  return (fraction: number) => {
    const percent = Math.floor(Math.min(Math.max(fraction, 0), 1) * 100);
    if (percent === shown) return;
    shown = percent;
    dispatch({ type: "progress", id, progress: percent / 100 });
  };
}

/**
 * One upload, from the phone to the server: a big video is made smaller first (the original goes if that fails), then
 * the file goes up unless it's too big. Each step reports how far it's come; one removed meanwhile sends nothing.
 */
export async function sendUpload(u: Upload, size: number | null, deps: SendDeps, dispatch: (action: UploadAction) => void) {
  if (size === null) return dispatch({ type: "failed", id: u.id, error: "Can't read this file" });
  let { uri, name } = u;
  let bytes = size;
  if (u.status === "compressing") {
    if (u.kind === "image" && deps.compressPhoto) {
      try {
        const result = await deps.compressPhoto(u, size);
        uri = result.uri;
        name = result.name;
      } catch {
        uri = u.uri;
        name = u.name;
      }
    } else {
      try {
        uri = await deps.compress(u.uri, reporter(dispatch, u.id));
        // The smaller copy is the compressor's format (MP4): its name says so.
        const ext = extensionOf(uri.split(/[?#]/)[0]?.split("/").pop() ?? "");
        if (ext) name = name.replace(/(\.[^./]*)?$/, `.${ext}`);
      } catch {
        uri = u.uri; // Not made smaller: the original goes, if it isn't too big.
      }
    }
    if (deps.removed(u.id)) return;
    dispatch({ type: "compressed", id: u.id, uri, name });
    bytes = deps.sizeOf(uri) ?? size;
  } else if (u.kind === "image" && deps.compressPhoto) {
    try {
      const result = await deps.compressPhoto(u, size);
      if (result.compressed) {
        uri = result.uri;
        name = result.name;
        bytes = deps.sizeOf(uri) ?? size;
      }
    } catch {
      uri = u.uri;
      name = u.name;
    }
    if (deps.removed(u.id)) return;
  }
  const refused = uploadRefusal(bytes);
  if (refused) return dispatch({ type: "failed", id: u.id, error: refused });
  if (deps.removed(u.id)) return;
  try {
    const file = await deps.upload(uri, name, reporter(dispatch, u.id));
    if (deps.onUploaded && file.url) {
      const effectiveMime = uri === u.uri ? u.mimeType : null;
      Promise.resolve()
        .then(() => deps.onUploaded?.({ localUri: uri, name, file, mimeType: effectiveMime }))
        .catch(() => undefined);
    }
    dispatch({ type: "sent", id: u.id, file });
  } catch (cause) {
    dispatch({ type: "failed", id: u.id, error: uploadFailure(cause) });
  }
}

/** The system's answer for the camera (expo-image-picker's PermissionResponse, as much as is read of it). */
export interface Access {
  granted: boolean;
  canAskAgain?: boolean;
}

/** What a camera or scanner gave: files to attach, nothing (cancelled), or why not, with Settings when that's the fix. */
export type Captured = { picked: Picked[] } | { canceled: true } | { failure: string; settings?: boolean };

const notAllowed: Captured = { failure: "OpenSecond isn't allowed to use the camera. You can allow it in Settings.", settings: true };

/**
 * A photo or video from the system camera: asked for only on a device that has one (the iOS camera picker on a device
 * without one, the Simulator, would crash the app), opened only once the camera is allowed.
 */
export async function capture(deps: {
  hasCamera: boolean;
  permission: () => Promise<Access>;
  launch: () => Promise<{ canceled: boolean; assets?: { uri: string; fileName?: string | null; mimeType?: string | null }[] | null }>;
}): Promise<Captured> {
  if (!deps.hasCamera) return { failure: "This device has no camera." };
  if (!(await deps.permission()).granted) return notAllowed;
  try {
    const result = await deps.launch();
    if (result.canceled || !result.assets?.length) return { canceled: true };
    return { picked: result.assets.map((a) => ({ uri: a.uri, name: a.fileName ?? null, mimeType: a.mimeType ?? null })) };
  } catch (cause) {
    const why = uploadFailure(cause);
    return { failure: `Couldn't open the camera${why ? `: ${why}` : "."}` };
  }
}

/**
 * A document from the system scanner (VisionKit on iOS, ML Kit on Android), cropped and straightened: its PDF of every
 * page when it made one, else the pages as pictures.
 */
export async function scan(
  deps: {
    hasScanner: boolean;
    permission: () => Promise<Access>;
    scan: () => Promise<{ pages: string[]; pdfUri?: string } | null>;
  },
  now: number,
): Promise<Captured> {
  if (!deps.hasScanner) return { failure: "This device can't scan documents." };
  if (!(await deps.permission()).granted) return notAllowed;
  try {
    const result = await deps.scan();
    if (!result || (!result.pdfUri && result.pages.length === 0)) return { canceled: true };
    if (result.pdfUri) return { picked: [{ uri: result.pdfUri, name: `scan-${Math.floor(now / 1000)}.pdf`, mimeType: "application/pdf" }] };
    return { picked: result.pages.map((uri) => ({ uri, name: null, mimeType: "image/jpeg" })) };
  } catch (cause) {
    const why = uploadFailure(cause);
    return { failure: `Couldn't open the scanner${why ? `: ${why}` : "."}` };
  }
}
