import {
  DeviceWsCloseCode,
  getConnectCryptoProvider,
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
  utf8Encode,
  type ActiveRouteKind,
  type CandidateRoute,
  type ProbeFetch,
  type RandomBytes,
  type RouteList,
  type RouteManagerOptions,
  type SealedResponse,
  type WebSocketFactory,
  type WebTransportFactory,
} from "@opensecond/connect";
import {
  CELLULAR_UPLOAD_CHUNK_BYTES,
  CHUNK_UPLOAD_THRESHOLD_BYTES,
  DEFAULT_UPLOAD_CHUNK_BYTES,
  memoryFileSliceSource,
  uploadFileChunked,
  type FileSliceSource,
  type OpenFileSliceSource,
} from "@/api/chunkedUpload";
import { isTimeoutAbort, type Fetch, type UploadFile } from "@/api/fetch";
import type { ServerAddress } from "@/api/server";
import type { DeviceKeyStore } from "./deviceKey";
import { getNativeCryptoBackend } from "./nativeCrypto";
import { getNativeQuicWebTransportFactory } from "./nativeQuic";
import type { NetworkLinkKind } from "./networkMonitor";
import type { RelayStore } from "./relayStore";

/** Minimum UTF-8/raw byte length before JSON/text POST request bodies are zstd-compressed. */
export const ZSTD_REQUEST_MIN_BYTES = 4 * 1024;

export type ZstdRequestCompressor = (data: Uint8Array, level?: number) => Uint8Array | null;

function isCompressibleTextContentType(contentType: string): boolean {
  return /^application\/(?:json|[\w.+-]+\+json)\b/i.test(contentType) || /^text\//i.test(contentType);
}

/**
 * Compresses large JSON/text POST bodies with zstd when a compressor is available and saves bytes.
 * Leaves binary uploads, small bodies, and already-encoded requests untouched.
 */
export function maybeCompressPostRequest(
  init: RequestInit,
  compressor: ZstdRequestCompressor | null,
): { init: RequestInit; compressed: boolean } {
  if (!compressor) return { init, compressed: false };
  const method = (init.method ?? "GET").toUpperCase();
  if (method !== "POST") return { init, compressed: false };

  const headers = new Headers(init.headers);
  if (headers.has("content-encoding")) return { init, compressed: false };

  const contentType = headers.get("content-type") ?? "";
  if (!isCompressibleTextContentType(contentType)) return { init, compressed: false };

  let rawBytes: Uint8Array | null = null;
  if (typeof init.body === "string") {
    rawBytes = utf8Encode(init.body);
  } else if (init.body instanceof Uint8Array) {
    rawBytes = init.body;
  }
  if (rawBytes === null || rawBytes.byteLength <= ZSTD_REQUEST_MIN_BYTES) {
    return { init, compressed: false };
  }

  let compressed: Uint8Array | null;
  try {
    compressed = compressor(rawBytes, 3);
  } catch {
    return { init, compressed: false };
  }
  if (!(compressed instanceof Uint8Array) || compressed.byteLength === 0 || compressed.byteLength >= rawBytes.byteLength) {
    return { init, compressed: false };
  }

  headers.set("Content-Encoding", "zstd");
  headers.delete("Content-Length");
  return {
    init: {
      ...init,
      headers,
      body: new Uint8Array(compressed),
    },
    compressed: true,
  };
}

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
  openFileSliceSource?: OpenFileSliceSource;
  uploadChunkThresholdBytes?: number;
  uploadChunkBytes?: number;
  uploadRetryDelayMs?: (attempt: number) => number;
  deviceKeyStore: DeviceKeyStore;
  relayStore: RelayStore;
  random?: RandomBytes;
  webSocketFactory?: WebSocketFactory;
  /** Optional WebTransport factory override (`null` disables QUIC/WebTransport; omit to probe native QUIC). */
  webTransportFactory?: WebTransportFactory | null;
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
  /** Optional zstd compressor override for large JSON/text POST bodies (`null` disables request compression). */
  compressZstd?: ZstdRequestCompressor | null;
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

interface QuicAwareRouteManagerOptions extends RouteManagerOptions {
  webTransportFactory?: WebTransportFactory | null;
}

