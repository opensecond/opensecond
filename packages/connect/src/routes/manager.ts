import { defaultRandomBytes, type RandomBytes } from "../bytes";
import type { ConnectCryptoProvider } from "../cryptoProvider";
import { parseRelayUrl } from "../hosts";
import { type RouteList } from "../probe";
import { DeviceWsCloseCode } from "../relay/protocol";
import { RelayCloseError, SealedSessionClient, type TicketStore, type WebSocketFactory } from "../relay/transport";
import { RttEstimator, type RttSnapshot } from "../rtt";
import { type StaticKeyHandle } from "../signature";
import { type CandidateRoute, KnownRoutes, routeEntriesFromUrls } from "./known";
import { isPlainHttpRoutePermitted } from "./network";
import { adaptiveProbeTimeoutMs, type ProbeFetch, probeDirectRoute, RACE_TIMINGS, raceRoutes } from "./race";

export type ActiveRouteKind = "direct" | "relay";

export type ActiveRoute =
  { type: "direct"; route: CandidateRoute } | { type: "relay"; route: CandidateRoute; session: SealedSessionClient };

export interface RouteManagerOptions {
  machineId?: string | null;
  pinnedKey?: Uint8Array | null;
  pinnedStaticKey?: Uint8Array | null;
  initialSealedVersions?: readonly number[] | null;
  initialRoutes?: readonly CandidateRoute[];
  /** Explicit URLs the user directly typed or scanned from a pairing link. */
  explicitDirectUrls?: readonly string[];
  /** Plain HTTP/HTTPS probe function for direct routes. */
  probeFetch: ProbeFetch;
  /** Provides a signed static key for sealed relay sessions (absent when relay is disabled). */
  getStaticKey?: () => Promise<StaticKeyHandle> | StaticKeyHandle;
  ticketStore?: TicketStore;
  webSocketFactory?: WebSocketFactory;
  now?: () => number;
  random?: RandomBytes;
  cryptoProvider?: ConnectCryptoProvider | null;
  directHeadStartMs?: number;
  probeTimeoutMs?: number;
  moveBackPollMs?: number;
  onPinnedKey?: (publicKey: Uint8Array) => void;
  onMachineStaticKey?: (staticKey: Uint8Array, expiresMs: number) => void;
  onMachineStaticKeyCleared?: () => void;
  onRouteChange?: (kind: ActiveRouteKind | null, url: string | null) => void;
  onSignedOut?: () => void;
  onLearn?: (list: RouteList) => void;
}

/**
 * Coordinates direct vs encrypted relay routing, failover, background Wi-Fi switchback, and `/api/connect` learning.
 */
export class RouteManager {
  readonly known = new KnownRoutes();
  private readonly explicitUrls = new Set<string>();
  private readonly options: RouteManagerOptions;
  private readonly now: () => number;
  private readonly random: RandomBytes;
  private readonly relayClients = new Map<string, SealedSessionClient>();
  private readonly listeners = new Set<(kind: ActiveRouteKind | null, url: string | null) => void>();
  private readonly directRtt = new RttEstimator();
  private machineId: string | null;
  private pinnedKey: Uint8Array | null;
  private pinnedStaticKey: Uint8Array | null;
  private active: ActiveRoute | null = null;
  private lastResolveError: unknown = null;
  private inFlightResolve: Promise<ActiveRoute | null> | null = null;
  private inFlightMoveBack: Promise<boolean> | null = null;
  private moveBackTimer: ReturnType<typeof setInterval> | null = null;
  private isForeground = false;
  private disposed = false;

  constructor(options: RouteManagerOptions) {
    this.options = options;
    this.machineId = options.machineId ?? null;
    this.pinnedKey = options.pinnedKey ? new Uint8Array(options.pinnedKey) : null;
    this.pinnedStaticKey = options.pinnedStaticKey ? new Uint8Array(options.pinnedStaticKey) : null;
    this.now = options.now ?? (() => Date.now());
    this.random = options.random ?? defaultRandomBytes;
    if (options.initialSealedVersions && options.initialSealedVersions.length > 0) {
      this.known.setSealedVersions(options.initialSealedVersions);
    }
    if (options.initialRoutes) {
      this.known.merge(options.initialRoutes);
    }
    if (options.explicitDirectUrls) {
      for (const u of options.explicitDirectUrls) this.explicitUrls.add(u);
      this.known.merge(routeEntriesFromUrls(options.explicitDirectUrls, true));
    }
    if (options.onRouteChange) {
      this.listeners.add(options.onRouteChange);
    }
  }

