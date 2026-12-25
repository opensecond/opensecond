import type {
  WebTransportBidirectionalStreamLike,
  WebTransportFactory,
  WebTransportLike,
  WebTransportReadableStreamLike,
  WebTransportWritableStreamLike,
} from "@opensecond/connect";

/** ALPN protocol identifier matching `crates/opensecond-relay/src/tls.rs`. */
export const NATIVE_QUIC_ALPN = "h3" as const;

export interface NativeQuicSessionOptions {
  alpn?: string[];
  enableMigration?: boolean;
  connectTimeoutMs?: number;
}

export interface NativeQuicSubscription {
  remove(): void;
}

export type NativeQuicStreamDataEvent = {
  sessionId: string;
  streamId: string;
  dataBase64?: string;
  data?: Uint8Array;
};

export type NativeQuicEventMap = {
  onSessionReady: (event: { sessionId: string }) => void;
  onSessionClosed: (event: { sessionId: string; closeCode: number; reason: string }) => void;
  onStreamData: (event: NativeQuicStreamDataEvent) => void;
  onStreamClosed: (event: { sessionId: string; streamId: string; error?: string }) => void;
};

/**
 * Structural bridge implemented by the local `OpenSecondNativeQuic` Expo native module.
 * Kept free of static `expo` imports so Node/Vitest and Expo Go never fail loading this module.
 */
export interface NativeQuicBridge {
  isSupported(): boolean;
  getAlpnProtocols?(): string[];
  openSession(url: string, options?: NativeQuicSessionOptions): Promise<string>;
  openBidirectionalStream(sessionId: string): Promise<string>;
  writeStream(sessionId: string, streamId: string, data: Uint8Array): Promise<void>;
  closeStream(sessionId: string, streamId: string): Promise<void>;
  closeSession(sessionId: string, closeCode?: number, reason?: string): Promise<void>;
  addListener<K extends keyof NativeQuicEventMap>(eventName: K, listener: NativeQuicEventMap[K]): NativeQuicSubscription;
}

const BASE64_LOOKUP = buildBase64Lookup();

function buildBase64Lookup(): Int16Array {
  const table = new Int16Array(128);
  table.fill(-1);
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  for (let i = 0; i < alphabet.length; i += 1) {
    table[alphabet.charCodeAt(i)] = i;
  }
  return table;
}

/** Pure, Hermes-safe base64 decoder avoiding `Buffer` or DOM-only `atob`. */
export function decodeBase64ToBytes(encoded: string): Uint8Array {
  const clean = encoded.replace(/[\r\n\t ]+/g, "");
  if (clean.length === 0) return new Uint8Array(0);
  if (clean.length % 4 !== 0) {
    throw new Error("Invalid base64 payload length");
  }
  let padding = 0;
  if (clean.endsWith("==")) padding = 2;
  else if (clean.endsWith("=")) padding = 1;

  const outLen = (clean.length / 4) * 3 - padding;
  const out = new Uint8Array(outLen);
  let outOffset = 0;

  for (let i = 0; i < clean.length; i += 4) {
    const c0 = clean.charCodeAt(i);
    const c1 = clean.charCodeAt(i + 1);
    const c2 = clean.charCodeAt(i + 2);
    const c3 = clean.charCodeAt(i + 3);
    const v0 = c0 < 128 ? (BASE64_LOOKUP[c0] ?? -1) : -1;
    const v1 = c1 < 128 ? (BASE64_LOOKUP[c1] ?? -1) : -1;
    const v2 = c2 === 61 ? 0 : c2 < 128 ? (BASE64_LOOKUP[c2] ?? -1) : -1;
    const v3 = c3 === 61 ? 0 : c3 < 128 ? (BASE64_LOOKUP[c3] ?? -1) : -1;
    if (v0 < 0 || v1 < 0 || v2 < 0 || v3 < 0) {
      throw new Error("Invalid base64 character in native QUIC stream event");
    }
    const triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
    if (outOffset < outLen) out[outOffset++] = (triple >>> 16) & 0xff;
    if (outOffset < outLen) out[outOffset++] = (triple >>> 8) & 0xff;
    if (outOffset < outLen) out[outOffset++] = triple & 0xff;
  }
  return out;
}

