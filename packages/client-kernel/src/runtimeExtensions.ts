import type { HostHttpClient } from "./host";
import type { ClientPlugin } from "./lifecycle";
import {
  ManifestValidationError,
  validateClientManifest,
  type ClientCapability,
  type ClientPluginManifest,
  type ClientSlotKind,
  type ClientUiSlotDecl,
} from "./manifest";
import type { ClientKernel, ClientSlotLoader } from "./registry";
import { validateExtensionViewDocument, type DeclarativeViewProvider, type ExtensionViewDocument } from "./ui";

const RUNTIME_PLUGINS_PATH = "/api/plugins/runtime";
const RUNTIME_PLUGINS_RELOAD_PATH = "/api/plugins/runtime/reload";

const SLOT_KIND_MAP: Readonly<Record<ClientSlotKind, true>> = {
  tab_bar: true,
  sidebar_section: true,
  right_rail: true,
  settings_panel: true,
  task_badge: true,
  command_palette: true,
  chat_message_action: true,
  chat_header_action: true,
  composer_action: true,
};

const CAPABILITY_MAP: Readonly<Record<ClientCapability, true>> = {
  ui_slots: true,
  lifecycle: true,
  services: true,
  sync: true,
  storage: true,
  commands: true,
  events: true,
  routes: true,
};

/** Returns `true` when `value` is a recognized [`ClientSlotKind`]. */
export function isClientSlotKind(value: unknown): value is ClientSlotKind {
  return typeof value === "string" && Object.prototype.hasOwnProperty.call(SLOT_KIND_MAP, value);
}

/** Returns `true` when `value` is a recognized [`ClientCapability`]. */
export function isClientCapability(value: unknown): value is ClientCapability {
  return typeof value === "string" && Object.prototype.hasOwnProperty.call(CAPABILITY_MAP, value);
}

/** UI slot declaration reported by the server's `/api/plugins/runtime` endpoint. */
export interface RuntimeUiSlotDecl {
  readonly slot: ClientSlotKind;
  readonly slotId: string;
  readonly title: string;
  readonly priority?: number;
}

/** Single drop-in runtime extension entry reported by `/api/plugins/runtime`. */
export interface RuntimeExtensionEntry {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly description: string;
  readonly source: "runtime";
  readonly enabled: boolean;
  readonly capabilities: readonly string[];
  readonly uiSlots: readonly RuntimeUiSlotDecl[];
  readonly hasView: boolean;
  readonly mcpUrl?: string | null;
  readonly healthStatus: "healthy" | "degraded";
  readonly healthDetail?: string | null;
}

/** Response envelope returned by `GET /api/plugins/runtime` and `POST /api/plugins/runtime/reload`. */
export interface RuntimeExtensionsPage {
  readonly directory: string;
  readonly extensions: readonly RuntimeExtensionEntry[];
}

/** Typed HTTP client contract for discovering, reloading, and fetching views from runtime extensions. */
export interface RuntimeExtensionClient {
  list(signal?: AbortSignal): Promise<RuntimeExtensionsPage>;
  reload(signal?: AbortSignal): Promise<RuntimeExtensionsPage>;
  getView(id: string, signal?: AbortSignal): Promise<ExtensionViewDocument>;
}

/** Declarative view provider backed by `/api/plugins/runtime/:id/view` with manual refresh and reset controls. */
export type RuntimeExtensionViewProvider = DeclarativeViewProvider & {
  refresh(): Promise<void>;
  reset(): void;
};

/** Factory producing a lazy slot loader for a runtime extension's declarative view provider. */
export type RuntimeExtensionSlotLoaderFactory = (provider: DeclarativeViewProvider, entry: RuntimeExtensionEntry) => ClientSlotLoader;

/** Options accepted by [`createRuntimeExtensionPlugin`]. */
export interface CreateRuntimeExtensionPluginOptions {
  readonly client: RuntimeExtensionClient;
  readonly createSlotLoader?: RuntimeExtensionSlotLoaderFactory;
}

/** Options accepted by [`syncRuntimeExtensions`]. */
export interface SyncRuntimeExtensionsOptions {
  readonly createSlotLoader?: RuntimeExtensionSlotLoaderFactory;
  readonly trackedIds?: Set<string>;
  readonly signal?: AbortSignal;
}

