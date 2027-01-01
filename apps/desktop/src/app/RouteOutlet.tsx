import { Suspense, lazy } from "react";
import type { DesktopRoute } from "@/app/routes.ts";
import { ChatRoomView } from "@/features/chat/ChatRoomView.tsx";
import { renderPhase3Route } from "@/features/phase3Routes.tsx";
import { renderPhase4Route } from "@/features/phase4Routes.tsx";
import { PhasePlaceholderView } from "@/features/shell/PhasePlaceholderView.tsx";
import type { HutStatusSnapshot, SessionTokens } from "@/shared/ipc.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

// Dev-only: production builds drop the gallery chunk entirely.
const LazyDesignSystemGallery = import.meta.env.DEV
  ? lazy(() => import("@/features/gallery/DesignSystemGallery.tsx").then((m) => ({ default: m.DesignSystemGallery })))
  : null;
const LazyConnectScreen = lazy(() => import("./ConnectScreen.tsx").then((m) => ({ default: m.ConnectScreen })));
// Developer Mode's Lab: its own chunk (and stylesheet), never loaded unless opened.
// A strip's New tab: its own chunk (and stylesheet), loaded the first time one opens.
const LazyNewTabPage = lazy(() => import("@/features/workStrip/NewTabPage.tsx").then((m) => ({ default: m.NewTabPage })));
// New thread screen: lazy-loaded so entry JS stays lean.
const LazyNewThreadView = lazy(() => import("@/features/chat/NewThreadView.tsx").then((m) => ({ default: m.NewThreadView })));
const LazyLabPage = lazy(() => import("@/features/lab/LabPage.tsx").then((m) => ({ default: m.LabPage })));
const LazyPluginRouteView = lazy(() => import("@/plugins/PluginRouteView.tsx").then((m) => ({ default: m.PluginRouteView })));

function RouteLoadingFallback() {
  return (
    <div className="flex flex-1 items-center justify-center bg-[var(--eh-bg)] p-8 text-list text-[var(--eh-text-muted)]">Loading view…</div>
  );
}

export interface RouteOutletProps {
  route: DesktopRoute;
  isMac: boolean;
  onStartHut: () => Promise<HutStatusSnapshot>;
  onStopHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
  onSaveSession: (tokens: SessionTokens) => Promise<void>;
  onOpenExternal: (url: string) => void;
  onSyncServerTheme: (page: import("@/design-system/theme/types.ts").ThemePage) => void;
}

/** Single central switch mapping every `DesktopRoute` with React.lazy code splitting for secondary routes. */
export function RouteOutlet({
  route,
  isMac,
  onStartHut,
  onStopHut,
  onMintLocalPairCode,
  onSaveSession,
  onOpenExternal,
  onSyncServerTheme,
}: RouteOutletProps) {
  const store = useWorkspaceStoreApi();
  const hutStatus = useWorkspace((s) => s.hutStatus);
  const developerMode = useWorkspace((s) => s.developerMode);

  if (route.kind === "room") {
    return <ChatRoomView roomId={route.roomId} isMac={isMac} onOpenExternal={onOpenExternal} />;
  }

  let view: React.ReactNode;
  switch (route.kind) {
    case "gallery":
      view = LazyDesignSystemGallery ? <LazyDesignSystemGallery /> : <PhasePlaceholderView route={route} />;
      break;

    case "connect":
      view = (
        <LazyConnectScreen
          initialServerUrl={hutStatus?.url ?? "http://127.0.0.1:18990"}
          hutStatus={hutStatus}
          onStartHut={onStartHut}
          onStopHut={onStopHut}
          onMintLocalPairCode={onMintLocalPairCode}
          onSaveSession={onSaveSession}
          onStartOnboarding={() => store.getState().navigate({ kind: "onboarding" })}
          onConnected={(url, nextSession) => {
            store
              .getState()
              .connect({
                primaryUrl: url,
                accessToken: nextSession?.accessToken ?? null,
                session: nextSession,
                onThemePage: onSyncServerTheme,
              })
              .catch(() => undefined);
            store.getState().navigate({ kind: "room", roomId: 1 });
          }}
          onNavigateRoute={(appRoute) => {
            if (appRoute === "gallery") store.getState().navigate({ kind: "gallery" });
            else if (appRoute === "connect") store.getState().navigate({ kind: "connect" });
            else store.getState().navigate({ kind: "room", roomId: 1 });
          }}
        />
      );
      break;

    case "newThread":
      view = <LazyNewThreadView spaceId={route.spaceId} agentId={route.agentId} isMac={isMac} />;
      break;

    case "newTab":
      view = <LazyNewTabPage roomId={route.roomId} isMac={isMac} />;
      break;

    case "lab":
      view = developerMode ? <LazyLabPage /> : <PhasePlaceholderView route={route} />;
      break;

    case "extension":
      view = <LazyPluginRouteView routeId={route.routeId} params={route.params} />;
      break;

    case "needs":
    case "tasks":
    case "task":
    case "session":
    case "approvals":
    case "approval":
      view = renderPhase3Route(route, { isMac, onOpenExternal });
      break;

    default:
      view = renderPhase4Route(route, {
        isMac,
        onStartHut,
        onStopHut,
        onMintLocalPairCode,
        onOpenExternal,
        onSyncServerTheme,
      }) ?? <PhasePlaceholderView route={route} />;
      break;
  }

  return <Suspense fallback={<RouteLoadingFallback />}>{view}</Suspense>;
}
