import { concatBytes, type RandomBytes, defaultRandomBytes } from "../bytes";
import type { ConnectCryptoProvider } from "../cryptoProvider";
import { decodeBase64Url, encodeBase64Url } from "../encoding";
import { parseRelayUrl } from "../hosts";
import {
  acceptingGzip,
  encodeHttp1Request,
  executeHttp1OverStream,
  type HeaderInit,
  type Http1ExecuteOptions,
  readHttp1ResponseFromStream,
  SealedHeaders,
  SealedResponse,
} from "../http1";
import {
  ADAPTIVE_PONG_TIMEOUT_MIN_MS,
  ADAPTIVE_TIMEOUT_MAX_MS,
  ADAPTIVE_TIMEOUT_MIN_MS,
  computeAdaptiveTimeoutMs,
  RttEstimator,
  type RttSnapshot,
} from "../rtt";
import { checkMachine } from "../machineId";
import { type StaticKeyHandle } from "../signature";
import { DevicePairing, WrongCodeError } from "../sealed/pairing";
import { afterRefusal, offerSealedVersionForMode, SEALED_SPEAKS, SEALED_VERSION_IK, SEALED_VERSION_XX } from "../sealed/preamble";
import { DeviceSession, DeviceSessionError, EARLY_DATA_MAX } from "../sealed/device";
import { CloseCode, type RelayTicket, verifyRelayTicket } from "../sealed/record";
import { isSafe0RttRequest } from "../sealed/replay";
import { YamuxSession, YamuxStream } from "../yamux";
import { classifyCloseForReconnect, DeviceWsCloseCode, encodeTicketControl, parseDeviceControl, RELAY_MAX_WRITE } from "./protocol";
import { isWebTransportAvailable, toWebTransportUrl, type WebTransportFactory, WebTransportRelaySession } from "./webtransport";

export const DEFAULT_KEEPALIVE_MS = 25_000;
export const DEFAULT_PONG_TIMEOUT_MS = 12_000;
export const DEFAULT_LIVENESS_PROBE_TIMEOUT_MS = 6_000;
export const DEFAULT_REKEY_TICK_MS = 60_000;
export const DEFAULT_SESSION_LIFETIME_MS = 23 * 3_600_000;

function abortErrorFromSignal(signal?: AbortSignal): Error {
  const reason: unknown = signal?.reason;
  if (reason instanceof Error) return reason;
  const err = new Error(typeof reason === "string" && reason ? reason : "Request aborted");
  err.name = "AbortError";
  return err;
}

export interface WebSocketCloseEventLike {
  code: number;
  reason?: string;
}

export interface WebSocketMessageEventLike {
  data: string | Uint8Array | ArrayBuffer;
}

/** Minimal WebSocket contract compatible with browser, React Native, Node 22, and test doubles. */
export interface WebSocketLike {
  binaryType: string;
  readonly readyState: number;
  onopen: ((ev: unknown) => void) | null;
  onmessage: ((ev: WebSocketMessageEventLike) => void) | null;
  onerror: ((ev: unknown) => void) | null;
  onclose: ((ev: WebSocketCloseEventLike) => void) | null;
  send(data: string | Uint8Array | ArrayBuffer): void;
  close(code?: number, reason?: string): void;
}

export type WebSocketFactory = (url: string) => WebSocketLike;

export function defaultWebSocketFactory(url: string): WebSocketLike {
  const Ws = (globalThis as { WebSocket?: new (u: string) => WebSocketLike }).WebSocket;
  if (typeof Ws !== "function") {
    throw new Error("globalThis.WebSocket is unavailable; pass webSocketFactory explicitly");
  }
  const ws = new Ws(url);
  ws.binaryType = "arraybuffer";
  return ws;
}

/** Persists per-(machineId, relayDomain) relay reconnect tickets. */
export interface TicketStore {
  get(machineId: string, relayDomain: string, nowMs: number): Promise<RelayTicket | null> | RelayTicket | null;
  set(machineId: string, relayDomain: string, ticket: RelayTicket): Promise<void> | void;
  clear(machineId: string, relayDomain: string): Promise<void> | void;
}

export class MemoryTicketStore implements TicketStore {
  private readonly map = new Map<string, RelayTicket>();

  private key(machineId: string, relayDomain: string): string {
    return `${machineId}@${relayDomain}`;
  }

  get(machineId: string, relayDomain: string, nowMs: number): RelayTicket | null {
    const k = this.key(machineId, relayDomain);
    const ticket = this.map.get(k);
    if (!ticket || ticket.expires <= nowMs) {
      if (ticket) this.map.delete(k);
      return null;
    }
    return ticket;
  }

  set(machineId: string, relayDomain: string, ticket: RelayTicket): void {
    this.map.set(this.key(machineId, relayDomain), ticket);
  }

  clear(machineId: string, relayDomain: string): void {
    this.map.delete(this.key(machineId, relayDomain));
  }
}

export interface SealedClientConfig {
  /** `wss://<relay-domain>/v1/sealed/<machine-id>` or `https://...` relay URL. */
  relayUrl: string;
  /** Provides a valid signed device static key (may rotate every 24 hours). */
  getStaticKey: () => Promise<StaticKeyHandle> | StaticKeyHandle;
  /** Pinned machine Ed25519 public key once paired (`null` during unpinned first pairing). */
  pinnedKey?: Uint8Array | null;
  /** Pinned machine X25519 static public key from a verified session, enabling `Noise_IK` 0-RTT. */
  pinnedStaticKey?: Uint8Array | null;
  /** Versions listed in `RouteList.sealed` if learned from `/api/connect`. */
  listedVersions?: number[] | null;
  /** Ticket store for zero-auth relay admission on subsequent connects. */
  ticketStore?: TicketStore;
  /** Optional WebSocket factory for custom runtimes/tests. */
  webSocketFactory?: WebSocketFactory;
  /** Optional WebTransport factory (`null` disables WebTransport; omit to use `globalThis.WebTransport`). */
  webTransportFactory?: WebTransportFactory | null;
  /** Prefer HTTP/3 WebTransport when available, automatically degrading to WebSocket (default `true`). */
  preferWebTransport?: boolean;
  /** Cooldown after a WebTransport connection failure before trying WebTransport again. */
  webTransportCooldownMs?: number;
  /** Optional clock in ms (defaults to `Date.now`). */
  now?: () => number;
  /** Optional CSPRNG for ephemeral keys and pings. */
  random?: RandomBytes;
  /** Optional float `[0, 1)` RNG for drain jitter scheduling. */
  randomFloat?: () => number;
  /** Optional crypto/decompression provider override (`null` forces pure-JS defaults). */
  cryptoProvider?: ConnectCryptoProvider | null;
  keepaliveMs?: number;
  pongTimeoutMs?: number;
  lifetimeMs?: number;
  onPinnedKey?: (publicKey: Uint8Array) => void;
  onMachineStaticKey?: (staticKey: Uint8Array, expiresMs: number) => void;
  onMachineStaticKeyCleared?: () => void;
  onTransportKind?: (kind: "webtransport" | "websocket") => void;
  onTicket?: (ticket: RelayTicket) => void;
  onSignedOut?: () => void;
  onStatusChange?: (connected: boolean) => void;
}