/**
 * Extends `RouteManager` so relay sessions receive a `WebTransportFactory` (native QUIC/HTTP/3)
 * and fall back seamlessly to TCP WebSockets when QUIC is unavailable or handshake fails.
 */
class QuicAwareRouteManager extends RouteManager {
  private readonly quicOptions: QuicAwareRouteManagerOptions;
  private readonly quicNow: () => number;
  private readonly quicRandom: RandomBytes;
  private readonly quicRelayClients = new Map<string, SealedSessionClient>();
  private quicMachineId: string | null;
  private quicPinnedKey: Uint8Array | null;
  private quicPinnedStaticKey: Uint8Array | null;

  constructor(options: QuicAwareRouteManagerOptions) {
    super(options);
    this.quicOptions = options;
    this.quicNow = options.now ?? (() => Date.now());
    this.quicRandom = options.random ?? defaultRandomBytes;
    this.quicMachineId = options.machineId ?? null;
    this.quicPinnedKey = options.pinnedKey ? new Uint8Array(options.pinnedKey) : null;
    this.quicPinnedStaticKey = options.pinnedStaticKey ? new Uint8Array(options.pinnedStaticKey) : null;
  }

  override setMachineStaticKey(staticKey: Uint8Array | null): void {
    super.setMachineStaticKey(staticKey);
    this.quicPinnedStaticKey = staticKey ? new Uint8Array(staticKey) : null;
    for (const client of this.quicRelayClients.values()) {
      client.setPinnedStaticKey(staticKey);
    }
  }

  override setMachinePin(machineId: string, publicKey: Uint8Array): void {
    super.setMachinePin(machineId, publicKey);
    const changedMachine = this.quicMachineId !== null && this.quicMachineId !== machineId;
    this.quicMachineId = machineId;
    this.quicPinnedKey = new Uint8Array(publicKey);
    if (changedMachine) {
      this.quicPinnedStaticKey = null;
    }
    for (const client of this.quicRelayClients.values()) {
      client.setPinnedKey(publicKey);
      if (changedMachine) client.setPinnedStaticKey(null);
    }
  }

  override setRelayUrl(relayUrl: string): boolean {
    const changed = super.setRelayUrl(relayUrl);
    const parsed = parseRelayUrl(relayUrl);
    if (!parsed) return changed;
    if (this.quicMachineId && parsed.machineId !== this.quicMachineId) return changed;
    for (const [url, client] of this.quicRelayClients) {
      if (url !== parsed.url) {
        client.close();
        this.quicRelayClients.delete(url);
      }
    }
    return changed;
  }

  override getOrCreateRelayClient(relayUrl: string): SealedSessionClient {
    const parsed = parseRelayUrl(relayUrl);
    const canonical = parsed ? parsed.url : relayUrl;
    const existing = this.quicRelayClients.get(canonical);
    if (existing) return existing;
    if (!this.quicOptions.getStaticKey) {
      throw new Error("Cannot create sealed relay client without getStaticKey");
    }
    const client = new SealedSessionClient({
      relayUrl: canonical,
      getStaticKey: this.quicOptions.getStaticKey,
      pinnedKey: this.quicPinnedKey,
      pinnedStaticKey: this.quicPinnedStaticKey,
      listedVersions: this.known.getSealedVersions(),
      ticketStore: this.quicOptions.ticketStore,
      webSocketFactory: this.quicOptions.webSocketFactory,
      webTransportFactory: this.quicOptions.webTransportFactory,
      now: this.quicNow,
      random: this.quicRandom,
      cryptoProvider: this.quicOptions.cryptoProvider,
      onPinnedKey: (key) => {
        if (!this.quicPinnedKey) {
          this.quicPinnedKey = new Uint8Array(key);
          if (this.quicMachineId) {
            super.setMachinePin(this.quicMachineId, key);
          }
          this.quicOptions.onPinnedKey?.(key);
        }
      },
      onMachineStaticKey: (staticKey, expiresMs) => {
        this.setMachineStaticKey(staticKey);
        this.quicOptions.onMachineStaticKey?.(staticKey, expiresMs);
      },
      onMachineStaticKeyCleared: () => {
        this.setMachineStaticKey(null);
        this.quicOptions.onMachineStaticKeyCleared?.();
      },
      onSignedOut: () => {
        this.quicOptions.onSignedOut?.();
      },
    });
    this.quicRelayClients.set(canonical, client);
    return client;
  }

