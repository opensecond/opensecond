/** The key prefixes the app's saved settings had before the rename (Emberhut is now OpenSecond), and their new ones. */
const RENAMED_PREFIXES: ReadonlyArray<readonly [legacy: string, current: string]> = [
  ["emberhut.", "opensecond."],
  ["emberhut:", "opensecond:"],
];

/**
 * Set once the keys from before the rename have been copied. Later starts copy nothing, so a value cleared under its
 * new key (a reset, a sign-out) never comes back from the old one.
 */
export const LEGACY_KEYS_COPIED = "opensecond.legacyKeysCopied.v1";

/** The part of `Storage` the migration uses. */
export interface KeyedStorage {
  readonly length: number;
  key: (index: number) => string | null;
  getItem: (key: string) => string | null;
  setItem: (key: string, value: string) => void;
}

/**
 * Copies, once, every saved value under a pre-rename key (`emberhut.diary.live.v1`, `emberhut.lockPrefs.v1`,
 * `emberhut.quietHours.v1`, `emberhut:sidebar-open`, ...) to its current name (`opensecond.…`, `opensecond:…`) when that
 * one isn't set, so the diary, the lock, quiet hours and the layout come back after the update. A value already under
 * the new key is never replaced, and the old keys are left as they are. Returns the keys it copied; it never throws
 * (storage may be unavailable), and a pass cut short runs again on the next start.
 */
export function migrateLegacyStorageKeys(storage: KeyedStorage | undefined): string[] {
  if (!storage) return [];
  const copied: string[] = [];
  try {
    if (storage.getItem(LEGACY_KEYS_COPIED) !== null) return [];
    const keys: string[] = [];
    for (let i = 0; i < storage.length; i += 1) {
      const key = storage.key(i);
      if (key !== null) keys.push(key);
    }
    for (const legacy of keys) {
      const renamed = RENAMED_PREFIXES.find(([from]) => legacy.startsWith(from));
      if (!renamed) continue;
      const current = renamed[1] + legacy.slice(renamed[0].length);
      if (storage.getItem(current) !== null) continue;
      const value = storage.getItem(legacy);
      if (value === null) continue;
      storage.setItem(current, value);
      copied.push(current);
    }
    storage.setItem(LEGACY_KEYS_COPIED, "1");
  } catch {
    // Storage unavailable or full: the app starts with what it has, and the copy is tried again next time
  }
  return copied;
}