export interface SealedPairOptions {
  code: string;
  install: string;
  name: string;
  model: string;
}

export interface SealedPairResult {
  tokens: Record<string, unknown>;
  machine: { id: string; publicKey: string };
  machineKeyBytes: Uint8Array;
  machineStaticKey?: Uint8Array | null;
  machineStaticExpiresMs?: number | null;
  ticket: RelayTicket | null;
}

/** `POST /api/auth/pair/sealed/account` for a client: no code, and no runner. */
export interface SealedAccountPairOptions {
  /** A fresh account token for the directory; sent only inside the sealed session, never kept. */
  accountToken: string;
  install: string;
  name: string;
  model: string;
}

/** The sealed account path a client pairs on. */
export const PAIR_ACCOUNT_PATH = "/api/auth/pair/sealed/account";

/**
 * A Home's refusal of an account pairing, with its HTTP status: 401 sign in to the account again, 403 this Home isn't the
 * account's (or, on an older Home, it wants a code), 404 this Home isn't linked to an account, 503 try again later.
 */
export class AccountPairError extends Error {
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = "AccountPairError";
    this.status = status;
  }

  /** The Home can't take this client on its account (another account's, unlinked, or older): pair with a code instead. */
  get wantsCode(): boolean {
    return this.status === 403 || this.status === 404;
  }
}

class ActiveRelayLink {
  readonly ws: WebSocketLike;
  readonly device: DeviceSession;
  readonly yamux: YamuxSession;
  readonly version: number;
  readonly openedAtMs: number;
  lastPongAtMs: number;
  handshakeSentAtMs: number | null = null;
  handshakeRttRecorded = false;
  earlyReady = false;
  draining = false;
  closed = false;
  acceptedKind: "device" | "pairing" | null = null;
  early0RttStream: YamuxStream | null = null;
  keepalivePongTimer: ReturnType<typeof setTimeout> | null = null;
  readonly pendingPings = new Map<string, number>();
  readonly livenessWaiters = new Set<(alive: boolean) => void>();
  private earlyReadyResolvers: {
    resolve: () => void;
    reject: (err: Error) => void;
  } | null = null;
  readonly earlyReadyPromise: Promise<void>;
  private acceptPromiseResolvers: {
    resolve: (kind: "device" | "pairing") => void;
    reject: (err: Error) => void;
  } | null = null;
  readonly acceptPromise: Promise<"device" | "pairing">;

  constructor(options: { ws: WebSocketLike; device: DeviceSession; yamux: YamuxSession; version: number; openedAtMs: number }) {
    this.ws = options.ws;
    this.device = options.device;
    this.yamux = options.yamux;
    this.version = options.version;
    this.openedAtMs = options.openedAtMs;
    this.lastPongAtMs = options.openedAtMs;
    this.earlyReadyPromise = new Promise<void>((resolve, reject) => {
      this.earlyReadyResolvers = { resolve, reject };
    });
    this.acceptPromise = new Promise<"device" | "pairing">((resolve, reject) => {
      this.acceptPromiseResolvers = { resolve, reject };
    });
    // Early-data callers may not await acceptPromise directly; prevent unhandled rejections on late closes.
    this.earlyReadyPromise.catch(() => {});
    this.acceptPromise.catch(() => {});
  }

  resolveEarlyReady(): void {
    this.earlyReady = true;
    this.earlyReadyResolvers?.resolve();
    this.earlyReadyResolvers = null;
  }

  rejectEarlyReady(err: Error): void {
    this.earlyReadyResolvers?.reject(err);
    this.earlyReadyResolvers = null;
  }

  resolveAccepted(kind: "device" | "pairing"): void {
    this.acceptedKind = kind;
    this.resolveEarlyReady();
    this.acceptPromiseResolvers?.resolve(kind);
    this.acceptPromiseResolvers = null;
  }

  rejectAccepted(err: Error): void {
    this.acceptPromiseResolvers?.reject(err);
    this.acceptPromiseResolvers = null;
  }

  clearTimers(): void {
    this.pendingPings.clear();
    if (this.keepalivePongTimer !== null) {
      clearTimeout(this.keepalivePongTimer);
      this.keepalivePongTimer = null;
    }
    if (this.livenessWaiters.size > 0) {
      const waiters = [...this.livenessWaiters];
      this.livenessWaiters.clear();
      for (const resolve of waiters) resolve(false);
    }
  }
}

function normalizeBinaryMessage(data: string | Uint8Array | ArrayBuffer): Uint8Array | string {
  if (typeof data === "string") return data;
  if (data instanceof Uint8Array) return data;
  return new Uint8Array(data);
}

/**
 * Manages a device's multiplexed encrypted session over a `/v1/sealed/<machine-id>` WebSocket relay,
 * including version negotiation retries, relay tickets, drain handoffs, keepalives, and HTTP/1.1 streams.
 */
export class SealedSessionClient {
  readonly machineId: string;
  readonly relayDomain: string;
  readonly wsUrl: string;
  readonly wtUrl: string | null;
  private readonly config: SealedClientConfig;
  private readonly now: () => number;
  private readonly random: RandomBytes;
  private readonly randomFloat: () => number;
  private readonly wsFactory: WebSocketFactory;
  private readonly ticketStore: TicketStore;
  private pinnedKey: Uint8Array | null;
  private pinnedStaticKey: Uint8Array | null;
  private listedVersions: number[] | null;
  private floorVersion: number | null = null;
  private current: ActiveRelayLink | null = null;
  private sseLink: ActiveRelayLink | null = null;
  private wtSession: WebTransportRelaySession | null = null;
  private transportKind: "webtransport" | "websocket" | null = null;
  private wtBackoffUntilMs = 0;
  private connectingPromise: Promise<ActiveRelayLink> | null = null;
  private warmingPromise: Promise<ActiveRelayLink> | null = null;
  private drainTimer: ReturnType<typeof setTimeout> | null = null;
  private tickTimer: ReturnType<typeof setInterval> | null = null;
  private livenessProbePromise: Promise<boolean> | null = null;
  private readonly rtt = new RttEstimator();
  private disposed = false;
  private lastActivityMs = 0;

  constructor(config: SealedClientConfig) {
    const parsed = parseRelayUrl(config.relayUrl);
    if (!parsed) {
      throw new Error(`Invalid sealed relay URL: ${config.relayUrl}`);
    }
    this.machineId = parsed.machineId;
    this.relayDomain = parsed.relayDomain;
    this.wsUrl = parsed.scheme === "https" ? `wss://${parsed.host}/v1/sealed/${parsed.machineId}` : parsed.url;
    this.wtUrl = toWebTransportUrl(config.relayUrl);
    this.config = config;
    this.now = config.now ?? (() => Date.now());
    this.random = config.random ?? defaultRandomBytes;
    this.randomFloat = config.randomFloat ?? (() => Math.random());
    this.wsFactory = config.webSocketFactory ?? defaultWebSocketFactory;
    this.ticketStore = config.ticketStore ?? new MemoryTicketStore();
    this.pinnedKey = config.pinnedKey ? new Uint8Array(config.pinnedKey) : null;
    this.pinnedStaticKey = config.pinnedStaticKey ? new Uint8Array(config.pinnedStaticKey) : null;
    this.listedVersions = config.listedVersions ? [...config.listedVersions] : null;
  }

