import { useMemo } from "react";
import { createJisrDeclarativeViewProvider } from "@opensecond/ext-connectors/view";
import { DeclarativeExtensionView } from "@/plugins/DeclarativeExtensionView.tsx";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { desktopJisrStatusStore, useJisrStatus } from "./jisrSummaryCache.ts";

export { resetJisrSummaryCache } from "./jisrSummaryCache.ts";

/** Lazy `settings.panel` card inside Settings -> Connections showing Jisr connector status. */
export function JisrSettingsPanel({ events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  useJisrStatus(events);

  const provider = useMemo(
    () =>
      createJisrDeclarativeViewProvider({
        store: desktopJisrStatusStore,
        disabled: !client,
        getHttp: () => (client ? getDesktopHostHttpForClient(client) : undefined),
      }),
    [client],
  );

  return <DeclarativeExtensionView testId="jisr-settings-panel" provider={provider} />;
}

export default JisrSettingsPanel;
