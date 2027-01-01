import { lazy, Suspense, useEffect, useMemo, useState, useSyncExternalStore, type ComponentType, type LazyExoticComponent } from "react";
import type { ClientSlotLoader } from "@opensecond/client-kernel";
import { Button, EmptyState, Icon } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { getDesktopKernel, getDesktopKernelVersion, notifyDesktopKernelChange, subscribeDesktopKernel } from "./kernelRef.ts";
import { PluginErrorBoundary } from "./PluginErrorBoundary.tsx";

export interface PluginRouteComponentProps {
  routeId: string;
  params?: Record<string, string>;
}

export interface PluginRouteViewProps {
  routeId: string;
  params?: Record<string, string>;
}

type KernelRouteLoader = ClientSlotLoader<ComponentType<PluginRouteComponentProps>>;
type LazyRouteComponent = LazyExoticComponent<ComponentType<PluginRouteComponentProps>>;

const lazyRouteCache = new WeakMap<KernelRouteLoader, LazyRouteComponent>();

function getLazyRoute(loader: KernelRouteLoader): LazyRouteComponent {
  let cached = lazyRouteCache.get(loader);
  if (!cached) {
    cached = lazy(loader);
    lazyRouteCache.set(loader, cached);
  }
  return cached;
}

function RouteLoadingCard() {
  return (
    <div
      data-testid="plugin-route-loading"
      className="flex flex-1 items-center justify-center bg-[var(--eh-bg)] p-8 text-list text-[var(--eh-text-muted)]"
    >
      Loading view…
    </div>
  );
}

/** Dynamic host mount for `{ kind: "extension", routeId, params }` routes with lazy activation and graceful fallback. */
export function PluginRouteView({ routeId, params }: PluginRouteViewProps) {
  const store = useWorkspaceStoreApi();
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const kernel = useMemo(() => {
    void kernelVersion;
    return getDesktopKernel();
  }, [kernelVersion]);
  const entry = useMemo(() => {
    void kernelVersion;
    return kernel?.resolveRoute?.<ComponentType<PluginRouteComponentProps>>(routeId);
  }, [kernel, kernelVersion, routeId]);

  const [activating, setActivating] = useState(false);

  useEffect(() => {
    if (entry || !kernel?.activateForEvent) {
      setActivating(false);
      return;
    }
    let cancelled = false;
    setActivating(true);
    const run = async () => {
      try {
        const activated = await kernel.activateForEvent(`onRoute:${routeId}`);
        if (!cancelled && activated.length > 0) notifyDesktopKernelChange();
        if (!cancelled && !kernel.resolveRoute(routeId)) {
          const pending = kernel
            .listPlugins?.()
            .find((r) => r.enabled && r.activated === false && r.manifest.routes?.some((rt) => rt.routeId === routeId));
          if (pending && (await kernel.activatePlugin(pending.manifest.id)) && !cancelled) notifyDesktopKernelChange();
        }
      } catch {
        // Fault-isolated activation falls back to unavailable card.
      } finally {
        if (!cancelled) setActivating(false);
      }
    };
    run().catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [entry, kernel, routeId]);

  if (entry) {
    const Component = getLazyRoute(entry.loader);
    return (
      <div data-testid={`plugin-route-${routeId}`} className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
        <PluginErrorBoundary pluginId={entry.pluginId} pluginName={entry.manifest.name} slotId={`route:${routeId}`}>
          <Suspense fallback={<RouteLoadingCard />}>
            <Component routeId={routeId} params={params} />
          </Suspense>
        </PluginErrorBoundary>
      </div>
    );
  }

  if (activating) return <RouteLoadingCard />;

  return (
    <div data-testid="plugin-route-unavailable" className="flex min-h-0 flex-1 items-center justify-center bg-[var(--eh-bg)] p-8">
      <div className="w-full max-w-md rounded-[var(--eh-radius-lg)] border border-[var(--eh-border-subtle)] bg-[var(--eh-card-bg)] p-6">
        <EmptyState
          icon={<Icon name="layout-grid" className="h-5 w-5" />}
          title="View unavailable"
          description={`No enabled extension handles "${routeId}". Enable it in Apps or return to chat.`}
          action={
            <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "room", roomId: activeRoom || 1 })}>
              Back to chat
            </Button>
          }
        />
      </div>
    </div>
  );
}
