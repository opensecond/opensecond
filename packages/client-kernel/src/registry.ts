import type { ClientLifecycleEvent, ClientPlugin, ClientPluginContext, ServiceToken } from "./lifecycle";
import {
  validateClientManifest,
  type ClientPlatform,
  type ClientPluginManifest,
  type ClientSlotKind,
  type ClientUiSlotDecl,
} from "./manifest";

/** Dynamic loader returning a lazily loaded UI slot component. */
export type ClientSlotLoader<TComponent = unknown> = () => Promise<{ default: TComponent }>;

/** Resolved slot entry ready for a platform shell to mount. */
export interface ClientSlotEntry<TComponent = unknown> {
  readonly pluginId: string;
  readonly manifest: ClientPluginManifest;
  readonly declaration: ClientUiSlotDecl;
  readonly loader: ClientSlotLoader<TComponent>;
}

/** Snapshot metadata describing one registered plugin. */
export interface ClientPluginRecord {
  readonly manifest: ClientPluginManifest;
  readonly enabled: boolean;
  readonly order: number;
}

/** Per-event dispatch summary reporting isolated plugin failures without aborting siblings. */
export interface LifecycleDispatchResult {
  readonly ok: readonly string[];
  readonly failed: readonly { readonly pluginId: string; readonly error: unknown }[];
}

/** Configuration options for [`createClientKernel`]. */
export interface ClientKernelOptions {
  readonly platform: ClientPlatform;
  readonly onPluginError?: (pluginId: string, event: ClientLifecycleEvent, error: unknown) => void;
}

/** Domain-neutral client microkernel managing services, plugins, slots, and lifecycle dispatch. */
export interface ClientKernel {
  readonly platform: ClientPlatform;
  registerService<T>(token: ServiceToken<T>, value: T): void;
  getService<T>(token: ServiceToken<T>): T | undefined;
  requireService<T>(token: ServiceToken<T>): T;
  hasService<T>(token: ServiceToken<T>): boolean;
  registerPlugin(plugin: ClientPlugin): boolean;
  enablePlugin(pluginId: string): boolean;
  disablePlugin(pluginId: string): boolean;
  isPluginEnabled(pluginId: string): boolean;
  listPlugins(): readonly ClientPluginRecord[];
  registerSlot<TComponent = unknown>(pluginId: string, slotId: string, loader: ClientSlotLoader<TComponent>): void;
  unregisterSlot(pluginId: string, slotId: string): boolean;
  resolveSlots<TComponent = unknown>(slotKind: ClientSlotKind): readonly ClientSlotEntry<TComponent>[];
  dispatchLifecycle(event: ClientLifecycleEvent): Promise<LifecycleDispatchResult>;
  subscribe(listener: () => void): () => void;
  getVersion(): number;
}

interface StoredPlugin {
  readonly plugin: ClientPlugin;
  enabled: boolean;
  readonly order: number;
  readonly context: ClientPluginContext;
}

interface StoredSlot {
  readonly pluginId: string;
  readonly slotId: string;
  readonly loader: ClientSlotLoader;
  readonly order: number;
}

function slotKey(pluginId: string, slotId: string): string {
  return `${pluginId}:${slotId}`;
}

function isPlatformSupported(manifest: ClientPluginManifest, platform: ClientPlatform): boolean {
  const platforms = manifest.platforms;
  if (!platforms || platforms.length === 0) return true;
  return platforms.includes(platform);
}

