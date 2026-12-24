import { diagnoseConnectivity, type ConnectivityDiagnosis, type InternetReachability } from "@opensecond/connect";
import { createStore } from "zustand/vanilla";

export type { ConnectivityDiagnosis, InternetReachability } from "@opensecond/connect";

/** A blip (the server busy a second or two) shows nothing; only this long of failing says OpenSecond can't be reached. */
export const quietMs = 5_000;

export const NO_INTERNET_MESSAGE = "No internet connection";

export interface ConnectionState {
  /** When polls started failing; null while they succeed. */
  failingSince: number | null;
  lastFailure: number | null;
  reason: string | null;
  /** Currently active transport route kind for primary server requests. */
  routeKind: "direct" | "relay" | null;
  /** Whether the OS reports an active network connection without explicit offline reachability. */
  osOnline: boolean;
  /** Whether the paired server is a loopback URL (localhost / 127.0.0.1 / [::1]). */
  serverIsLoopback: boolean;
  /** Outcome of probing external OpenSecond endpoints (relay / cloud) when Home fails. */
  internetProbe: InternetReachability;
  internetProbedAt: number | null;
  probingInternet: boolean;
  noteSuccess: () => void;
  noteFailure: (reason: string, now?: number) => void;
  setRouteKind: (routeKind: "direct" | "relay" | null) => void;
  setServerIsLoopback: (isLoopback: boolean) => void;
  setOsOnline: (online: boolean) => void;
  setProbingInternet: (probing: boolean) => void;
  setInternetProbe: (status: InternetReachability, now?: number) => void;
}

export function createConnectionStore() {
  return createStore<ConnectionState>()((set, get) => ({
    failingSince: null,
    lastFailure: null,
    reason: null,
    routeKind: null,
    osOnline: true,
    serverIsLoopback: false,
    internetProbe: "unknown",
    internetProbedAt: null,
    probingInternet: false,
    noteSuccess() {
      const s = get();
      const needsClear = s.failingSince !== null || s.probingInternet;
      const needsOnlineReset = !s.serverIsLoopback && (!s.osOnline || s.internetProbe === "offline");
      if (!needsClear && !needsOnlineReset) return;
      set({
        failingSince: null,
        lastFailure: null,
        reason: null,
        probingInternet: false,
        ...(!s.serverIsLoopback
          ? {
              osOnline: true,
              ...(s.internetProbe === "offline" ? { internetProbe: "unknown" as const } : {}),
            }
          : {}),
      });
    },
    noteFailure(reason, now = Date.now()) {
      set((s) => ({ failingSince: s.failingSince ?? now, lastFailure: now, reason }));
    },
    setRouteKind(routeKind) {
      if (get().routeKind !== routeKind) set({ routeKind });
    },
    setServerIsLoopback(isLoopback) {
      if (get().serverIsLoopback !== isLoopback) set({ serverIsLoopback: isLoopback });
    },
    setOsOnline(online) {
      if (get().osOnline === online) return;
      if (!online) {
        set({ osOnline: false, internetProbe: "offline", probingInternet: false });
      } else {
        set({
          osOnline: true,
          internetProbe: "unknown",
          internetProbedAt: null,
          probingInternet: false,
          failingSince: null,
          lastFailure: null,
          reason: null,
        });
      }
    },
    setProbingInternet(probing) {
      if (get().probingInternet !== probing) set({ probingInternet: probing });
    },
    setInternetProbe(status, now = Date.now()) {
      if (!get().osOnline && status === "online") return;
      set({ internetProbe: status, internetProbedAt: now, probingInternet: false });
    },
  }));
}

/** Whether server failures have persisted past `quietMs`. */
export const hasServerFailure = (s: Pick<ConnectionState, "failingSince" | "lastFailure">): boolean =>
  s.failingSince !== null && s.lastFailure !== null && s.lastFailure - s.failingSince >= quietMs;

/**
 * First-class diagnosis distinguishing device internet loss from an unreachable Home server.
 * Defensive against partial mocked states in tests.
 */
export const connectionDiagnosis = (
  s: Pick<ConnectionState, "failingSince" | "lastFailure"> &
    Partial<Pick<ConnectionState, "osOnline" | "internetProbe" | "serverIsLoopback">>,
): ConnectivityDiagnosis =>
  diagnoseConnectivity({
    serverUnreachable: hasServerFailure(s),
    serverFailing: s.failingSince !== null,
    isLoopback: s.serverIsLoopback ?? false,
    osOnline: s.osOnline ?? true,
    internetProbe: s.internetProbe ?? "unknown",
  });

export const isNoInternet = (
  s: Pick<ConnectionState, "failingSince" | "lastFailure"> &
    Partial<Pick<ConnectionState, "osOnline" | "internetProbe" | "serverIsLoopback">>,
): boolean => connectionDiagnosis(s) === "offline_no_internet";

export const isServerAsleep = (
  s: Pick<ConnectionState, "failingSince" | "lastFailure"> &
    Partial<Pick<ConnectionState, "osOnline" | "internetProbe" | "serverIsLoopback">>,
): boolean => connectionDiagnosis(s) === "server_unreachable";

/** The line to show when offline or when Home can't be reached despite working internet. */
export const offlineReason = (
  s: Pick<ConnectionState, "failingSince" | "lastFailure" | "reason"> &
    Partial<Pick<ConnectionState, "osOnline" | "internetProbe" | "serverIsLoopback">>,
): string | null => {
  const diagnosis = connectionDiagnosis(s);
  if (diagnosis === "offline_no_internet") return NO_INTERNET_MESSAGE;
  if (diagnosis === "server_unreachable") return s.reason ?? "Can't reach OpenSecond";
  return null;
};