  override learn(routeList: RouteList): void {
    super.learn(routeList);
    this.quicMachineId = routeList.id;
    if (!this.quicPinnedKey) {
      this.quicPinnedKey = new Uint8Array(routeList.publicKey);
    }
    for (const client of this.quicRelayClients.values()) {
      client.setListedVersions(routeList.sealed);
    }
  }

  override close(): void {
    super.close();
    for (const client of this.quicRelayClients.values()) {
      client.close();
    }
    this.quicRelayClients.clear();
  }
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
  const zstdUnsupportedOrigins = new Set<string>();
  const chunkedUnsupportedOrigins = new Set<string>();
  let manager: RouteManager | null = null;
  let activeManagerKey: string | null = null;
  let lastRelayLookupAt = 0;
  let isForeground = false;
  let networkKind: NetworkLinkKind = "unknown";

  const cellularNow = (): boolean => networkKind === "cellular" || Boolean(options.isCellular?.());
  const resolveZstdCompressor = (): ZstdRequestCompressor | null => {
    if (options.compressZstd !== undefined) return options.compressZstd;
    const provider = getConnectCryptoProvider();
    if (provider?.compressZstd) return provider.compressZstd;
    const backend = getNativeCryptoBackend();
    return backend.supportsNativeZstd ? (data, level) => backend.compressZstd(data, level) : null;
  };
  const resolveWebTransportFactory = (): WebTransportFactory | null =>
    options.webTransportFactory !== undefined ? options.webTransportFactory : getNativeQuicWebTransportFactory();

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