  getPinnedKey(): Uint8Array | null {
    return this.pinnedKey ? new Uint8Array(this.pinnedKey) : null;
  }

  setPinnedKey(key: Uint8Array | null): void {
    this.pinnedKey = key ? new Uint8Array(key) : null;
  }

  getPinnedStaticKey(): Uint8Array | null {
    return this.pinnedStaticKey ? new Uint8Array(this.pinnedStaticKey) : null;
  }

  setPinnedStaticKey(key: Uint8Array | null): void {
    this.pinnedStaticKey = key ? new Uint8Array(key) : null;
  }

  getTransportKind(): "webtransport" | "websocket" | null {
    return this.transportKind;
  }

  setListedVersions(versions: number[] | null): void {
    this.listedVersions = versions ? [...versions] : null;
    if (versions?.includes(SEALED_VERSION_IK) && this.current && !this.current.closed && !this.pinnedStaticKey) {
      const mStatic = this.current.device.machineStaticKey();
      const mStaticExp = this.current.device.machineStaticExpiresMs();
      if (mStatic && mStaticExp !== null) {
        this.pinnedStaticKey = mStatic;
        this.config.onMachineStaticKey?.(mStatic, mStaticExp);
      }
    }
  }

  isConnected(): boolean {
    return this.current !== null && !this.current.closed && (this.current.earlyReady || this.current.acceptedKind !== null);
  }

  getLastPongAt(): number {
    return this.current?.lastPongAtMs ?? 0;
  }

  getRttStats(): RttSnapshot {
    return this.rtt.snapshot();
  }

  getAdaptiveLivenessTimeoutMs(): number {
    return computeAdaptiveTimeoutMs(this.rtt.snapshot(), {
      fallbackMs: DEFAULT_LIVENESS_PROBE_TIMEOUT_MS,
      minMs: ADAPTIVE_TIMEOUT_MIN_MS,
      maxMs: ADAPTIVE_TIMEOUT_MAX_MS,
    });
  }

  getAdaptivePongTimeoutMs(): number {
    if (this.config.pongTimeoutMs !== undefined) return this.config.pongTimeoutMs;
    return computeAdaptiveTimeoutMs(this.rtt.snapshot(), {
      fallbackMs: DEFAULT_PONG_TIMEOUT_MS,
      minMs: ADAPTIVE_PONG_TIMEOUT_MIN_MS,
      maxMs: ADAPTIVE_TIMEOUT_MAX_MS,
    });
  }

  private recordPingSent(link: ActiveRelayLink, payload: Uint8Array, sentAtMs: number): void {
    const key = encodeBase64Url(payload);
    link.pendingPings.set(key, sentAtMs);
    if (link.pendingPings.size > 16) {
      const oldest = link.pendingPings.keys().next().value;
      if (oldest !== undefined) link.pendingPings.delete(oldest);
    }
  }

  /** Ensures an active encrypted device session is open; waits for full accept unless `waitForAccept` is false. */
  async connect(options?: { waitForAccept?: boolean }): Promise<void> {
    const { link } = await this.ensureActiveLink();
    if (options?.waitForAccept !== false) {
      await link.acceptPromise;
    }
  }

  private async ensureActiveLink(initial0RttBytes?: Uint8Array): Promise<{ link: ActiveRelayLink; sentIn0Rtt: boolean }> {
    if (this.disposed) throw new Error("SealedSessionClient is closed");
    if (this.current && !this.current.closed && !this.current.draining) {
      await this.current.earlyReadyPromise;
      return { link: this.current, sentIn0Rtt: false };
    }
    if (this.warmingPromise) {
      return { link: await this.warmingPromise, sentIn0Rtt: false };
    }
    if (this.connectingPromise) {
      return { link: await this.connectingPromise, sentIn0Rtt: false };
    }
    let carried0Rtt = false;
    this.connectingPromise = this.openWithRefusalRetry(true, undefined, "device", false, initial0RttBytes)
      .then((res) => {
        carried0Rtt = res.carried0Rtt;
        this.current = res.link;
        this.ensureMaintenanceTimer();
        this.config.onStatusChange?.(true);
        return res.link;
      })
      .finally(() => {
        this.connectingPromise = null;
      });
    const link = await this.connectingPromise;
    return { link, sentIn0Rtt: carried0Rtt };
  }

  private canTryWebTransport(): boolean {
    return (
      this.config.preferWebTransport !== false &&
      this.wtUrl !== null &&
      isWebTransportAvailable(this.config.webTransportFactory) &&
      this.now() >= this.wtBackoffUntilMs
    );
  }

  private async tryOpenWebTransport(): Promise<WebSocketLike | null> {
    if (!this.canTryWebTransport() || this.wtUrl === null) return null;
    try {
      if (!this.wtSession || this.wtSession.isClosed()) {
        this.wtSession = await WebTransportRelaySession.connect(this.wtUrl, this.config.webTransportFactory ?? undefined);
      }
      return await this.wtSession.openStreamSocket();
    } catch {
      this.wtSession?.close();
      this.wtSession = null;
      this.wtBackoffUntilMs = this.now() + (this.config.webTransportCooldownMs ?? 30_000);
      return null;
    }
  }

  private async openWithRefusalRetry(
    allowTicket: boolean,
    floorOverride?: number | null,
    expectedKind: "device" | "pairing" = "device",
    waitForAccept: boolean = expectedKind === "pairing",
    initial0RttBytes?: Uint8Array,
  ): Promise<{ link: ActiveRelayLink; carried0Rtt: boolean }> {
    const floor = floorOverride !== undefined ? floorOverride : this.floorVersion;
    const allowIk = expectedKind === "device" && this.pinnedStaticKey !== null;
    const firstVersion = offerSealedVersionForMode(SEALED_SPEAKS, this.listedVersions, floor, allowIk);
    if (firstVersion === null) {
      throw new DeviceSessionError("version", "no sealed version both sides speak");
    }
    const use0Rtt = firstVersion === SEALED_VERSION_IK && initial0RttBytes !== undefined && initial0RttBytes.length <= EARLY_DATA_MAX;
    try {
      const link = await this.openSingleAttempt(
        firstVersion,
        allowTicket,
        expectedKind,
        waitForAccept,
        use0Rtt ? initial0RttBytes : undefined,
      );
      return { link, carried0Rtt: use0Rtt };
    } catch (err) {
      if (err instanceof VersionRefusedError) {
        if (firstVersion === SEALED_VERSION_IK && !err.versions.includes(SEALED_VERSION_IK)) {
          this.listedVersions = [...err.versions];
          this.pinnedStaticKey = null;
          this.config.onMachineStaticKeyCleared?.();
        }
        const retryVersion = afterRefusal(SEALED_SPEAKS, err.versions, floor);
        if (retryVersion === null || retryVersion === firstVersion) {
          throw new DeviceSessionError("version", "no mutually supported sealed version");
        }
        const link = await this.openSingleAttempt(retryVersion, allowTicket, expectedKind, waitForAccept);
        return { link, carried0Rtt: false };
      }
      if (firstVersion === SEALED_VERSION_IK && (floor === null || SEALED_VERSION_XX >= floor)) {
        // Only fall back on handshake/statement/relay reset before accept (e.g. rotated or expired
        // server static key), never when the relay reports the machine offline or on machine identity mismatch.
        const isRelayOffline = err instanceof RelayCloseError && err.code === DeviceWsCloseCode.Offline;
        const shouldFallback =
          !isRelayOffline &&
          (err instanceof RelayCloseError ||
            (err instanceof DeviceSessionError && (err.kind === "handshake" || err.kind === "refused" || err.kind === "statement")) ||
            (err instanceof Error && /closed|reset|handshake/i.test(err.message)));
        if (!shouldFallback) {
          throw err;
        }
        // Server static key may have rotated or peer rejected Noise_IK before accept: clear stale
        // pin and fall back cleanly to Noise_XX once.
        this.pinnedStaticKey = null;
        this.config.onMachineStaticKeyCleared?.();
        const link = await this.openSingleAttempt(SEALED_VERSION_XX, allowTicket, expectedKind, waitForAccept);
        return { link, carried0Rtt: false };
      }
      throw err;
    }
  }

