import Constants from "expo-constants";
import { Directory, File, Paths } from "expo-file-system";
import { Platform } from "react-native";
import { DEFAULT_APP_GROUP_ID, PREHYDRATION_RELATIVE_PATH, type PreHydrationStorageAdapter } from "./pushPreHydration";

export interface PreHydrationFileHandle {
  exists: boolean;
  text(): Promise<string>;
  create(options?: { overwrite?: boolean; intermediates?: boolean }): void;
  write(contents: string): void | Promise<void>;
  delete(): void;
}

export interface AppGroupPreHydrationStorageDeps {
  isIos: boolean;
  getSharedContainers: () => Record<string, { uri?: string } | undefined> | null | undefined;
  createFile: (container: unknown, segments: readonly string[]) => PreHydrationFileHandle;
  appGroupIds: readonly string[];
  relativePath?: string;
}

/**
 * Pure factory building a fail-safe iOS App Group `PreHydrationStorageAdapter`.
 * Returns `null` on read and no-ops on write/clear whenever running outside iOS,
 * without an entitled App Group container, or when filesystem access throws.
 */
export function createAppGroupPreHydrationStorage(deps: AppGroupPreHydrationStorageDeps): PreHydrationStorageAdapter {
  const segments = (deps.relativePath ?? PREHYDRATION_RELATIVE_PATH).split("/").filter((part) => part.length > 0);

  function resolveFile(): PreHydrationFileHandle | null {
    if (!deps.isIos || segments.length === 0) return null;
    try {
      const containers = deps.getSharedContainers();
      if (!containers || typeof containers !== "object") return null;
      for (const groupId of deps.appGroupIds) {
        const container = containers[groupId];
        if (container) {
          return deps.createFile(container, segments);
        }
      }
      const fallbackKeys = Object.keys(containers);
      if (fallbackKeys.length > 0) {
        const first = containers[fallbackKeys[0]!];
        if (first) return deps.createFile(first, segments);
      }
      return null;
    } catch {
      return null;
    }
  }

  return {
    async read(): Promise<string | null> {
      try {
        const file = resolveFile();
        if (!file || !file.exists) return null;
        return await file.text();
      } catch {
        return null;
      }
    },

    async write(contents: string): Promise<void> {
      try {
        const file = resolveFile();
        if (!file) return;
        file.create({ overwrite: true, intermediates: true });
        await file.write(contents);
      } catch {
        // Ignore unavailable App Group container errors so drain stays resilient.
      }
    },

    async clear(): Promise<void> {
      try {
        const file = resolveFile();
        if (!file || !file.exists) return;
        file.delete();
      } catch {
        // Ignore unavailable App Group container errors so drain stays resilient.
      }
    },
  };
}

function resolveConfiguredAppGroupIds(): string[] {
  const ids = new Set<string>();
  const infoPlist = Constants.expoConfig?.ios?.infoPlist as Record<string, unknown> | undefined;
  const configuredGroup = infoPlist?.OpenSecondAppGroup;
  if (typeof configuredGroup === "string" && configuredGroup.trim().length > 0) {
    ids.add(configuredGroup.trim());
  }
  const entitlements = Constants.expoConfig?.ios?.entitlements as Record<string, unknown> | undefined;
  const groups = entitlements?.["com.apple.security.application-groups"];
  if (Array.isArray(groups)) {
    for (const entry of groups) {
      if (typeof entry === "string" && entry.trim().length > 0) {
        ids.add(entry.trim());
      }
    }
  }
  const bundleId = Constants.expoConfig?.ios?.bundleIdentifier;
  if (typeof bundleId === "string" && bundleId.trim().length > 0) {
    ids.add(`group.${bundleId.trim()}`);
  }
  ids.add(DEFAULT_APP_GROUP_ID);
  return [...ids];
}

/**
 * Runtime App Group storage adapter backed by `expo-file-system`.
 * Imported only from `src/services.ts` so Node/Vitest never loads native Expo/RN modules.
 */
export function createExpoPushPreHydrationStorage(): PreHydrationStorageAdapter {
  return createAppGroupPreHydrationStorage({
    isIos: Platform.OS === "ios",
    getSharedContainers: () => Paths.appleSharedContainers,
    createFile: (container, segments) => new File(container as Directory, ...segments),
    appGroupIds: resolveConfiguredAppGroupIds(),
  });
}
