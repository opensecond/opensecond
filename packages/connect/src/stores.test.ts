import { describe, expect, it } from "vitest";
import { encodeBase64Url } from "./encoding";
import { createDeviceKeyStore, createRelayStore, DEVICE_IDENTITY_KEY, type KeyValueStorage, LEGACY_DEVICE_IDENTITY_KEY } from "./stores";
import { generateEd25519Key } from "./signature";
import { machineIdOf } from "./machineId";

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

describe("createRelayStore static key persistence", () => {
  it("persists X25519 static keys per machine, honors expiry, clears cleanly, and isolates machine switches", async () => {
    const storage = memoryStorage();
    const store = createRelayStore(storage, "test.connect.state.v1");
    const machineA = generateEd25519Key();
    const machineB = generateEd25519Key();
    const idA = machineIdOf(machineA.publicKey);
    const idB = machineIdOf(machineB.publicKey);
    const staticA = new Uint8Array(32).fill(0xaa);
    const staticB = new Uint8Array(32).fill(0xbb);
    const nowMs = 1_800_000_000_000;

    await store.saveRouteList({
      id: idA,
      publicKey: machineA.publicKey,
      publicKeyB64: encodeBase64Url(machineA.publicKey),
      name: "Home A",
      sealed: [1, 2],
      routes: [{ kind: "relay", url: `wss://relay.example/v1/sealed/${idA}`, label: null, up: true }],
    });
    expect(store.hasRelayRoute()).toBe(true);

    await store.saveMachineStaticKey(staticA, nowMs + 60_000, idA);
    await store.saveMachineStaticKey(staticB, nowMs + 120_000, idB);

    // Reload from backing storage to verify persistence across cold starts.
    const reloaded = createRelayStore(storage, "test.connect.state.v1");
    await reloaded.load();
    expect(reloaded.getPinnedStaticKey(nowMs, idA)).toEqual(staticA);
    expect(reloaded.getPinnedStaticKey(nowMs, idB)).toEqual(staticB);
    expect(reloaded.getPinnedStaticKey(nowMs + 60_000, idA)).toBeNull();
    expect(reloaded.getPinnedStaticKey(nowMs + 60_000, idB)).toEqual(staticB);

    // Switching active machine to B syncs the top-level legacy slot instead of leaking A's static key.
    await reloaded.saveRelayPin(idB, machineB.publicKey, `wss://relay.example/v1/sealed/${idB}`);
    expect(reloaded.getPinnedStaticKey(nowMs)).toEqual(staticB);

    // Clearing B removes B without touching A.
    await reloaded.clearMachineStaticKey(idB);
    expect(reloaded.getPinnedStaticKey(nowMs, idB)).toBeNull();
    expect(reloaded.getPinnedStaticKey(nowMs, idA)).toEqual(staticA);
    expect(reloaded.getState().machineStaticKeyB64).toBeNull();

    // v2-only sealed list still counts as a relay route.
    await reloaded.saveRouteList({
      id: idA,
      publicKey: machineA.publicKey,
      publicKeyB64: encodeBase64Url(machineA.publicKey),
      name: "Home A",
      sealed: [2],
      routes: [{ kind: "relay", url: `wss://relay.example/v1/sealed/${idA}`, label: null, up: true }],
    });
    expect(reloaded.hasRelayRoute()).toBe(true);
  });
});
