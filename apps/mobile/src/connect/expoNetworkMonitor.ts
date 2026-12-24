import * as Network from "expo-network";
import type { NetworkLinkKind, NetworkMonitorSource, NetworkSnapshot } from "./networkMonitor";

function mapLinkKind(type: Network.NetworkStateType | undefined): NetworkLinkKind {
  switch (type) {
    case Network.NetworkStateType.WIFI:
      return "wifi";
    case Network.NetworkStateType.CELLULAR:
      return "cellular";
    case Network.NetworkStateType.ETHERNET:
      return "ethernet";
    case Network.NetworkStateType.VPN:
      return "vpn";
    case Network.NetworkStateType.NONE:
      return "none";
    case Network.NetworkStateType.UNKNOWN:
    case undefined:
      return "unknown";
    default:
      return "other";
  }
}

function mapSnapshot(state: Network.NetworkState): NetworkSnapshot {
  const kind = mapLinkKind(state.type);
  const connected = state.isConnected ?? (kind !== "none" && kind !== "unknown");
  return {
    connected,
    internetReachable: state.isInternetReachable ?? null,
    kind,
  };
}

/**
 * Native Expo Network adapter wrapping `expo-network`.
 * Imported only from `src/services.ts` so Node/Vitest never loads native Expo modules.
 */
export function createExpoNetworkMonitorSource(): NetworkMonitorSource {
  return {
    async getState(): Promise<NetworkSnapshot> {
      const state = await Network.getNetworkStateAsync();
      return mapSnapshot(state);
    },
    subscribe(listener: (state: NetworkSnapshot) => void): () => void {
      const subscription = Network.addNetworkStateListener((event) => {
        listener(mapSnapshot(event));
      });
      return () => {
        subscription.remove();
      };
    },
  };
}
