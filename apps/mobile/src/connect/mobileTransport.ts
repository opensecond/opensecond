import {
  DeviceWsCloseCode,
  isRelayRoute,
  decodeBase64Url,
  defaultRandomBytes,
  machineIdOf,
  parseRelayUrl,
  parseRouteList,
  RelayCloseError,
  RouteManager,
  routeEntriesFromUrls,
  SealedSessionClient,
  type ActiveRouteKind,
  type CandidateRoute,
  type ProbeFetch,
  type RandomBytes,
  type SealedResponse,
  type WebSocketFactory,
} from "@opensecond/connect";
import { isTimeoutAbort, type Fetch, type UploadFile } from "@/api/fetch";
import type { ServerAddress } from "@/api/server";
import type { DeviceKeyStore } from "./deviceKey";
import type { NetworkLinkKind } from "./networkMonitor";
import type { RelayStore } from "./relayStore";

export interface SealedPairFlowOptions {
  relayUrl: string;
  directUrls?: readonly string[];
  code: string;
  install: string;
  name: string;
  model: string;
}

/** Pairing with a Home on the account, with no code: the Home as the account's directory lists it, and a fresh token. */
export interface AccountPairFlowOptions {
  /** The Home's relay route, `wss://<relay domain>/v1/sealed/<machine id>`. */
  relayUrl: string;
  /** The Home's machine id and Ed25519 public key (base64url), as the directory lists them: the session must prove it. */
  machineId: string;
  publicKey: string;
  /** A fresh account token for the directory: sent only inside the sealed session, never kept. */
  accountToken: string;
  install: string;
  name: string;
  model: string;
}

export interface SealedPairFlowResult {
  tokens: Record<string, unknown>;
  machine: { id: string; publicKey: string };
  baseUrl: string;
}

export interface MobileTransportOptions {
  serverAddress: ServerAddress;
  nativeFetch: Fetch;
  nativeUploadFile: UploadFile;
  readFileBytes?: (fileUri: string) => Promise<Uint8Array>;
  deviceKeyStore: DeviceKeyStore;
  relayStore: RelayStore;
  random?: RandomBytes;
  webSocketFactory?: WebSocketFactory;
  now?: () => number;
  directHeadStartMs?: number;
  probeTimeoutMs?: number;
  moveBackPollMs?: number;
  onRouteChange?: (kind: ActiveRouteKind | null, url: string | null) => void;
  onSignedOut?: () => void;
  /** Optional Directory lookup to discover an updated regional gateway URL after a relay failure. */
  resolveRelayUrl?: (machineId: string) => Promise<string | null>;
  /** Optional callback reporting whether the OS is currently on a cellular link. */
  isCellular?: () => boolean;
  log?: (where: string, cause: unknown) => void;
}

export interface MobileTransport {
  readonly fetch: Fetch;
  readonly uploadFile: UploadFile;
  refreshRoutes(accessToken: string | null): Promise<boolean>;
  /** Updates the stored and active relay route for `machineId` when the directory reports a new regional gateway. */
  syncRelayUrl(machineId: string, relayUrl: string): Promise<boolean>;
  pairSealed(options: SealedPairFlowOptions): Promise<SealedPairFlowResult>;
  pairAccount(options: AccountPairFlowOptions): Promise<SealedPairFlowResult>;
  foreground(active: boolean): void;
  onForeground(): Promise<boolean>;
  probeLiveness(timeoutMs?: number): Promise<boolean>;
  setNetworkKind(kind: NetworkLinkKind): void;
  isCellular(): boolean;
  networkChanged(kind?: NetworkLinkKind): Promise<boolean>;
  getRouteKind(): ActiveRouteKind | null;
  isRelayPrimary(): boolean;
  reset(): Promise<void>;
}

function isRelayHostUrl(url: string, routes: readonly CandidateRoute[]): boolean {
  let host: string;
  let hostname: string;
  try {
    const parsed = new URL(url);
    host = parsed.host.toLowerCase();
    hostname = parsed.hostname.toLowerCase();
  } catch {
    return false;
  }
  for (const route of routes) {
    const relay = parseRelayUrl(route.url);
    if (!relay) continue;
    if (relay.host.toLowerCase() === host || relay.relayDomain.toLowerCase() === hostname) {
      return true;
    }
  }
  return false;
}

