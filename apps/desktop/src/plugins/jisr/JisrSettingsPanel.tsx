import {
  formatJisrConnectorsRatioLabel,
  formatJisrModeLabel,
  formatJisrWebhooksRatioLabel,
  getJisrStatusBadges,
} from "@opensecond/ext-jisr/model";
import { PluginSettingsCard } from "@/plugins/PluginSettingsKit.tsx";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { refreshJisrStatus, setJisrConfigInCache, useJisrStatus } from "./jisrSummaryCache.ts";

export { resetJisrSummaryCache } from "./jisrSummaryCache.ts";

/** Lazy `settings.panel` card inside Settings -> Connections showing Jisr connector status. */
export function JisrSettingsPanel({ plugin, events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const { status: s, loading } = useJisrStatus(events);

  const toggle = (key: "enabled" | "injectTurnContext") => async (val: boolean) => {
    if (!client) return;
    setJisrConfigInCache(await client.updateJisrPluginConfig({ [key]: val }));
    await refreshJisrStatus(client);
  };

  return (
    <PluginSettingsCard
      testId="jisr-settings-panel"
      icon="plug"
      plugin={plugin}
      loading={loading}
      togglesDisabled={!client || !s}
      onRefresh={() => {
        if (client) refreshJisrStatus(client).catch(() => undefined);
      }}
      kpis={[
        { label: "Mode", value: s ? formatJisrModeLabel(s.config) : "—" },
        { label: "Connectors", value: s ? formatJisrConnectorsRatioLabel(s.connectors) : "—" },
        { label: "Events", value: s ? s.storedEventsCount : "—" },
        { label: "Webhooks", value: s ? formatJisrWebhooksRatioLabel(s.telemetry) : "—" },
      ]}
      toggles={(
        [
          ["enabled", "Connector bridge", "Ingest configured inbound connectors.", s?.config.enabled ?? false],
          ["injectTurnContext", "Turn context", "Inject recent signals before turns.", s?.config.injectTurnContext ?? false],
        ] as const
      ).map(([key, label, description, checked]) => ({ key, label, description, checked, onToggle: toggle(key) }))}
      badges={s ? [...getJisrStatusBadges(s)] : []}
    />
  );
}

export default JisrSettingsPanel;