  private async openSingleAttempt(
    version: number,
    allowTicket: boolean,
    expectedKind: "device" | "pairing",
    waitForAccept: boolean,
    early0Rtt?: Uint8Array,
    existingSocket?: { ws: WebSocketLike; kind: "webtransport" | "websocket" },
  ): Promise<ActiveRelayLink> {
    const nowMs = this.now();
    const staticKey = await this.config.getStaticKey();
    const ticket = allowTicket ? await this.ticketStore.get(this.machineId, this.relayDomain, nowMs) : null;
    const device =
      version === SEALED_VERSION_IK && this.pinnedStaticKey !== null
        ? await DeviceSession.createIk({
            staticKey,
            machineId: this.machineId,
            relayHost: this.relayDomain,
            pinned: this.pinnedKey,
            pinnedStaticKey: this.pinnedStaticKey,
            clientTimeMs: nowMs,
            earlyData: early0Rtt,
            version,
            random: this.random,
            cryptoProvider: this.config.cryptoProvider,
          })
        : new DeviceSession({
            staticKey,
            machineId: this.machineId,
            relayHost: this.relayDomain,
            pinned: this.pinnedKey,
            version,
            random: this.random,
            cryptoProvider: this.config.cryptoProvider,
          });

    const flushDeviceOutput = (ws: WebSocketLike): void => {
      if (ws.readyState !== 1) return;
      const bytes = device.takeOutput();
      for (let off = 0; off < bytes.length; off += RELAY_MAX_WRITE) {
        ws.send(bytes.subarray(off, Math.min(off + RELAY_MAX_WRITE, bytes.length)));
      }
      if (bytes.length > 0) this.lastActivityMs = this.now();
    };

    let opened: { ws: WebSocketLike; kind: "webtransport" | "websocket" };
    if (existingSocket) {
      opened = existingSocket;
    } else {
      // Keep wsFactory synchronous right before attaching handlers so sockets that fail in a
      // queued microtask never drop their close event across an extra await boundary.
      const wtSocket = this.canTryWebTransport() ? await this.tryOpenWebTransport() : null;
      opened = wtSocket ? { ws: wtSocket, kind: "webtransport" } : { ws: this.wsFactory(this.wsUrl), kind: "websocket" };
    }
    const ws = opened.ws;
    this.transportKind = opened.kind;
    this.config.onTransportKind?.(opened.kind);
    ws.binaryType = "arraybuffer";

    let activeLink: ActiveRelayLink | null = null;
    const yamux = new YamuxSession({
      side: "client",
      onOutput: (bytes) => {
        device.send(bytes);
        flushDeviceOutput(ws);
      },
      onGoAway: () => {
        if (activeLink) activeLink.draining = true;
      },
    });

    const link = new ActiveRelayLink({ ws, device, yamux, version, openedAtMs: nowMs });
    if (version === SEALED_VERSION_IK && early0Rtt !== undefined && early0Rtt.length > 0) {
      // Adopt stream 1 before sending Flight 1 so an immediate 0-RTT reply never races stream registration.
      link.early0RttStream = yamux.adoptPreSentStream(1);
    }
    activeLink = link;
    let closedByRefusal = false;

    const closeLink = (reason: string, rejectErr?: Error): void => {
      if (link.closed) return;
      link.closed = true;
      link.clearTimers();
      yamux.closeAll(reason);
      const err = rejectErr ?? new Error(reason);
      link.rejectEarlyReady(err);
      link.rejectAccepted(err);
      if (this.current === link) {
        this.current = null;
        this.config.onStatusChange?.(false);
      }
      if (this.sseLink === link) {
        this.sseLink = null;
      }
    };

    let serializeReceive = Promise.resolve();

    const startInitialSend = (): void => {
      if (link.closed) {
        ws.close();
        return;
      }
      if (ticket) {
        ws.send(encodeTicketControl(ticket));
      }
      if (link.handshakeSentAtMs === null) {
        link.handshakeSentAtMs = this.now();
      }
      flushDeviceOutput(ws);
    };

    ws.onopen = startInitialSend;
    // In synchronous mock sockets or already-open sockets, `onopen` may have fired while awaiting
    // `getStaticKey()` / `ticketStore.get()` before `ws.onopen` was attached.
    if (ws.readyState === 1) {
      startInitialSend();
    }

    ws.onmessage = (ev) => {
      const normalized = normalizeBinaryMessage(ev.data);
      if (typeof normalized === "string") {
        const ctrl = parseDeviceControl(normalized);
        if (ctrl?.type === "drain") {
          this.handleDrain(link, ctrl.within);
        }
        return;
      }
      this.lastActivityMs = this.now();
      serializeReceive = serializeReceive
        .then(async () => {
          if (link.closed) return;
          await device.receive(normalized, this.now());
          flushDeviceOutput(ws);

          while (true) {
            const event = device.pollEvent();
            if (!event) break;
            if (event.type === "refused") {
              closedByRefusal = true;
              const err = new VersionRefusedError(event.versions);
              closeLink("version refused", err);
              ws.close(1000, "version refused");
              return;
            }
            if (event.type === "accepted") {
              // Cap floorVersion at Noise_XX (v1) so a rotated server static key can always fall back from IK to XX.
              this.floorVersion = Math.max(this.floorVersion ?? 0, link.version === SEALED_VERSION_IK ? SEALED_VERSION_XX : link.version);
              const mKey = device.machineKey();
              const mStatic = device.machineStaticKey();
              const mStaticExp = device.machineStaticExpiresMs();
              if (event.kind !== expectedKind) {
                device.close(CloseCode.Normal, "unexpected accept kind");
                flushDeviceOutput(ws);
                const err = new Error(`Expected ${expectedKind} session, machine accepted ${event.kind}`);
                closeLink(err.message, err);
                ws.close(1000, "unexpected accept kind");
                return;
              }
              if (mKey && !this.pinnedKey) {
                this.pinnedKey = mKey;
                this.config.onPinnedKey?.(mKey);
              }
              if (mStatic && mStaticExp !== null && this.listedVersions?.includes(SEALED_VERSION_IK)) {
                this.pinnedStaticKey = mStatic;
                this.config.onMachineStaticKey?.(mStatic, mStaticExp);
              } else if (mStatic && mStaticExp !== null && link.version === SEALED_VERSION_IK) {
                this.pinnedStaticKey = mStatic;
                this.config.onMachineStaticKey?.(mStatic, mStaticExp);
              }
              if (event.ticket && mKey) {
                const ok = verifyRelayTicket(event.ticket, mKey, this.machineId, this.relayDomain, this.now());
                if (ok) {
                  await this.ticketStore.set(this.machineId, this.relayDomain, event.ticket);
                  this.config.onTicket?.(event.ticket);
                }
              }
              const acceptedAt = this.now();
              if (link.handshakeSentAtMs !== null && !link.handshakeRttRecorded) {
                link.handshakeRttRecorded = true;
                this.rtt.observe(Math.max(0, acceptedAt - link.handshakeSentAtMs));
              }
              link.lastPongAtMs = acceptedAt;
              link.resolveAccepted(event.kind);
            } else if (event.type === "pong") {
              const pongAt = this.now();
              const pingKey = encodeBase64Url(event.bytes);
              const sentAt = link.pendingPings.get(pingKey);
              if (sentAt !== undefined) {
                link.pendingPings.delete(pingKey);
                this.rtt.observe(Math.max(0, pongAt - sentAt));
              }
              link.lastPongAtMs = pongAt;
              this.lastActivityMs = pongAt;
              if (link.keepalivePongTimer !== null) {
                clearTimeout(link.keepalivePongTimer);
                link.keepalivePongTimer = null;
              }
              if (link.livenessWaiters.size > 0) {
                const waiters = [...link.livenessWaiters];
                link.livenessWaiters.clear();
                for (const resolve of waiters) resolve(true);
              }
            } else if (event.type === "data") {
              yamux.receive(event.data);
              flushDeviceOutput(ws);
            } else if (event.type === "closed") {
              if (event.code === CloseCode.SignedOut) {
                await this.ticketStore.clear(this.machineId, this.relayDomain);
                this.config.onSignedOut?.();
              }
              const err = new Error(`Sealed session closed (${event.code}): ${event.reason}`);
              closeLink(err.message, err);
              ws.close(1000, event.reason);
              return;
            }
          }

          if (!link.closed && expectedKind === "device" && !link.earlyReady && device.canSendEarlyData()) {
            const mKey = device.machineKey();
            const mStatic = device.machineStaticKey();
            const mStaticExp = device.machineStaticExpiresMs();
            if (mKey && !this.pinnedKey) {
              this.pinnedKey = mKey;
              this.config.onPinnedKey?.(mKey);
            }
            if (
              mStatic &&
              mStaticExp !== null &&
              (this.listedVersions?.includes(SEALED_VERSION_IK) || link.version === SEALED_VERSION_IK)
            ) {
              this.pinnedStaticKey = mStatic;
              this.config.onMachineStaticKey?.(mStatic, mStaticExp);
            }
            if (link.handshakeSentAtMs !== null && !link.handshakeRttRecorded) {
              link.handshakeRttRecorded = true;
              this.rtt.observe(Math.max(0, this.now() - link.handshakeSentAtMs));
            }
            link.resolveEarlyReady();
          }
        })
        .catch((err) => {
          const failure = err instanceof Error ? err : new Error("Sealed receive failed");
          flushDeviceOutput(ws);
          closeLink(failure.message, failure);
          try {
            ws.close(1002, failure.message.slice(0, 120));
          } catch {
            // Ignore close failure on broken socket.
          }
        });
    };

    ws.onerror = () => {
      // Wait for onclose to carry close reason or tear down.
    };

    ws.onclose = (ev) => {
      if (closedByRefusal || link.closed) return;
      const reasonText = ev.reason ?? "";
      const policy = classifyCloseForReconnect(ev.code, reasonText);
      const err = new RelayCloseError(ev.code, reasonText, policy.kind);
      closeLink(err.message, err);
    };

    if (waitForAccept) {
      await link.acceptPromise;
    } else {
      await link.earlyReadyPromise;
    }
    return link;
  }

