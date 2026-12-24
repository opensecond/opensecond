import { describe, expect, it, vi } from "vitest";
import { createServerAddress } from "@/api/server";
import { createDeviceKeyStore } from "./deviceKey";
import { createMobileTransport } from "./mobileTransport";
import { createNetworkMonitor, type NetworkSnapshot } from "./networkMonitor";
import { createRelayStore } from "./relayStore";

function createFakeNetworkSource(initial: NetworkSnapshot) {
  let state = initial;
  const listeners = new Set<(snap: NetworkSnapshot) => void>();
  return {
    source: {
      getState: () => Promise.resolve(state),
      subscribe: (listener: (snap: NetworkSnapshot) => void) => {
        listeners.add(listener);
        return () => listeners.delete(listener);
      },
    },
    emit(next: NetworkSnapshot) {
      state = next;
      for (const listener of listeners) listener(next);
    },
  };
}

describe("networkMonitor", () => {
  it("detects Wi-Fi <-> cellular and offline <-> online transitions without firing on duplicate snapshots", async () => {
    const fake = createFakeNetworkSource({ connected: true, internetReachable: true, kind: "wifi" });
    const transitions: { next: NetworkSnapshot; prev: NetworkSnapshot | null }[] = [];
    const connectivity: { online: boolean; prev: boolean | null }[] = [];
    const onLinkKindChanged = vi.fn();

    const monitor = createNetworkMonitor({
      source: fake.source,
      onLinkKindChanged,
      onConnectivityChanged: (online, prev) => {
        connectivity.push({ online, prev });
      },
      onNetworkChanged: (next, prev) => {
        transitions.push({ next, prev });
      },
    });

    await monitor.start();
    expect(monitor.isCellular()).toBe(false);
    expect(monitor.isOnline()).toBe(true);
    expect(transitions).toEqual([]);
    expect(connectivity).toEqual([{ online: true, prev: null }]);

    // Duplicate Wi-Fi snapshot does not spam networkChanged.
    fake.emit({ connected: true, internetReachable: true, kind: "wifi" });
    expect(transitions).toEqual([]);

    // Wi-Fi -> cellular triggers transition and flags cellular link.
    fake.emit({ connected: true, internetReachable: true, kind: "cellular" });
    expect(monitor.isCellular()).toBe(true);
    expect(transitions).toHaveLength(1);
    expect(transitions[0]?.prev?.kind).toBe("wifi");
    expect(transitions[0]?.next.kind).toBe("cellular");

    // Cellular connected with internetReachable: false reports offline connectivity change.
    fake.emit({ connected: true, internetReachable: false, kind: "cellular" });
    expect(monitor.isOnline()).toBe(false);
    expect(connectivity.at(-1)).toEqual({ online: false, prev: true });

    // Cellular -> offline -> Wi-Fi.
    fake.emit({ connected: false, internetReachable: false, kind: "none" });
    expect(monitor.isOnline()).toBe(false);
    fake.emit({ connected: true, internetReachable: true, kind: "wifi" });
    expect(monitor.isOnline()).toBe(true);
    expect(monitor.isCellular()).toBe(false);
    expect(connectivity.at(-1)).toEqual({ online: true, prev: false });
    expect(transitions).toHaveLength(4);

    monitor.stop();
  });

  it("wires Wi-Fi <-> cellular transitions into mobileTransport.networkChanged() and cellular detection", async () => {
    const map = new Map<string, string>();
    const storage = {
      getItem: (k: string) => Promise.resolve(map.get(k) ?? null),
      setItem: (k: string, v: string) => {
        map.set(k, v);
        return Promise.resolve();
      },
      deleteItem: (k: string) => {
        map.delete(k);
        return Promise.resolve();
      },
    };
    const serverAddress = createServerAddress(storage);
    await serverAddress.save("https://home.example.com");
    const transport = createMobileTransport({
      serverAddress,
      nativeFetch: () => Promise.resolve(new Response("{}")),
      nativeUploadFile: () => Promise.resolve(new Response("{}")),
      deviceKeyStore: createDeviceKeyStore(storage),
      relayStore: createRelayStore(storage),
    });
    const spy = vi.spyOn(transport, "networkChanged");
    const fake = createFakeNetworkSource({ connected: true, internetReachable: true, kind: "wifi" });
    const monitor = createNetworkMonitor({
      source: fake.source,
      onLinkKindChanged: (kind) => transport.setNetworkKind(kind),
      onNetworkChanged: (next) => {
        void transport.networkChanged(next.kind).catch(() => undefined);
      },
    });

    await monitor.start();
    expect(transport.isCellular()).toBe(false);

    fake.emit({ connected: true, internetReachable: true, kind: "cellular" });
    expect(transport.isCellular()).toBe(true);
    expect(spy).toHaveBeenCalledWith("cellular");

    fake.emit({ connected: true, internetReachable: true, kind: "wifi" });
    expect(transport.isCellular()).toBe(false);
    expect(spy).toHaveBeenCalledWith("wifi");

    monitor.stop();
    await transport.reset();
  });
});
