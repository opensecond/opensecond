import type { ClientPlatform, ClientPluginManifest } from "./manifest";

/** Coarse link classification shared across mobile and desktop lifecycle events. */
export type ClientNetworkLinkKind = "wifi" | "cellular" | "ethernet" | "offline" | "unknown";

/** Normalized lifecycle event broadcast to enabled client plugins. */
export type ClientLifecycleEvent =
  | { readonly type: "boot"; readonly serverId: string | null }
  | { readonly type: "foreground" }
  | { readonly type: "background" }
  | { readonly type: "network_change"; readonly online: boolean; readonly link: ClientNetworkLinkKind }
  | { readonly type: "server_change"; readonly previousServerId: string | null; readonly serverId: string | null }
  | { readonly type: "sign_out"; readonly previousServerId: string | null };

/** Optional lifecycle hooks implemented by plugins declaring the `"lifecycle"` capability. */
export interface ClientPluginHooks {
  readonly onBoot?: (ctx: ClientPluginContext, event: Extract<ClientLifecycleEvent, { type: "boot" }>) => void | Promise<void>;
  readonly onForeground?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onBackground?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onNetworkChange?: (
    ctx: ClientPluginContext,
    event: Extract<ClientLifecycleEvent, { type: "network_change" }>,
  ) => void | Promise<void>;
  readonly onServerChange?: (
    ctx: ClientPluginContext,
    event: Extract<ClientLifecycleEvent, { type: "server_change" }>,
  ) => void | Promise<void>;
  readonly onSignOut?: (ctx: ClientPluginContext, event: Extract<ClientLifecycleEvent, { type: "sign_out" }>) => void | Promise<void>;
}

const SERVICE_TOKEN_BRAND: unique symbol = Symbol("opensecond.client-kernel.service-token");

/** Typed dependency-injection token shared between kernel hosts and plugins. */
export interface ServiceToken<T> {
  readonly id: string;
  readonly [SERVICE_TOKEN_BRAND]?: T;
}

/** Creates a typed service token keyed by a stable unique identifier. */
export function createServiceToken<T>(id: string): ServiceToken<T> {
  const trimmed = id.trim();
  if (trimmed === "" || trimmed !== id) {
    throw new Error(`Invalid service token id "${id}": must be non-empty and trimmed.`);
  }
  return Object.freeze({ id: trimmed });
}

/** Minimal context handed to a plugin during registration and lifecycle hooks. */
export interface ClientPluginContext {
  readonly platform: ClientPlatform;
  readonly pluginId: string;
  getService<T>(token: ServiceToken<T>): T | undefined;
  requireService<T>(token: ServiceToken<T>): T;
  hasService<T>(token: ServiceToken<T>): boolean;
  registerSlot<TComponent = unknown>(slotId: string, loader: () => Promise<{ default: TComponent }>): void;
  unregisterSlot(slotId: string): void;
}

/** Complete client plugin definition registered with [`createClientKernel`]. */
export interface ClientPlugin {
  readonly manifest: ClientPluginManifest;
  readonly hooks?: ClientPluginHooks;
  readonly setup?: (ctx: ClientPluginContext) => void;
}