  private tearDownLink(link: ActiveRelayLink, reason: string): void {
    if (link.closed) return;
    link.closed = true;
    link.clearTimers();
    link.yamux.closeAll(reason);
    const err = new Error(reason);
    link.rejectEarlyReady(err);
    link.rejectAccepted(err);
    if (this.current === link) {
      this.current = null;
      this.config.onStatusChange?.(false);
    }
    try {
      link.ws.close(1000, reason.slice(0, 120));
    } catch {
      // Ignore close failure on broken socket.
    }
  }

  /**
   * Sends a sealed ping and tears down + reconnects immediately if no pong arrives within `timeoutMs`.
   * Used on app foreground resume and timeout aborts to recover dead mobile sockets without waiting for TCP timeouts.
   */
  async probeLiveness(timeoutMs?: number): Promise<boolean> {
    if (this.disposed) return false;
    if (this.livenessProbePromise) return this.livenessProbePromise;
    const effectiveTimeoutMs = timeoutMs ?? this.getAdaptiveLivenessTimeoutMs();

    const run = async (): Promise<boolean> => {
      const link = this.current;
      if (!link || link.closed) return false;
      if (link.ws.readyState !== 1) {
        this.tearDownLink(link, "liveness probe closed socket");
        void this.ensureActiveLink().catch(() => {});
        return false;
      }

      if (link.acceptedKind === null) {
        let timer: ReturnType<typeof setTimeout> | null = null;
        const alive = await new Promise<boolean>((resolve) => {
          timer = setTimeout(() => {
            timer = null;
            resolve(false);
          }, effectiveTimeoutMs);
          link.acceptPromise.then(
            () => {
              if (timer !== null) {
                clearTimeout(timer);
                timer = null;
              }
              resolve(!link.closed);
            },
            () => {
              if (timer !== null) {
                clearTimeout(timer);
                timer = null;
              }
              resolve(false);
            },
          );
        });
        if (!alive) {
          this.tearDownLink(link, "liveness probe accept timeout");
          void this.ensureActiveLink().catch(() => {});
        }
        return alive;
      }

      try {
        const pingPayload = this.random(8);
        this.recordPingSent(link, pingPayload, this.now());
        link.device.ping(pingPayload);
        const out = link.device.takeOutput();
        if (out.length > 0) {
          for (let off = 0; off < out.length; off += RELAY_MAX_WRITE) {
            link.ws.send(out.subarray(off, Math.min(off + RELAY_MAX_WRITE, out.length)));
          }
          this.lastActivityMs = this.now();
        }
      } catch {
        this.tearDownLink(link, "liveness probe send failed");
        void this.ensureActiveLink().catch(() => {});
        return false;
      }

      const alive = await new Promise<boolean>((resolve) => {
        let settled = false;
        const finish = (ok: boolean) => {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          link.livenessWaiters.delete(waiter);
          resolve(ok);
        };
        const waiter = (ok: boolean) => finish(ok);
        const timer = setTimeout(() => finish(false), effectiveTimeoutMs);
        link.livenessWaiters.add(waiter);
      });

      if (!alive) {
        this.tearDownLink(link, "liveness probe timeout");
        void this.ensureActiveLink().catch(() => {});
      }
      return alive;
    };

    this.livenessProbePromise = run().finally(() => {
      this.livenessProbePromise = null;
    });
    return this.livenessProbePromise;
  }