    manager = new QuicAwareRouteManager({
      machineId: state.machineId,
      pinnedKey: options.relayStore.getPinnedKeyBytes(),
      pinnedStaticKey: options.relayStore.getPinnedStaticKey(now(), state.machineId),
      initialSealedVersions: state.sealed.length > 0 ? state.sealed : null,
      initialRoutes,
      explicitDirectUrls: primaryIsRelayHost ? [] : [primaryUrl],
      probeFetch,
      getStaticKey: () => options.deviceKeyStore.getStaticKey(),
      ticketStore: options.relayStore.getTicketStore(),
      webSocketFactory: options.webSocketFactory,
      webTransportFactory: resolveWebTransportFactory(),
      now,
      random,
      directHeadStartMs: cellularNow() ? 0 : options.directHeadStartMs,
      probeTimeoutMs: options.probeTimeoutMs,
      moveBackPollMs: options.moveBackPollMs,
      onMachineStaticKey: (staticKey, expiresMs) => {
        void options.relayStore
          .saveMachineStaticKey(staticKey, expiresMs, state.machineId)
          .catch((err) => options.log?.("connect: saveMachineStaticKey", err));
      },
      onMachineStaticKeyCleared: () => {
        void options.relayStore.clearMachineStaticKey(state.machineId).catch((err) => options.log?.("connect: clearMachineStaticKey", err));
      },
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
          const hasRtt = route.session.getRttStats().sampleCount > 0;
          void route.session.probeLiveness(hasRtt ? undefined : cellularNow() ? 8_000 : undefined).catch(() => {});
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

    const sendRequest = async (reqInit: RequestInit): Promise<Response> => {
      const mgr = ensureManager();
      if (mgr === null) {
        return options.nativeFetch(url, reqInit);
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
        return options.nativeFetch(url, reqInit);
      }

      if (route.type === "direct") {
        try {
          return await options.nativeFetch(rewriteOrigin(url, route.route.url), reqInit);
        } catch (err) {
          if (reqInit.signal?.aborted) {
            if (isTimeoutAbort(reqInit.signal)) {
              void mgr.reportDirectFailure(route.route.url).catch(() => {});
            }
            throw err;
          }
          const fallback = await mgr.reportDirectFailure(route.route.url);
          if (fallback?.type === "relay") {
            return await executeOverRelayWithRedirect(mgr, fallback, url, reqInit);
          }
          throw err;
        }
      }

      return await executeOverRelayWithRedirect(mgr, route, url, reqInit);
    };

    const origin = originOf(url);
    const prepared =
      origin !== null && !zstdUnsupportedOrigins.has(origin)
        ? maybeCompressPostRequest(init, resolveZstdCompressor())
        : { init, compressed: false };
    const response = await sendRequest(prepared.init);
    if (prepared.compressed && response.status === 415 && origin !== null) {
      zstdUnsupportedOrigins.add(origin);
      return await sendRequest(init);
    }
    return response;
  };

  const transportUploadFile: UploadFile = async (fileUri, url, init) => {
    await options.relayStore.load();
    if (!isPrimaryServerUrl(url)) {
      return options.nativeUploadFile(fileUri, url, init);
    }

    const origin = originOf(url);
    const parsedUrl = new URL(url);
    const canChunk =
      parsedUrl.pathname === "/api/uploads" &&
      !init.skipChunked &&
      origin !== null &&
      !chunkedUnsupportedOrigins.has(origin) &&
      (options.openFileSliceSource !== undefined || options.readFileBytes !== undefined);

    let cachedBytes: Uint8Array | null = null;
    if (canChunk) {
      let source: FileSliceSource | null = null;
      if (options.openFileSliceSource) {
        source = await options.openFileSliceSource(fileUri);
      } else if (options.readFileBytes) {
        cachedBytes = await options.readFileBytes(fileUri);
        source = memoryFileSliceSource(cachedBytes);
      }
      const threshold = options.uploadChunkThresholdBytes ?? CHUNK_UPLOAD_THRESHOLD_BYTES;
      if (source !== null && source.size > threshold) {
        const name = parsedUrl.searchParams.get("name") || "file";
        const chunkBytes =
          options.uploadChunkBytes ??
          (cellularNow() || getRouteKind() === "relay" ? CELLULAR_UPLOAD_CHUNK_BYTES : DEFAULT_UPLOAD_CHUNK_BYTES);
        const outcome = await uploadFileChunked({
          source,
          name,
          chunkBytes,
          signal: init.signal,
          onProgress: init.onProgress,
          retryDelayMs: options.uploadRetryDelayMs,
          sendChunk: ({ uploadId, name: chunkName, offset, complete, body, signal }) => {
            const qs = new URLSearchParams();
            if (uploadId) qs.set("uploadId", uploadId);
            qs.set("name", chunkName);
            qs.set("offset", String(offset));
            qs.set("complete", complete ? "true" : "false");
            const headers = new Headers(init.headers);
            headers.set("Content-Type", "application/octet-stream");
            return transportFetch(`${parsedUrl.origin}/api/uploads/chunks?${qs.toString()}`, {
              method: "POST",
              headers,
              body,
              signal,
            });
          },
          getStatus: (uploadId, signal) =>
            transportFetch(`${parsedUrl.origin}/api/uploads/chunks/${encodeURIComponent(uploadId)}`, {
              method: "GET",
              headers: init.headers,
              signal,
            }),
        });
        if (outcome.kind === "uploaded") {
          return outcome.response;
        }
        chunkedUnsupportedOrigins.add(origin);
      } else {
        await source?.close?.();
      }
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
      if (!options.readFileBytes && cachedBytes === null) {
        throw new Error("Sealed file upload reader is not configured");
      }
      const bytes = cachedBytes ?? (await options.readFileBytes!(fileUri));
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
      webTransportFactory: resolveWebTransportFactory(),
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
      if (result.machineStaticKey && result.machineStaticExpiresMs != null) {
        await options.relayStore.saveMachineStaticKey(result.machineStaticKey, result.machineStaticExpiresMs, result.machine.id);
      }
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
      webTransportFactory: resolveWebTransportFactory(),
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
      if (result.machineStaticKey && result.machineStaticExpiresMs != null) {
        await options.relayStore.saveMachineStaticKey(result.machineStaticKey, result.machineStaticExpiresMs, result.machine.id);
      }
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
    const active = manager?.getActiveRoute();
    const hasRtt = active?.type === "relay" && active.session.getRttStats().sampleCount > 0;
    return probeLiveness(hasRtt ? undefined : cellularNow() ? 8_000 : undefined);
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
    zstdUnsupportedOrigins.clear();
    chunkedUnsupportedOrigins.clear();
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
