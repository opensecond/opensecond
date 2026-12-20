import { useState } from "react";
import { Badge, Icon, ListRow, Section } from "@/design-system/index.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useMemorySummary } from "./memorySummaryCache.ts";

/** Lazy `sidebar.section` component showing active pinned memory cues and quick navigation. */
export function MemorySidebarSection({ events }: PluginSlotComponentProps) {
  const store = useWorkspaceStoreApi();
  const { summary } = useMemorySummary(events);
  const activeCues = (summary?.activeCues ?? []).filter((cue) => cue.includeInContext);
  const totalBadge = activeCues.length > 0 ? activeCues.length : undefined;
  const [userExpanded, setUserExpanded] = useState<boolean | null>(null);
  const expanded = userExpanded ?? activeCues.length > 0;

  return (
    <Section
      data-testid="memory-sidebar-section"
      title="Memory Cues"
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
      {activeCues.length > 0 ? (
        activeCues.slice(0, 4).map((cue) => (
          <ListRow
            key={cue.cueId}
            compact
            data-testid={`memory-sidebar-cue-${cue.cueId}`}
            title={cue.title}
            subtitle={cue.factId ? `fact: ${cue.factId}` : cue.roomId ? `room #${cue.roomId}` : "all rooms"}
            leading={<Icon name="bookmark" className="h-3.5 w-3.5 text-[var(--eh-text)]" />}
            trailing={
              <Badge tone="neutral" variant="outline">
                p{cue.priority}
              </Badge>
            }
            onClick={() => {
              if (cue.roomId) {
                store.getState().navigate({ kind: "room", roomId: cue.roomId });
              } else {
                store.getState().navigate({ kind: "settings", pane: "connections" });
              }
            }}
          />
        ))
      ) : (
        <div className="flex flex-col items-start gap-1.5 px-2.5 py-1.5 text-caption text-[var(--eh-text-faint)]">
          <span>
            {summary
              ? summary.facts.confirmed > 0
                ? `${summary.facts.confirmed} remembered facts · no pinned cues`
                : "No pinned memory cues yet."
              : "Checking memory…"}
          </span>
          {summary && (
            <button
              type="button"
              data-testid="memory-sidebar-empty-action"
              onClick={() => store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "memory" })}
              className="text-micro font-medium text-[var(--eh-text)] hover:underline"
            >
              Manage memory
            </button>
          )}
        </div>
      )}
    </Section>
  );
}

export default MemorySidebarSection;