function originOf(url: string): string | null {
  try {
    return new URL(url).origin;
  } catch {
    return null;
  }
}

function rewriteOrigin(targetUrl: string, routeBaseUrl: string): string {
  const target = new URL(targetUrl);
  const base = routeBaseUrl.replace(/\/+$/, "");
  return `${base}${target.pathname}${target.search}`;
}

async function normalizeBody(body: BodyInit | null | undefined): Promise<Uint8Array | string | null> {
  if (body === null || body === undefined) return null;
  if (typeof body === "string") return body;
  if (body instanceof Uint8Array) return body;
  if (body instanceof ArrayBuffer) return new Uint8Array(body);
  if (ArrayBuffer.isView(body)) {
    return new Uint8Array(body.buffer, body.byteOffset, body.byteLength);
  }
  if (typeof Blob !== "undefined" && body instanceof Blob) {
    return new Uint8Array(await body.arrayBuffer());
  }
  throw new Error("Unsupported sealed request body type");
}

function adaptHeaders(init: HeadersInit | undefined): [string, string][] {
  if (!init) return [];
  if (Array.isArray(init)) return init.map(([k, v]) => [String(k), String(v)]);
  if (typeof Headers !== "undefined" && init instanceof Headers) {
    const out: [string, string][] = [];
    init.forEach((value, key) => {
      out.push([key, value]);
    });
    return out;
  }
  return Object.entries(init as Record<string, string>);
}

function adaptSealedResponse(res: SealedResponse): Response {
  const headers = new Headers();
  res.headers.forEach((value, key) => {
    headers.append(key, value);
  });
  const adapter = {
    ok: res.ok,
    status: res.status,
    statusText: res.statusText,
    url: res.url,
    redirected: false,
    type: "basic" as ResponseType,
    headers,
    get body() {
      return res.body;
    },
    bodyUsed: false,
    text: () => res.text(),
    json: () => res.json(),
    arrayBuffer: () => res.arrayBuffer(),
    bytes: () => res.bytes(),
    blob: async () => new Blob([new Uint8Array(await res.arrayBuffer())]),
    formData: () => Promise.reject(new Error("FormData not supported on sealed response")),
    clone: () => {
      throw new Error("Response.clone is not supported on sealed responses");
    },
  };
  return adapter as unknown as Response;
}

/**
 * Coordinates direct LAN/Tailscale connections vs encrypted sealed relay fallback for the primary server.
 * When no relay configuration is stored, or when targeting a fallback/unconfigured server, requests go
 * directly to `nativeFetch` and `nativeUploadFile`.
 */
