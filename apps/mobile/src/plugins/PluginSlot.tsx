import type { ClientKernel, ClientSlotKind, ClientSlotLoader } from "@opensecond/client-kernel";
import { lazy, Suspense, useEffect, useMemo, useSyncExternalStore, type ErrorInfo, type LazyExoticComponent, type ReactNode } from "react";
import { StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import { inBackground } from "@/log";
import { mobileKernel } from "./kernel";
import { PluginErrorBoundary } from "./PluginErrorBoundary";
import type { MobilePluginSlotComponent } from "./tokens";

export interface PluginSlotProps {
  readonly slot: ClientSlotKind;
  readonly kernel?: ClientKernel;
  readonly context?: Readonly<Record<string, unknown>>;
  readonly inline?: boolean;
  readonly bare?: boolean;
  readonly fallback?: ReactNode;
  readonly onPluginError?: (pluginId: string, slotId: string, error: Error, info: ErrorInfo) => void;
  readonly style?: StyleProp<ViewStyle>;
}

const lazyComponentCache = new WeakMap<ClientSlotLoader, LazyExoticComponent<MobilePluginSlotComponent>>();

function getLazySlotComponent(loader: ClientSlotLoader<MobilePluginSlotComponent>): LazyExoticComponent<MobilePluginSlotComponent> {
  const existing = lazyComponentCache.get(loader as ClientSlotLoader);
  if (existing) return existing;
  const created = lazy(loader);
  lazyComponentCache.set(loader as ClientSlotLoader, created);
  return created;
}

/**
 * Reactive UI mount anchor for one [`ClientSlotKind`] on mobile.
 * Subscribes to kernel version updates via `useSyncExternalStore` and isolates every plugin inside `PluginErrorBoundary`.
 */
export function PluginSlot({
  slot,
  kernel = mobileKernel,
  context,
  inline = false,
  bare = false,
  fallback = null,
  onPluginError,
  style,
}: PluginSlotProps) {
  const version = useSyncExternalStore(kernel.subscribe, kernel.getVersion, kernel.getVersion);
  const entries = useMemo(() => (version >= 0 ? kernel.resolveSlots<MobilePluginSlotComponent>(slot) : []), [kernel, slot, version]);

  useEffect(() => {
    if (typeof kernel.activateForEvent === "function") {
      inBackground(kernel.activateForEvent(`onSlot:${slot}`), `PluginSlot: activate onSlot:${slot}`);
    }
  }, [kernel, slot]);

  if (entries.length === 0) {
    return null;
  }

  const content = entries.map((entry) => {
    const LazyComponent = getLazySlotComponent(entry.loader);
    const { slotId } = entry.declaration;
    return (
      <PluginErrorBoundary
        key={`${entry.pluginId}:${slotId}`}
        pluginId={entry.pluginId}
        pluginName={entry.manifest.name}
        slotId={slotId}
        inline={inline}
        onError={onPluginError ? (error, info) => onPluginError(entry.pluginId, slotId, error, info) : undefined}
      >
        <Suspense fallback={fallback}>
          <LazyComponent
            pluginId={entry.pluginId}
            manifest={entry.manifest}
            declaration={entry.declaration}
            kernel={kernel}
            context={context}
          />
        </Suspense>
      </PluginErrorBoundary>
    );
  });

  if (bare) {
    return <>{content}</>;
  }

  return (
    <View testID={`plugin-slot-${slot}`} style={[inline ? styles.inline : styles.stack, style]}>
      {content}
    </View>
  );
}

const styles = StyleSheet.create({
  inline: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
  },
  stack: {
    flexDirection: "column",
    gap: 8,
  },
});
