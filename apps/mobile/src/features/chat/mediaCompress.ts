import type { ChatFile } from "@/api";
import { extensionOf } from "@/features/files/files";

export const PHOTO_MAX_DIMENSION = 1920;
export const PHOTO_QUALITY = 0.82;
/** Images at or below this size are already compact and skip on-device re-encoding. */
export const PHOTO_COMPRESS_MIN_BYTES = 200 * 1024;

export interface CompressPhotoInput {
  uri: string;
  name?: string | null;
  mimeType?: string | null;
  kind?: ChatFile["kind"];
  sizeBytes?: number | null;
  /** Skip downscaling and compression when the caller explicitly requests the original file. */
  original?: boolean;
}

export interface ImageCompressOptions {
  compressionMethod: "manual";
  maxWidth: number;
  maxHeight: number;
  quality: number;
  output: "jpg";
}

export interface CompressPhotoDeps {
  compressImage?: (uri: string, options: ImageCompressOptions) => Promise<string | null | undefined>;
  sizeOf?: (uri: string) => number | null;
}

export interface CompressPhotoResult {
  uri: string;
  name: string;
  compressed: boolean;
}

const RASTER_IMAGE_EXTENSIONS = new Set(["jpg", "jpeg", "png", "heic", "heif", "webp", "bmp", "tif", "tiff"]);

function pathExtension(uriOrName: string): string {
  const clean = uriOrName.split(/[?#]/)[0]?.split("/").pop() ?? "";
  return extensionOf(clean).toLowerCase();
}

function defaultFileName(input: CompressPhotoInput): string {
  const given = input.name?.trim();
  if (given) return given;
  const fromUri = input.uri.split(/[?#]/)[0]?.split("/").pop();
  return fromUri && fromUri.trim().length > 0 ? fromUri : "photo.jpg";
}

/** Returns true when a picked attachment is a large non-animated photo eligible for on-device resizing/compression. */
export function shouldCompressPhoto(input: CompressPhotoInput): boolean {
  if (input.original === true) return false;
  if (input.kind !== undefined && input.kind !== "image") return false;

  const mime = input.mimeType?.trim().toLowerCase() ?? "";
  const nameExt = input.name ? pathExtension(input.name) : "";
  const uriExt = pathExtension(input.uri);
  const ext = nameExt || uriExt;

  if (mime === "image/gif" || mime === "image/svg+xml" || ext === "gif" || ext === "svg") {
    return false;
  }

  const isImage = input.kind === "image" || mime.startsWith("image/") || RASTER_IMAGE_EXTENSIONS.has(ext);
  if (!isImage) return false;

  if (mime !== "" && !mime.startsWith("image/")) {
    return false;
  }

  if (typeof input.sizeBytes === "number" && input.sizeBytes <= PHOTO_COMPRESS_MIN_BYTES) {
    return false;
  }

  return true;
}

async function defaultNativeImageCompressor(uri: string, options: ImageCompressOptions): Promise<string | null> {
  try {
    const mod = await import("react-native-compressor");
    if (typeof mod?.Image?.compress !== "function") return null;
    return await mod.Image.compress(uri, options);
  } catch {
    return null;
  }
}

/**
 * Downscales and compresses large raster photos before upload using `react-native-compressor`.
 * Skips non-images, animated GIFs, SVGs, already-small images, and explicit `original` requests,
 * and fails open to the original file whenever compression fails or doesn't save bytes.
 */
export async function compressPhotoForUpload(input: CompressPhotoInput, deps: CompressPhotoDeps = {}): Promise<CompressPhotoResult> {
  const fallbackName = defaultFileName(input);
  if (!shouldCompressPhoto(input)) {
    return { uri: input.uri, name: fallbackName, compressed: false };
  }

  const compressImage = deps.compressImage ?? defaultNativeImageCompressor;
  const options: ImageCompressOptions = {
    compressionMethod: "manual",
    maxWidth: PHOTO_MAX_DIMENSION,
    maxHeight: PHOTO_MAX_DIMENSION,
    quality: PHOTO_QUALITY,
    output: "jpg",
  };

  let outUri: string | null | undefined;
  try {
    outUri = await compressImage(input.uri, options);
  } catch {
    return { uri: input.uri, name: fallbackName, compressed: false };
  }

  if (typeof outUri !== "string" || outUri.trim().length === 0) {
    return { uri: input.uri, name: fallbackName, compressed: false };
  }

  if (deps.sizeOf && typeof input.sizeBytes === "number") {
    const compressedSize = deps.sizeOf(outUri);
    if (compressedSize !== null && compressedSize >= input.sizeBytes) {
      return { uri: input.uri, name: fallbackName, compressed: false };
    }
  }

  const outExt = pathExtension(outUri);
  const nextExt = outExt === "jpeg" ? "jpg" : outExt || "jpg";
  const nextName = fallbackName.replace(/(\.[^./]*)?$/, `.${nextExt}`);

  return { uri: outUri, name: nextName, compressed: true };
}
