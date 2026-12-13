import { describe, expect, it } from "vitest";
import { LEGACY_KEYS_COPIED, migrateLegacyStorageKeys, type KeyedStorage } from "./legacyStorage.ts";

function memoryStorage(entries: Record<string, string>): KeyedStorage & { data: Map<string, string> } {
  const data = new Map(Object.entries(entries));
  return {
    data,
    get length() {
      return data.size;
    },
    key: (index) => [...data.keys()][index] ?? null,
    getItem: (key) => data.get(key) ?? null,
    setItem: (key, value) => {
      data.set(key, value);
    },
  };
}

describe("migrateLegacyStorageKeys", () => {
  it("brings back the diary, lock, quiet hours and layout saved before the rename, and keeps the old keys", () => {
    const storage = memoryStorage({
      "emberhut.diary.live.v1": '{"notes":[1]}',
      "emberhut.lockPrefs.v1": '{"enabled":true}',
      "emberhut.quietHours.v1": '{"start":"22:00"}',
      "emberhut:sidebar-open": "false",
      "emberhut:sidebar-group:rooms": "true",
      "other.key": "x",
    });

    const copied = migrateLegacyStorageKeys(storage);

    expect(copied.sort()).toEqual([
      "opensecond.diary.live.v1",
      "opensecond.lockPrefs.v1",
      "opensecond.quietHours.v1",
      "opensecond:sidebar-group:rooms",
      "opensecond:sidebar-open",
    ]);
    expect(storage.getItem("opensecond.diary.live.v1")).toBe('{"notes":[1]}');
    expect(storage.getItem("opensecond:sidebar-group:rooms")).toBe("true");
    expect(storage.getItem("emberhut.diary.live.v1")).toBe('{"notes":[1]}');
    expect(storage.getItem(LEGACY_KEYS_COPIED)).toBe("1");
    expect(storage.data.size).toBe(12);
  });

  it("never overwrites a value saved under the new key", () => {
    const storage = memoryStorage({ "emberhut.lockPrefs.v1": "old", "opensecond.lockPrefs.v1": "new" });
    expect(migrateLegacyStorageKeys(storage)).toEqual([]);
    expect(storage.getItem("opensecond.lockPrefs.v1")).toBe("new");
  });

  it("copies once: a value cleared later under its new key doesn't come back", () => {
    const storage = memoryStorage({ "emberhut.diary.live.v1": "old notes" });
    expect(migrateLegacyStorageKeys(storage)).toEqual(["opensecond.diary.live.v1"]);
    storage.data.delete("opensecond.diary.live.v1");

    expect(migrateLegacyStorageKeys(storage)).toEqual([]);
    expect(storage.getItem("opensecond.diary.live.v1")).toBeNull();
  });

  it("starts with what it has when storage is missing or throws, and tries again next time", () => {
    expect(migrateLegacyStorageKeys(undefined)).toEqual([]);
    const data = new Map([["emberhut.quietHours.v1", "v"]]);
    let full = true;
    const flaky: KeyedStorage = {
      get length() {
        return data.size;
      },
      key: (index) => [...data.keys()][index] ?? null,
      getItem: (key) => data.get(key) ?? null,
      setItem: (key, value) => {
        if (full) throw new Error("quota");
        data.set(key, value);
      },
    };
    expect(migrateLegacyStorageKeys(flaky)).toEqual([]);
    expect(data.has(LEGACY_KEYS_COPIED)).toBe(false);

    full = false;
    expect(migrateLegacyStorageKeys(flaky)).toEqual(["opensecond.quietHours.v1"]);
  });
});
