import { lazy, type ComponentType, type LazyExoticComponent } from "react";
import type { PluginDescriptor, PluginLiveEvent, PluginUiSlot } from "@/api/types/plugins.ts";

/** Props injected into every plugin slot component by `<PluginSlot>`. */
export interface PluginSlotComponentProps {
  plugin: PluginDescriptor;
  uiSlot: PluginUiSlot;
  context?: Record<string, unknown>;
  events: readonly PluginLiveEvent[];
}

/** Dynamic ESM loader for lazy code-split plugin UI slot components. */
export type PluginSlotLoader = () => Promise<{ default: ComponentType<PluginSlotComponentProps> }>;

type LazyPluginSlotComponent = LazyExoticComponent<ComponentType<PluginSlotComponentProps>>;

const slotRegistry = new Map<string, LazyPluginSlotComponent>();
const listeners = new Set<() => void>();
let registryVersion = 0;

function registryKey(pluginId: string, slotId: string): string {
  return `${pluginId}:${slotId}`;
}

function notifyRegistryChange(): void {
  registryVersion += 1;
  for (const listener of listeners) {
    listener();
  }
}

/** Registers a lazy React component for `(pluginId, slotId)`. */
export function registerPluginSlotComponent(pluginId: string, slotId: string, loader: PluginSlotLoader): void {
  slotRegistry.set(registryKey(pluginId, slotId), lazy(loader));
  notifyRegistryChange();
}

/** Unregisters the component mapped to `(pluginId, slotId)`. */
export function unregisterPluginSlotComponent(pluginId: string, slotId: string): void {
  if (slotRegistry.delete(registryKey(pluginId, slotId))) {
    notifyRegistryChange();
  }
}

/** Removes all registered slot components (intended for unit test isolation). */
export function clearPluginSlotRegistry(): void {
  if (slotRegistry.size > 0) {
    slotRegistry.clear();
    notifyRegistryChange();
  }
}

/** Resolves the lazy React component registered for `(pluginId, slotId)`, if any. */
export function getPluginSlotComponent(pluginId: string, slotId: string): LazyPluginSlotComponent | undefined {
  return slotRegistry.get(registryKey(pluginId, slotId));
}

/** Returns `true` when `(pluginId, slotId)` has a registered slot component. */
export function hasPluginSlotComponent(pluginId: string, slotId: string): boolean {
  return slotRegistry.has(registryKey(pluginId, slotId));
}

/** Subscribes a listener to registry mutations for reactive slot mounting. */
export function subscribePluginRegistry(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Monotonic version counter incremented on every registry mutation. */
export function getPluginRegistryVersion(): number {
  return registryVersion;
}

/** Registers lazy code-split UI slot components for OpenSecond's built-in plugins. */
export function registerBuiltInPluginSlots(): void {
  registerPluginSlotComponent("focus", "focus-stack-rail", () => import("./focus/FocusRightRail.tsx"));
  registerPluginSlotComponent("focus", "focus-task-badge", () => import("./focus/FocusTaskBadge.tsx"));
  registerPluginSlotComponent("focus", "focus-commands", () => import("./focus/FocusCommandPalette.tsx"));
  registerPluginSlotComponent("focus", "focus-settings", () => import("./focus/FocusSettingsPanel.tsx"));
  registerPluginSlotComponent("briefings", "briefings-settings", () => import("./briefings/BriefingsSettingsPanel.tsx"));
  registerPluginSlotComponent("briefings", "briefings-sidebar", () => import("./briefings/BriefingsSidebarSection.tsx"));
  registerPluginSlotComponent("memory", "memory-settings", () => import("./memory/MemorySettingsPanel.tsx"));
  registerPluginSlotComponent("memory", "memory-sidebar", () => import("./memory/MemorySidebarSection.tsx"));
  registerPluginSlotComponent("health", "health-settings", () => import("./health/HealthSettingsPanel.tsx"));
  registerPluginSlotComponent("health", "health-sidebar", () => import("./health/HealthSidebarSection.tsx"));
  registerPluginSlotComponent("perceive", "perceive-settings", () => import("./perceive/PerceiveSettingsPanel.tsx"));
  registerPluginSlotComponent("wake", "wake-settings", () => import("./wake/WakeSettingsPanel.tsx"));
  registerPluginSlotComponent("jisr", "jisr-settings", () => import("./jisr/JisrSettingsPanel.tsx"));
}

registerBuiltInPluginSlots();