  getActiveRoute(): ActiveRoute | null {
    return this.active;
  }

  getRouteKind(): ActiveRouteKind | null {
    return this.active?.type ?? null;
  }

  getLastResolveError(): unknown {
    return this.lastResolveError;
  }

  getRttStats(): RttSnapshot {
    if (this.active?.type === "relay") {
      const relayStats = this.active.session.getRttStats();
      if (relayStats.sampleCount > 0) return relayStats;
    }
    return this.directRtt.snapshot();
  }

  getAdaptiveProbeTimeoutMs(): number {
    return this.options.probeTimeoutMs ?? adaptiveProbeTimeoutMs(this.getRttStats(), RACE_TIMINGS.PROBE_TIMEOUT_MS);
  }

  onRouteChange(cb: (kind: ActiveRouteKind | null, url: string | null) => void): () => void {
    this.listeners.add(cb);
    return () => this.listeners.delete(cb);
  }

  private setActive(next: ActiveRoute | null): void {
    const prevKind = this.active?.type ?? null;
    const prevUrl = this.active?.route.url ?? null;
    const nextKind = next?.type ?? null;
    const nextUrl = next?.route.url ?? null;
    this.active = next;

    if (nextKind === "relay") {
      this.ensureMoveBackTimer();
    } else {
      this.stopMoveBackTimer();
    }

    if (prevKind !== nextKind || prevUrl !== nextUrl) {
      for (const listener of this.listeners) {
        listener(nextKind, nextUrl);
      }
    }
  }

  getPinnedStaticKey(): Uint8Array | null {
    return this.pinnedStaticKey ? new Uint8Array(this.pinnedStaticKey) : null;
  }

  setMachineStaticKey(staticKey: Uint8Array | null): void {
    this.pinnedStaticKey = staticKey ? new Uint8Array(staticKey) : null;
    for (const client of this.relayClients.values()) {
      client.setPinnedStaticKey(staticKey);
    }
  }

  setMachinePin(machineId: string, publicKey: Uint8Array): void {
    const changedMachine = this.machineId !== null && this.machineId !== machineId;
    this.machineId = machineId;
    this.pinnedKey = new Uint8Array(publicKey);
    if (changedMachine) {
      this.pinnedStaticKey = null;
    }
    for (const client of this.relayClients.values()) {
      client.setPinnedKey(publicKey);
      if (changedMachine) client.setPinnedStaticKey(null);
    }
  }

  addExplicitUrls(urls: readonly string[]): void {
    for (const u of urls) this.explicitUrls.add(u);
    this.known.merge(routeEntriesFromUrls(urls, true));
  }

  /** Switches the manager's relay candidate to `relayUrl` and closes stale relay clients; returns true if changed. */
  setRelayUrl(relayUrl: string): boolean {
    const parsed = parseRelayUrl(relayUrl);
    if (!parsed) return false;
    if (this.machineId && parsed.machineId !== this.machineId) return false;
    const changed = this.known.setRelayRoute(parsed.url);
    for (const [url, client] of this.relayClients) {
      if (url !== parsed.url) {
        client.close();
        this.relayClients.delete(url);
      }
    }
    if (this.active?.type === "relay" && this.active.route.url !== parsed.url) {
      this.setActive(null);
    }
    return changed;
  }

  getOrCreateRelayClient(relayUrl: string): SealedSessionClient {
    const parsed = parseRelayUrl(relayUrl);
    const canonical = parsed ? parsed.url : relayUrl;
    const existing = this.relayClients.get(canonical);
    if (existing) return existing;
    if (!this.options.getStaticKey) {
      throw new Error("Cannot create sealed relay client without getStaticKey");
    }
    const client = new SealedSessionClient({
      relayUrl: canonical,
      getStaticKey: this.options.getStaticKey,
      pinnedKey: this.pinnedKey,
      pinnedStaticKey: this.pinnedStaticKey,
      listedVersions: this.known.getSealedVersions(),
      ticketStore: this.options.ticketStore,
      webSocketFactory: this.options.webSocketFactory,
      now: this.now,
      random: this.random,
      cryptoProvider: this.options.cryptoProvider,
      onPinnedKey: (key) => {
        if (!this.pinnedKey) {
          this.pinnedKey = new Uint8Array(key);
          this.options.onPinnedKey?.(key);
        }
      },
      onMachineStaticKey: (staticKey, expiresMs) => {
        this.pinnedStaticKey = new Uint8Array(staticKey);
        for (const other of this.relayClients.values()) {
          other.setPinnedStaticKey(staticKey);
        }
        this.options.onMachineStaticKey?.(staticKey, expiresMs);
      },
      onMachineStaticKeyCleared: () => {
        this.pinnedStaticKey = null;
        for (const other of this.relayClients.values()) {
          other.setPinnedStaticKey(null);
        }
        this.options.onMachineStaticKeyCleared?.();
      },
      onSignedOut: () => {
        this.options.onSignedOut?.();
      },
    });
    this.relayClients.set(canonical, client);
    return client;
  }

