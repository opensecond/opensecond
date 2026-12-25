import { parseRelayUrl, routeAddress } from "../hosts";
import type { RouteEntry, RouteList } from "../probe";

export type RouteCategory = "loopback" | "lan" | "vpn" | "public" | "ssh" | "relay";

export const ROUTE_HOLD_DOWN_MS = 15_000;
export const MAX_HOLD_DOWN_MS = 120_000;

export interface CandidateRoute {
  kind: RouteCategory | (string & {});
  url: string;
  label: string | null;
  up: boolean;
  explicit?: boolean;
}

const RANK_MAP: Record<string, number> = {
  loopback: 0,
  lan: 1,
  vpn: 2,
  public: 3,
  ssh: 4,
  relay: 5,
};

/** Returns numeric preference rank (lower is preferred: loopback < lan < vpn < public < ssh < relay). */
export function rankRouteKind(kind: string): number {
  return RANK_MAP[kind] ?? 99;
}

export function isRelayRoute(route: Pick<CandidateRoute, "kind" | "url">): boolean {
  return route.kind === "relay" || parseRelayUrl(route.url) !== null;
}

export function isDirectRoute(route: Pick<CandidateRoute, "kind" | "url">): boolean {
  if (isRelayRoute(route)) return false;
  return routeAddress(route.url) !== null;
}

interface HoldState {
  failures: number;
  untilMs: number;
}

/** Tracks known routes for one machine with ranking, failure hold-downs, and RouteList merging. */
export class KnownRoutes {
  private readonly routes = new Map<string, CandidateRoute>();
  private readonly holdDowns = new Map<string, HoldState>();
  private readonly lastSucceededAt = new Map<string, number>();
  private sealedVersions: number[] | null = null;

  constructor(initial: readonly CandidateRoute[] = []) {
    this.merge(initial);
  }

  getSealedVersions(): number[] | null {
    return this.sealedVersions ? [...this.sealedVersions] : null;
  }

  setSealedVersions(versions: readonly number[] | null): void {
    this.sealedVersions = versions && versions.length > 0 ? [...versions] : null;
  }

  merge(entries: readonly CandidateRoute[]): void {
    for (const entry of entries) {
      const existing = this.routes.get(entry.url);
      this.routes.set(entry.url, {
        ...entry,
        explicit: existing?.explicit || entry.explicit,
      });
    }
  }

  applyRouteList(list: RouteList): void {
    this.sealedVersions = [...list.sealed];
    const nextUrls = new Set<string>();
    for (const entry of list.routes) {
      if (isRelayRoute(entry) && list.sealed.length === 0) continue;
      nextUrls.add(entry.url);
      const existing = this.routes.get(entry.url);
      this.routes.set(entry.url, {
        kind: entry.kind,
        url: entry.url,
        label: entry.label,
        up: entry.up,
        explicit: existing?.explicit,
      });
    }
    // Preserve explicit routes while dropping stale server-advertised routes no longer listed.
    for (const [url, route] of this.routes) {
      if (!nextUrls.has(url) && !route.explicit) {
        this.routes.delete(url);
        this.holdDowns.delete(url);
      }
    }
  }

  markFailed(url: string, nowMs: number): void {
    this.lastSucceededAt.delete(url);
    const prev = this.holdDowns.get(url);
    const failures = (prev?.failures ?? 0) + 1;
    const duration = Math.min(ROUTE_HOLD_DOWN_MS * 2 ** (failures - 1), MAX_HOLD_DOWN_MS);
    this.holdDowns.set(url, { failures, untilMs: nowMs + duration });
  }

  markSucceeded(url: string, nowMs?: number): void {
    this.holdDowns.delete(url);
    this.lastSucceededAt.set(url, nowMs ?? Date.now());
  }

  hasRecentlyHealthyDirect(urls: readonly string[], nowMs: number, windowMs = 5 * 60_000): boolean {
    return urls.some((url) => {
      if (this.isHeldDown(url, nowMs)) return false;
      const last = this.lastSucceededAt.get(url);
      return last !== undefined && nowMs - last <= windowMs;
    });
  }

  clearAllHoldDowns(): void {
    this.holdDowns.clear();
  }

  /** Replaces relay candidates with the single authoritative regional relay URL while keeping direct routes intact. */
  setRelayRoute(relayUrl: string): boolean {
    const existingRelays = Array.from(this.routes.values()).filter((r) => isRelayRoute(r));
    if (existingRelays.length === 1 && existingRelays[0]!.url === relayUrl) {
      return false;
    }
    for (const prev of existingRelays) {
      this.routes.delete(prev.url);
      this.holdDowns.delete(prev.url);
    }
    this.routes.set(relayUrl, { kind: "relay", url: relayUrl, label: null, up: true, explicit: true });
    this.holdDowns.delete(relayUrl);
    return true;
  }

  isHeldDown(url: string, nowMs: number): boolean {
    const state = this.holdDowns.get(url);
    return state !== undefined && state.untilMs > nowMs;
  }

  all(): CandidateRoute[] {
    return Array.from(this.routes.values()).sort((a, b) => rankRouteKind(a.kind) - rankRouteKind(b.kind));
  }

  directCandidates(nowMs: number, includeHeldDown = false): CandidateRoute[] {
    return this.all().filter((r) => isDirectRoute(r) && r.up !== false && (includeHeldDown || !this.isHeldDown(r.url, nowMs)));
  }

  relayCandidates(nowMs: number, includeHeldDown = false): CandidateRoute[] {
    return this.all().filter((r) => isRelayRoute(r) && (includeHeldDown || !this.isHeldDown(r.url, nowMs)));
  }
}

export function routeEntriesFromUrls(urls: readonly string[], explicit = false): CandidateRoute[] {
  const out: CandidateRoute[] = [];
  for (const url of urls) {
    if (parseRelayUrl(url)) {
      out.push({ kind: "relay", url, label: null, up: true, explicit });
      continue;
    }
    const addr = routeAddress(url);
    if (!addr) continue;
    const kind: RouteCategory = !addr.isAddress
      ? "public"
      : addr.socket?.startsWith("127.") || addr.socket?.startsWith("[::1]")
        ? "loopback"
        : "lan";
    out.push({ kind, url, label: null, up: true, explicit });
  }
  return out;
}

export function toRouteEntries(routes: readonly CandidateRoute[]): RouteEntry[] {
  return routes.map((r) => ({ kind: r.kind, url: r.url, label: r.label, up: r.up }));
}
