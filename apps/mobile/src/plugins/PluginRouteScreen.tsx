import type { ClientKernel, ClientSlotLoader } from "@opensecond/client-kernel";
import {
  createElement,
  lazy,
  Suspense,
  useEffect,
  useMemo,
  useSyncExternalStore,
  type ErrorInfo,
  type LazyExoticComponent,
  type ReactNode,
} from "react";
import { StyleSheet, Text, View } from "react-native";
import { inBackground } from "@/log";
import { mobileKernel } from "./kernel";
import { PluginErrorBoundary } from "./PluginErrorBoundary";
import type { MobilePluginRouteComponent } from "./tokens";

export interface PluginRouteScreenProps {
  readonly routeId: string;
  readonly kernel?: ClientKernel;
  readonly params?: Readonly<Record<string, unknown>>;
  readonly navigation?: unknown;
  readonly route?: unknown;
  readonly fallbackTitle?: string;
  readonly fallback?: ReactNode;
  readonly onPluginError?: (pluginId: string, routeId: string, error: Error, info: ErrorInfo) => void;
}

const lazyRouteCache = new WeakMap<ClientSlotLoader, LazyExoticComponent<MobilePluginRouteComponent>>();

function getLazyRouteComponent(loader: ClientSlotLoader<MobilePluginRouteComponent>): LazyExoticComponent<MobilePluginRouteComponent> {
  const existing = lazyRouteCache.get(loader as ClientSlotLoader);
  if (existing) return existing;
  const created = lazy(loader);
  lazyRouteCache.set(loader as ClientSlotLoader, created);
  return created;
}

/**
 * Reactive full-screen mount host for one dynamic extension route on mobile.
 * Subscribes to kernel version updates via `useSyncExternalStore` and isolates the active route inside `PluginErrorBoundary`.
 */
export function PluginRouteScreen({
  routeId,
  kernel = mobileKernel,
  params,
  navigation,
  route,
  fallbackTitle,
  fallback = null,
  onPluginError,
}: PluginRouteScreenProps) {
  const version = useSyncExternalStore(kernel.subscribe, kernel.getVersion, kernel.getVersion);
  const entry = useMemo(
    () => (version >= 0 ? kernel.resolveRoute<MobilePluginRouteComponent>(routeId) : undefined),
    [kernel, routeId, version],
  );

  useEffect(() => {
    if (typeof kernel.activateForEvent === "function") {
      inBackground(kernel.activateForEvent(`onRoute:${routeId}`), `PluginRouteScreen: activate onRoute:${routeId}`);
    }
  }, [kernel, routeId]);

  if (!entry) {
    return (
      <View testID={`plugin-route-unavailable-${routeId}`} accessibilityRole="summary" style={styles.emptyContainer}>
        <Text testID={`plugin-route-unavailable-title-${routeId}`} style={styles.emptyTitle}>
          {fallbackTitle ?? `${routeId} is unavailable`}
        </Text>
        <Text style={styles.emptyBody}>No enabled extension currently provides this screen.</Text>
      </View>
    );
  }

  const resolvedRouteId = entry.declaration.routeId;

  return (
    <PluginErrorBoundary
      key={`${entry.pluginId}:${resolvedRouteId}`}
      pluginId={entry.pluginId}
      pluginName={entry.manifest.name}
      slotId={resolvedRouteId}
      onError={onPluginError ? (error, info) => onPluginError(entry.pluginId, resolvedRouteId, error, info) : undefined}
    >
      <Suspense fallback={fallback}>
        {createElement(getLazyRouteComponent(entry.loader), {
          pluginId: entry.pluginId,
          manifest: entry.manifest,
          declaration: entry.declaration,
          kernel,
          params,
          navigation,
          route,
        })}
      </Suspense>
    </PluginErrorBoundary>
  );
}

const styles = StyleSheet.create({
  emptyContainer: {
    flex: 1,
    alignItems: "center",
    justifyContent: "center",
    gap: 8,
    padding: 24,
  },
  emptyTitle: {
    fontSize: 17,
    fontWeight: "600",
    textAlign: "center",
  },
  emptyBody: {
    fontSize: 14,
    opacity: 0.72,
    textAlign: "center",
  },
});
