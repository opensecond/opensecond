import { createServiceToken, type ServiceToken } from "./lifecycle";
import type { ClientPluginManifest } from "./manifest";

/** Minimal disposal contract matching VS Code/editor extension hosts. */
export interface Disposable {
  dispose(): void;
}

/** Wraps a cleanup callback as an idempotent [`Disposable`]. */
export function toDisposable(fn: () => void): Disposable {
  let disposed = false;
  return {
    dispose(): void {
      if (disposed) return;
      disposed = true;
      fn();
    },
  };
}

/** Aggregates multiple disposables and disposes them idempotently in LIFO order. */
export class CompositeDisposable implements Disposable {
  private readonly items: Disposable[] = [];
  private disposed = false;

  get isDisposed(): boolean {
    return this.disposed;
  }

  add(item: Disposable | (() => void)): Disposable {
    const disposable = typeof item === "function" ? toDisposable(item) : item;
    if (this.disposed) {
      disposable.dispose();
      return disposable;
    }
    this.items.push(disposable);
    return disposable;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    const errors: unknown[] = [];
    for (let i = this.items.length - 1; i >= 0; i -= 1) {
      const item = this.items[i];
      if (!item) continue;
      try {
        item.dispose();
      } catch (error) {
        errors.push(error);
      }
    }
    this.items.length = 0;
    if (errors.length === 1) {
      throw errors[0];
    }
    if (errors.length > 1) {
      throw new AggregateError(errors, "Multiple disposables failed during disposal.");
    }
  }
}

/** Allowed scalar query parameters on [`HostHttpOptions`]. */
export type HostQueryValue = string | number | boolean | null | undefined;

/** Options accepted by every [`HostHttpClient`] method. */
export interface HostHttpOptions {
  readonly query?: Readonly<Record<string, HostQueryValue>>;
  readonly signal?: AbortSignal;
  readonly timeoutMs?: number;
}

/** Platform-neutral, authenticated HTTP port injected into extensions by the host shell. */
export interface HostHttpClient {
  get<T>(path: string, options?: HostHttpOptions): Promise<T>;
  post<T>(path: string, body?: unknown, options?: HostHttpOptions): Promise<T>;
  put<T>(path: string, body?: unknown, options?: HostHttpOptions): Promise<T>;
  patch<T>(path: string, body?: unknown, options?: HostHttpOptions): Promise<T>;
  delete<T>(path: string, options?: HostHttpOptions): Promise<T>;
}

/** Synchronous namespaced key-value storage port injected into extensions by the host shell. */
export interface HostStorage {
  get<T = unknown>(key: string): T | undefined;
  set<T = unknown>(key: string, value: T): void;
  remove(key: string): void;
  keys(): readonly string[];
}

/** Creates an isolated in-memory [`HostStorage`] instance (suitable for tests and volatile shells). */
export function createMemoryHostStorage(): HostStorage {
  const store = new Map<string, unknown>();
  return {
    get<T = unknown>(key: string): T | undefined {
      if (!store.has(key)) return undefined;
      return store.get(key) as T;
    },
    set<T = unknown>(key: string, value: T): void {
      store.set(key, value);
    },
    remove(key: string): void {
      store.delete(key);
    },
    keys(): readonly string[] {
      return [...store.keys()];
    },
  };
}

/** Wraps a shared [`HostStorage`] so every key owned by `pluginId` stays isolated under `ext:<pluginId>:`. */
export function createNamespacedStorage(storage: HostStorage, pluginId: string): HostStorage {
  const trimmed = pluginId.trim();
  if (trimmed === "" || trimmed !== pluginId) {
    throw new Error(`Invalid storage namespace pluginId "${pluginId}": must be non-empty and trimmed.`);
  }
  const prefix = `ext:${trimmed}:`;
  return {
    get<T = unknown>(key: string): T | undefined {
      return storage.get<T>(`${prefix}${key}`);
    },
    set<T = unknown>(key: string, value: T): void {
      storage.set<T>(`${prefix}${key}`, value);
    },
    remove(key: string): void {
      storage.remove(`${prefix}${key}`);
    },
    keys(): readonly string[] {
      const out: string[] = [];
      for (const fullKey of storage.keys()) {
        if (fullKey.startsWith(prefix)) {
          out.push(fullKey.slice(prefix.length));
        }
      }
      return out;
    },
  };
}

/** Generic navigation target for opening an extension's settings panel. */
export interface HostSettingsTarget {
  readonly pane?: string;
  readonly section?: string;
  readonly pluginId?: string;
}

/** Platform-neutral navigation port injected into extensions by the host shell. */
export interface HostNavigation {
  openRoute(routeId: string, params?: Readonly<Record<string, unknown>>): void;
  openSettings(target: HostSettingsTarget): void;
  readonly goBack?: () => void;
}

