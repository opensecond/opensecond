import { Directory as FsDirectory, File, Paths } from "expo-file-system";
import type { MediaFileSystem } from "./mediaCache";

/**
 * Native Expo FileSystem adapter storing server-partitioned thumbnails under
 * `<cache>/media/<server_id_hash>/`. Imported only from `src/services.ts`.
 */
export function createExpoMediaFs(): MediaFileSystem {
  return {
    mediaDirFor(serverHash: string): string {
      return new FsDirectory(Paths.cache, "media", serverHash).uri;
    },

    exists(localPath: string): Promise<boolean> {
      try {
        const file = new File(localPath);
        return Promise.resolve(file.exists && file.size > 0);
      } catch {
        return Promise.resolve(false);
      }
    },

    async writeFile(dirUri: string, filename: string, bytes: Uint8Array): Promise<string> {
      const dir = new FsDirectory(dirUri);
      if (!dir.exists) {
        dir.create({ intermediates: true });
      }
      const file = new File(dir, filename);
      file.create({ overwrite: true });
      await file.write(bytes);
      return file.uri;
    },

    deleteFile(localPath: string): Promise<void> {
      try {
        const file = new File(localPath);
        if (file.exists) {
          file.delete();
        }
      } catch {
        // Ignore missing/locked cache files during LRU eviction.
      }
      return Promise.resolve();
    },

    deleteDir(dirUri: string): Promise<void> {
      try {
        const dir = new FsDirectory(dirUri);
        if (dir.exists) {
          dir.delete();
        }
      } catch {
        // Ignore missing cache directory on sign-out.
      }
      return Promise.resolve();
    },
  };
}
