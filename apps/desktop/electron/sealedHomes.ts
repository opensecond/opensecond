import {
  classifyServerFailure,
  createDeviceKeyStore,
  createRelayStore,
  defaultRandomBytes,
  encodeBase64Url,
  decodeBase64Url,
  isRelayRoute,
  machineIdOf,
  parseRelayUrl,
  parseRouteList,
  resolveMachineRelayUrl,
  RouteManager,
  SealedSessionClient,
  type ActiveRoute,
  type DeviceKeyStore,
  type KeyValueStorage,
  type ProbeFetch,
  type RandomBytes,
  type RelayStore,
  type SealedResponse,
  type WebSocketFactory,
} from "@opensecond/connect";
import type { AccountLinkedMachine, HomePairRequest as AppHomePairRequest, SessionTokens } from "../src/shared/ipc.ts";
import { sealedHomeUrl } from "../src/shared/sealedHome.ts";

/**
 * The Homes this computer reaches over their sealed relay: pairing with one by its code (CPace over the encrypted
 * session) or, for a Home of the signed-in account, on the account with no code, and carrying the app's requests to it on the best route, a direct one when it answers (a LAN or private mesh
 * address the Home lists) and its encrypted relay otherwise. Built as its own chunk (`dist/main/sealed-homes.cjs`), which
 * the main process loads the first time the app opens a sealed Home.
 */

export interface SealedHomesOptions {
  /** This computer's encrypted vault: its device key, and each Home's key pin, routes and relay tickets. */
  storage: KeyValueStorage;
  /** Plain fetch for direct routes and their probes. */
  fetchImpl?: typeof fetch;
  webSocketFactory?: WebSocketFactory;
  random?: RandomBytes;
  now?: () => number;
  directHeadStartMs?: number;
  probeTimeoutMs?: number;
  /** How often a Home's route list is read again from `/api/connect` while the app uses it. */
  learnEveryMs?: number;
  /** Optional Directory lookup used to discover a Home's updated regional gateway URL after a relay failure. */
  resolveRelayUrl?: (machineId: string) => Promise<string | null>;
}

export interface HomePairRequest {
  /** The Home's sealed relay address, `wss://<relay>/v1/sealed/<machine id>`. */
  relayUrl: string;
  code: string;
  /** Direct addresses to try before the relay, when known. */
  directUrls?: readonly string[];
  name: string;
  model: string;
}

/** Pairing with a Home of the account, with no code (`POST /api/auth/pair/sealed/account`, no runner). */
export interface HomeAccountPairRequest {
  /** The Home's sealed relay address, as the account's directory lists it. */
  relayUrl: string;
  /** The Home's machine id and public key (base64url), as the directory lists them: the session must prove them. */
  machineId: string;
  publicKey: string;
  /** A fresh account token: sent to the Home only inside the sealed session, never kept. */
  accountToken: string;
  name: string;
  model: string;
}

export interface HomePairResult {
  machineId: string;
  /** The Home's sign-in answer: `access`, `refresh`, `device`, `expires`. */
  tokens: Record<string, unknown>;
}

export interface HomeRequest {
  method: string;
  /** Path and query, as `/api/state?room=1`. */
  path: string;
  headers: readonly [string, string][];
  body: Uint8Array | null;
  signal?: AbortSignal;
}

interface HomeEntry {
  store: RelayStore;
  manager: RouteManager | null;
  learnedAt: number;
}

const INSTALL_KEY = "connect.install.v1";
const homeKey = (machineId: string) => `connect.home.${machineId}.v1`;
const DEFAULT_LEARN_EVERY_MS = 10 * 60_000;
const RELAY_LOOKUP_COOLDOWN_MS = 15_000;

// Headers that belong to one hop, or say where the request came from inside the app: never sent on to the Home.
const DROPPED_REQUEST_HEADERS = new Set(["host", "origin", "referer", "connection", "keep-alive", "transfer-encoding", "content-length"]);
// A sealed answer is already unchunked and unzipped: these would describe bytes the app never gets.
const DROPPED_RESPONSE_HEADERS = new Set(["content-encoding", "content-length", "transfer-encoding", "connection", "keep-alive"]);
const NULL_BODY_STATUSES = new Set([101, 204, 205, 304]);

