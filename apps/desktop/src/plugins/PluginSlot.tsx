import { lazy, Suspense, useEffect, useMemo, useSyncExternalStore, type ComponentType, type LazyExoticComponent } from "react";
import type { ClientPluginRecord, ClientSlotEntry, ClientSlotKind, ClientSlotLoader } from "@opensecond/client-kernel";
import type { PluginDescriptor, PluginLiveEvent, PluginSlotKind, PluginUiSlot } from "@/api/types.ts";
import { cn } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { getDesktopKernel, getDesktopKernelVersion, notifyDesktopKernelChange, subscribeDesktopKernel } from "./kernelRef.ts";
import { PluginErrorBoundary } from "./PluginErrorBoundary.tsx";
import { getPluginRegistryVersion, getPluginSlotComponent, subscribePluginRegistry, type PluginSlotComponentProps } from "./registry.ts";

export interface PluginSlotProps {
  slot: PluginSlotKind;
  context?: Record<string, unknown>;
  inline?: boolean;
  className?: string;
}

type KernelSlotLoader = ClientSlotLoader<ComponentType<PluginSlotComponentProps>>;
type LazyPluginSlotComponent = LazyExoticComponent<ComponentType<PluginSlotComponentProps>>;

const EMPTY_PLUGINS: readonly PluginDescriptor[] = [];
const EMPTY_EVENTS: readonly PluginLiveEvent[] = [];
const LazyExternalSlotView = lazy(() => import("./builtInSlotsLazy.ts").then((m) => ({ default: m.ExternalSlotView })));
const lazyKernelSlotCache = new WeakMap<KernelSlotLoader, LazyPluginSlotComponent>();

const DESKTOP_TO_KERNEL_SLOT_KIND: Record<string, ClientSlotKind> = {
  "chat.rightRail": "right_rail",
  "sidebar.section": "sidebar_section",
  "settings.panel": "settings_panel",
  "task.badge": "task_badge",
  "command.palette": "command_palette",
  "tab.bar": "tab_bar",
  "chat.messageAction": "chat_message_action",
  "chat.headerAction": "chat_header_action",
  "composer.action": "composer_action",
};

const KERNEL_SLOT_KINDS = new Set<string>(Object.values(DESKTOP_TO_KERNEL_SLOT_KIND));

function toKernelSlotKind(slot: string): ClientSlotKind | undefined {
  return DESKTOP_TO_KERNEL_SLOT_KIND[slot] ?? (KERNEL_SLOT_KINDS.has(slot) ? (slot as ClientSlotKind) : undefined);
}

function matchesSlotKind(candidate: string, target: string, targetKernelKind: ClientSlotKind | undefined): boolean {
  return candidate === target || (Boolean(targetKernelKind) && toKernelSlotKind(candidate) === targetKernelKind);
}

function getOrCreateLazyKernelSlot(loader: KernelSlotLoader): LazyPluginSlotComponent {
  const cached = lazyKernelSlotCache.get(loader);
  if (cached) return cached;
  const created = lazy(loader);
  lazyKernelSlotCache.set(loader, created);
  return created;
}

interface ResolvedSlotEntry {
  plugin: PluginDescriptor;
  uiSlot: PluginUiSlot;
  Component: LazyPluginSlotComponent;
}

/**
 * Declarative plugin host anchor for one [`PluginSlotKind`].
 * Renders nothing (`null`) when no enabled plugin contributes a registered component to `slot`.
 */
