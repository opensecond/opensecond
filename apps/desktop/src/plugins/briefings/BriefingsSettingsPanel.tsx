import { useMemo } from "react";
import { createBriefingsDeclarativeViewProvider } from "@opensecond/ext-briefings/view";
import { DeclarativeExtensionView } from "@/plugins/DeclarativeExtensionView.tsx";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { desktopBriefingsSummaryStore, useBriefingsSummary } from "./briefingsSummaryCache.ts";

/** Lazy `settings.panel` card inside Settings -> Connections displaying Briefings schedule and digest. */
export function BriefingsSettingsPanel({ events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  useBriefingsSummary(events);

  const provider = useMemo(
    () =>
      createBriefingsDeclarativeViewProvider({
        store: desktopBriefingsSummaryStore,
        surface: "settings",
        disabled: !client,
        getHttp: () => (client ? getDesktopHostHttpForClient(client) : undefined),
      }),
    [client],
  );

  return <DeclarativeExtensionView testId="briefings-settings-panel" provider={provider} />;
}

export default BriefingsSettingsPanel;