/** Resolves registered plugins in deterministic topological dependency order; rejects missing or cyclic deps. */
function resolveDependencyOrder(plugins: Map<string, StoredPlugin>): StoredPlugin[] {
  const sorted = [...plugins.values()].sort((a, b) => a.order - b.order);
  const visited = new Set<string>();
  const visiting = new Set<string>();
  const ordered: StoredPlugin[] = [];

  const visit = (entry: StoredPlugin, trail: string[]): void => {
    const id = entry.plugin.manifest.id;
    if (visited.has(id)) return;
    if (visiting.has(id)) {
      const cycleStart = trail.indexOf(id);
      const cycle = [...trail.slice(cycleStart), id].join(" -> ");
      throw new Error(`Circular client plugin dependency detected: ${cycle}`);
    }
    visiting.add(id);
    trail.push(id);
    for (const depId of entry.plugin.manifest.dependsOn ?? []) {
      const dep = plugins.get(depId);
      if (!dep) {
        throw new Error(`Client plugin "${id}" depends on unregistered plugin "${depId}".`);
      }
      visit(dep, trail);
    }
    trail.pop();
    visiting.delete(id);
    visited.add(id);
    ordered.push(entry);
  };

  for (const entry of sorted) {
    visit(entry, []);
  }
  return ordered;
}

async function runPluginHook(entry: StoredPlugin, event: ClientLifecycleEvent): Promise<boolean> {
  const hooks = entry.plugin.hooks;
  if (!hooks || !entry.plugin.manifest.capabilities.includes("lifecycle")) return false;
  switch (event.type) {
    case "boot":
      if (!hooks.onBoot) return false;
      await hooks.onBoot(entry.context, event);
      return true;
    case "foreground":
      if (!hooks.onForeground) return false;
      await hooks.onForeground(entry.context);
      return true;
    case "background":
      if (!hooks.onBackground) return false;
      await hooks.onBackground(entry.context);
      return true;
    case "network_change":
      if (!hooks.onNetworkChange) return false;
      await hooks.onNetworkChange(entry.context, event);
      return true;
    case "server_change":
      if (!hooks.onServerChange) return false;
      await hooks.onServerChange(entry.context, event);
      return true;
    case "sign_out":
      if (!hooks.onSignOut) return false;
      await hooks.onSignOut(entry.context, event);
      return true;
  }
}