/** Normalized live event routed from the host shell's SSE stream to subscribed extensions. */
export interface ClientLiveEvent {
  readonly topic: string;
  readonly pluginId?: string;
  readonly payload?: unknown;
  readonly emittedAt?: string;
}

/** Subscription filter matching an exact topic (or `"*"`), or scoped by `pluginId` and optional `topic`. */
export type ClientEventFilter = string | { readonly pluginId?: string; readonly topic?: string };

/** Returns `true` when `event` satisfies `filter`. */
export function matchesClientEventFilter(filter: ClientEventFilter, event: ClientLiveEvent): boolean {
  if (typeof filter === "string") {
    return filter === "*" || filter === event.topic;
  }
  if (filter.pluginId !== undefined && filter.pluginId !== event.pluginId) {
    return false;
  }
  if (filter.topic !== undefined && filter.topic !== "*" && filter.topic !== event.topic) {
    return false;
  }
  return true;
}

/** Presentation style hint for dynamically registered extension routes. */
export type ClientRoutePresentation = "screen" | "modal" | "sheet";

/** Static manifest declaration for a full-screen or modal route owned by an extension. */
export interface ClientRouteDecl {
  readonly routeId: string;
  readonly title: string;
  readonly presentation?: ClientRoutePresentation;
  /** Optional deep-link alias patterns (for example, `"item/:id"` or `"overview"`). */
  readonly aliases?: readonly string[];
}

/** Resolved dynamic route entry ready for a host shell navigator to mount. */
export interface ClientRouteEntry<TComponent = unknown> {
  readonly pluginId: string;
  readonly manifest: ClientPluginManifest;
  readonly declaration: ClientRouteDecl;
  readonly loader: () => Promise<{ default: TComponent }>;
}

/** Result of resolving a deep-link path or URI against registered extension route aliases. */
export interface ClientRouteAliasMatch<TComponent = unknown> {
  readonly pluginId: string;
  readonly routeId: string;
  readonly declaration: ClientRouteDecl;
  readonly params: Readonly<Record<string, string>>;
  readonly entry?: ClientRouteEntry<TComponent>;
}

/** Static manifest declaration for a command contributed by an extension. */
export interface ClientCommandDecl {
  readonly id: string;
  readonly title: string;
  readonly description?: string;
  readonly keywords?: readonly string[];
  readonly shortcut?: string;
}

/** Resolved command metadata exposed to command palettes and host actions. */
export interface ClientCommandEntry {
  readonly pluginId: string;
  readonly manifest: ClientPluginManifest;
  readonly declaration: ClientCommandDecl;
}

/** Typed non-UI contribution exposed by an extension for decoupled core extension points. */
export interface ClientContributionEntry<T = unknown> {
  readonly pluginId: string;
  readonly point: string;
  readonly id: string;
  readonly priority: number;
  readonly value: T;
}

/** Minimal server-reported plugin enablement entry consumed by `syncServerPlugins`. */
export interface ServerPluginDescriptor {
  readonly id: string;
  readonly enabled: boolean;
}

/** Semantic tone for host UI notifications. */
export type HostUiTone = "neutral" | "success" | "warn" | "danger";

/** Options passed to [`HostUiBridge.confirm`]. */
export interface HostUiConfirmOptions {
  readonly title: string;
  readonly message?: string;
  readonly confirmLabel?: string;
  readonly cancelLabel?: string;
  readonly destructive?: boolean;
}

/** Options passed to [`HostUiBridge.notify`]. */
export interface HostUiNotifyOptions {
  readonly title: string;
  readonly body?: string;
  readonly tone?: HostUiTone;
  readonly durationMs?: number;
}

/** Platform-neutral UI interaction port injected into extensions by the host shell. */
export interface HostUiBridge {
  confirm(options: HostUiConfirmOptions): Promise<boolean>;
  notify(options: HostUiNotifyOptions): void;
  copyText(text: string): Promise<boolean>;
  openExternal(url: string): Promise<boolean>;
}

/** Well-known host service token providing shell-agnostic confirmations, notifications, clipboard copy, and external links. */
export const HOST_UI_TOKEN: ServiceToken<HostUiBridge> = createServiceToken<HostUiBridge>("host.ui");

/** Creates a safe no-op [`HostUiBridge`] instance (suitable for tests and headless shells). */
export function createNoopHostUi(): HostUiBridge {
  return {
    confirm(): Promise<boolean> {
      return Promise.resolve(false);
    },
    notify(): void {
      // Intentional no-op for headless and test shells.
    },
    copyText(): Promise<boolean> {
      return Promise.resolve(false);
    },
    openExternal(): Promise<boolean> {
      return Promise.resolve(false);
    },
  };
}