/** The headers every answer to the app window carries: it loads from `file://`, so each Home answer is cross-origin. */
export const HOME_CORS_HEADERS: readonly [string, string][] = [
  ["access-control-allow-origin", "*"],
  ["access-control-allow-methods", "GET, POST, PUT, PATCH, DELETE, OPTIONS"],
  ["access-control-allow-headers", "Content-Type, Authorization, Accept, Cache-Control, Last-Event-ID, If-None-Match"],
  ["access-control-expose-headers", "Content-Type, Content-Disposition, ETag"],
  ["access-control-max-age", "600"],
];

/** The session a Home's sealed pairing answer gives, at the Home's `opensecond-home://` address. */
export function sealedPairSession(machineId: string, tokens: Record<string, unknown>, now: Date = new Date()): SessionTokens {
  const access = tokens.access;
  if (typeof access !== "string" || !access) {
    throw new Error(typeof tokens.error === "string" && tokens.error ? tokens.error : "Pairing did not return a sign-in.");
  }
  return {
    serverUrl: sealedHomeUrl(machineId),
    accessToken: access,
    ...(typeof tokens.refresh === "string" ? { refreshToken: tokens.refresh } : {}),
    ...(typeof tokens.device === "number" ? { deviceId: tokens.device } : {}),
    ...(typeof tokens.expires === "string" ? { expires: tokens.expires } : {}),
    machineId,
    pairedAt: now.toISOString(),
  };
}

function isDirectUrl(url: string): boolean {
  return url.startsWith("http://") || url.startsWith("https://");
}

/** Answers the app window with `status`, `headers` and `body`, minus the headers a sealed answer no longer matches. */
export function homeResponse(
  status: number,
  statusText: string,
  headers: Iterable<[string, string]>,
  body: ReadableStream<Uint8Array> | null,
): Response {
  const out = new Headers();
  for (const [name, value] of headers) {
    const lower = name.toLowerCase();
    if (DROPPED_RESPONSE_HEADERS.has(lower) || lower.startsWith("access-control-")) continue;
    out.append(name, value);
  }
  for (const [name, value] of HOME_CORS_HEADERS) out.set(name, value);
  return new Response(NULL_BODY_STATUSES.has(status) ? null : body, { status, statusText, headers: out });
}

function jsonError(status: number, message: string, code?: string): Response {
  return homeResponse(
    status,
    "",
    [["content-type", "application/json"]],
    new Blob([JSON.stringify({ ok: false, error: message, ...(code ? { code } : {}) })]).stream(),
  );
}

/** One request's own abort: the app's (it stopped reading), or the end of the body. */
function linkedAbort(outer: AbortSignal | undefined): AbortController {
  const controller = new AbortController();
  if (outer?.aborted) controller.abort();
  else outer?.addEventListener("abort", () => controller.abort(), { once: true });
  return controller;
}

export class SealedHomes {
  readonly deviceKeys: DeviceKeyStore;
  private readonly options: SealedHomesOptions;
  private readonly fetchImpl: typeof fetch;
  private readonly random: RandomBytes;
  private readonly now: () => number;
  private readonly homes = new Map<string, HomeEntry>();
  private readonly lastRelayLookupAt = new Map<string, number>();
  private readonly probeFetch: ProbeFetch;

  constructor(options: SealedHomesOptions) {
    this.options = options;
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch.bind(globalThis);
    this.random = options.random ?? defaultRandomBytes;
    this.now = options.now ?? (() => Date.now());
    this.deviceKeys = createDeviceKeyStore(options.storage, this.random, this.now);
    this.probeFetch = async (url, init) => {
      const res = await this.fetchImpl(url, { method: "GET", ...(init?.signal ? { signal: init.signal } : {}) });
      return { ok: res.ok, status: res.status, json: () => res.json() };
    };
  }

  private entry(machineId: string): HomeEntry {
    let entry = this.homes.get(machineId);
    if (!entry) {
      entry = { store: createRelayStore(this.options.storage, homeKey(machineId)), manager: null, learnedAt: 0 };
      this.homes.set(machineId, entry);
    }
    return entry;
  }

  private dropManager(machineId: string): void {
    const entry = this.homes.get(machineId);
    entry?.manager?.close();
    if (entry) entry.manager = null;
  }

  /** This computer's install id, sent when it pairs, so a Home sees one device per install. */
  private async installId(): Promise<string> {
    const saved = await this.options.storage.getItem(INSTALL_KEY);
    if (saved) return saved;
    const created = encodeBase64Url(this.random(16));
    await this.options.storage.setItem(INSTALL_KEY, created);
    return created;
  }