function isNativeQuicBridge(candidate: unknown): candidate is NativeQuicBridge {
  if (typeof candidate !== "object" || candidate === null) return false;
  const obj = candidate as Record<string, unknown>;
  return (
    typeof obj.isSupported === "function" &&
    typeof obj.openSession === "function" &&
    typeof obj.openBidirectionalStream === "function" &&
    typeof obj.writeStream === "function" &&
    typeof obj.closeStream === "function" &&
    typeof obj.closeSession === "function" &&
    typeof obj.addListener === "function"
  );
}

let registeredBridge: NativeQuicBridge | null | undefined;

/** Registers (or clears with `null`) an explicit native QUIC bridge instance. */
export function registerNativeQuicBridge(bridge: NativeQuicBridge | null): void {
  registeredBridge = bridge;
}

/** Resets the registered native QUIC bridge override back to automatic runtime discovery. */
export function resetNativeQuicBridge(): void {
  registeredBridge = undefined;
}

/** Resolves the registered bridge or probes `globalThis.expo.modules.OpenSecondNativeQuic` without importing Expo. */
export function getNativeQuicBridge(): NativeQuicBridge | null {
  if (registeredBridge !== undefined) {
    return registeredBridge;
  }
  const expoGlobal = (globalThis as { expo?: { modules?: Record<string, unknown> } }).expo;
  const candidate = expoGlobal?.modules?.OpenSecondNativeQuic;
  return isNativeQuicBridge(candidate) ? candidate : null;
}

/** Returns true when a native QUIC bridge is linked and reports runtime support. */
export function isNativeQuicAvailable(bridge?: NativeQuicBridge | null): boolean {
  const resolved = bridge === undefined ? getNativeQuicBridge() : bridge;
  if (resolved === null) return false;
  try {
    return resolved.isSupported() === true;
  } catch {
    return false;
  }
}

interface PendingRead {
  resolve: (result: { value?: Uint8Array; done: boolean }) => void;
  reject: (err: Error) => void;
}

class NativeQuicStreamState {
  private readonly sessionId: string;
  private readonly streamId: string;
  private readonly bridge: NativeQuicBridge;
  private readonly queue: Uint8Array[] = [];
  private readonly waiters: PendingRead[] = [];
  private closed = false;
  private closeError: Error | null = null;
  private readerLocked = false;
  private writerLocked = false;
  private writeChain: Promise<void> = Promise.resolve();

  readonly readable: WebTransportReadableStreamLike;
  readonly writable: WebTransportWritableStreamLike;

  constructor(bridge: NativeQuicBridge, sessionId: string, streamId: string) {
    this.bridge = bridge;
    this.sessionId = sessionId;
    this.streamId = streamId;
    this.readable = {
      getReader: () => {
        if (this.readerLocked) {
          throw new Error("Readable stream is already locked");
        }
        this.readerLocked = true;
        return {
          read: () => this.readNext(),
          cancel: (reason?: unknown) => this.cancelRead(reason),
          releaseLock: () => {
            this.readerLocked = false;
          },
        };
      },
    };
    this.writable = {
      getWriter: () => {
        if (this.writerLocked) {
          throw new Error("Writable stream is already locked");
        }
        this.writerLocked = true;
        return {
          write: (chunk: Uint8Array) => this.enqueueWrite(chunk),
          close: () => this.closeWrite(),
          abort: (reason?: unknown) => this.abortWrite(reason),
          releaseLock: () => {
            this.writerLocked = false;
          },
        };
      },
    };
  }

