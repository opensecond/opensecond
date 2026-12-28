import type { HostStorage } from "@opensecond/client-kernel/host";

const memoryFallback = new Map<string, unknown>();

/** Unprefixed `HostStorage` backed directly by `localStorage` so extension keys match legacy Desktop storage. */
export const desktopRawHostStorage: HostStorage = {
  get<T = unknown>(key: string): T | undefined {
    try {
      if (typeof localStorage !== "undefined") {
        const raw = localStorage.getItem(key);
        return raw !== null ? (JSON.parse(raw) as T) : undefined;
      }
    } catch {
      return undefined;
    }
    return memoryFallback.has(key) ? (memoryFallback.get(key) as T) : undefined;
  },
  set<T = unknown>(key: string, value: T): void {
    try {
      if (typeof localStorage !== "undefined") {
        localStorage.setItem(key, JSON.stringify(value));
        return;
      }
    } catch {
      // Ignore storage quota errors.
    }
    memoryFallback.set(key, value);
  },
  remove(key: string): void {
    try {
      if (typeof localStorage !== "undefined") {
        localStorage.removeItem(key);
        return;
      }
    } catch {
      // Ignore storage errors.
    }
    memoryFallback.delete(key);
  },
  keys(): readonly string[] {
    try {
      if (typeof localStorage !== "undefined") {
        const out: string[] = [];
        for (let i = 0; i < localStorage.length; i += 1) {
          const k = localStorage.key(i);
          if (k !== null) out.push(k);
        }
        return out;
      }
    } catch {
      return [];
    }
    return [...memoryFallback.keys()];
  },
};
