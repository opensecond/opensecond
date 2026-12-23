import { lazy, Suspense, useMemo, useSyncExternalStore } from "react";
import type { PluginDescriptor, PluginLiveEvent, PluginSlotKind, PluginUiSlot } from "@/api/types.ts";
import { cn } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { PluginErrorBoundary } from "./PluginErrorBoundary.tsx";
import { getPluginRegistryVersion, getPluginSlotComponent, subscribePluginRegistry } from "./registry.ts";

export interface PluginSlotProps {
  slot: PluginSlotKind;
  context?: Record<string, unknown>;
  inline?: boolean;
  className?: string;
}

const EMPTY_PLUGINS: readonly PluginDescriptor[] = [];
const EMPTY_EVENTS: readonly PluginLiveEvent[] = [];
const LazyExternalSlotView = lazy(() => import("./external/ExternalSlotView.tsx"));

interface ResolvedSlotEntry {
  plugin: PluginDescriptor;
  uiSlot: PluginUiSlot;
  Component: NonNullable<ReturnType<typeof getPluginSlotComponent>>;
}

/**
 * Declarative plugin host anchor for one [`PluginSlotKind`].
 * Renders nothing (`null`) when no enabled plugin contributes a registered component to `slot`.
 */
export function PluginSlot({ slot, context, inline = false, className }: PluginSlotProps) {
  const plugins = useWorkspace((s) => s.plugins ?? EMPTY_PLUGINS);
  const pluginEvents = useWorkspace((s) => s.pluginEvents ?? EMPTY_EVENTS);
  const registryVersion = useSyncExternalStore(subscribePluginRegistry, getPluginRegistryVersion, getPluginRegistryVersion);

  const entries = useMemo(() => {
    void registryVersion;
    const matched: ResolvedSlotEntry[] = [];
    for (const plugin of plugins) {
      if (!plugin.enabled) continue;
      for (const uiSlot of plugin.uiSlots ?? []) {
        if (uiSlot.slot !== slot) continue;
        const registered = getPluginSlotComponent(plugin.id, uiSlot.slotId);
        const Component =
          registered ??
          (plugin.source === "external" && uiSlot.slot !== "settings.panel" && Boolean(uiSlot.route) ? LazyExternalSlotView : undefined);
        if (!Component) continue;
        matched.push({ plugin, uiSlot, Component });
      }
    }
    matched.sort(
      (a, b) =>
        (b.uiSlot.priority ?? 0) - (a.uiSlot.priority ?? 0) ||
        a.plugin.id.localeCompare(b.plugin.id) ||
        a.uiSlot.slotId.localeCompare(b.uiSlot.slotId),
    );
    return matched;
  }, [plugins, slot, registryVersion]);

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