  /** Pairs as this desktop app with the app's request, and gives the session to keep. */
  async pairSession(request: AppHomePairRequest): Promise<SessionTokens> {
    const directUrls = Array.isArray(request.directUrls) ? request.directUrls.filter((u) => typeof u === "string") : [];
    const result = await this.pair({
      relayUrl: request.relayUrl,
      code: request.code,
      directUrls,
      name: "OpenSecond Desktop",
      model: "desktop",
    });
    return sealedPairSession(result.machineId, result.tokens, new Date(this.now()));
  }

  /** Pairs as this desktop app's chats with the account's `home`, with no code, and gives the session to keep. */
  async pairAccountSession(home: AccountLinkedMachine, accountToken: string): Promise<SessionTokens> {
    const result = await this.pairWithAccount({
      relayUrl: resolveMachineRelayUrl(home),
      machineId: home.id,
      publicKey: home.publicKey,
      accountToken,
      name: "OpenSecond Desktop",
      model: "desktop",
    });
    return sealedPairSession(result.machineId, result.tokens, new Date(this.now()));
  }

  /** Updates a paired Home's stored and active relay route when the directory reports a new regional gateway. */
  async syncMachineRelay(home: AccountLinkedMachine): Promise<boolean> {
    const preferred = resolveMachineRelayUrl(home);
    if (!preferred || !(await this.isPaired(home.id))) return false;
    const entry = this.entry(home.id);
    const changed = await entry.store.setRelayUrl(preferred);
    const switched = entry.manager?.setRelayUrl(preferred) ?? false;
    return changed || switched;
  }

  private async maybeRefreshRelayUrl(machineId: string, manager: RouteManager): Promise<string | null> {
    if (!this.options.resolveRelayUrl) return null;
    const nowMs = this.now();
    const last = this.lastRelayLookupAt.get(machineId) ?? 0;
    if (last > 0 && nowMs - last < RELAY_LOOKUP_COOLDOWN_MS) return null;
    this.lastRelayLookupAt.set(machineId, nowMs);
    const nextUrl = await this.options.resolveRelayUrl(machineId).catch(() => null);
    if (!nextUrl) return null;
    const entry = this.entry(machineId);
    const changed = await entry.store.setRelayUrl(nextUrl);
    if (!changed) return null;
    manager.setRelayUrl(nextUrl);
    return nextUrl;
  }

  /**
   * Pairs with a Home of the account through its relay, with no code: the session is pinned to the key the directory
   * lists, so only that Home can answer, and the Home checks the account token with the directory. A refusal throws the
   * connect layer's `AccountPairError`, with the Home's status.
   */
  async pairWithAccount(request: HomeAccountPairRequest): Promise<HomePairResult> {
    const parsed = parseRelayUrl(request.relayUrl.trim());
    if (!parsed || parsed.machineId !== request.machineId) throw new Error("This Home's relay address isn't valid.");
    const key = decodeBase64Url(request.publicKey, 32);
    if (!key.ok || machineIdOf(key.bytes) !== request.machineId) throw new Error("Your account's key for this Home doesn't match it.");
    const entry = this.entry(parsed.machineId);
    await entry.store.load();
    const client = new SealedSessionClient({
      relayUrl: parsed.url,
      getStaticKey: () => this.deviceKeys.getStaticKey(),
      pinnedKey: key.bytes,
      ticketStore: entry.store.getTicketStore(),
      ...(this.options.webSocketFactory ? { webSocketFactory: this.options.webSocketFactory } : {}),
      now: this.now,
      random: this.random,
    });
    try {
      const result = await client.pairWithAccount({
        accountToken: request.accountToken,
        install: await this.installId(),
        name: request.name,
        model: request.model,
      });
      await entry.store.saveRelayPin(result.machine.id, result.machineKeyBytes, parsed.url, []);
      this.dropManager(parsed.machineId);
      return { machineId: result.machine.id, tokens: result.tokens };
    } finally {
      client.close();
    }
  }

  /** Whether this computer holds a key pin and routes for `machineId`. */
  async isPaired(machineId: string): Promise<boolean> {
    const state = await this.entry(machineId).store.load();
    return state.machineId === machineId && state.pinnedKeyB64 !== null && state.routes.length > 0;
  }

