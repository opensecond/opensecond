import type { HealthConfigUpdateRequest } from "@/api/types.ts";
import { PluginSettingsCard } from "@/plugins/PluginSettingsKit.tsx";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { refreshHealthSummary, setHealthConfigInCache, useHealthSummary } from "./healthSummaryCache.ts";

/** Lazy `settings.panel` card inside Settings -> Connections for personal Health & Screen Time. */
export function HealthSettingsPanel({ plugin, events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const { summary, loading } = useHealthSummary(events);

  const patchConfig = async (patch: HealthConfigUpdateRequest) => {
    if (!client) return;
    setHealthConfigInCache(await client.updateHealthPluginConfig(patch));
    await refreshHealthSummary(client);
  };

  const stepsText = summary
    ? summary.today.steps != null
      ? `${Math.round(summary.today.steps)} / ${Math.round(summary.today.stepsTarget)}`
      : `— / ${Math.round(summary.today.stepsTarget)}`
    : "—";

  return (
    <PluginSettingsCard
      testId="health-settings-panel"
      icon="activity"
      plugin={plugin}
      loading={loading}
      togglesDisabled={!client || !summary}
      onRefresh={() => {
        if (client) refreshHealthSummary(client).catch(() => undefined);
      }}
      kpis={[
        { label: "Steps Today", value: stepsText },
        {
          label: "Exercise Min",
          value: summary?.today.exerciseMin != null ? `${Math.round(summary.today.exerciseMin)} min` : "—",
        },
        { label: "Open Walk Tasks", value: summary ? summary.today.openWalkTasks : "—" },
        { label: "Sync Events", value: summary ? `${summary.counts.syncEventsCount} (${summary.counts.walkClosuresCount} walks)` : "—" },
      ]}
      toggles={[
        {
          key: "turnContext",
          label: "Turn-context injection",
          description: "Inject today's steps and workout minutes on health turns.",
          checked: summary?.config.turnContextEnabled ?? true,
          onToggle: (checked) => patchConfig({ turnContextEnabled: checked }),
        },
        {
          key: "autoClose",
          label: "Auto-close walk tasks",
          description: "Close or log matching Health walk tasks after Apple Health syncs.",
          checked: summary?.config.autoCloseWalkTasks ?? true,
          onToggle: (checked) => patchConfig({ autoCloseWalkTasks: checked }),
        },
      ]}
      badges={
        summary
          ? [
              { key: "target", label: `Target: ${Math.round(summary.config.stepsTarget)}`, tone: "accent" },
              { key: "walkMin", label: `Walk: ${Math.round(summary.config.minWalkMinutes)}m` },
              ...(summary.sync.timeZone ? [{ key: "tz", label: `TZ: ${summary.sync.timeZone}` }] : []),
            ]
          : []
      }
    />
  );
}

export default HealthSettingsPanel;
