import { useMemo } from "react";
import { createHealthDeclarativeViewProvider } from "@opensecond/ext-health/view";
import { DeclarativeExtensionView } from "@/plugins/DeclarativeExtensionView.tsx";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { desktopHealthSummaryStore, useHealthSummary } from "./healthSummaryCache.ts";

/** Lazy `settings.panel` card inside Settings -> Connections for personal Health & Screen Time. */
export function HealthSettingsPanel({ events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  useHealthSummary(events);

  const provider = useMemo(
    () =>
      createHealthDeclarativeViewProvider({
        store: desktopHealthSummaryStore,
        surface: "settings",
        disabled: !client,
        getHttp: () => (client ? getDesktopHostHttpForClient(client) : undefined),
      }),
    [client],
  );

  return <DeclarativeExtensionView testId="health-settings-panel" provider={provider} />;
}

export default HealthSettingsPanel;