  pushData(chunk: Uint8Array): void {
    if (this.closed || chunk.length === 0) return;
    const copy = new Uint8Array(chunk);
    const waiter = this.waiters.shift();
    if (waiter) {
      waiter.resolve({ value: copy, done: false });
      return;
    }
    this.queue.push(copy);
  }

  finish(error?: Error): void {
    if (this.closed) return;
    this.closed = true;
    this.closeError = error ?? null;
    while (this.waiters.length > 0) {
      const waiter = this.waiters.shift()!;
      if (this.closeError) waiter.reject(this.closeError);
      else waiter.resolve({ done: true });
    }
  }

  private readNext(): Promise<{ value?: Uint8Array; done: boolean }> {
    const queued = this.queue.shift();
    if (queued) {
      return Promise.resolve({ value: queued, done: false });
    }
    if (this.closed) {
      if (this.closeError) return Promise.reject(this.closeError);
      return Promise.resolve({ done: true });
    }
    return new Promise((resolve, reject) => {
      this.waiters.push({ resolve, reject });
    });
  }

  private cancelRead(reason?: unknown): Promise<void> {
    const err = reason instanceof Error ? reason : undefined;
    this.finish(err);
    return this.bridge.closeStream(this.sessionId, this.streamId).catch(() => {});
  }

  private enqueueWrite(chunk: Uint8Array): Promise<void> {
    if (this.closed) {
      return Promise.reject(this.closeError ?? new Error("Native QUIC stream is closed"));
    }
    const copy = new Uint8Array(chunk);
    const op = this.writeChain.then(() => {
      if (this.closed) {
        throw this.closeError ?? new Error("Native QUIC stream is closed");
      }
      return this.bridge.writeStream(this.sessionId, this.streamId, copy);
    });
    this.writeChain = op.catch(() => {});
    return op;
  }

  private closeWrite(): Promise<void> {
    if (this.closed) return Promise.resolve();
    this.finish();
    return this.writeChain.then(() => this.bridge.closeStream(this.sessionId, this.streamId)).catch(() => {});
  }

  private abortWrite(reason?: unknown): Promise<void> {
    const err = reason instanceof Error ? reason : new Error(typeof reason === "string" ? reason : "stream aborted");
    this.finish(err);
    return this.bridge.closeStream(this.sessionId, this.streamId).catch(() => {});
  }

  toBidirectional(): WebTransportBidirectionalStreamLike {
    return {
      readable: this.readable,
      writable: this.writable,
    };
  }
}

function isHttpsUrl(raw: string): boolean {
  try {
    return new URL(raw).protocol === "https:";
  } catch {
    return false;
  }
}

/**
 * Adapts a native Expo QUIC/WebTransport module bridge into the `WebTransportFactory`
 * contract expected by `@opensecond/connect`.
 */
