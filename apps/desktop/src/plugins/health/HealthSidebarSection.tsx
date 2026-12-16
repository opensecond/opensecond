import { useState } from "react";
import { Badge, Icon, ListRow, Section } from "@/design-system/index.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useHealthSummary } from "./healthSummaryCache.ts";

/** Lazy `sidebar.section` component showing today's steps and walk task progress. */
export function HealthSidebarSection({ events }: PluginSlotComponentProps) {
  const store = useWorkspaceStoreApi();
  const { summary } = useHealthSummary(events);
  const openWalks = summary?.today.openWalkTasks ?? 0;
  const [userExpanded, setUserExpanded] = useState<boolean | null>(null);
  const expanded = userExpanded ?? (summary?.today.steps !== null || openWalks > 0);

  const stepsLabel =
    summary?.today.steps !== null && summary?.today.steps !== undefined
      ? `${Math.round(summary.today.steps)} / ${Math.round(summary.today.stepsTarget)} steps`
      : "No steps synced today";
  const exerciseLabel =
    summary?.today.exerciseMin !== null && summary?.today.exerciseMin !== undefined
      ? `${Math.round(summary.today.exerciseMin)}m exercise · ${openWalks} open walk${openWalks === 1 ? "" : "s"}`
      : `${openWalks} open walk task${openWalks === 1 ? "" : "s"}`;

  return (
    <Section
      data-testid="health-sidebar-section"
      title="Health"
      count={openWalks > 0 ? openWalks : undefined}
      collapsible
      expanded={expanded}
      onToggle={() => setUserExpanded(!expanded)}
      action={
        <button
          type="button"
          onClick={() => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "health" })}
          className="text-micro font-medium text-[var(--eh-text)] hover:underline"
        >
          Manage
        </button>
      }
    >
      {summary ? (
        summary.today.steps === null && openWalks === 0 ? (
          <div className="flex flex-col items-start gap-1.5 px-2.5 py-1.5 text-caption text-[var(--eh-text-faint)]">
            <span>No health metrics synced today.</span>
            <button
              type="button"
              data-testid="health-sidebar-empty-action"
              onClick={() => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "health" })}
              className="text-micro font-medium text-[var(--eh-text)] hover:underline"
            >
              Configure health
            </button>
          </div>
        ) : (
          <ListRow
            compact
            data-testid="health-sidebar-today"
            title={stepsLabel}
            subtitle={exerciseLabel}
            leading={<Icon name="activity" className="h-3.5 w-3.5 text-[var(--eh-text)]" />}
            trailing={
              <Badge tone="neutral" variant="outline">
                {summary.today.date}
              </Badge>
            }
            onClick={() => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "health" })}
          />
        )
      ) : (
        <div className="px-2.5 py-1 text-caption text-[var(--eh-text-faint)]">Checking health…</div>
      )}
    </Section>
  );
}

export default HealthSidebarSection;