  private handleDrain(link: ActiveRelayLink, withinSeconds: number): void {
    if (link.draining || this.disposed) return;
    link.draining = true;
    const delayMs = withinSeconds <= 0 ? 0 : Math.floor(this.randomFloat() * withinSeconds * 1000);
    if (this.drainTimer !== null) clearTimeout(this.drainTimer);
    this.drainTimer = setTimeout(() => {
      this.drainTimer = null;
      this.warmReplacement(link).catch(() => {
        // Ignore background replacement failure; next request will reconnect.
      });
    }, delayMs);
  }

  private async warmReplacement(oldLink: ActiveRelayLink): Promise<void> {
    if (this.disposed || this.warmingPromise) return;
    this.warmingPromise = this.openWithRefusalRetry(true, undefined, "device", true)
      .then(({ link: nextLink }) => {
        if (this.disposed) {
          nextLink.ws.close(1000);
          return nextLink;
        }
        this.current = nextLink;
        this.config.onStatusChange?.(true);
        if (oldLink && !oldLink.closed) {
          this.closeDrainedLinkWhenIdle(oldLink);
        }
        return nextLink;
      })
      .finally(() => {
        this.warmingPromise = null;
      });
    try {
      await this.warmingPromise;
    } catch {
      // Ignore background replacement failure; next request will reconnect.
    }
  }

  private closeDrainedLinkWhenIdle(oldLink: ActiveRelayLink): void {
    if (oldLink.closed) return;
    if (oldLink.yamux.activeStreamCount() === 0) {
      oldLink.device.close(CloseCode.Normal, "drained");
      const out = oldLink.device.takeOutput();
      if (out.length > 0 && oldLink.ws.readyState === 1) {
        oldLink.ws.send(out);
      }
      oldLink.closed = true;
      oldLink.clearTimers();
      oldLink.yamux.closeAll("drained");
      oldLink.ws.close(1000, "drained");
      return;
    }
    setTimeout(() => this.closeDrainedLinkWhenIdle(oldLink), 100);
  }

  private ensureMaintenanceTimer(): void {
    if (this.tickTimer !== null || this.disposed) return;
    const keepaliveMs = this.config.keepaliveMs ?? DEFAULT_KEEPALIVE_MS;
    const lifetimeMs = this.config.lifetimeMs ?? DEFAULT_SESSION_LIFETIME_MS;
    const interval = Math.min(keepaliveMs, DEFAULT_REKEY_TICK_MS);
    this.tickTimer = setInterval(() => {
      const link = this.current;
      if (!link || link.closed || this.disposed) return;
      const nowMs = this.now();
      try {
        link.device.tick(nowMs);
        if (link.acceptedKind !== null && nowMs - this.lastActivityMs >= keepaliveMs) {
          const pingPayload = this.random(8);
          this.recordPingSent(link, pingPayload, nowMs);
          link.device.ping(pingPayload);
          this.lastActivityMs = nowMs;
          if (link.keepalivePongTimer === null) {
            const pongTimeoutMs = this.getAdaptivePongTimeoutMs();
            link.keepalivePongTimer = setTimeout(() => {
              link.keepalivePongTimer = null;
              this.tearDownLink(link, "pong timeout");
            }, pongTimeoutMs);
          }
        }
        const out = link.device.takeOutput();
        if (out.length > 0 && link.ws.readyState === 1) {
          for (let off = 0; off < out.length; off += RELAY_MAX_WRITE) {
            link.ws.send(out.subarray(off, Math.min(off + RELAY_MAX_WRITE, out.length)));
          }
        }
        if (!link.draining && nowMs - link.openedAtMs >= lifetimeMs) {
          this.handleDrain(link, 5);
        }
      } catch {
        // Ignore maintenance error; socket close/next fetch handles recovery.
      }
    }, interval);
  }

  private isSseRequest(path: string, headers: HeaderInit | SealedHeaders | readonly [string, string][] | undefined): boolean {
    if (path.startsWith("/api/live")) return true;
    const h = new SealedHeaders(headers);
    const accept = h.get("accept");
    return accept !== null && accept.toLowerCase().includes("text/event-stream");
  }

  private async ensureSseLink(): Promise<ActiveRelayLink> {
    if (this.sseLink && !this.sseLink.closed && !this.sseLink.draining) {
      await this.sseLink.acceptPromise;
      return this.sseLink;
    }
    if (this.wtSession && !this.wtSession.isClosed()) {
      try {
        const socket = await this.wtSession.openStreamSocket();
        const allowIk = this.pinnedStaticKey !== null;
        const version = offerSealedVersionForMode(SEALED_SPEAKS, this.listedVersions, this.floorVersion, allowIk) ?? SEALED_VERSION_XX;
        const link = await this.openSingleAttempt(version, true, "device", true, undefined, { ws: socket, kind: "webtransport" });
        this.sseLink = link;
        return link;
      } catch {
        // Fall through to primary link if secondary WebTransport stream fails.
      }
    }
    const { link } = await this.ensureActiveLink();
    return link;
  }

