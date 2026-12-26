import { Directory as FsDirectory, File, Paths } from "expo-file-system";
import type { MediaFileSystem } from "./mediaCache";

const LEGACY_MEDIA_FILE_RE = /(?:^|\/)(media\/[^/]+\/[^/?#]+)$/;
const MEDIA_DIR_HASH_RE = /(?:^|\/)media\/([^/]+)\/?$/;

function existsSync(localPath: string): boolean {
  try {
    const file = new File(localPath);
    return file.exists && file.size > 0;
  } catch {
    return false;
  }
}

function resolveUri(storedPath: string): string {
  if (!storedPath.startsWith("file://") && !storedPath.startsWith("/")) {
    const parts = storedPath.split("/").filter(Boolean);
    return parts.length > 0 ? new File(Paths.document, ...parts).uri : storedPath;
  }
  if (existsSync(storedPath)) return storedPath;
  const match = LEGACY_MEDIA_FILE_RE.exec(storedPath);
  if (match?.[1]) {
    const parts = match[1].split("/").filter(Boolean);
    const docUri = new File(Paths.document, ...parts).uri;
    if (existsSync(docUri)) return docUri;
    const cacheUri = new File(Paths.cache, ...parts).uri;
    if (existsSync(cacheUri)) return cacheUri;
    return docUri;
  }
  return storedPath;
}

function safeDeleteDir(dir: FsDirectory): void {
  try {
    if (dir.exists) {
      dir.delete();
    }
  } catch {
    // Ignore missing cache directory on sign-out.
  }
}

/**
 * Native Expo FileSystem adapter storing server-partitioned media under
 * `<document>/media/<server_id_hash>/` so cached files survive iOS cache eviction
 * and container UUID rotation when referenced by relative path.
 */
export function createExpoMediaFs(): MediaFileSystem {
  return {
    mediaDirFor(serverHash: string): string {
      return new FsDirectory(Paths.document, "media", serverHash).uri;
    },

    resolveUri,

    existsSync,

    exists(localPath: string): Promise<boolean> {
      return Promise.resolve(existsSync(resolveUri(localPath)));
    },

    async writeFile(dirUri: string, filename: string, bytes: Uint8Array): Promise<string> {
      const dir = new FsDirectory(dirUri);
      if (!dir.exists) {
        dir.create({ intermediates: true });
      }
      const file = new File(dir, filename);
      file.create({ overwrite: true });
      try {
        await file.write(bytes);
      } catch (err) {
        try {
          if (file.exists) file.delete();
        } catch {
          // Best-effort cleanup after partial write failure.
        }
        throw err;
      }
      return file.uri;
    },

    async copyFromUri(srcUri: string, dirUri: string, filename: string): Promise<{ uri: string; byteSize: number }> {
      const dir = new FsDirectory(dirUri);
      if (!dir.exists) {
        dir.create({ intermediates: true });
      }
      const src = new File(srcUri);
      const dest = new File(dir, filename);
      if (src.uri === dest.uri) {
        if (dest.size <= 0) {
          throw new Error("Source media file is empty");
        }
        return { uri: dest.uri, byteSize: dest.size };
      }
      if (dest.exists) {
        dest.delete();
      }
      await src.copy(dest, { overwrite: true });
      const byteSize = dest.size || src.size || 0;
      if (byteSize <= 0) {
        throw new Error("Copied media file is empty");
      }
      return { uri: dest.uri, byteSize };
    },

    readBytes(localPath: string): Promise<Uint8Array> {
      return new File(resolveUri(localPath)).bytes();
    },

    readText(localPath: string): Promise<string> {
      return new File(resolveUri(localPath)).text();
    },

    deleteFile(localPath: string): Promise<void> {
      try {
        const file = new File(resolveUri(localPath));
        if (file.exists) {
          file.delete();
        }
      } catch {
        // Ignore missing/locked cache files during LRU eviction.
      }
      return Promise.resolve();
    },

    deleteDir(dirUri: string): Promise<void> {
      safeDeleteDir(new FsDirectory(dirUri));
      const match = MEDIA_DIR_HASH_RE.exec(dirUri);
      if (match?.[1]) {
        const serverHash = match[1];
        safeDeleteDir(new FsDirectory(Paths.document, "media", serverHash));
        safeDeleteDir(new FsDirectory(Paths.cache, "media", serverHash));
      }
      return Promise.resolve();
    },
  };
}