/** Summary of changes applied by [`syncRuntimeExtensions`]. */
export interface SyncRuntimeExtensionsResult {
  readonly registered: string[];
  readonly unregistered: string[];
  readonly skipped: string[];
}

function assertNonEmptyTrimmedId(value: string, label: string): string {
  if (typeof value !== "string" || value.trim() === "" || value !== value.trim()) {
    throw new Error(`Invalid ${label}: must be a non-empty trimmed string.`);
  }
  return value;
}

function validateRuntimeExtensionsPage(page: unknown, endpoint: string): RuntimeExtensionsPage {
  if (typeof page !== "object" || page === null) {
    throw new Error(`Invalid runtime extensions response from "${endpoint}": expected an object.`);
  }
  const candidate = page as { readonly directory?: unknown; readonly extensions?: unknown };
  if (typeof candidate.directory !== "string" || !Array.isArray(candidate.extensions)) {
    throw new Error(`Invalid runtime extensions response from "${endpoint}": expected string directory and extensions array.`);
  }
  return page as RuntimeExtensionsPage;
}

function filterCapabilities(raw: readonly string[]): ClientCapability[] {
  const seen = new Set<ClientCapability>();
  const out: ClientCapability[] = [];
  if (Array.isArray(raw)) {
    for (const item of raw) {
      if (isClientCapability(item) && !seen.has(item)) {
        seen.add(item);
        out.push(item);
      }
    }
  }
  // Ensure host-owned lifecycle cleanup hooks (server_change / sign_out) always run.
  if (!seen.has("lifecycle")) {
    out.push("lifecycle");
  }
  return out;
}

function normalizeRuntimeUiSlots(pluginId: string, rawSlots: readonly RuntimeUiSlotDecl[]): ClientUiSlotDecl[] {
  if (!Array.isArray(rawSlots)) {
    throw new ManifestValidationError(pluginId, "uiSlots must be an array.");
  }
  const out: ClientUiSlotDecl[] = [];
  for (const item of rawSlots as readonly unknown[]) {
    if (typeof item !== "object" || item === null) {
      throw new ManifestValidationError(pluginId, "uiSlots entries must be objects.");
    }
    const decl = item as Record<string, unknown>;
    const slotValue: unknown = decl.slot;
    const slotId = typeof decl.slotId === "string" ? decl.slotId : "";
    const title = typeof decl.title === "string" ? decl.title : "";
    if (!isClientSlotKind(slotValue)) {
      throw new ManifestValidationError(pluginId, `uiSlot "${slotId}" has invalid slot kind "${String(slotValue)}".`);
    }
    const priority = decl.priority ?? 0;
    if (typeof priority !== "number" || !Number.isFinite(priority)) {
      throw new ManifestValidationError(pluginId, `uiSlot "${slotId}" priority must be a finite number.`);
    }
    out.push({
      slot: slotValue,
      slotId,
      title,
      priority,
    });
  }
  return out;
}

function buildLoadingDocument(extensionId: string, title?: string): ExtensionViewDocument {
  return {
    id: extensionId,
    ...(title !== undefined ? { title } : {}),
    nodes: [
      {
        kind: "notice",
        id: `${extensionId}-loading`,
        tone: "neutral",
        title: title ? `Loading ${title}…` : "Loading extension…",
      },
    ],
  };
}

function buildErrorDocument(extensionId: string, error: unknown, title?: string): ExtensionViewDocument {
  const detail = error instanceof Error && error.message.trim() !== "" ? error.message : "Failed to load extension view.";
  return {
    id: extensionId,
    ...(title !== undefined ? { title } : {}),
    nodes: [
      {
        kind: "notice",
        id: `${extensionId}-error`,
        tone: "danger",
        title: title ? `Unable to load ${title}` : "Unable to load extension view",
        body: detail,
        action: { id: "refresh", label: "Retry", variant: "secondary" },
      },
    ],
  };
}

