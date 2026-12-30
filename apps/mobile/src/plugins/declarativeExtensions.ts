import {
  createRuntimeExtensionClient,
  syncRuntimeExtensions,
  type ClientActivationEvent,
  type ClientKernel,
  type ClientPlugin,
  type ClientPluginManifest,
  type ClientSlotLoader,
  type DeclarativeViewProvider,
  type HostHttpClient,
  type RuntimeExtensionEntry,
  type SyncRuntimeExtensionsOptions,
  type SyncRuntimeExtensionsResult,
} from "@opensecond/client-kernel";
import { BRIEFINGS_PLUGIN_ID, createBriefingsManifest } from "@opensecond/ext-briefings/manifest";
import { CALENDAR_PLUGIN_ID, createCalendarManifest } from "@opensecond/ext-calendar/manifest";
import { COMPACT_PLUGIN_ID, createCompactManifest } from "@opensecond/ext-compact/manifest";
import { JISR_PLUGIN_ID, createJisrManifest } from "@opensecond/ext-connectors/manifest";
import { DARK_PLUGIN_ID, createDarkManifest } from "@opensecond/ext-dark/manifest";
import { MEMORY_PLUGIN_ID, createMemoryManifest } from "@opensecond/ext-memory/manifest";
import { ONBOARDING_PLUGIN_ID, createOnboardingManifest } from "@opensecond/ext-onboarding/manifest";
import { PERCEIVE_PLUGIN_ID, createPerceiveManifest } from "@opensecond/ext-perceive/manifest";
import { ROUTINES_PLUGIN_ID, createRoutinesManifest } from "@opensecond/ext-routines/manifest";
import { TASKS_PLUGIN_ID, createTasksManifest } from "@opensecond/ext-tasks/manifest";
import { THEME_PLUGIN_ID, createThemeManifest } from "@opensecond/ext-theme/manifest";
import { WAKE_PLUGIN_ID, createWakeManifest } from "@opensecond/ext-wake/manifest";
import type { MobilePluginRouteComponent, MobilePluginSlotComponent } from "./tokens";

interface DeclarativeMobileExtensionEntry {
  readonly pluginId: string;
  readonly routeId: string;
  readonly title: string;
  readonly createManifest: (overrides?: Partial<ClientPluginManifest>) => ClientPluginManifest;
  readonly loadPlugin: (manifest: ClientPluginManifest) => Promise<ClientPlugin>;
  readonly loadRoute: () => Promise<{ default: MobilePluginRouteComponent }>;
}

const MOBILE_DECLARATIVE_CAPABILITIES = ["ui_slots", "lifecycle", "services", "events", "routes"] as const;

function buildDeclarativeManifest(
  createManifest: (overrides?: Partial<ClientPluginManifest>) => ClientPluginManifest,
  pluginId: string,
  routeId: string,
  title: string,
): ClientPluginManifest {
  const activationEvents: readonly ClientActivationEvent[] = [`onRoute:${routeId}`, `onEvent:${pluginId}.*`];
  return createManifest({
    platforms: ["mobile"],
    capabilities: MOBILE_DECLARATIVE_CAPABILITIES,
    serverManaged: false,
    defaultEnabled: true,
    activationEvents,
    routes: [{ routeId, title, presentation: "screen" }],
  });
}

function wrapWithDeclarativeRoute(
  basePlugin: ClientPlugin,
  routeId: string,
  loadRoute: () => Promise<{ default: MobilePluginRouteComponent }>,
): ClientPlugin {
  return {
    ...basePlugin,
    setup(ctx) {
      basePlugin.setup?.(ctx);
      ctx.addDisposable(ctx.registerRoute(routeId, loadRoute));
    },
  };
}

const CALENDAR_DEFAULT_RANGE_DAYS = 7;

/** Canonical dynamic route IDs exposed by the lazy declarative Mobile extensions. */
export const MOBILE_DECLARATIVE_EXTENSION_ROUTES = {
  briefings: "BriefingsDetails",
  calendar: "CalendarDetails",
  compact: "CompactDetails",
  connectors: "ConnectorsDetails",
  dark: "DarkDetails",
  memory: "MemoryDetails",
  onboarding: "OnboardingDetails",
  perceive: "PerceiveDetails",
  routines: "RoutinesDetails",
  tasks: "TasksDetails",
  theme: "ThemeDetails",
  wake: "WakeDetails",
} as const;

