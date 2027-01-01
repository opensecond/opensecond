import { BROWSER_DEVICE_STORAGE_KEY } from "@opensecond/ext-browser/store";
import { beforeEach, describe, expect, it, vi } from "vitest";

const storage = vi.hoisted(() => ({
  map: new Map<string, string>(),
  getItem: vi.fn(async (key: string) => storage.map.get(key) ?? null),
  setItem: vi.fn(async (key: string, value: string) => {
    storage.map.set(key, value);
  }),
  randomUUID: vi.fn(() => "uuid-generated-1"),
}));

vi.mock("@react-native-async-storage/async-storage", () => ({
  default: {
    getItem: storage.getItem,
    setItem: storage.setItem,
  },
}));
vi.mock("expo-crypto", () => ({
  randomUUID: storage.randomUUID,
}));
vi.mock("@/log", () => ({ inBackground: vi.fn() }));

describe("browserDevice persistence", () => {
  beforeEach(() => {
    vi.resetModules();
    storage.map.clear();
    storage.getItem.mockClear();
    storage.setItem.mockClear();
    storage.randomUUID.mockClear();
  });

  it("uses the canonical opensecond.browserDevice storage key and preserves existing device ids", async () => {
    expect(BROWSER_DEVICE_STORAGE_KEY).toBe("opensecond.browserDevice");
    storage.map.set("opensecond.browserDevice", "persisted-phone-id");

    const { resolveBrowserDevice } = await import("./browserDevice");
    await expect(resolveBrowserDevice()).resolves.toBe("persisted-phone-id");
    await expect(resolveBrowserDevice()).resolves.toBe("persisted-phone-id");

    expect(storage.getItem).toHaveBeenCalledTimes(1);
    expect(storage.getItem).toHaveBeenCalledWith("opensecond.browserDevice");
    expect(storage.setItem).not.toHaveBeenCalled();
    expect(storage.randomUUID).not.toHaveBeenCalled();
  });

  it("generates and persists a UUID under opensecond.browserDevice when absent", async () => {
    const { resolveBrowserDevice } = await import("./browserDevice");
    await expect(resolveBrowserDevice()).resolves.toBe("uuid-generated-1");
    await expect(resolveBrowserDevice()).resolves.toBe("uuid-generated-1");

    expect(storage.getItem).toHaveBeenCalledWith("opensecond.browserDevice");
    expect(storage.setItem).toHaveBeenCalledWith("opensecond.browserDevice", "uuid-generated-1");
    expect(storage.randomUUID).toHaveBeenCalledTimes(1);
  });
});
