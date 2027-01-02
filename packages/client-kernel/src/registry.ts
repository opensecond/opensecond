import {
  CONTRIBUTION_POINT_AVATAR_DECORATORS,
  CONTRIBUTION_POINT_COMPOSER_MENTION_PROVIDERS,
  CONTRIBUTION_POINT_MESSAGE_DECORATORS,
  CONTRIBUTION_POINT_ROOM_HEADER_EXTENSIONS,
  CONTRIBUTION_POINT_ROOM_INSPECTOR_PANELS,
  CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES,
  matchRouteAliasPattern,
  type AvatarDecoratorContribution,
  type ComposerMentionProviderContribution,
  type MessageDecoratorContribution,
  type RoomHeaderExtensionContribution,
  type RoomInspectorPanelContribution,
  type RoomViewOverrideContribution,
} from "./contributions";
import {
  CompositeDisposable,
  createNamespacedStorage,
  matchesClientEventFilter,
  toDisposable,
  type ClientCommandEntry,
  type ClientContributionEntry,
  type ClientEventFilter,
  type ClientLiveEvent,
  type ClientRouteAliasMatch,
  type ClientRouteEntry,
  type Disposable,
  type HostStorage,
  type ServerPluginDescriptor,
} from "./host";
import { HOST_STORAGE_TOKEN, type ClientLifecycleEvent, type ClientPlugin, type ClientPluginContext, type ServiceToken } from "./lifecycle";
import { HOST_MESSAGE_BLOCKS_TOKEN } from "./messageBlocks";
import {
  validateClientManifest,
  type ClientActivationEvent,
  type ClientPlatform,
  type ClientPluginManifest,
  type ClientSlotKind,
  type ClientUiSlotDecl,
} from "./manifest";

/** Dynamic loader returning a lazily loaded UI slot component. */
export type ClientSlotLoader<TComponent = unknown> = () => Promise<{ default: TComponent }>;

/** Dynamic loader returning a lazily activated client plugin module. */
export type ClientLazyPluginLoader = () => Promise<ClientPlugin | { default: ClientPlugin }>;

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
  readonly activated?: boolean;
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
  readonly onEventError?: (pluginId: string, event: ClientLiveEvent, error: unknown) => void;
}

/** Domain-neutral client microkernel managing services, plugins, slots, routes, commands, contributions, events, and lifecycle dispatch. */
export interface ClientKernel {
  readonly platform: ClientPlatform;
  registerService<T>(token: ServiceToken<T>, value: T): void;
  getService<T>(token: ServiceToken<T>): T | undefined;
  requireService<T>(token: ServiceToken<T>): T;
  hasService<T>(token: ServiceToken<T>): boolean;
  registerPlugin(plugin: ClientPlugin): boolean;
  registerLazyPlugin(manifest: ClientPluginManifest, loader: ClientLazyPluginLoader): boolean;
  isPluginActivated(pluginId: string): boolean;
  activatePlugin(pluginId: string): Promise<boolean>;
  activateForEvent(trigger: ClientActivationEvent): Promise<readonly string[]>;
  unregisterPlugin(pluginId: string): boolean;
  enablePlugin(pluginId: string): boolean;
  disablePlugin(pluginId: string): boolean;
  isPluginEnabled(pluginId: string): boolean;
  syncServerPlugins(descriptors: readonly ServerPluginDescriptor[]): void;
  listPlugins(): readonly ClientPluginRecord[];
  registerSlot<TComponent = unknown>(pluginId: string, slotId: string, loader: ClientSlotLoader<TComponent>): void;
  unregisterSlot(pluginId: string, slotId: string): boolean;
  resolveSlots<TComponent = unknown>(slotKind: ClientSlotKind): readonly ClientSlotEntry<TComponent>[];
  resolveRoute<TComponent = unknown>(routeId: string): ClientRouteEntry<TComponent> | undefined;
  resolveRoutes<TComponent = unknown>(): readonly ClientRouteEntry<TComponent>[];
  resolveRouteByAlias<TComponent = unknown>(pathOrUri: string): ClientRouteAliasMatch<TComponent> | undefined;
  listCommands(): readonly ClientCommandEntry[];
  executeCommand(commandId: string, context?: Readonly<Record<string, unknown>>): Promise<boolean>;
  resolveContributions<T = unknown>(point: string): readonly ClientContributionEntry<T>[];
  resolveRoomViewOverrides<TContext = unknown, TOutput = unknown>(): readonly ClientContributionEntry<
    RoomViewOverrideContribution<TContext, TOutput>
  >[];
  resolveAvatarDecorators<TContext = unknown, TOutput = unknown>(): readonly ClientContributionEntry<
    AvatarDecoratorContribution<TContext, TOutput>
  >[];
  resolveMessageDecorators<TContext = unknown, TOutput = unknown>(): readonly ClientContributionEntry<
    MessageDecoratorContribution<TContext, TOutput>
  >[];
  resolveComposerMentionProviders<TContext = unknown, TOutput = unknown>(): readonly ClientContributionEntry<
    ComposerMentionProviderContribution<TContext, TOutput>
  >[];
  resolveRoomHeaderExtensions<TContext = unknown, TOutput = unknown>(): readonly ClientContributionEntry<
    RoomHeaderExtensionContribution<TContext, TOutput>
  >[];
  resolveRoomInspectorPanels<TContext = unknown, TOutput = unknown>(): readonly ClientContributionEntry<
    RoomInspectorPanelContribution<TContext, TOutput>
  >[];
  emitEvent(event: ClientLiveEvent): number;
  dispatchLifecycle(event: ClientLifecycleEvent): Promise<LifecycleDispatchResult>;
  subscribe(listener: () => void): () => void;
  getVersion(): number;
}