export function createMobileTransport(options: MobileTransportOptions): MobileTransport {
  const random = options.random ?? defaultRandomBytes;
  const now = options.now ?? (() => Date.now());
  const RELAY_LOOKUP_COOLDOWN_MS = 15_000;
  let manager: RouteManager | null = null;
  let activeManagerKey: string | null = null;
  let lastRelayLookupAt = 0;
  let isForeground = false;
  let networkKind: NetworkLinkKind = "unknown";

  const cellularNow = (): boolean => networkKind === "cellular" || Boolean(options.isCellular?.());

  const probeFetch: ProbeFetch = async (url, init) => {
    const res = await options.nativeFetch(url, { method: "GET", signal: init?.signal });
    return {
      ok: res.ok,
      status: res.status,
      json: () => res.json(),
    };
  };

  function ensureManager(): RouteManager | null {
    const primaryUrl = options.serverAddress.url;
    const state = options.relayStore.getState();
    if (primaryUrl === null || !options.relayStore.hasRelayRoute()) {
      return null;
    }

    const key = `${primaryUrl}|${state.machineId ?? ""}|${state.pinnedKeyB64 ?? ""}|${state.routes.map((r) => r.url).join(",")}`;
    if (manager !== null && activeManagerKey === key) {
      return manager;
    }
    manager?.close();

    const primaryIsRelayHost = isRelayHostUrl(primaryUrl, state.routes);
    const initialRoutes: CandidateRoute[] = state.routes.filter((r) => isRelayRoute(r) || !isRelayHostUrl(r.url, state.routes));
    if (!primaryIsRelayHost) {
      for (const explicitRoute of routeEntriesFromUrls([primaryUrl], true)) {
        if (!initialRoutes.some((r) => r.url === explicitRoute.url)) {
          initialRoutes.push(explicitRoute);
        }
      }
    }

    manager = new RouteManager({
      machineId: state.machineId,
      pinnedKey: options.relayStore.getPinnedKeyBytes(),
      initialRoutes,
      explicitDirectUrls: primaryIsRelayHost ? [] : [primaryUrl],
      probeFetch,
      getStaticKey: () => options.deviceKeyStore.getStaticKey(),
      ticketStore: options.relayStore.getTicketStore(),
      webSocketFactory: options.webSocketFactory,
      now,
      random,
      directHeadStartMs: cellularNow() ? 0 : options.directHeadStartMs,
      probeTimeoutMs: options.probeTimeoutMs,
      moveBackPollMs: options.moveBackPollMs,
      onRouteChange: (kind, url) => {
        options.onRouteChange?.(kind, url);
      },
      onSignedOut: () => {
        options.onSignedOut?.();
      },
    });
    activeManagerKey = key;
    if (isForeground) {
      manager.foreground(true);
    }
    return manager;
  }

  function isPrimaryServerUrl(url: string): boolean {
    const primary = options.serverAddress.url;
    if (primary === null) return false;
    const reqOrigin = originOf(url);
    const primaryOrigin = originOf(primary);
    return reqOrigin !== null && primaryOrigin !== null && reqOrigin === primaryOrigin;
  }

  async function executeOverRelay(session: SealedSessionClient, url: string, init: RequestInit): Promise<Response> {
    const parsed = new URL(url);
    const pathAndQuery = `${parsed.pathname}${parsed.search}`;
    const body = await normalizeBody(init.body);
    const sealedRes = await session.fetch(pathAndQuery, {
      method: init.method ?? "GET",
      headers: adaptHeaders(init.headers),
      body,
      signal: init.signal ?? undefined,
    });
    return adaptSealedResponse(sealedRes);
  }

  function managerKey(): string {
    const primaryUrl = options.serverAddress.url ?? "";
    const state = options.relayStore.getState();
    return `${primaryUrl}|${state.machineId ?? ""}|${state.pinnedKeyB64 ?? ""}|${state.routes.map((r) => r.url).join(",")}`;
  }

  async function syncRelayUrl(machineId: string, relayUrl: string): Promise<boolean> {
    if (!relayUrl) return false;
    await options.relayStore.load();
    const state = options.relayStore.getState();
    if (state.machineId !== machineId) return false;
    const changed = await options.relayStore.setRelayUrl(relayUrl);
    const switched = manager?.setRelayUrl(relayUrl) ?? false;
    if (changed || switched) {
      activeManagerKey = manager === null ? null : managerKey();
    }
    return changed || switched;
  }

  async function maybeRefreshRelayUrl(mgr: RouteManager): Promise<boolean> {
    if (!options.resolveRelayUrl) return false;
    const machineId = options.relayStore.getState().machineId;
    if (!machineId) return false;
    const nowMs = now();
    if (lastRelayLookupAt > 0 && nowMs - lastRelayLookupAt < RELAY_LOOKUP_COOLDOWN_MS) return false;
    lastRelayLookupAt = nowMs;
    const nextUrl = await options.resolveRelayUrl(machineId).catch(() => null);
    if (!nextUrl) return false;
    const moved = await syncRelayUrl(machineId, nextUrl);
    if (moved) {
      mgr.setRelayUrl(nextUrl);
      activeManagerKey = managerKey();
    }
    return moved;
  }

  async function executeOverRelayWithRedirect(
    mgr: RouteManager,
    route: Extract<import("@opensecond/connect").ActiveRoute, { type: "relay" }>,
    url: string,
    init: RequestInit,
  ): Promise<Response> {
    try {
      return await executeOverRelay(route.session, url, init);
    } catch (relayErr) {
      const timedOut = isTimeoutAbort(init.signal);
      // An explicit user/caller cancellation says nothing about the route; timeout aborts may mean a zombie socket.
      const userAborted = Boolean(init.signal?.aborted) && !timedOut;
      if (!userAborted) {
        mgr.reportRelayFailure(route.route.url);
        if (timedOut) {
          void route.session.probeLiveness(cellularNow() ? 8_000 : undefined).catch(() => {});
        } else if (await maybeRefreshRelayUrl(mgr)) {
          const retried = await mgr.resolveRoute();
          if (retried?.type === "relay") {
            return await executeOverRelay(retried.session, url, init);
          }
        }
      }
      throw relayErr;
    }
  }

  const transportFetch: Fetch = async (url, init) => {
    await options.relayStore.load();
    if (!isPrimaryServerUrl(url)) {
      return options.nativeFetch(url, init);
    }
    const reqUrl = new URL(url);
    if (reqUrl.pathname === "/api/connect/probe") {
      return options.nativeFetch(url, init);
    }

    const mgr = ensureManager();
    if (mgr === null) {
      return options.nativeFetch(url, init);
    }

    let route = await mgr.resolveRoute();
    if (route === null && (await maybeRefreshRelayUrl(mgr))) {
      route = await mgr.resolveRoute();
    }
    if (route === null) {
      const lastErr = mgr.getLastResolveError();
      if (lastErr instanceof RelayCloseError && lastErr.code === DeviceWsCloseCode.Offline) {
        throw lastErr;
      }
      if (lastErr && isRelayHostUrl(url, options.relayStore.getState().routes)) {
        throw lastErr;
      }
      return options.nativeFetch(url, init);
    }

    if (route.type === "direct") {
      try {
        return await options.nativeFetch(rewriteOrigin(url, route.route.url), init);
      } catch (err) {
        if (init.signal?.aborted) {
          if (isTimeoutAbort(init.signal)) {
            void mgr.reportDirectFailure(route.route.url).catch(() => {});
          }
          throw err;
        }
        const fallback = await mgr.reportDirectFailure(route.route.url);
        if (fallback?.type === "relay") {
          return await executeOverRelayWithRedirect(mgr, fallback, url, init);
        }
        throw err;
      }
    }

    return await executeOverRelayWithRedirect(mgr, route, url, init);
  };

  const transportUploadFile: UploadFile = async (fileUri, url, init) => {
    await options.relayStore.load();
    if (!isPrimaryServerUrl(url)) {
      return options.nativeUploadFile(fileUri, url, init);
    }

    const mgr = ensureManager();
    if (mgr === null) {
      return options.nativeUploadFile(fileUri, url, init);
    }

    const route = await mgr.resolveRoute();
    if (route === null) {
      return options.nativeUploadFile(fileUri, url, init);
    }

    const sendViaRelay = async (session: SealedSessionClient): Promise<Response> => {
      if (!options.readFileBytes) {
        throw new Error("Sealed file upload reader is not configured");
      }
      const bytes = await options.readFileBytes(fileUri);
      const res = await executeOverRelay(session, url, {
        method: "POST",
        headers: init.headers,
        body: bytes as unknown as BodyInit,
        signal: init.signal,
      });
      init.onProgress?.(1);
      return res;
    };

    if (route.type === "direct") {
      try {
        return await options.nativeUploadFile(fileUri, rewriteOrigin(url, route.route.url), init);
      } catch (err) {
        if (init.signal?.aborted || !options.readFileBytes) throw err;
        const fallback = await mgr.reportDirectFailure(route.route.url);
        if (fallback?.type === "relay") {
          return sendViaRelay(fallback.session);
        }
        throw err;
      }
    }

    return sendViaRelay(route.session);
  };

  async function refreshRoutes(accessToken: string | null): Promise<boolean> {
    const primaryUrl = options.serverAddress.url;
    if (primaryUrl === null || accessToken === null) return false;
    await options.relayStore.load();
    try {
      const res = await transportFetch(`${primaryUrl.replace(/\/+$/, "")}/api/connect`, {
        method: "GET",
        headers: { Authorization: `Bearer ${accessToken}` },
      });
      if (!res.ok) return false;
      const body: unknown = await res.json();
      const parsed = parseRouteList(body);
      if (parsed === null) return false;
      await options.relayStore.saveRouteList(parsed, [primaryUrl]);
      const mgr = ensureManager();
      mgr?.learn(parsed);
      return true;
    } catch (cause) {
      options.log?.("connect: refreshRoutes", cause);
      return false;
    }
  }

  async function pairSealed(pairOptions: SealedPairFlowOptions): Promise<SealedPairFlowResult> {
    const parsed = parseRelayUrl(pairOptions.relayUrl);
    if (parsed === null) {
      throw new Error("Invalid sealed relay address");
    }
    await options.relayStore.load();
    const client = new SealedSessionClient({
      relayUrl: parsed.url,
      getStaticKey: () => options.deviceKeyStore.getStaticKey(),
      ticketStore: options.relayStore.getTicketStore(),
      webSocketFactory: options.webSocketFactory,
      now,
      random,
    });
    try {
      const result = await client.pair({
        code: pairOptions.code,
        install: pairOptions.install,
        name: pairOptions.name,
        model: pairOptions.model,
      });
      await options.relayStore.saveRelayPin(result.machine.id, result.machineKeyBytes, parsed.url, pairOptions.directUrls ?? []);
      return {
        tokens: result.tokens,
        machine: result.machine,
        baseUrl: `https://${parsed.host}`,
      };
    } finally {
      client.close();
    }
  }

  /**
   * Pairs with a Home of the account through its relay, with no code: the session is pinned to the key the directory
   * lists (so only that Home can answer), and the Home checks the account token with the directory. A refusal throws the
   * connect layer's `AccountPairError`, with its status.
   */
  async function pairAccount(pairOptions: AccountPairFlowOptions): Promise<SealedPairFlowResult> {
    const parsed = parseRelayUrl(pairOptions.relayUrl);
    if (parsed === null || parsed.machineId !== pairOptions.machineId) {
      throw new Error("Your account's address for that Home isn't one this phone can use.");
    }
    const key = decodeBase64Url(pairOptions.publicKey, 32);
    if (!key.ok || machineIdOf(key.bytes) !== pairOptions.machineId) {
      throw new Error("Your account's key for that Home doesn't match it.");
    }
    await options.relayStore.load();
    const client = new SealedSessionClient({
      relayUrl: parsed.url,
      getStaticKey: () => options.deviceKeyStore.getStaticKey(),
      pinnedKey: key.bytes,
      ticketStore: options.relayStore.getTicketStore(),
      webSocketFactory: options.webSocketFactory,
      now,
      random,
    });
    try {
      const result = await client.pairWithAccount({
        accountToken: pairOptions.accountToken,
        install: pairOptions.install,
        name: pairOptions.name,
        model: pairOptions.model,
      });
      await options.relayStore.saveRelayPin(result.machine.id, result.machineKeyBytes, parsed.url, []);
      return {
        tokens: result.tokens,
        machine: result.machine,
        baseUrl: `https://${parsed.host}`,
      };
    } finally {
      client.close();
    }
  }

  function foreground(active: boolean): void {
    isForeground = active;
    manager?.foreground(active);
  }

  async function probeLiveness(timeoutMs?: number): Promise<boolean> {
    if (manager === null) return true;
    return manager.probeLiveness(timeoutMs);
  }

  async function onForeground(): Promise<boolean> {
    foreground(true);
    return probeLiveness(cellularNow() ? 8_000 : undefined);
  }

  function setNetworkKind(kind: NetworkLinkKind): void {
    networkKind = kind;
  }

  function isCellular(): boolean {
    return cellularNow();
  }

  async function networkChanged(kind?: NetworkLinkKind): Promise<boolean> {
    if (kind !== undefined) {
      networkKind = kind;
    }
    await options.relayStore.load();
    const mgr = ensureManager();
    if (mgr === null) return false;
    // Moving onto cellular invalidates direct LAN routes immediately so requests dial relay at t = 0.
    if (cellularNow()) {
      const active = mgr.getActiveRoute();
      if (active?.type === "direct") {
        const next = await mgr.reportDirectFailure(active.route.url);
        return next?.type === "relay";
      }
      return mgr.networkChanged();
    }
    return mgr.networkChanged();
  }

  function getRouteKind(): ActiveRouteKind | null {
    return manager?.getRouteKind() ?? null;
  }

  function isRelayPrimary(): boolean {
    const primaryUrl = options.serverAddress.url;
    if (primaryUrl === null) return false;
    return isRelayHostUrl(primaryUrl, options.relayStore.getState().routes);
  }

  async function reset(): Promise<void> {
    manager?.close();
    manager = null;
    activeManagerKey = null;
    options.onRouteChange?.(null, null);
    await options.relayStore.clear();
  }

  return {
    fetch: transportFetch,
    uploadFile: transportUploadFile,
    refreshRoutes,
    syncRelayUrl,
    pairSealed,
    pairAccount,
    foreground,
    onForeground,
    probeLiveness,
    setNetworkKind,
    isCellular,
    networkChanged,
    getRouteKind,
    isRelayPrimary,
    reset,
  };
}