const DECLARATIVE_MOBILE_EXTENSIONS: readonly DeclarativeMobileExtensionEntry[] = [
  {
    pluginId: BRIEFINGS_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.briefings,
    title: "Briefings",
    createManifest: createBriefingsManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-briefings")).createBriefingsExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createBriefingsSummaryStore }, { createBriefingsDeclarativeViewProvider }] =
        await Promise.all([
          import("./DeclarativeExtensionRoute"),
          import("@opensecond/ext-briefings/store"),
          import("@opensecond/ext-briefings/view"),
        ]);
      return {
        default: createDeclarativeExtensionRoute("briefings", createBriefingsSummaryStore, (store, getHttp) =>
          createBriefingsDeclarativeViewProvider({ store, surface: "settings", getHttp }),
        ),
      };
    },
  },
  {
    pluginId: CALENDAR_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.calendar,
    title: "Calendar",
    createManifest: createCalendarManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-calendar")).createCalendarExtension({ manifest }),
    loadRoute: async () => {
      const [
        { createDeclarativeExtensionRoute },
        { addDays, formatIsoDay },
        { createCalendarStore },
        { createCalendarDeclarativeViewProvider },
      ] = await Promise.all([
        import("./DeclarativeExtensionRoute"),
        import("@opensecond/ext-calendar/model"),
        import("@opensecond/ext-calendar/store"),
        import("@opensecond/ext-calendar/view"),
      ]);
      const createRefreshableCalendarStore = (getHttp: () => HostHttpClient | undefined) => {
        const inner = createCalendarStore();
        return {
          inner,
          shouldFetch: () => !inner.getState().loading && inner.getState().page === null,
          refresh: async (httpOverride?: HostHttpClient) => {
            const http = httpOverride ?? getHttp();
            if (!http) return;
            const anchor = new Date();
            const from = formatIsoDay(anchor);
            const to = formatIsoDay(addDays(anchor, CALENDAR_DEFAULT_RANGE_DAYS - 1));
            await inner.refresh(http, from, to);
          },
        };
      };
      return {
        default: createDeclarativeExtensionRoute("calendar", createRefreshableCalendarStore, (store, getHttp) =>
          createCalendarDeclarativeViewProvider({ store: store.inner, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: COMPACT_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.compact,
    title: "Compact",
    createManifest: createCompactManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-compact")).createCompactExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createCompactSummaryStore }, { createCompactDeclarativeViewProvider }] =
        await Promise.all([
          import("./DeclarativeExtensionRoute"),
          import("@opensecond/ext-compact/store"),
          import("@opensecond/ext-compact/view"),
        ]);
      return {
        default: createDeclarativeExtensionRoute("compact", createCompactSummaryStore, (store, getHttp) =>
          createCompactDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: JISR_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.connectors,
    title: "Jisr Bridges",
    createManifest: createJisrManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-connectors")).createJisrExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createJisrStatusStore }, { createJisrDeclarativeViewProvider }] = await Promise.all([
        import("./DeclarativeExtensionRoute"),
        import("@opensecond/ext-connectors/store"),
        import("@opensecond/ext-connectors/view"),
      ]);
      return {
        default: createDeclarativeExtensionRoute("connectors", createJisrStatusStore, (store, getHttp) =>
          createJisrDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: DARK_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.dark,
    title: "Dark Room",
    createManifest: createDarkManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-dark")).createDarkExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createDarkSummaryStore }, { createDarkDeclarativeViewProvider }] = await Promise.all([
        import("./DeclarativeExtensionRoute"),
        import("@opensecond/ext-dark/store"),
        import("@opensecond/ext-dark/view"),
      ]);
      return {
        default: createDeclarativeExtensionRoute("dark", createDarkSummaryStore, (store, getHttp) =>
          createDarkDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: MEMORY_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.memory,
    title: "Memory",
    createManifest: createMemoryManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-memory")).createMemoryExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createMemorySummaryStore }, { createMemoryDeclarativeViewProvider }] =
        await Promise.all([
          import("./DeclarativeExtensionRoute"),
          import("@opensecond/ext-memory/store"),
          import("@opensecond/ext-memory/view"),
        ]);
      return {
        default: createDeclarativeExtensionRoute("memory", createMemorySummaryStore, (store, getHttp) =>
          createMemoryDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: ONBOARDING_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.onboarding,
    title: "Onboarding",
    createManifest: createOnboardingManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-onboarding")).createOnboardingExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createOnboardingStore }, { createOnboardingDeclarativeViewProvider }] =
        await Promise.all([
          import("./DeclarativeExtensionRoute"),
          import("@opensecond/ext-onboarding/store"),
          import("@opensecond/ext-onboarding/view"),
        ]);
      return {
        default: createDeclarativeExtensionRoute("onboarding", createOnboardingStore, (store, getHttp) =>
          createOnboardingDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: PERCEIVE_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.perceive,
    title: "Perceive",
    createManifest: createPerceiveManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-perceive")).createPerceiveExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createPerceiveSummaryStore }, { createPerceiveDeclarativeViewProvider }] =
        await Promise.all([
          import("./DeclarativeExtensionRoute"),
          import("@opensecond/ext-perceive/store"),
          import("@opensecond/ext-perceive/view"),
        ]);
      return {
        default: createDeclarativeExtensionRoute("perceive", createPerceiveSummaryStore, (store, getHttp) =>
          createPerceiveDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: ROUTINES_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.routines,
    title: "Routines & Quiet Hours",
    createManifest: createRoutinesManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-routines")).createRoutinesExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createRoutinesStore }, { createRoutinesDeclarativeViewProvider }] = await Promise.all([
        import("./DeclarativeExtensionRoute"),
        import("@opensecond/ext-routines/store"),
        import("@opensecond/ext-routines/view"),
      ]);
      return {
        default: createDeclarativeExtensionRoute("routines", createRoutinesStore, (store, getHttp) =>
          createRoutinesDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: TASKS_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.tasks,
    title: "Tasks",
    createManifest: createTasksManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-tasks")).createTasksExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createTasksSummaryStore }, { createTasksDeclarativeViewProvider }] = await Promise.all([
        import("./DeclarativeExtensionRoute"),
        import("@opensecond/ext-tasks/store"),
        import("@opensecond/ext-tasks/view"),
      ]);
      return {
        default: createDeclarativeExtensionRoute("tasks", createTasksSummaryStore, (store, getHttp) =>
          createTasksDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: THEME_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.theme,
    title: "Theme",
    createManifest: createThemeManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-theme")).createThemeExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createThemeStore }, { createThemeDeclarativeViewProvider }] = await Promise.all([
        import("./DeclarativeExtensionRoute"),
        import("@opensecond/ext-theme/store"),
        import("@opensecond/ext-theme/view"),
      ]);
      return {
        default: createDeclarativeExtensionRoute("theme", createThemeStore, (store, getHttp) =>
          createThemeDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
  {
    pluginId: WAKE_PLUGIN_ID,
    routeId: MOBILE_DECLARATIVE_EXTENSION_ROUTES.wake,
    title: "Wake",
    createManifest: createWakeManifest,
    loadPlugin: async (manifest) => (await import("@opensecond/ext-wake")).createWakeExtension({ manifest }),
    loadRoute: async () => {
      const [{ createDeclarativeExtensionRoute }, { createWakeSummaryStore }, { createWakeDeclarativeViewProvider }] = await Promise.all([
        import("./DeclarativeExtensionRoute"),
        import("@opensecond/ext-wake/store"),
        import("@opensecond/ext-wake/view"),
      ]);
      return {
        default: createDeclarativeExtensionRoute("wake", createWakeSummaryStore, (store, getHttp) =>
          createWakeDeclarativeViewProvider({ store, getHttp }),
        ),
      };
    },
  },
];

const runtimeExtensionIdsByKernel = new WeakMap<ClientKernel, Set<string>>();

const createDefaultMobileRuntimeSlotLoader = (
  provider: DeclarativeViewProvider,
  entry: RuntimeExtensionEntry,
): ClientSlotLoader<MobilePluginSlotComponent> => {
  return async () => {
    const [{ createElement, useEffect }, { DeclarativeExtensionView }] = await Promise.all([
      import("react"),
      import("./DeclarativeExtensionView"),
    ]);
    const RuntimeExtensionSlotView: MobilePluginSlotComponent = () => {
      useEffect(() => {
        if (entry.hasView && "refresh" in provider && typeof provider.refresh === "function") {
          void (provider as { refresh: () => Promise<void> }).refresh().catch(() => undefined);
        }
      }, []);
      return createElement(DeclarativeExtensionView, {
        provider,
        testID: `runtime-ext-${entry.id}`,
      });
    };
    return { default: RuntimeExtensionSlotView };
  };
};

/** Unregisters all tracked drop-in runtime extensions from a Mobile kernel. */
export function clearMobileRuntimeExtensions(kernel: ClientKernel): readonly string[] {
  const trackedIds = runtimeExtensionIdsByKernel.get(kernel);
  if (!trackedIds || trackedIds.size === 0) return [];
  const removed: string[] = [];
  for (const id of [...trackedIds]) {
    trackedIds.delete(id);
    if (kernel.unregisterPlugin(id)) {
      removed.push(id);
    }
  }
  return removed;
}

/** Fetches `/api/plugins/runtime` and synchronizes drop-in runtime extensions onto a Mobile kernel. */
export function syncMobileRuntimeExtensions(
  kernel: ClientKernel,
  http: HostHttpClient,
  options: SyncRuntimeExtensionsOptions = {},
): Promise<SyncRuntimeExtensionsResult> {
  const existing = runtimeExtensionIdsByKernel.get(kernel);
  const trackedIds = options.trackedIds ?? existing ?? new Set<string>();
  if (!options.trackedIds && !existing) {
    runtimeExtensionIdsByKernel.set(kernel, trackedIds);
  }
  return syncRuntimeExtensions(kernel, createRuntimeExtensionClient(http), {
    createSlotLoader: createDefaultMobileRuntimeSlotLoader,
    ...options,
    trackedIds,
  });
}

/** Registers all 12 lazy declarative Mobile extensions on `kernel`. */
export function registerLazyMobileDeclarativeExtensions(kernel: ClientKernel): void {
  const existing = new Set(kernel.listPlugins().map((entry) => entry.manifest.id));
  for (const entry of DECLARATIVE_MOBILE_EXTENSIONS) {
    if (existing.has(entry.pluginId)) continue;
    const manifest = buildDeclarativeManifest(entry.createManifest, entry.pluginId, entry.routeId, entry.title);
    kernel.registerLazyPlugin(manifest, async () => {
      const basePlugin = await entry.loadPlugin(manifest);
      return wrapWithDeclarativeRoute(basePlugin, entry.routeId, entry.loadRoute);
    });
  }
}
