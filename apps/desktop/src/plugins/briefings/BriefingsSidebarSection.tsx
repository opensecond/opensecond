import { useMemo } from "react";
import { createBriefingsDeclarativeViewProvider } from "@opensecond/ext-briefings/view";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { DeclarativeExtensionView } from "@/plugins/DeclarativeExtensionView.tsx";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { desktopBriefingsSummaryStore, useBriefingsSummary } from "./briefingsSummaryCache.ts";

const mapBriefingsSidebarNodeTestId = (nodeId: string): string => (nodeId.startsWith("prep-") ? `briefings-sidebar-${nodeId}` : nodeId);

/** Lazy `sidebar.section` component showing active meeting preps and quick access to Briefings settings. */
export function BriefingsSidebarSection({ events }: PluginSlotComponentProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  useBriefingsSummary(events);

  const provider = useMemo(
    () =>
      createBriefingsDeclarativeViewProvider({
        store: desktopBriefingsSummaryStore,
        surface: "sidebar",
        getHttp: () => (client ? getDesktopHostHttpForClient(client) : undefined),
        onOpenSettings: () => {
          store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "briefings" });
        },
        onOpenPrep: (prep) => {
          if (prep.taskId) {
            openThreadInPane(store, { kind: "task", taskId: prep.taskId });
          } else {
            store.getState().navigate({ kind: "settings", pane: "connections" });
          }
        },
      }),
    [client, store],
  );

  return <DeclarativeExtensionView bare provider={provider} nodeTestIdMap={mapBriefingsSidebarNodeTestId} />;
}

export default BriefingsSidebarSection;