/** Creates a [`RuntimeExtensionClient`] bound to a host shell's authenticated [`HostHttpClient`]. */
export function createRuntimeExtensionClient(http: HostHttpClient): RuntimeExtensionClient {
  return {
    async list(signal?: AbortSignal): Promise<RuntimeExtensionsPage> {
      const page = await http.get<RuntimeExtensionsPage>(RUNTIME_PLUGINS_PATH, signal ? { signal } : undefined);
      return validateRuntimeExtensionsPage(page, RUNTIME_PLUGINS_PATH);
    },
    async reload(signal?: AbortSignal): Promise<RuntimeExtensionsPage> {
      const page = await http.post<RuntimeExtensionsPage>(RUNTIME_PLUGINS_RELOAD_PATH, undefined, signal ? { signal } : undefined);
      return validateRuntimeExtensionsPage(page, RUNTIME_PLUGINS_RELOAD_PATH);
    },
    async getView(id: string, signal?: AbortSignal): Promise<ExtensionViewDocument> {
      const validatedId = assertNonEmptyTrimmedId(id, "runtime extension id");
      const path = `${RUNTIME_PLUGINS_PATH}/${encodeURIComponent(validatedId)}/view`;
      const doc = await http.get<ExtensionViewDocument>(path, signal ? { signal } : undefined);
      validateExtensionViewDocument(doc);
      return doc;
    },
  };
}

/**
 * Creates a framework-neutral [`DeclarativeViewProvider`] backed by `/api/plugins/runtime/:id/view`.
 *
 * View documents are validated with [`validateExtensionViewDocument`], memoized between updates,
 * and replaced with a safe `danger` notice document whenever loading or validation fails.
 */
export function createRuntimeExtensionViewProvider(
  extensionId: string,
  client: RuntimeExtensionClient,
  initialTitle?: string,
): RuntimeExtensionViewProvider {
  const validatedId = assertNonEmptyTrimmedId(extensionId, "runtime extension id");
  const listeners = new Set<() => void>();
  let currentDoc: ExtensionViewDocument = buildLoadingDocument(validatedId, initialTitle);
  let generation = 0;

  const notify = (): void => {
    for (const listener of listeners) {
      listener();
    }
  };

  const refresh = async (): Promise<void> => {
    const requestGen = ++generation;
    try {
      const doc = await client.getView(validatedId);
      validateExtensionViewDocument(doc);
      if (requestGen !== generation) return;
      currentDoc = doc;
      notify();
    } catch (error) {
      if (requestGen !== generation) return;
      currentDoc = buildErrorDocument(validatedId, error, initialTitle);
      notify();
    }
  };

  const reset = (): void => {
    generation += 1;
    currentDoc = buildLoadingDocument(validatedId, initialTitle);
    notify();
  };

  return {
    subscribe(listener: () => void): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    getDocument(): ExtensionViewDocument {
      return currentDoc;
    },
    refresh,
    reset,
    async onAction(event): Promise<void> {
      if (event.actionId === "refresh") {
        await refresh();
      }
    },
  };
}

/**
 * Wraps a server-reported [`RuntimeExtensionEntry`] as a validated [`ClientPlugin`].
 *
 * Unknown capabilities are filtered out cleanly, declared `uiSlots` are wired via `createSlotLoader`,
 * and cached declarative view state is reset on `server_change`, `sign_out`, and plugin disposal.
 */
export function createRuntimeExtensionPlugin(entry: RuntimeExtensionEntry, options: CreateRuntimeExtensionPluginOptions): ClientPlugin {
  return buildRuntimeExtensionPlugin(entry, options).plugin;
}

function buildRuntimeExtensionPlugin(
  entry: RuntimeExtensionEntry,
  options: CreateRuntimeExtensionPluginOptions,
): { readonly plugin: ClientPlugin; readonly provider: RuntimeExtensionViewProvider } {
  const uiSlots = normalizeRuntimeUiSlots(entry.id, entry.uiSlots);
  const capabilities = filterCapabilities(entry.capabilities);
  const manifest: ClientPluginManifest = {
    id: entry.id,
    name: entry.name,
    version: entry.version,
    description: entry.description,
    capabilities,
    ...(uiSlots.length > 0 ? { uiSlots } : {}),
    serverManaged: false,
    defaultEnabled: entry.enabled,
  };
  validateClientManifest(manifest);

  const provider = createRuntimeExtensionViewProvider(entry.id, options.client, entry.name);

  const plugin: ClientPlugin = {
    manifest,
    setup(ctx): void {
      if (!options.createSlotLoader || uiSlots.length === 0) return;
      for (const decl of uiSlots) {
        ctx.registerSlot(decl.slotId, options.createSlotLoader(provider, entry));
      }
    },
    hooks: {
      onServerChange(): void {
        provider.reset();
      },
      onSignOut(): void {
        provider.reset();
      },
    },
    dispose(): void {
      provider.reset();
    },
  };
  return { plugin, provider };
}

