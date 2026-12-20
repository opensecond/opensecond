import { useMemo } from "react";
import { Badge, Icon } from "@/design-system/index.ts";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useFocusSummary } from "./focusSummaryCache.ts";

interface FocusCommandItem {
  id: string;
  label: string;
  subtitle: string;
  badge?: string;
  keywords: string;
  run: () => void;
}

/** Lazy `command.palette` items injected into Spotlight for jumping to active Focus frames,
 * opening the Focus Stack right rail, or inspecting Focus health in Connections. */
export function FocusCommandPalette({ context, events }: PluginSlotComponentProps) {
  const store = useWorkspaceStoreApi();
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const { summary } = useFocusSummary(events);

  const query = typeof context?.query === "string" ? context.query.trim().toLowerCase() : "";
  const onClose = typeof context?.onClose === "function" ? (context.onClose as () => void) : undefined;

  const commands = useMemo(() => {
    const items: FocusCommandItem[] = [
      {
        id: "focus:open-rail",
        label: "Open Focus Stack rail",
        subtitle: `Inspect active discourse focus & DAG steps in room #${activeRoom}`,
        badge: "Focus",
        keywords: "focus stack rail dag plan",
        run: () => {
          store.getState().navigate({ kind: "room", roomId: activeRoom });
          window.dispatchEvent(new CustomEvent("opensecond:focus-rail-open", { detail: { roomId: activeRoom } }));
          onClose?.();
        },
      },
      {
        id: "focus:new-frame",
        label: "Push new Focus frame",
        subtitle: `Start or interrupt a Focus goal in room #${activeRoom}`,
        badge: "Focus",
        keywords: "focus push create new frame interruption",
        run: () => {
          store.getState().navigate({ kind: "room", roomId: activeRoom });
          window.dispatchEvent(new CustomEvent("opensecond:focus-rail-open", { detail: { roomId: activeRoom, openCreate: true } }));
          onClose?.();
        },
      },
      {
        id: "focus:settings-health",
        label: "Inspect Focus Engine status",
        subtitle: summary
          ? `${summary.activeFrames} active · ${summary.totalFrames} frames · ${summary.routedTurns} routed turns`
          : "Open Focus Engine telemetry in Connections",
        badge: "Connections",
        keywords: "focus health settings status sticky crp",
        run: () => {
          store.getState().navigate({ kind: "settings", pane: "connections", pluginId: "focus" });
          onClose?.();
        },
      },
    ];

    if (summary) {
      for (const scope of summary.scopes) {
        if (typeof scope.roomId === "number" && scope.activeFrameTitle) {
          const targetRoom = scope.roomId;
          items.push({
            id: `focus:jump:${scope.scopeId}`,
            label: `Jump to Focus: ${scope.activeFrameTitle}`,
            subtitle: `Room #${targetRoom} · ${scope.frameCount} frame(s)`,
            badge: "Active",
            keywords: `focus jump ${scope.activeFrameTitle.toLowerCase()} room ${targetRoom}`,
            run: () => {
              store.getState().navigate({ kind: "room", roomId: targetRoom });
              window.dispatchEvent(new CustomEvent("opensecond:focus-rail-open", { detail: { roomId: targetRoom } }));
              onClose?.();
            },
          });
        }
      }
    }

    if (!query) return items;
    return items.filter(
      (item) => item.label.toLowerCase().includes(query) || item.subtitle.toLowerCase().includes(query) || item.keywords.includes(query),
    );
  }, [activeRoom, onClose, query, store, summary]);

  if (commands.length === 0) {
    return null;
  }

  return (
    <div data-testid="focus-command-palette" className="flex flex-col gap-0.5">
      <div className="px-2.5 py-1 text-micro font-semibold uppercase tracking-[0.06em] text-[var(--eh-text-faint)]">Focus Plugin</div>
      {commands.map((cmd) => (
        <button
          key={cmd.id}
          type="button"
          onClick={cmd.run}
          className="flex w-full items-center gap-3 rounded-[var(--eh-radius-md)] px-2.5 py-2 text-left text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
        >
          <Icon name="layers" className="h-4 w-4 shrink-0 text-[var(--eh-text)]" />
          <div className="flex min-w-0 flex-1 flex-col">
            <span className="truncate text-list font-medium text-[var(--eh-text)]">{cmd.label}</span>
            <span className="truncate text-caption text-[var(--eh-text-faint)]">{cmd.subtitle}</span>
          </div>
          {cmd.badge && (
            <Badge tone="neutral" variant="soft">
              {cmd.badge}
            </Badge>
          )}
        </button>
      ))}
    </div>
  );
}

export default FocusCommandPalette;
