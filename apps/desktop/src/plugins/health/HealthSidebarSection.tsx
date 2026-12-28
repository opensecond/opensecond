import { useMemo } from "react";
import { createHealthDeclarativeViewProvider } from "@opensecond/ext-health/view";
import { DeclarativeExtensionView } from "@/plugins/DeclarativeExtensionView.tsx";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { desktopHealthSummaryStore, useHealthSummary } from "./healthSummaryCache.ts";

/** Lazy `sidebar.section` component showing today's steps and walk task progress. */
export function HealthSidebarSection({ events }: PluginSlotComponentProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  useHealthSummary(events);

  const provider = useMemo(
    () =>
      createHealthDeclarativeViewProvider({
        store: desktopHealthSummaryStore,
        surface: "sidebar",
        getHttp: () => (client ? getDesktopHostHttpForClient(client) : undefined),
        onOpenSettings: () => {
          store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "health" });
        },
      }),
    [client, store],
  );

  return <DeclarativeExtensionView bare provider={provider} />;
}

export default HealthSidebarSection;