interface TrackedRuntimeRecord {
  readonly signature: string;
  readonly provider: RuntimeExtensionViewProvider;
}

const runtimeRecordsByKernel = new WeakMap<ClientKernel, Map<string, TrackedRuntimeRecord>>();

function runtimeEntrySignature(entry: RuntimeExtensionEntry): string {
  return JSON.stringify({
    name: entry.name,
    version: entry.version,
    description: entry.description,
    enabled: entry.enabled,
    capabilities: entry.capabilities,
    uiSlots: entry.uiSlots,
    hasView: entry.hasView,
    mcpUrl: entry.mcpUrl ?? null,
  });
}

/**
 * Discovers drop-in runtime extensions from `/api/plugins/runtime`, registers newly available
 * healthy enabled plugins on `kernel`, hot-reloads changed manifests or views for retained
 * runtime plugins, skips invalid/degraded/disabled entries, and unregisters previously tracked
 * runtime plugins that are no longer active.
 */
export async function syncRuntimeExtensions(
  kernel: ClientKernel,
  client: RuntimeExtensionClient,
  options: SyncRuntimeExtensionsOptions = {},
): Promise<SyncRuntimeExtensionsResult> {
  const tracked = options.trackedIds ?? new Set<string>();
  let records = runtimeRecordsByKernel.get(kernel);
  if (!records) {
    records = new Map<string, TrackedRuntimeRecord>();
    runtimeRecordsByKernel.set(kernel, records);
  }
  const page = await client.list(options.signal);
  if (options.signal?.aborted) {
    return { registered: [], unregistered: [], skipped: [] };
  }
  const registered: string[] = [];
  const unregistered: string[] = [];
  const skipped: string[] = [];
  const activeIds = new Set<string>();
  const existingPluginIds = new Set(kernel.listPlugins().map((record) => record.manifest.id));

  for (const entry of page.extensions) {
    if (typeof entry !== "object" || entry === null || typeof entry.id !== "string" || entry.id.trim() === "") {
      continue;
    }
    const id = entry.id;
    if (activeIds.has(id)) {
      skipped.push(id);
      continue;
    }
    if (entry.source !== "runtime" || entry.healthStatus !== "healthy" || !entry.enabled) {
      skipped.push(id);
      continue;
    }
    const signature = runtimeEntrySignature(entry);
    if (tracked.has(id) && existingPluginIds.has(id)) {
      const prev = records.get(id);
      if (prev && prev.signature === signature) {
        activeIds.add(id);
        if (entry.hasView) {
          await prev.provider.refresh();
          if (options.signal?.aborted) {
            return { registered, unregistered, skipped };
          }
        }
        continue;
      }
      // Manifest or slot metadata changed on disk: unregister before re-registering.
      kernel.unregisterPlugin(id);
      existingPluginIds.delete(id);
      records.delete(id);
    }
    if (existingPluginIds.has(id)) {
      skipped.push(id);
      continue;
    }

    try {
      const built = buildRuntimeExtensionPlugin(entry, {
        client,
        createSlotLoader: options.createSlotLoader,
      });
      const didRegister = kernel.registerPlugin(built.plugin);
      if (didRegister) {
        activeIds.add(id);
        existingPluginIds.add(id);
        tracked.add(id);
        records.set(id, { signature, provider: built.provider });
        registered.push(id);
      } else {
        skipped.push(id);
      }
    } catch {
      skipped.push(id);
    }
  }

  for (const id of [...tracked]) {
    if (!activeIds.has(id)) {
      if (kernel.unregisterPlugin(id)) {
        unregistered.push(id);
      }
      tracked.delete(id);
      records.delete(id);
    }
  }

  return { registered, unregistered, skipped };
}