  private eligibleDirectRoutes(includeHeldDown = false): CandidateRoute[] {
    const nowMs = this.now();
    return this.known
      .directCandidates(nowMs, includeHeldDown)
      .filter((r) => isPlainHttpRoutePermitted(r.url, Boolean(r.explicit || this.explicitUrls.has(r.url))));
  }

  private eligibleRelayRoutes(includeHeldDown = false): CandidateRoute[] {
    if (!this.options.getStaticKey) return [];
    const nowMs = this.now();
    return this.known.relayCandidates(nowMs, includeHeldDown);
  }

  /** Resolves an active route, racing eligible direct and relay candidates when none is active. */
  async resolveRoute(): Promise<ActiveRoute | null> {
    if (this.disposed) return null;
    if (this.active) {
      if (this.active.type === "direct") return this.active;
      if (this.active.session.isConnected()) return this.active;
    }
    if (this.inFlightResolve) {
      return this.inFlightResolve;
    }

    this.inFlightResolve = this.runRace().finally(() => {
      this.inFlightResolve = null;
    });
    return this.inFlightResolve;
  }

  private async runRace(): Promise<ActiveRoute | null> {
    let directs = this.eligibleDirectRoutes(false);
    let relays = this.eligibleRelayRoutes(false);
    if (directs.length === 0 && relays.length === 0) {
      // Fallback: retry held-down candidates if nothing else is available.
      directs = this.eligibleDirectRoutes(true);
      relays = this.eligibleRelayRoutes(true);
    }

    const defaultHeadStartMs = this.known.hasRecentlyHealthyDirect(
      directs.map((r) => r.url),
      this.now(),
    )
      ? RACE_TIMINGS.DIRECT_RECENT_HEALTHY_HEAD_START_MS
      : RACE_TIMINGS.DIRECT_HEAD_START_MS;
    const failedDirects = new Set<string>();

    const winner = await raceRoutes<SealedSessionClient>({
      directRoutes: directs,
      relayRoutes: relays,
      directHeadStartMs: this.options.directHeadStartMs ?? defaultHeadStartMs,
      probeDirect: async (route, signal) => {
        const outcome = await probeDirectRoute(route, {
          fetchFn: this.options.probeFetch,
          expectedId: this.machineId ?? undefined,
          pinnedKey: this.pinnedKey ?? undefined,
          random: this.random,
          timeoutMs: this.getAdaptiveProbeTimeoutMs(),
          now: this.now,
          rttEstimator: this.directRtt,
          signal,
        });
        if (outcome.ok) {
          this.known.markSucceeded(route.url, this.now());
        } else if (!signal.aborted) {
          failedDirects.add(route.url);
          this.known.markFailed(route.url, this.now());
        }
        return outcome;
      },
      connectRelay: async (route, signal) => {
        if (signal.aborted) throw new Error("Aborted");
        const client = this.getOrCreateRelayClient(route.url);
        await client.connect({ waitForAccept: false });
        if (signal.aborted) throw new Error("Aborted");
        this.known.markSucceeded(route.url, this.now());
        return client;
      },
    });

    if (winner.type === "direct") {
      this.lastResolveError = null;
      if (!this.pinnedKey) {
        this.machineId = winner.id;
        this.pinnedKey = winner.publicKey;
        this.options.onPinnedKey?.(winner.publicKey);
      }
      const next: ActiveRoute = { type: "direct", route: winner.route };
      this.setActive(next);
      return next;
    }
    if (winner.type === "relay") {
      this.lastResolveError = null;
      // Aborted direct probes lose the race without returning early; hold them down so blackholed LAN IPs don't repeat.
      const failedAt = this.now();
      for (const direct of directs) {
        if (!failedDirects.has(direct.url)) {
          this.known.markFailed(direct.url, failedAt);
        }
      }
      const next: ActiveRoute = { type: "relay", route: winner.route, session: winner.connection };
      this.setActive(next);
      return next;
    }
    const errs = winner.errors ?? [];
    const offlineErr = errs.find((err) => err instanceof RelayCloseError && err.code === DeviceWsCloseCode.Offline);
    this.lastResolveError = offlineErr ?? errs[0] ?? null;
    this.setActive(null);
    return null;
  }

