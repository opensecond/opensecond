import { diagnoseConnectivity, type ConnectivityDiagnosis, type InternetReachability, type ServerFailureKind } from "@opensecond/connect";
import { NO_INTERNET_ERROR, SLOW_CONNECTION_ERROR } from "@opensecond/connect/failover";
import { createStore } from "zustand/vanilla";

export type { ConnectivityDiagnosis, InternetReachability, ServerFailureKind } from "@opensecond/connect";

/** A blip or slow cellular RTT shows nothing; only sustained failures past this window transition state. */
export const quietMs = 10_000;

export const NO_INTERNET_MESSAGE = NO_INTERNET_ERROR;
export const SLOW_CONNECTION_MESSAGE = SLOW_CONNECTION_ERROR;

export interface FailureDetails {
  failureKind?: ServerFailureKind;
  homeOfflineConfirmed?: boolean;
}

export interface ConnectionState {
  /** When polls started failing; null while they succeed. */
  failingSince: number | null;
  lastFailure: number | null;
  consecutiveFailures: number;
  reason: string | null;
  /** Last failure category so client timeouts never claim the Home server is asleep. */
  failureKind: ServerFailureKind | null;
  /** Positive relay/directory/server confirmation that Home itself is offline. */
  homeOfflineConfirmed: boolean;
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
  noteFailure: (reason: string, now?: number, options?: FailureDetails) => void;
  setHomeOfflineConfirmed: (confirmed: boolean) => void;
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
    consecutiveFailures: 0,
    reason: null,
    failureKind: null,
    homeOfflineConfirmed: false,
    routeKind: null,
    osOnline: true,
    serverIsLoopback: false,
    internetProbe: "unknown",
    internetProbedAt: null,
    probingInternet: false,
    noteSuccess() {
      const s = get();
      const needsClear =
        s.failingSince !== null || s.consecutiveFailures > 0 || s.failureKind !== null || s.homeOfflineConfirmed || s.probingInternet;
      const needsOnlineReset = !s.serverIsLoopback && (!s.osOnline || s.internetProbe === "offline");
      if (!needsClear && !needsOnlineReset) return;
      set({
        failingSince: null,
        lastFailure: null,
        consecutiveFailures: 0,
        reason: null,
        failureKind: null,
        homeOfflineConfirmed: false,
        probingInternet: false,
        ...(!s.serverIsLoopback
          ? {
              osOnline: true,
              ...(s.internetProbe === "offline" ? { internetProbe: "unknown" as const } : {}),
            }
          : {}),
      });
    },
    noteFailure(reason, now = Date.now(), options) {
      const nextKind = options?.failureKind ?? "transport";
      set((s) => ({
        failingSince: s.failingSince ?? now,
        lastFailure: now,
        consecutiveFailures: s.consecutiveFailures + 1,
        reason,
        failureKind: nextKind,
        homeOfflineConfirmed:
          options?.homeOfflineConfirmed === true || nextKind === "home_offline"
            ? true
            : options?.homeOfflineConfirmed === false
              ? false
              : s.homeOfflineConfirmed,
      }));
    },
    setHomeOfflineConfirmed(confirmed) {
      set((s) => {
        const nextKind = !confirmed && s.failureKind === "home_offline" ? "transport" : s.failureKind;
        if (s.homeOfflineConfirmed === confirmed && s.failureKind === nextKind) return s;
        return { homeOfflineConfirmed: confirmed, failureKind: nextKind };
      });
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
          consecutiveFailures: 0,
          reason: null,
          failureKind: null,
          homeOfflineConfirmed: false,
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

type DiagnosisSlice = Pick<ConnectionState, "failingSince" | "lastFailure"> &
  Partial<
    Pick<
      ConnectionState,
      "consecutiveFailures" | "osOnline" | "internetProbe" | "serverIsLoopback" | "homeOfflineConfirmed" | "failureKind"
    >
  >;

/** Whether server failures have persisted past `quietMs` with at least two consecutive failures. */
export const hasServerFailure = (
  s: Pick<ConnectionState, "failingSince" | "lastFailure"> & Partial<Pick<ConnectionState, "consecutiveFailures">>,
): boolean =>
  s.failingSince !== null &&
  s.lastFailure !== null &&
  s.lastFailure - s.failingSince >= quietMs &&
  (s.consecutiveFailures === undefined || s.consecutiveFailures >= 2);

/**
 * First-class diagnosis distinguishing device internet loss, slow/reconnecting links, and confirmed Home outages.
 * Defensive against partial mocked states in tests.
 */
export const connectionDiagnosis = (s: DiagnosisSlice): ConnectivityDiagnosis =>
  diagnoseConnectivity({
    serverUnreachable: hasServerFailure(s),
    serverFailing: s.failingSince !== null,
    isLoopback: s.serverIsLoopback ?? false,
    osOnline: s.osOnline ?? true,
    internetProbe: s.internetProbe ?? "unknown",
    homeOfflineConfirmed: s.homeOfflineConfirmed ?? false,
    failureKind: s.failureKind ?? null,
  });

export const isNoInternet = (s: DiagnosisSlice): boolean => connectionDiagnosis(s) === "offline_no_internet";

export const isSlowConnecting = (s: DiagnosisSlice): boolean => connectionDiagnosis(s) === "slow_connecting";

export const isServerAsleep = (s: DiagnosisSlice): boolean => connectionDiagnosis(s) === "server_unreachable";

/** The line to show when offline or when Home is confirmed unreachable despite working internet. */
export const offlineReason = (s: DiagnosisSlice & Pick<ConnectionState, "reason">): string | null => {
  const diagnosis = connectionDiagnosis(s);
  if (diagnosis === "offline_no_internet") return NO_INTERNET_MESSAGE;
  if (diagnosis === "server_unreachable") return s.reason ?? "Can't reach OpenSecond";
  return null;
};