  /** Executes an HTTP/1.1 request over the active sealed session, using 0-RTT only for allowlisted GETs and retrying 425 once at 1-RTT. */
  async fetch(
    path: string,
    init: {
      method?: string;
      headers?: HeaderInit | SealedHeaders | readonly [string, string][];
      body?: Uint8Array | string | null;
      signal?: AbortSignal;
    } = {},
  ): Promise<SealedResponse> {
    if (init.signal?.aborted) {
      throw abortErrorFromSignal(init.signal);
    }
    const method = (init.method ?? "GET").toUpperCase();
    const safe0Rtt = isSafe0RttRequest(method, path);
    const reqHeaders = acceptingGzip(init.headers, this.config.cryptoProvider);
    const opts: Http1ExecuteOptions = {
      method,
      target: path,
      host: this.machineId,
      headers: reqHeaders,
      body: init.body,
      url: `${this.wsUrl}${path}`,
      cryptoProvider: this.config.cryptoProvider,
    };

    // Use a dedicated secondary WebTransport bidirectional stream for SSE so it never blocks RPCs.
    const isSse =
      this.transportKind === "webtransport" &&
      this.wtSession !== null &&
      !this.wtSession.isClosed() &&
      this.isSseRequest(path, init.headers);
    if (isSse) {
      const sseLink = await this.ensureSseLink();
      return await this.executeOnLink(sseLink, opts, init.signal);
    }

    // Attempt Noise_IK 0-RTT strictly when cold, pinned, and the request is in the idempotent read allowlist.
    const canTry0Rtt =
      safe0Rtt &&
      this.pinnedStaticKey !== null &&
      (!this.current || this.current.closed) &&
      this.connectingPromise === null &&
      this.warmingPromise === null;

    if (canTry0Rtt) {
      const encodedReq = encodeHttp1Request(opts);
      const rawYamuxBytes = this.buildYamuxDataFrame(1, encodedReq);
      if (rawYamuxBytes.length <= EARLY_DATA_MAX) {
        // Frame the allowlisted GET directly inside Noise_IK Flight 1 early data.
        const { link, sentIn0Rtt } = await this.ensureActiveLink(rawYamuxBytes);
        if (sentIn0Rtt && link.early0RttStream !== null) {
          const stream = link.early0RttStream;
          link.early0RttStream = null;
          let aborted = false;
          const onAbort = () => {
            aborted = true;
            stream.reset();
          };
          init.signal?.addEventListener("abort", onAbort, { once: true });
          let res: SealedResponse;
          try {
            res = await readHttp1ResponseFromStream(stream, opts);
            if (aborted) throw abortErrorFromSignal(init.signal);
          } catch (err) {
            init.signal?.removeEventListener("abort", onAbort);
            throw err;
          }
          if (res.status === 425) {
            init.signal?.removeEventListener("abort", onAbort);
            await res.arrayBuffer().catch(() => {});
            await link.acceptPromise.catch(() => {});
            const retryLink = link.closed ? (await this.ensureActiveLink()).link : link;
            await retryLink.acceptPromise;
            return await this.executeOnLink(retryLink, opts, init.signal);
          }
          return res;
        }
      }
    }

    const { link } = await this.ensureActiveLink();
    // Keep Noise_XX post-msg3 EARLY_DATA for idempotent GETs before accept (Phase 1A), while
    // blocking mutating / non-allowlisted requests until accept completes (1-RTT).
    const allowPreAccept = safe0Rtt || (method === "GET" && link.version === SEALED_VERSION_XX);
    if (!allowPreAccept && link.acceptedKind === null) {
      await link.acceptPromise;
    }
    const sentBeforeAccept = link.acceptedKind === null;
    const res = await this.executeOnLink(link, opts, init.signal);
    if (res.status === 425 && sentBeforeAccept) {
      await res.arrayBuffer().catch(() => {});
      const retryLink = link.closed ? (await this.ensureActiveLink()).link : link;
      await retryLink.acceptPromise;
      return await this.executeOnLink(retryLink, opts, init.signal);
    }
    return res;
  }

  private buildYamuxDataFrame(streamId: number, payload: Uint8Array): Uint8Array {
    const frame = new Uint8Array(12 + payload.length);
    frame[0] = 0; // version 0
    frame[1] = 0; // Data
    frame[2] = 0;
    frame[3] = 5; // SYN (0x01) | FIN (0x04) so the server sees a complete GET request in 0-RTT.
    frame[4] = (streamId >>> 24) & 0xff;
    frame[5] = (streamId >>> 16) & 0xff;
    frame[6] = (streamId >>> 8) & 0xff;
    frame[7] = streamId & 0xff;
    frame[8] = (payload.length >>> 24) & 0xff;
    frame[9] = (payload.length >>> 16) & 0xff;
    frame[10] = (payload.length >>> 8) & 0xff;
    frame[11] = payload.length & 0xff;
    frame.set(payload, 12);
    return frame;
  }