  /** Pairs with the Home at `relayUrl` by its code, over a fresh sealed session, and keeps its pin and routes. */
  async pair(request: HomePairRequest): Promise<HomePairResult> {
    const parsed = parseRelayUrl(request.relayUrl.trim());
    if (!parsed) throw new Error("This Home's relay address isn't valid.");
    if (!request.code.trim()) throw new Error("Enter the pairing code shown on your Home.");
    const entry = this.entry(parsed.machineId);
    await entry.store.load();
    const client = new SealedSessionClient({
      relayUrl: parsed.url,
      getStaticKey: () => this.deviceKeys.getStaticKey(),
      ticketStore: entry.store.getTicketStore(),
      ...(this.options.webSocketFactory ? { webSocketFactory: this.options.webSocketFactory } : {}),
      now: this.now,
      random: this.random,
    });
    try {
      const result = await client.pair({
        code: request.code.trim(),
        install: await this.installId(),
        name: request.name,
        model: request.model,
      });
      const directUrls = (request.directUrls ?? []).filter(isDirectUrl);
      await entry.store.saveRelayPin(result.machine.id, result.machineKeyBytes, parsed.url, directUrls);
      this.dropManager(parsed.machineId);
      return { machineId: result.machine.id, tokens: result.tokens };
    } finally {
      client.close();
    }
  }

  private async manager(machineId: string): Promise<RouteManager | null> {
    const entry = this.entry(machineId);
    if (entry.manager) return entry.manager;
    if (!(await this.isPaired(machineId))) return null;
    const state = entry.store.getState();
    const manager = new RouteManager({
      machineId,
      pinnedKey: entry.store.getPinnedKeyBytes(),
      initialRoutes: state.routes,
      explicitDirectUrls: state.routes.filter((r) => r.explicit && !isRelayRoute(r)).map((r) => r.url),
      probeFetch: this.probeFetch,
      getStaticKey: () => this.deviceKeys.getStaticKey(),
      ticketStore: entry.store.getTicketStore(),
      ...(this.options.webSocketFactory ? { webSocketFactory: this.options.webSocketFactory } : {}),
      now: this.now,
      random: this.random,
      ...(this.options.directHeadStartMs !== undefined ? { directHeadStartMs: this.options.directHeadStartMs } : {}),
      ...(this.options.probeTimeoutMs !== undefined ? { probeTimeoutMs: this.options.probeTimeoutMs } : {}),
    });
    // The app is in front while it runs: on the relay, keep checking whether a direct route answers again.
    manager.foreground(true);
    entry.manager = manager;
    return manager;
  }

  /** The kind of route a Home's requests take now, once one was chosen. */
  routeKind(machineId: string): "direct" | "relay" | null {
    return this.homes.get(machineId)?.manager?.getRouteKind() ?? null;
  }

  /** Carries one request to the Home on its best route; when a direct route fails mid-way, it moves to the relay. */
  async request(machineId: string, request: HomeRequest): Promise<Response> {
    const manager = await this.manager(machineId);
    if (!manager) return jsonError(503, "This computer isn't paired with that Home yet.");
    let route = await manager.resolveRoute();
    if (!route) {
      const moved = await this.maybeRefreshRelayUrl(machineId, manager);
      if (moved) route = await manager.resolveRoute();
    }
    if (!route) {
      const kind = classifyServerFailure(manager.getLastResolveError());
      if (kind === "home_offline") return jsonError(503, "Home computer is offline.", "home_offline");
      if (kind === "timeout") return jsonError(504, "Connection timed out.", "timeout");
      return jsonError(502, "Can't reach this Home right now.", "transport_error");
    }
    const res = await this.send(machineId, manager, route, request);
    this.maybeLearn(machineId, manager, request);
    return res;
  }

  private async send(machineId: string, manager: RouteManager, route: ActiveRoute, request: HomeRequest): Promise<Response> {
    if (route.type === "relay") return this.overRelay(machineId, manager, route, request, true);
    try {
      return await this.direct(route.route.url, request);
    } catch (err) {
      if (request.signal?.aborted) throw err;
      const fallback = await manager.reportDirectFailure(route.route.url);
      if (fallback?.type === "relay") return this.overRelay(machineId, manager, fallback, request, true);
      if (fallback?.type === "direct") return this.direct(fallback.route.url, request);
      throw err;
    }
  }

  private async direct(baseUrl: string, request: HomeRequest): Promise<Response> {
    const res = await this.fetchImpl(`${baseUrl.replace(/\/+$/, "")}${request.path}`, {
      method: request.method,
      headers: [...request.headers],
      ...(request.body ? { body: request.body } : {}),
      ...(request.signal ? { signal: request.signal } : {}),
    });
    return homeResponse(res.status, res.statusText, res.headers.entries(), res.body);
  }