/** Instantiates a fresh, domain-neutral client microkernel host for a single app shell. */
export function createClientKernel(options: ClientKernelOptions): ClientKernel {
  const services = new Map<string, unknown>();
  const plugins = new Map<string, StoredPlugin>();
  const slots = new Map<string, StoredSlot>();
  const listeners = new Set<() => void>();
  let version = 0;
  let nextPluginOrder = 0;
  let nextSlotOrder = 0;

  const notify = (): void => {
    version += 1;
    for (const listener of listeners) {
      listener();
    }
  };

  const registerService = <T>(token: ServiceToken<T>, value: T): void => {
    services.set(token.id, value);
    notify();
  };

  const getService = <T>(token: ServiceToken<T>): T | undefined => {
    if (!services.has(token.id)) return undefined;
    return services.get(token.id) as T;
  };

  const requireService = <T>(token: ServiceToken<T>): T => {
    if (!services.has(token.id)) {
      throw new Error(`Required client kernel service "${token.id}" is not registered.`);
    }
    return services.get(token.id) as T;
  };

  const hasService = <T>(token: ServiceToken<T>): boolean => services.has(token.id);

  const registerSlot = <TComponent = unknown>(pluginId: string, slotId: string, loader: ClientSlotLoader<TComponent>): void => {
    const entry = plugins.get(pluginId);
    if (!entry) {
      throw new Error(`Cannot register slot "${slotId}" for unregistered plugin "${pluginId}".`);
    }
    const decl = entry.plugin.manifest.uiSlots?.find((s) => s.slotId === slotId);
    if (!decl) {
      throw new Error(`Plugin "${pluginId}" does not declare uiSlot "${slotId}" in its manifest.`);
    }
    slots.set(slotKey(pluginId, slotId), {
      pluginId,
      slotId,
      loader,
      order: nextSlotOrder++,
    });
    notify();
  };

  const unregisterSlot = (pluginId: string, slotId: string): boolean => {
    const removed = slots.delete(slotKey(pluginId, slotId));
    if (removed) notify();
    return removed;
  };

  const registerPlugin = (plugin: ClientPlugin): boolean => {
    validateClientManifest(plugin.manifest);
    const id = plugin.manifest.id;
    if (plugins.has(id)) {
      throw new Error(`Client plugin "${id}" is already registered.`);
    }
    if (!isPlatformSupported(plugin.manifest, options.platform)) {
      return false;
    }

    const context: ClientPluginContext = {
      platform: options.platform,
      pluginId: id,
      getService,
      requireService,
      hasService,
      registerSlot: (slotId, loader) => registerSlot(id, slotId, loader),
      unregisterSlot: (slotId) => {
        unregisterSlot(id, slotId);
      },
    };

    const stored: StoredPlugin = {
      plugin,
      enabled: plugin.manifest.defaultEnabled ?? true,
      order: nextPluginOrder++,
      context,
    };
    plugins.set(id, stored);
    try {
      plugin.setup?.(context);
    } catch (error) {
      plugins.delete(id);
      for (const [k, s] of slots) {
        if (s.pluginId === id) slots.delete(k);
      }
      throw error;
    }
    notify();
    return true;
  };

  const setPluginEnabled = (pluginId: string, enabled: boolean): boolean => {
    const entry = plugins.get(pluginId);
    if (!entry) return false;
    if (entry.enabled === enabled) return true;
    entry.enabled = enabled;
    notify();
    return true;
  };

  const listPlugins = (): readonly ClientPluginRecord[] =>
    [...plugins.values()]
      .sort((a, b) => a.order - b.order)
      .map((entry) => ({ manifest: entry.plugin.manifest, enabled: entry.enabled, order: entry.order }));

  const resolveSlots = <TComponent = unknown>(slotKind: ClientSlotKind): readonly ClientSlotEntry<TComponent>[] => {
    const matched: { entry: ClientSlotEntry<TComponent>; order: number }[] = [];
    for (const stored of slots.values()) {
      const pluginEntry = plugins.get(stored.pluginId);
      if (!pluginEntry || !pluginEntry.enabled) continue;
      const decl = pluginEntry.plugin.manifest.uiSlots?.find((s) => s.slotId === stored.slotId);
      if (!decl || decl.slot !== slotKind) continue;
      matched.push({
        entry: {
          pluginId: stored.pluginId,
          manifest: pluginEntry.plugin.manifest,
          declaration: decl,
          loader: stored.loader as ClientSlotLoader<TComponent>,
        },
        order: stored.order,
      });
    }
    matched.sort((a, b) => b.entry.declaration.priority - a.entry.declaration.priority || a.order - b.order);
    return matched.map((item) => item.entry);
  };

  const dispatchLifecycle = async (event: ClientLifecycleEvent): Promise<LifecycleDispatchResult> => {
    const ordered = resolveDependencyOrder(plugins);
    const ok: string[] = [];
    const failed: { pluginId: string; error: unknown }[] = [];
    for (const entry of ordered) {
      if (!entry.enabled) continue;
      try {
        const ran = await runPluginHook(entry, event);
        if (ran) ok.push(entry.plugin.manifest.id);
      } catch (error) {
        failed.push({ pluginId: entry.plugin.manifest.id, error });
        options.onPluginError?.(entry.plugin.manifest.id, event, error);
      }
    }
    return { ok, failed };
  };

  const subscribe = (listener: () => void): (() => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  };

  return {
    platform: options.platform,
    registerService,
    getService,
    requireService,
    hasService,
    registerPlugin,
    enablePlugin: (id) => setPluginEnabled(id, true),
    disablePlugin: (id) => setPluginEnabled(id, false),
    isPluginEnabled: (id) => plugins.get(id)?.enabled ?? false,
    listPlugins,
    registerSlot,
    unregisterSlot,
    resolveSlots,
    dispatchLifecycle,
    subscribe,
    getVersion: () => version,
  };
}