  private async executeOnLink(link: ActiveRelayLink, opts: Http1ExecuteOptions, signal?: AbortSignal): Promise<SealedResponse> {
    const stream: YamuxStream = link.yamux.openStream();
    let aborted = false;
    const onAbort = () => {
      aborted = true;
      stream.reset();
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    try {
      const res = await executeHttp1OverStream(stream, opts);
      if (aborted) throw abortErrorFromSignal(signal);
      return res;
    } catch (err) {
      signal?.removeEventListener("abort", onAbort);
      throw err;
    }
  }

  /** Runs a 4-slot CPace pairing flow over a fresh un-ticketed `/v1/sealed/<machine-id>` session. */
  async pair(options: SealedPairOptions): Promise<SealedPairResult> {
    const { link } = await this.openWithRefusalRetry(false, undefined, "pairing");
    try {
      if (link.acceptedKind !== "pairing") {
        throw new Error(`Expected pairing session, server accepted ${link.acceptedKind}`);
      }
      const sid = link.device.handshakeHash();
      const machineKeyBytes = link.device.machineKey();
      if (!sid || !machineKeyBytes) {
        throw new Error("Handshake incomplete");
      }

      const pairing = DevicePairing.start(this.machineId, sid, options.code, this.random);
      const startStream = link.yamux.openStream();
      const startRes = await executeHttp1OverStream(startStream, {
        method: "POST",
        target: "/api/auth/pair/sealed/start",
        host: this.machineId,
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          shares: pairing.shares.map((share) => encodeBase64Url(share)),
        }),
        cryptoProvider: this.config.cryptoProvider,
      });
      const startBody = (await startRes.json()) as Record<string, unknown>;
      if (!startRes.ok) {
        const msg = typeof startBody.error === "string" ? startBody.error : "Pairing failed. Try again.";
        throw new Error(msg);
      }

      const sharesArr = startBody.shares;
      const confirmsArr = startBody.confirms;
      if (!Array.isArray(sharesArr) || sharesArr.length !== 4 || !Array.isArray(confirmsArr) || confirmsArr.length !== 4) {
        throw new Error("Invalid sealed pairing start response");
      }
      const machineShares: Uint8Array[] = [];
      const machineConfirms: Uint8Array[] = [];
      for (let i = 0; i < 4; i += 1) {
        const s = decodeBase64Url(String(sharesArr[i]), 32);
        const c = decodeBase64Url(String(confirmsArr[i]), 32);
        if (!s.ok || !c.ok) throw new Error("Malformed share or confirm tag");
        machineShares.push(s.bytes);
        machineConfirms.push(c.bytes);
      }

      const matched = pairing.finish(
        machineShares as [Uint8Array, Uint8Array, Uint8Array, Uint8Array],
        machineConfirms as [Uint8Array, Uint8Array, Uint8Array, Uint8Array],
      );

      const finishStream = link.yamux.openStream();
      const finishRes = await executeHttp1OverStream(finishStream, {
        method: "POST",
        target: "/api/auth/pair/sealed/finish",
        host: this.machineId,
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          slot: matched.slot,
          confirm: encodeBase64Url(matched.confirm),
          install: options.install,
          name: options.name,
          model: options.model,
        }),
        cryptoProvider: this.config.cryptoProvider,
      });
      const finishBody = (await finishRes.json()) as Record<string, unknown>;
      if (!finishRes.ok) {
        const msg =
          typeof finishBody.error === "string"
            ? finishBody.error
            : finishRes.status === 401
              ? new WrongCodeError().message
              : "Pairing failed. Try again.";
        throw new Error(msg);
      }

      return await this.completePairing(link, finishBody, machineKeyBytes);
    } catch (err) {
      this.abandonPairingLink(link);
      throw err;
    }
  }

  /**
   * Pairs this device on the Home's account, with no code: a fresh un-ticketed pairing session to the pinned or listed
   * machine, then `POST /api/auth/pair/sealed/account` with the account token and no runner. The Home asks its account
   * directory whether it is the account's Home; the answer's machine must be the session's.
   *
   * @throws {AccountPairError} when the Home refuses, with its status and sentence.
   */
  async pairWithAccount(options: SealedAccountPairOptions): Promise<SealedPairResult> {
    const { link } = await this.openWithRefusalRetry(false, undefined, "pairing");
    try {
      if (link.acceptedKind !== "pairing") {
        throw new Error(`Expected pairing session, server accepted ${link.acceptedKind}`);
      }
      const machineKeyBytes = link.device.machineKey();
      if (!link.device.handshakeHash() || !machineKeyBytes) {
        throw new Error("Handshake incomplete");
      }
      const stream = link.yamux.openStream();
      const res = await executeHttp1OverStream(stream, {
        method: "POST",
        target: PAIR_ACCOUNT_PATH,
        host: this.machineId,
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          accountToken: options.accountToken,
          install: options.install,
          name: options.name,
          model: options.model,
        }),
        cryptoProvider: this.config.cryptoProvider,
      });
      let answer: Record<string, unknown> = {};
      try {
        answer = (await res.json()) as Record<string, unknown>;
      } catch {
        // A refusal with no JSON body (an older Home's 404) keeps its status.
      }
      if (!res.ok) {
        const msg = typeof answer.error === "string" ? answer.error : "Pairing with your account failed. Try again.";
        throw new AccountPairError(res.status, msg);
      }
      const device = answer.device;
      if (!device || typeof device !== "object") {
        throw new Error("Invalid account pairing answer");
      }
      return await this.completePairing(link, device as Record<string, unknown>, machineKeyBytes);
    } catch (err) {
      this.abandonPairingLink(link);
      throw err;
    }
  }

  /** Closes a pairing session's link that didn't pair. */
  private abandonPairingLink(link: ActiveRelayLink): void {
    link.closed = true;
    link.yamux.closeAll("pairing failed");
    try {
      link.ws.close(1000, "pairing failed");
    } catch {
      // Ignore close error.
    }
  }

  /**
   * After a pairing answer: checks its machine is the session's, keeps its verified ticket and the machine's key, and
   * promotes the session to this client's device session (or closes it when one is already open).
   */
  private async completePairing(
    link: ActiveRelayLink,
    reply: Record<string, unknown>,
    machineKeyBytes: Uint8Array,
  ): Promise<SealedPairResult> {
    const machineCheck = checkMachine(reply.machine, this.machineId);
    if (!machineCheck.ok || !machineCheck.machine || machineCheck.machine.publicKey !== encodeBase64Url(machineKeyBytes)) {
      throw new Error("Machine identity in pairing answer did not match session key");
    }

    let ticket: RelayTicket | null = null;
    if (reply.ticket && typeof reply.ticket === "object") {
      const t = reply.ticket as Record<string, unknown>;
      if (typeof t.id === "string" && typeof t.expires === "number" && typeof t.signature === "string") {
        const id = decodeBase64Url(t.id, 16);
        const sig = decodeBase64Url(t.signature, 64);
        if (id.ok && sig.ok) {
          const candidate: RelayTicket = { id: id.bytes, expires: t.expires, signature: sig.bytes };
          if (verifyRelayTicket(candidate, machineKeyBytes, this.machineId, this.relayDomain, this.now())) {
            ticket = candidate;
            await this.ticketStore.set(this.machineId, this.relayDomain, ticket);
            this.config.onTicket?.(ticket);
          }
        }
      }
    }

    this.setPinnedKey(machineKeyBytes);
    this.config.onPinnedKey?.(machineKeyBytes);

    // Promote paired session as the active connection if none exists yet.
    if (!this.current || this.current.closed) {
      link.resolveAccepted("device");
      this.current = link;
      this.ensureMaintenanceTimer();
      this.config.onStatusChange?.(true);
    } else {
      link.device.close(CloseCode.Normal, "paired");
      const out = link.device.takeOutput();
      if (out.length > 0 && link.ws.readyState === 1) link.ws.send(out);
      link.closed = true;
      link.yamux.closeAll("paired");
      link.ws.close(1000, "paired");
    }

    const machineStaticKey = link.device.machineStaticKey();
    const machineStaticExpiresMs = link.device.machineStaticExpiresMs();
    return {
      tokens: reply,
      machine: machineCheck.machine,
      machineKeyBytes,
      machineStaticKey,
      machineStaticExpiresMs,
      ticket,
    };
  }

  /** Closes the active session and cancels background timers. */
  close(): void {
    this.disposed = true;
    if (this.drainTimer !== null) {
      clearTimeout(this.drainTimer);
      this.drainTimer = null;
    }
    if (this.tickTimer !== null) {
      clearInterval(this.tickTimer);
      this.tickTimer = null;
    }
    if (this.sseLink && !this.sseLink.closed) {
      this.sseLink.closed = true;
      this.sseLink.clearTimers();
      this.sseLink.yamux.closeAll("client closed");
      this.sseLink.ws.close(1000, "client closed");
      this.sseLink = null;
    }
    if (this.wtSession) {
      this.wtSession.close(0, "client closed");
      this.wtSession = null;
    }
    if (this.current && !this.current.closed) {
      this.current.device.close(CloseCode.Normal, "client closed");
      const out = this.current.device.takeOutput();
      if (out.length > 0 && this.current.ws.readyState === 1) {
        this.current.ws.send(out);
      }
      this.current.closed = true;
      this.current.clearTimers();
      this.current.yamux.closeAll("client closed");
      const err = new Error("client closed");
      this.current.rejectEarlyReady(err);
      this.current.rejectAccepted(err);
      this.current.ws.close(1000, "client closed");
      this.current = null;
      this.config.onStatusChange?.(false);
    }
  }
}

class VersionRefusedError extends Error {
  readonly versions: number[];

  constructor(versions: number[]) {
    super(`Machine refused sealed version; speaks [${versions.join(", ")}]`);
    this.name = "VersionRefusedError";
    this.versions = versions;
  }
}

export class RelayCloseError extends Error {
  readonly code: number;
  readonly reasonText: string;
  readonly policyKind: string;

  constructor(code: number, reasonText: string, policyKind: string) {
    super(`Relay closed (${code}): ${reasonText}`);
    this.name = "RelayCloseError";
    this.code = code;
    this.reasonText = reasonText;
    this.policyKind = policyKind;
  }
}

export function concatUint8Arrays(parts: readonly Uint8Array[]): Uint8Array {
  return concatBytes(...parts);
}