  /** Marks a direct URL failed, clears it as active if selected, and re-races immediately. */
  async reportDirectFailure(url: string): Promise<ActiveRoute | null> {
    this.known.markFailed(url, this.now());
    if (this.active?.type === "direct" && this.active.route.url === url) {
      this.setActive(null);
    }
    return this.resolveRoute();
  }

  /** Marks a relay URL failed and clears it as active if selected. */
  reportRelayFailure(url: string): void {
    this.known.markFailed(url, this.now());
    if (this.active?.type === "relay" && this.active.route.url === url) {
      this.setActive(null);
    }
  }

  /**
   * Probes known direct routes in the background when currently on relay; switches active route back
   * to direct as soon as a direct route answers (e.g., phone rejoined Wi-Fi).
   */
  async checkMoveBack(): Promise<boolean> {
    if (this.disposed || this.active?.type !== "relay") return false;
    if (this.inFlightMoveBack) return this.inFlightMoveBack;

    this.inFlightMoveBack = (async () => {
      const directs = this.eligibleDirectRoutes(true);
      if (directs.length === 0) return false;
      const winner = await raceRoutes<never>({
        directRoutes: directs,
        relayRoutes: [],
        probeDirect: (route, signal) =>
          probeDirectRoute(route, {
            fetchFn: this.options.probeFetch,
            expectedId: this.machineId ?? undefined,
            pinnedKey: this.pinnedKey ?? undefined,
            random: this.random,
            timeoutMs: this.getAdaptiveProbeTimeoutMs(),
            now: this.now,
            rttEstimator: this.directRtt,
            signal,
          }),
        connectRelay: () => Promise.reject(new Error("unused")),
      });
      if (winner.type === "direct") {
        this.known.markSucceeded(winner.route.url, this.now());
        this.setActive({ type: "direct", route: winner.route });
        return true;
      }
      return false;
    })().finally(() => {
      this.inFlightMoveBack = null;
    });

    return this.inFlightMoveBack;
  }

  /** Probes the active relay session's liveness via a fast sealed ping/pong; returns true when direct or healthy. */
  async probeLiveness(timeoutMs?: number): Promise<boolean> {
    if (this.disposed) return false;
    if (this.active?.type !== "relay") return true;
    return this.active.session.probeLiveness(timeoutMs);
  }

  /** Called on OS network / Wi-Fi transitions to clear hold-downs and immediately test direct LAN switchback. */
  async networkChanged(): Promise<boolean> {
    this.known.clearAllHoldDowns();
    return this.checkMoveBack();
  }

  /** Updates foreground state so background move-back probes only run while the app is active. */
  foreground(active: boolean): void {
    this.isForeground = active;
    if (active && this.active?.type === "relay") {
      this.ensureMoveBackTimer();
      this.checkMoveBack().catch(() => {});
    } else if (!active) {
      this.stopMoveBackTimer();
    }
  }

  /** Merges a verified `/api/connect` `RouteList` into known routes and relay client configs. */
  learn(routeList: RouteList): void {
    if (this.machineId && routeList.id !== this.machineId) {
      throw new Error(`RouteList machine id ${routeList.id} does not match pinned ${this.machineId}`);
    }
    this.machineId = routeList.id;
    if (!this.pinnedKey) {
      this.pinnedKey = new Uint8Array(routeList.publicKey);
      this.options.onPinnedKey?.(routeList.publicKey);
    }
    this.known.applyRouteList(routeList);
    for (const client of this.relayClients.values()) {
      client.setListedVersions(routeList.sealed);
    }
    this.options.onLearn?.(routeList);
  }

  private ensureMoveBackTimer(): void {
    if (!this.isForeground || this.moveBackTimer !== null || this.disposed) return;
    const intervalMs = this.options.moveBackPollMs ?? RACE_TIMINGS.MOVE_BACK_POLL_MS;
    this.moveBackTimer = setInterval(() => {
      this.checkMoveBack().catch(() => {});
    }, intervalMs);
  }

  private stopMoveBackTimer(): void {
    if (this.moveBackTimer !== null) {
      clearInterval(this.moveBackTimer);
      this.moveBackTimer = null;
    }
  }

  close(): void {
    this.disposed = true;
    this.stopMoveBackTimer();
    this.setActive(null);
    for (const client of this.relayClients.values()) {
      client.close();
    }
    this.relayClients.clear();
  }
}