export function createNativeQuicWebTransportFactory(bridge: NativeQuicBridge): WebTransportFactory {
  return (url: string): WebTransportLike => {
    let sessionId: string | null = null;
    let closedState = false;
    const streams = new Map<string, NativeQuicStreamState>();
    const subscriptions: NativeQuicSubscription[] = [];

    let resolveClosed!: (info: { closeCode?: number; reason?: string }) => void;
    const closed = new Promise<{ closeCode?: number; reason?: string }>((resolve) => {
      resolveClosed = resolve;
    });

    const detachListeners = (): void => {
      while (subscriptions.length > 0) {
        const sub = subscriptions.pop();
        try {
          sub?.remove();
        } catch {
          // Ignore listener cleanup failures on torn-down native modules.
        }
      }
    };

    const finalizeClosed = (closeCode: number, reason: string, streamError?: Error): void => {
      if (closedState) return;
      closedState = true;
      detachListeners();
      for (const stream of streams.values()) {
        stream.finish(streamError);
      }
      streams.clear();
      resolveClosed({ closeCode, reason });
    };

    const close = (closeInfo?: { closeCode?: number; reason?: string }): void => {
      const code = closeInfo?.closeCode ?? 1000;
      const reason = closeInfo?.reason ?? "";
      const activeSessionId = sessionId;
      finalizeClosed(code, reason);
      if (activeSessionId !== null) {
        bridge.closeSession(activeSessionId, code, reason).catch(() => {});
      }
    };

    subscriptions.push(
      bridge.addListener("onStreamData", (event) => {
        if (closedState || sessionId === null || event.sessionId !== sessionId) return;
        const stream = streams.get(event.streamId);
        if (!stream) return;
        try {
          if (event.data instanceof Uint8Array) {
            stream.pushData(event.data);
          } else if (typeof event.dataBase64 === "string") {
            stream.pushData(decodeBase64ToBytes(event.dataBase64));
          }
        } catch (err) {
          stream.finish(err instanceof Error ? err : new Error("invalid stream chunk"));
          streams.delete(event.streamId);
        }
      }),
    );

    subscriptions.push(
      bridge.addListener("onStreamClosed", (event) => {
        if (closedState || sessionId === null || event.sessionId !== sessionId) return;
        const stream = streams.get(event.streamId);
        if (!stream) return;
        streams.delete(event.streamId);
        stream.finish(event.error ? new Error(event.error) : undefined);
      }),
    );

    subscriptions.push(
      bridge.addListener("onSessionClosed", (event) => {
        if (sessionId === null || event.sessionId !== sessionId) return;
        const err = event.closeCode !== 1000 && event.reason ? new Error(event.reason) : undefined;
        finalizeClosed(event.closeCode, event.reason, err);
      }),
    );

    const ready = (async (): Promise<void> => {
      if (!isHttpsUrl(url)) {
        const err = new Error(`Native QUIC WebTransport requires an https:// URL: ${url}`);
        finalizeClosed(1006, err.message, err);
        throw err;
      }
      if (!isNativeQuicAvailable(bridge)) {
        const err = new Error("Native QUIC WebTransport is unavailable on this runtime");
        finalizeClosed(1006, err.message, err);
        throw err;
      }
      try {
        const openedId = await bridge.openSession(url, {
          alpn: [NATIVE_QUIC_ALPN],
          enableMigration: true,
        });
        if (closedState) {
          bridge.closeSession(openedId, 1000, "closed before ready").catch(() => {});
          throw new Error("Native QUIC session closed before ready");
        }
        sessionId = openedId;
      } catch (err) {
        const error = err instanceof Error ? err : new Error("Native QUIC handshake failed");
        finalizeClosed(1006, error.message, error);
        throw error;
      }
    })();

    const createBidirectionalStream = async (): Promise<WebTransportBidirectionalStreamLike> => {
      await ready;
      if (closedState || sessionId === null) {
        throw new Error("Native QUIC session is closed");
      }
      const streamId = await bridge.openBidirectionalStream(sessionId);
      if (closedState) {
        bridge.closeStream(sessionId, streamId).catch(() => {});
        throw new Error("Native QUIC session is closed");
      }
      const state = new NativeQuicStreamState(bridge, sessionId, streamId);
      streams.set(streamId, state);
      return state.toBidirectional();
    };

    return {
      ready,
      closed,
      createBidirectionalStream,
      close,
    };
  };
}

/**
 * Returns a `WebTransportFactory` backed by the native QUIC module when available, or `null`
 * cleanly on Expo Go, Node/Vitest, web, or builds without native QUIC support.
 */
export function getNativeQuicWebTransportFactory(bridge?: NativeQuicBridge | null): WebTransportFactory | null {
  const resolved = bridge === undefined ? getNativeQuicBridge() : bridge;
  if (!isNativeQuicAvailable(resolved) || resolved === null) {
    return null;
  }
  return createNativeQuicWebTransportFactory(resolved);
}
