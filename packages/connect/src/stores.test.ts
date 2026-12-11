import { describe, expect, it } from "vitest";
import { encodeBase64Url } from "./encoding";
import { createDeviceKeyStore, DEVICE_IDENTITY_KEY, type KeyValueStorage, LEGACY_DEVICE_IDENTITY_KEY } from "./stores";

function memoryStorage(entries: Record<string, string> = {}): KeyValueStorage & { data: Map<string, string> } {
  const data = new Map(Object.entries(entries));
  return {
    data,
    getItem: (key) => Promise.resolve(data.get(key) ?? null),
    setItem: (key, value) => {
      data.set(key, value);
      return Promise.resolve();
    },
    deleteItem: (key) => {
      data.delete(key);
      return Promise.resolve();
    },
  };
}

const seed = (fill: number): Uint8Array => new Uint8Array(32).fill(fill);
const neverRandom = (): Uint8Array => {
  throw new Error("no new identity may be made");
};

describe("createDeviceKeyStore", () => {
  it("keeps the identity a device saved before the rename, under the current key too", async () => {
    const old = encodeBase64Url(seed(7));
    const storage = memoryStorage({ [LEGACY_DEVICE_IDENTITY_KEY]: old });

    const store = createDeviceKeyStore(storage, neverRandom);

    expect(await store.getIdentitySeed()).toEqual(seed(7));
    expect(storage.data.get(DEVICE_IDENTITY_KEY)).toBe(old);
    expect(storage.data.get(LEGACY_DEVICE_IDENTITY_KEY)).toBe(old);
    expect(LEGACY_DEVICE_IDENTITY_KEY).toBe("emberhut.device.identity.v1");
  });

  it("prefers the current key over the old one", async () => {
    const storage = memoryStorage({
      [DEVICE_IDENTITY_KEY]: encodeBase64Url(seed(1)),
      [LEGACY_DEVICE_IDENTITY_KEY]: encodeBase64Url(seed(2)),
    });

    expect(await createDeviceKeyStore(storage, neverRandom).getIdentitySeed()).toEqual(seed(1));
  });

  it("makes a new identity when neither key holds a valid one", async () => {
    const storage = memoryStorage({ [LEGACY_DEVICE_IDENTITY_KEY]: "not a seed" });

    const made = await createDeviceKeyStore(storage, () => seed(9)).getIdentitySeed();

    expect(made).toEqual(seed(9));
    expect(storage.data.get(DEVICE_IDENTITY_KEY)).toBe(encodeBase64Url(seed(9)));
  });
});