interface StoredPlugin {
  readonly plugin: ClientPlugin;
  enabled: boolean;
  readonly order: number;
  readonly context: ClientPluginContext;
  readonly disposables: CompositeDisposable;
}

interface StoredLazyPlugin {
  readonly manifest: ClientPluginManifest;
  readonly loader: ClientLazyPluginLoader;
  enabled: boolean;
  readonly order: number;
  inFlight: Promise<boolean> | null;
}

function unwrapLoadedPlugin(loaded: ClientPlugin | { default: ClientPlugin }): ClientPlugin {
  if ("default" in loaded) {
    return loaded.default;
  }
  return loaded;
}

interface StoredSlot {
  readonly pluginId: string;
  readonly slotId: string;
  readonly loader: ClientSlotLoader;
  readonly order: number;
}

interface StoredRoute {
  readonly pluginId: string;
  readonly routeId: string;
  readonly loader: ClientSlotLoader;
  readonly order: number;
}

interface StoredCommand {
  readonly pluginId: string;
  readonly commandId: string;
  readonly handler: (context?: Readonly<Record<string, unknown>>) => void | Promise<void>;
  readonly order: number;
}

interface StoredContribution {
  readonly pluginId: string;
  readonly point: string;
  readonly id: string;
  readonly priority: number;
  readonly value: unknown;
  readonly order: number;
}

interface StoredEventSub {
  readonly subId: number;
  readonly pluginId: string;
  readonly filter: ClientEventFilter;
  readonly handler: (event: ClientLiveEvent) => void;
}

function slotKey(pluginId: string, slotId: string): string {
  return `${pluginId}:${slotId}`;
}