  private async overRelay(
    machineId: string,
    manager: RouteManager,
    route: Extract<ActiveRoute, { type: "relay" }>,
    request: HomeRequest,
    allowRedirectRetry: boolean,
  ): Promise<Response> {
    const abort = linkedAbort(request.signal);
    let res: SealedResponse;
    try {
      res = await route.session.fetch(request.path, {
        method: request.method,
        headers: request.headers,
        body: request.body,
        signal: abort.signal,
      });
    } catch (err) {
      if (!abort.signal.aborted) {
        manager.reportRelayFailure(route.route.url);
        if (allowRedirectRetry) {
          const moved = await this.maybeRefreshRelayUrl(machineId, manager);
          if (moved) {
            const retried = await manager.resolveRoute();
            if (retried?.type === "relay") {
              return this.overRelay(machineId, manager, retried, request, false);
            }
          }
        }
      }
      throw err;
    }
    const chunks = res.asyncIterable()[Symbol.asyncIterator]();
    const body = new ReadableStream<Uint8Array>({
      async pull(controller) {
        try {
          const step = await chunks.next();
          if (step.done) controller.close();
          else controller.enqueue(step.value);
        } catch (err) {
          controller.error(err);
        }
      },
      // The app stopped reading (an event stream it left): reset the stream so the Home stops sending.
      cancel() {
        abort.abort();
      },
    });
    return homeResponse(res.status, res.statusText, res.headers.entries(), body);
  }

  /** Reads the Home's route list again now and then, on a request that carries the app's sign-in. */
  private maybeLearn(machineId: string, manager: RouteManager, request: HomeRequest): void {
    const entry = this.homes.get(machineId);
    const nowMs = this.now();
    if (!entry || nowMs - entry.learnedAt < (this.options.learnEveryMs ?? DEFAULT_LEARN_EVERY_MS)) return;
    const auth = request.headers.find(([name]) => name.toLowerCase() === "authorization");
    if (!auth || request.path.startsWith("/api/connect")) return;
    entry.learnedAt = nowMs;
    (async () => {
      const route = await manager.resolveRoute();
      if (!route) return;
      const res = await this.send(machineId, manager, route, {
        method: "GET",
        path: "/api/connect",
        headers: [auth, ["accept", "application/json"]],
        body: null,
      });
      if (!res.ok) return;
      const list = parseRouteList(await res.json());
      if (!list || list.id !== machineId) return;
      const explicit = entry.store
        .getState()
        .routes.filter((r) => r.explicit)
        .map((r) => r.url);
      await entry.store.saveRouteList(list, explicit);
      manager.learn(list);
    })().catch(() => {
      // A Home that can't list its routes keeps the ones this computer knows.
    });
  }

  close(): void {
    for (const entry of this.homes.values()) entry.manager?.close();
    this.homes.clear();
  }
}

/** Serves one app-window request for `opensecond-home://<machine id>/<path>` from `homes`. */
export async function handleHomeRequest(homes: SealedHomes, request: Request): Promise<Response> {
  if (request.method === "OPTIONS") return homeResponse(204, "No Content", [], null);
  let url: URL;
  try {
    url = new URL(request.url);
  } catch {
    return jsonError(400, "Bad Home address.");
  }
  const machineId = url.hostname.toLowerCase();
  if (!/^[a-z2-7]{32}$/.test(machineId)) return jsonError(400, "Bad Home address.");
  const headers: [string, string][] = [];
  request.headers.forEach((value, name) => {
    const lower = name.toLowerCase();
    if (!DROPPED_REQUEST_HEADERS.has(lower) && !lower.startsWith("sec-")) headers.push([name, value]);
  });
  const hasBody = request.method !== "GET" && request.method !== "HEAD";
  const bytes = hasBody ? new Uint8Array(await request.arrayBuffer()) : null;
  try {
    return await homes.request(machineId, {
      method: request.method,
      path: `${url.pathname || "/"}${url.search}`,
      headers,
      body: bytes && bytes.length > 0 ? bytes : null,
      ...(request.signal ? { signal: request.signal } : {}),
    });
  } catch (err) {
    const kind = classifyServerFailure(err);
    if (kind === "home_offline") return jsonError(503, "Home computer is offline.", "home_offline");
    if (kind === "timeout") {
      return jsonError(504, err instanceof Error ? err.message : "Connection timed out.", "timeout");
    }
    return jsonError(502, err instanceof Error ? err.message : "Can't reach this Home right now.", "transport_error");
  }
}
