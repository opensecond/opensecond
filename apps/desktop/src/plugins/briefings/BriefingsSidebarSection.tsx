import { useState } from "react";
import { formatBriefingsPrepSubtitle, formatBriefingsSidebarStatusLabel, hasActiveBriefingsPreps } from "@opensecond/ext-briefings/model";
import { Badge, Icon, ListRow, Section } from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useBriefingsSummary } from "./briefingsSummaryCache.ts";

/** Lazy `sidebar.section` component showing active meeting preps and quick access to Briefings settings. */
export function BriefingsSidebarSection({ events }: PluginSlotComponentProps) {
  const store = useWorkspaceStoreApi();
  const { summary } = useBriefingsSummary(events);
  const activePreps = summary?.activePreps ?? [];
  const hasActivePreps = hasActiveBriefingsPreps(summary);
  const totalBadge = hasActivePreps ? activePreps.length : undefined;
  const [userExpanded, setUserExpanded] = useState<boolean | null>(null);
  const expanded = userExpanded ?? hasActivePreps;

  return (
    <Section
      data-testid="briefings-sidebar-section"
      title="Briefings"
      count={totalBadge}
      collapsible
      expanded={expanded}
      onToggle={() => setUserExpanded(!expanded)}
      action={
        <button
          type="button"
          onClick={() => store.getState().navigate({ kind: "settings", pane: "connections" })}
          className="text-micro font-medium text-[var(--eh-text)] hover:underline"
        >
          Manage
        </button>
      }
    >
      {activePreps.length > 0 ? (
        activePreps.slice(0, 4).map((prep) => (
          <ListRow
            key={prep.dedupKey}
            compact
            data-testid={`briefings-sidebar-prep-${prep.dedupKey}`}
            title={prep.meetingTitle}
            subtitle={formatBriefingsPrepSubtitle(prep)}
            leading={<Icon name="calendar-clock" className="h-3.5 w-3.5 text-[var(--eh-text)]" />}
            trailing={
              prep.taskId ? (
                <Badge tone="neutral" variant="outline">
                  #{prep.taskId}
                </Badge>
              ) : undefined
            }
            onClick={() => {
              if (prep.taskId) {
                openThreadInPane(store, { kind: "task", taskId: prep.taskId });
              } else {
                store.getState().navigate({ kind: "settings", pane: "connections" });
              }
            }}
          />
        ))
      ) : (
        <div className="flex flex-col items-start gap-1.5 px-2.5 py-1.5 text-caption text-[var(--eh-text-faint)]">
          <span>{formatBriefingsSidebarStatusLabel(summary ? { activePrepsCount: activePreps.length } : null)}</span>
          {summary && (
            <button
              type="button"
              data-testid="briefings-sidebar-empty-action"
              onClick={() => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "briefings" })}
              className="text-micro font-medium text-[var(--eh-text)] hover:underline"
            >
              Configure briefings
            </button>
          )}
        </div>
      )}
    </Section>
  );
}

export default BriefingsSidebarSection;