function contributionKey(pluginId: string, point: string, id: string): string {
  return `${pluginId}:${point}:${id}`;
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
  const lazyPlugins = new Map<string, StoredLazyPlugin>();
  const slots = new Map<string, StoredSlot>();
  const routes = new Map<string, StoredRoute>();
  const commands = new Map<string, StoredCommand>();
  const contributions = new Map<string, StoredContribution>();
  const eventSubs = new Map<number, StoredEventSub>();
  const listeners = new Set<() => void>();
  let version = 0;
  let nextPluginOrder = 0;
  let nextSlotOrder = 0;
  let nextRouteOrder = 0;
  let nextCommandOrder = 0;
  let nextContributionOrder = 0;
  let nextEventSubId = 0;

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

  const clearPluginRegistrations = (pluginId: string): void => {
    for (const [k, s] of slots) {
      if (s.pluginId === pluginId) slots.delete(k);
    }
    for (const [k, r] of routes) {
      if (r.pluginId === pluginId) routes.delete(k);
    }
    for (const [k, c] of commands) {
      if (c.pluginId === pluginId) commands.delete(k);
    }
    for (const [k, item] of contributions) {
      if (item.pluginId === pluginId) contributions.delete(k);
    }
    for (const [k, sub] of eventSubs) {
      if (sub.pluginId === pluginId) eventSubs.delete(k);
    }
  };

  const createPluginEntry = (plugin: ClientPlugin, enabled: boolean, order: number): StoredPlugin => {
    const id = plugin.manifest.id;
    const disposables = new CompositeDisposable();
    const namespacedStorageCache = new WeakMap<HostStorage, HostStorage>();

    const getStorage = (): HostStorage | undefined => {
      const base = getService(HOST_STORAGE_TOKEN);
      if (!base) return undefined;
      const existing = namespacedStorageCache.get(base);
      if (existing) return existing;
      const wrapped = createNamespacedStorage(base, id);
      namespacedStorageCache.set(base, wrapped);
      return wrapped;
    };

    const onEvent = (filter: ClientEventFilter, handler: (event: ClientLiveEvent) => void): Disposable => {
      if (!plugin.manifest.capabilities.includes("events")) {
        throw new Error(`Plugin "${id}" must declare the "events" capability before subscribing via onEvent.`);
      }
      const subId = nextEventSubId++;
      eventSubs.set(subId, { subId, pluginId: id, filter, handler });
      return toDisposable(() => {
        eventSubs.delete(subId);
      });
    };

    const registerRoute = <TComponent = unknown>(routeId: string, loader: () => Promise<{ default: TComponent }>): Disposable => {
      const decl = plugin.manifest.routes?.find((r) => r.routeId === routeId);
      if (!decl) {
        throw new Error(`Plugin "${id}" does not declare route "${routeId}" in its manifest.`);
      }
      const key = slotKey(id, routeId);
      routes.set(key, { pluginId: id, routeId, loader, order: nextRouteOrder++ });
      notify();
      return toDisposable(() => {
        if (routes.delete(key)) notify();
      });
    };

    const registerCommand = (
      commandId: string,
      handler: (context?: Readonly<Record<string, unknown>>) => void | Promise<void>,
    ): Disposable => {
      const decl = plugin.manifest.commands?.find((c) => c.id === commandId);
      if (!decl) {
        throw new Error(`Plugin "${id}" does not declare command "${commandId}" in its manifest.`);
      }
      const key = slotKey(id, commandId);
      commands.set(key, { pluginId: id, commandId, handler, order: nextCommandOrder++ });
      notify();
      return toDisposable(() => {
        if (commands.delete(key)) notify();
      });
    };

    const registerContribution = <T>(point: string, contribId: string, value: T, priority = 0): Disposable => {
      const trimmedPoint = point.trim();
      const trimmedId = contribId.trim();
      if (trimmedPoint === "" || trimmedPoint !== point) {
        throw new Error(`Plugin "${id}" contribution point "${point}" must be non-empty and trimmed.`);
      }
      if (trimmedId === "" || trimmedId !== contribId) {
        throw new Error(`Plugin "${id}" contribution id "${contribId}" must be non-empty and trimmed.`);
      }
      if (!Number.isFinite(priority)) {
        throw new Error(`Plugin "${id}" contribution "${point}:${contribId}" priority must be a finite number.`);
      }
      const key = contributionKey(id, point, contribId);
      contributions.set(key, {
        pluginId: id,
        point,
        id: contribId,
        priority,
        value,
        order: nextContributionOrder++,
      });
      notify();
      return toDisposable(() => {
        if (contributions.delete(key)) notify();
      });
    };

    const context: ClientPluginContext = {
      platform: options.platform,
      pluginId: id,
      getService,
      requireService,
      hasService,
      getStorage,
      addDisposable: (item) => {
        disposables.add(item);
      },
      registerSlot: (slotId, loader) => registerSlot(id, slotId, loader),
      unregisterSlot: (slotId) => {
        unregisterSlot(id, slotId);
      },
      onEvent,
      registerRoute,
      registerCommand,
      registerContribution,
    };

    return {
      plugin,
      enabled,
      order,
      context,
      disposables,
    };
  };

  const registerPlugin = (plugin: ClientPlugin): boolean => {
    validateClientManifest(plugin.manifest);
    const id = plugin.manifest.id;
    if (plugins.has(id) || lazyPlugins.has(id)) {
      throw new Error(`Client plugin "${id}" is already registered.`);
    }
    if (!isPlatformSupported(plugin.manifest, options.platform)) {
      return false;
    }

    const stored = createPluginEntry(plugin, plugin.manifest.defaultEnabled ?? true, nextPluginOrder++);
    plugins.set(id, stored);
    try {
      plugin.setup?.(stored.context);
    } catch (error) {
      plugins.delete(id);
      clearPluginRegistrations(id);
      try {
        stored.disposables.dispose();
      } catch {
        // Preserve the original setup error during rollback.
      }
      throw error;
    }
    notify();
    return true;
  };

  const registerLazyPlugin = (manifest: ClientPluginManifest, loader: ClientLazyPluginLoader): boolean => {
    validateClientManifest(manifest);
    const id = manifest.id;
    if (plugins.has(id) || lazyPlugins.has(id)) {
      throw new Error(`Client plugin "${id}" is already registered.`);
    }
    if (!isPlatformSupported(manifest, options.platform)) {
      return false;
    }

    lazyPlugins.set(id, {
      manifest,
      loader,
      enabled: manifest.defaultEnabled ?? true,
      order: nextPluginOrder++,
      inFlight: null,
    });
    notify();
    return true;
  };

  const isPluginActivated = (pluginId: string): boolean => plugins.has(pluginId);

  const activatePlugin = (pluginId: string): Promise<boolean> => {
    const active = plugins.get(pluginId);
    if (active) {
      return Promise.resolve(active.enabled);
    }
    const lazyEntry = lazyPlugins.get(pluginId);
    if (!lazyEntry || !lazyEntry.enabled) {
      return Promise.resolve(false);
    }
    if (lazyEntry.inFlight) {
      return lazyEntry.inFlight;
    }

    const run = async (): Promise<boolean> => {
      let raw: ClientPlugin | { default: ClientPlugin };
      try {
        raw = await lazyEntry.loader();
      } catch (error) {
        if (lazyPlugins.get(pluginId) !== lazyEntry) return false;
        throw error;
      }

      if (lazyPlugins.get(pluginId) !== lazyEntry) return false;
      if (!lazyEntry.enabled) return false;

      const plugin = unwrapLoadedPlugin(raw);
      if (typeof plugin !== "object" || plugin === null || typeof plugin.manifest !== "object" || plugin.manifest === null) {
        throw new Error(`Lazy client plugin "${pluginId}" loader did not return a valid plugin object.`);
      }
      if (plugin.manifest.id !== pluginId) {
        throw new Error(`Lazy client plugin "${pluginId}" loaded mismatched manifest id "${plugin.manifest.id}".`);
      }
      validateClientManifest(plugin.manifest);

      const stored = createPluginEntry(plugin, lazyEntry.enabled, lazyEntry.order);
      lazyPlugins.delete(pluginId);
      plugins.set(pluginId, stored);
      try {
        plugin.setup?.(stored.context);
      } catch (error) {
        plugins.delete(pluginId);
        lazyPlugins.set(pluginId, lazyEntry);
        clearPluginRegistrations(pluginId);
        try {
          stored.disposables.dispose();
        } catch {
          // Preserve the original setup error during rollback.
        }
        throw error;
      }
      notify();
      return true;
    };

    const promise = run().finally(() => {
      if (lazyEntry.inFlight === promise) {
        lazyEntry.inFlight = null;
      }
    });
    lazyEntry.inFlight = promise;
    return promise;
  };

  const activateForEvent = async (trigger: ClientActivationEvent): Promise<readonly string[]> => {
    const matchingIds = [...lazyPlugins.values()]
      .filter((entry) => entry.enabled && (entry.manifest.activationEvents?.some((ev) => ev === "*" || ev === trigger) ?? false))
      .sort((a, b) => a.order - b.order)
      .map((entry) => entry.manifest.id);

    const results = await Promise.all(
      matchingIds.map(async (pluginId): Promise<string | null> => {
        try {
          const activated = await activatePlugin(pluginId);
          return activated ? pluginId : null;
        } catch (error) {
          if (trigger === "onBoot") {
            try {
              options.onPluginError?.(pluginId, { type: "boot", serverId: null }, error);
            } catch {
              // Fault-isolated activation must not abort sibling plugins.
            }
          }
          return null;
        }
      }),
    );

    const activatedIds: string[] = [];
    for (const pluginId of results) {
      if (pluginId !== null) activatedIds.push(pluginId);
    }
    return activatedIds;
  };

  const unregisterPlugin = (pluginId: string): boolean => {
    const entry = plugins.get(pluginId);
    if (!entry) {
      const lazyEntry = lazyPlugins.get(pluginId);
      if (!lazyEntry) return false;
      lazyPlugins.delete(pluginId);
      lazyEntry.inFlight = null;
      notify();
      return true;
    }
    plugins.delete(pluginId);
    clearPluginRegistrations(pluginId);
    try {
      getService(HOST_MESSAGE_BLOCKS_TOKEN)?.unregisterByPlugin(pluginId);
    } catch {
      // Unregistration must always finish detaching plugin state.
    }
    try {
      entry.disposables.dispose();
    } catch {
      // Unregistration must always finish detaching plugin state.
    }
    try {
      entry.plugin.dispose?.();
    } catch {
      // Unregistration must always finish detaching plugin state.
    }
    notify();
    return true;
  };

  const setPluginEnabled = (pluginId: string, enabled: boolean): boolean => {
    const entry = plugins.get(pluginId);
    if (entry) {
      if (entry.enabled === enabled) return true;
      entry.enabled = enabled;
      notify();
      return true;
    }
    const lazyEntry = lazyPlugins.get(pluginId);
    if (lazyEntry) {
      if (lazyEntry.enabled === enabled) return true;
      lazyEntry.enabled = enabled;
      notify();
      return true;
    }
    return false;
  };

  const syncServerPlugins = (descriptors: readonly ServerPluginDescriptor[]): void => {
    const byId = new Map<string, boolean>();
    for (const desc of descriptors) {
      byId.set(desc.id, desc.enabled);
    }
    let changed = false;
    for (const [id, entry] of plugins) {
      let nextEnabled: boolean | undefined;
      if (byId.has(id)) {
        nextEnabled = byId.get(id);
      } else if (entry.plugin.manifest.serverManaged === true) {
        nextEnabled = false;
      }
      if (nextEnabled !== undefined && entry.enabled !== nextEnabled) {
        entry.enabled = nextEnabled;
        changed = true;
      }
    }
    for (const [id, entry] of lazyPlugins) {
      let nextEnabled: boolean | undefined;
      if (byId.has(id)) {
        nextEnabled = byId.get(id);
      } else if (entry.manifest.serverManaged === true) {
        nextEnabled = false;
      }
      if (nextEnabled !== undefined && entry.enabled !== nextEnabled) {
        entry.enabled = nextEnabled;
        changed = true;
      }
    }
    if (changed) notify();
  };

  const resolveRoutes = <TComponent = unknown>(): readonly ClientRouteEntry<TComponent>[] => {
    const matched: { entry: ClientRouteEntry<TComponent>; order: number }[] = [];
    for (const stored of routes.values()) {
      const pluginEntry = plugins.get(stored.pluginId);
      if (!pluginEntry || !pluginEntry.enabled) continue;
      const decl = pluginEntry.plugin.manifest.routes?.find((r) => r.routeId === stored.routeId);
      if (!decl) continue;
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
    matched.sort((a, b) => a.order - b.order);
    return matched.map((item) => item.entry);
  };

  const resolveRoute = <TComponent = unknown>(routeId: string): ClientRouteEntry<TComponent> | undefined =>
    resolveRoutes<TComponent>().find((entry) => entry.declaration.routeId === routeId);

  const listCommands = (): readonly ClientCommandEntry[] => {
    const matched: { entry: ClientCommandEntry; order: number }[] = [];
    for (const stored of commands.values()) {
      const pluginEntry = plugins.get(stored.pluginId);
      if (!pluginEntry || !pluginEntry.enabled) continue;
      const decl = pluginEntry.plugin.manifest.commands?.find((c) => c.id === stored.commandId);
      if (!decl) continue;
      matched.push({
        entry: {
          pluginId: stored.pluginId,
          manifest: pluginEntry.plugin.manifest,
          declaration: decl,
        },
        order: stored.order,
      });
    }
    matched.sort((a, b) => a.order - b.order);
    return matched.map((item) => item.entry);
  };

  const executeCommand = async (commandId: string, context?: Readonly<Record<string, unknown>>): Promise<boolean> => {
    const candidates = [...commands.values()]
      .filter((stored) => {
        if (stored.commandId !== commandId) return false;
        const pluginEntry = plugins.get(stored.pluginId);
        return Boolean(pluginEntry && pluginEntry.enabled);
      })
      .sort((a, b) => a.order - b.order);
    const target = candidates[0];
    if (!target) return false;
    await target.handler(context);
    return true;
  };

  const resolveContributions = <T = unknown>(point: string): readonly ClientContributionEntry<T>[] => {
    const matched: { entry: ClientContributionEntry<T>; order: number }[] = [];
    for (const stored of contributions.values()) {
      if (stored.point !== point) continue;
      const pluginEntry = plugins.get(stored.pluginId);
      if (!pluginEntry || !pluginEntry.enabled) continue;
      matched.push({
        entry: {
          pluginId: stored.pluginId,
          point: stored.point,
          id: stored.id,
          priority: stored.priority,
          value: stored.value as T,
        },
        order: stored.order,
      });
    }
    matched.sort((a, b) => b.entry.priority - a.entry.priority || a.order - b.order);
    return matched.map((item) => item.entry);
  };

  const resolveRouteByAlias = <TComponent = unknown>(pathOrUri: string): ClientRouteAliasMatch<TComponent> | undefined => {
    const candidates: { pluginId: string; order: number; routes: readonly import("./host").ClientRouteDecl[] }[] = [];
    for (const entry of plugins.values()) {
      if (!entry.enabled || !entry.plugin.manifest.routes?.length) continue;
      candidates.push({ pluginId: entry.plugin.manifest.id, order: entry.order, routes: entry.plugin.manifest.routes });
    }
    for (const entry of lazyPlugins.values()) {
      if (!entry.enabled || !entry.manifest.routes?.length) continue;
      candidates.push({ pluginId: entry.manifest.id, order: entry.order, routes: entry.manifest.routes });
    }
    candidates.sort((a, b) => a.order - b.order);
    for (const candidate of candidates) {
      for (const decl of candidate.routes) {
        if (!decl.aliases?.length) continue;
        for (const alias of decl.aliases) {
          const params = matchRouteAliasPattern(alias, pathOrUri);
          if (params !== null) {
            const entry = resolveRoute<TComponent>(decl.routeId);
            return entry !== undefined
              ? { pluginId: candidate.pluginId, routeId: decl.routeId, declaration: decl, params, entry }
              : { pluginId: candidate.pluginId, routeId: decl.routeId, declaration: decl, params };
          }
        }
      }
    }
    return undefined;
  };

  const resolveRoomViewOverrides = <TContext = unknown, TOutput = unknown>() =>
    resolveContributions<RoomViewOverrideContribution<TContext, TOutput>>(CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES);

  const resolveAvatarDecorators = <TContext = unknown, TOutput = unknown>() =>
    resolveContributions<AvatarDecoratorContribution<TContext, TOutput>>(CONTRIBUTION_POINT_AVATAR_DECORATORS);

  const resolveMessageDecorators = <TContext = unknown, TOutput = unknown>() =>
    resolveContributions<MessageDecoratorContribution<TContext, TOutput>>(CONTRIBUTION_POINT_MESSAGE_DECORATORS);

  const resolveComposerMentionProviders = <TContext = unknown, TOutput = unknown>() =>
    resolveContributions<ComposerMentionProviderContribution<TContext, TOutput>>(CONTRIBUTION_POINT_COMPOSER_MENTION_PROVIDERS);

  const resolveRoomHeaderExtensions = <TContext = unknown, TOutput = unknown>() =>
    resolveContributions<RoomHeaderExtensionContribution<TContext, TOutput>>(CONTRIBUTION_POINT_ROOM_HEADER_EXTENSIONS);

  const resolveRoomInspectorPanels = <TContext = unknown, TOutput = unknown>() =>
    resolveContributions<RoomInspectorPanelContribution<TContext, TOutput>>(CONTRIBUTION_POINT_ROOM_INSPECTOR_PANELS);

  const emitEvent = (event: ClientLiveEvent): number => {
    let delivered = 0;
    const snapshot = [...eventSubs.values()];
    for (const sub of snapshot) {
      if (!eventSubs.has(sub.subId)) continue;
      const pluginEntry = plugins.get(sub.pluginId);
      if (!pluginEntry || !pluginEntry.enabled) continue;
      if (!matchesClientEventFilter(sub.filter, event)) continue;
      delivered += 1;
      try {
        sub.handler(event);
      } catch (error) {
        options.onEventError?.(sub.pluginId, event, error);
      }
    }
    return delivered;
  };

  const listPlugins = (): readonly ClientPluginRecord[] => {
    const records: ClientPluginRecord[] = [];
    for (const entry of plugins.values()) {
      records.push({ manifest: entry.plugin.manifest, enabled: entry.enabled, order: entry.order, activated: true });
    }
    for (const entry of lazyPlugins.values()) {
      records.push({ manifest: entry.manifest, enabled: entry.enabled, order: entry.order, activated: false });
    }
    records.sort((a, b) => a.order - b.order);
    return records;
  };

  const resolveSlots = <TComponent = unknown>(slotKind: ClientSlotKind): readonly ClientSlotEntry<TComponent>[] => {
    const matched: { entry: ClientSlotEntry<TComponent>; pluginOrder: number; order: number }[] = [];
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
        pluginOrder: pluginEntry.order,
        order: stored.order,
      });
    }
    matched.sort(
      (a, b) => b.entry.declaration.priority - a.entry.declaration.priority || a.pluginOrder - b.pluginOrder || a.order - b.order,
    );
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
    registerLazyPlugin,
    isPluginActivated,
    activatePlugin,
    activateForEvent,
    unregisterPlugin,
    enablePlugin: (id) => setPluginEnabled(id, true),
    disablePlugin: (id) => setPluginEnabled(id, false),
    isPluginEnabled: (id) => plugins.get(id)?.enabled ?? lazyPlugins.get(id)?.enabled ?? false,
    syncServerPlugins,
    listPlugins,
    registerSlot,
    unregisterSlot,
    resolveSlots,
    resolveRoute,
    resolveRoutes,
    resolveRouteByAlias,
    listCommands,
    executeCommand,
    resolveContributions,
    resolveRoomViewOverrides,
    resolveAvatarDecorators,
    resolveMessageDecorators,
    resolveComposerMentionProviders,
    resolveRoomHeaderExtensions,
    resolveRoomInspectorPanels,
    emitEvent,
    dispatchLifecycle,
    subscribe,
    getVersion: () => version,
  };
}