export function PluginSlot({ slot, context, inline = false, className }: PluginSlotProps) {
  const plugins = useWorkspace((s) => s.plugins ?? EMPTY_PLUGINS);
  const pluginEvents = useWorkspace((s) => s.pluginEvents ?? EMPTY_EVENTS);
  const registryVersion = useSyncExternalStore(subscribePluginRegistry, getPluginRegistryVersion, getPluginRegistryVersion);
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const kernelKind = toKernelSlotKind(slot);
  const kernel = useMemo(() => {
    void kernelVersion;
    return getDesktopKernel();
  }, [kernelVersion]);

  useEffect(() => {
    if (!kernelKind || !kernel || typeof kernel.activateForEvent !== "function") return;
    let cancelled = false;
    kernel
      .activateForEvent(`onSlot:${kernelKind}`)
      .then((activated) => {
        if (!cancelled && activated.length > 0) {
          notifyDesktopKernelChange();
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [kernel, kernelKind, plugins]);

  const entries = useMemo(() => {
    void registryVersion;
    void kernelVersion;
    const kernelSlots = kernelKind ? (kernel?.resolveSlots<ComponentType<PluginSlotComponentProps>>(kernelKind) ?? []) : [];
    const kernelSlotByKey = new Map<string, ClientSlotEntry<ComponentType<PluginSlotComponentProps>>>();
    for (const entry of kernelSlots) {
      kernelSlotByKey.set(`${entry.pluginId}:${entry.declaration.slotId}`, entry);
    }

    const matched: ResolvedSlotEntry[] = [];
    const matchedKeys = new Set<string>();
    const serverPluginEnabled = new Map<string, boolean>();
    for (const plugin of plugins) {
      serverPluginEnabled.set(plugin.id, plugin.enabled);
      if (!plugin.enabled) continue;
      for (const uiSlot of plugin.uiSlots ?? []) {
        if (!matchesSlotKind(uiSlot.slot, slot, kernelKind)) continue;
        const key = `${plugin.id}:${uiSlot.slotId}`;
        const kernelEntry = kernelSlotByKey.get(key);
        const Component = kernelEntry
          ? getOrCreateLazyKernelSlot(kernelEntry.loader)
          : (getPluginSlotComponent(plugin.id, uiSlot.slotId) ??
            (plugin.source === "external" && uiSlot.slot !== "settings.panel" && Boolean(uiSlot.route) ? LazyExternalSlotView : undefined));
        if (!Component) continue;
        matchedKeys.add(key);
        matched.push({ plugin, uiSlot, Component });
      }
    }
    if (kernel && kernelSlots.length > 0 && typeof kernel.listPlugins === "function") {
      const runtimeRecords = new Map<string, ClientPluginRecord>();
      for (const record of kernel.listPlugins()) {
        if (!record.enabled) continue;
        const serverFlag = serverPluginEnabled.get(record.manifest.id);
        if (serverFlag === false) continue;
        if (record.manifest.serverManaged === false || serverFlag === true) {
          runtimeRecords.set(record.manifest.id, record);
        }
      }
      for (const kernelEntry of kernelSlots) {
        const key = `${kernelEntry.pluginId}:${kernelEntry.declaration.slotId}`;
        if (matchedKeys.has(key)) continue;
        const record = runtimeRecords.get(kernelEntry.pluginId);
        if (!record) continue;
        const uiSlot: PluginUiSlot = {
          slot,
          slotId: kernelEntry.declaration.slotId,
          title: kernelEntry.declaration.title,
          priority: kernelEntry.declaration.priority ?? 0,
        };
        const plugin: PluginDescriptor = {
          id: record.manifest.id,
          name: record.manifest.name,
          version: record.manifest.version,
          description: record.manifest.description,
          enabled: true,
          defaultEnabled: record.manifest.defaultEnabled ?? true,
          capabilities: [...record.manifest.capabilities],
          hooks: [],
          migrations: [],
          uiSlots: [uiSlot],
          routePrefix: null,
          settingsSchema: null,
          source: "external",
          health: {
            status: "healthy",
            consecutiveFailures: 0,
            totalFailures: 0,
          },
        };
        matchedKeys.add(key);
        matched.push({ plugin, uiSlot, Component: getOrCreateLazyKernelSlot(kernelEntry.loader) });
      }
    }
    matched.sort(
      (a, b) =>
        (b.uiSlot.priority ?? 0) - (a.uiSlot.priority ?? 0) ||
        a.plugin.id.localeCompare(b.plugin.id) ||
        a.uiSlot.slotId.localeCompare(b.uiSlot.slotId),
    );
    return matched;
  }, [plugins, slot, registryVersion, kernelVersion, kernel, kernelKind]);

  if (entries.length === 0) {
    return null;
  }

  const content = entries.map(({ plugin, uiSlot, Component }) => {
    const scopedEvents = pluginEvents.filter((evt) => evt.pluginId === plugin.id);
    return (
      <PluginErrorBoundary
        key={`${plugin.id}:${uiSlot.slotId}`}
        pluginId={plugin.id}
        pluginName={plugin.name}
        slotId={uiSlot.slotId}
        inline={inline}
      >
        <Suspense fallback={null}>
          <Component plugin={plugin} uiSlot={uiSlot} context={context} events={scopedEvents} />
        </Suspense>
      </PluginErrorBoundary>
    );
  });

  if (inline) {
    return (
      <span data-testid={`plugin-slot-${slot}`} className={cn("inline-flex items-center gap-1", className)}>
        {content}
      </span>
    );
  }

  return (
    <div data-testid={`plugin-slot-${slot}`} className={cn("flex flex-col gap-2", className)}>
      {content}
    </div>
  );
}
