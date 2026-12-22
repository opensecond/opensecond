import type { Agent, RoomRow, SpaceView } from "@/api/types.ts";
import { Button, CastTile, Icon, cn } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { calmStatusOf, humanRoleSummary, userSpaces, type ChiefOfStaff, type SpaceTeammateGroup } from "./spaceTeammates.ts";

export interface SpaceTeammateListProps {
  groups: readonly SpaceTeammateGroup[];
  spaces: readonly SpaceView[];
  rooms: readonly RoomRow[];
  selectedSpaceId: number | null;
  selectedAgentId: string | null;
  chief: ChiefOfStaff;
  onSelectSpace: (spaceId: number | null) => void;
  onSelectAgent: (id: string) => void;
  onOpenChat: (roomId: number) => void;
  onNewTeammate: () => void;
}

/** Space-native teammates list: clean Space pills, calm grouped Space sections, and one effortless Chat button per row. */
export function SpaceTeammateList({
  groups,
  spaces,
  rooms,
  selectedSpaceId,
  selectedAgentId,
  chief,
  onSelectSpace,
  onSelectAgent,
  onOpenChat,
  onNewTeammate,
}: SpaceTeammateListProps) {
  const visibleSpaces = userSpaces(spaces);

  return (
    <div className="flex flex-col gap-4" data-testid="space-teammate-list">
      {visibleSpaces.length > 1 && (
        <div role="tablist" aria-label="Spaces" className="flex flex-wrap gap-1.5" data-testid="teammate-space-pills">
          {[{ id: null as number | null, name: "All Spaces" }, ...visibleSpaces.map((s) => ({ id: s.id, name: s.name }))].map((chip) => {
            const active = chip.id === selectedSpaceId;
            return (
              <button
                key={chip.id ?? "all"}
                type="button"
                role="tab"
                aria-selected={active}
                data-testid={chip.id === null ? "teammate-space-pill-all" : `teammate-space-pill-${chip.id}`}
                onClick={() => onSelectSpace(chip.id)}
                className={cn(
                  "rounded-full border px-3 py-1 text-caption font-semibold transition-colors",
                  active
                    ? "border-[var(--eh-text)] bg-[var(--eh-text)]"
                    : "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
                )}
                style={active ? { color: "var(--eh-cta-fg)" } : undefined}
              >
                {chip.name}
              </button>
            );
          })}
        </div>
      )}

      {groups.map((group) => (
        <section key={group.spaceId} data-testid={`space-group-${group.spaceId}`} className="flex flex-col gap-2">
          <h3 className="px-1 text-caption font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">{group.spaceName}</h3>
          <div className="overflow-hidden rounded-[16px] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)]">
            {group.teammates.length === 0 ? (
              <p className="px-4 py-5 text-center text-meta text-[var(--eh-text-muted)]">
                No teammates in {group.spaceName} yet. Tell {chief.name} who you need.
              </p>
            ) : (
              group.teammates.map((agent: Agent, idx) => {
                const isMain = agent.id === "main";
                const active = agent.id === selectedAgentId;
                const room = rooms.find((r) => r.id === agent.room);
                const status = calmStatusOf(agent, room);
                const roleLine = humanRoleSummary(agent, group.spaceName);
                return (
                  <div
                    key={agent.id}
                    data-testid={`teammate-row-${agent.id}`}
                    role="button"
                    tabIndex={0}
                    aria-pressed={active}
                    onClick={() => onSelectAgent(agent.id)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        onSelectAgent(agent.id);
                      }
                    }}
                    className={cn(
                      "flex cursor-pointer items-center gap-3 px-3.5 py-3 transition-colors",
                      idx > 0 && "border-t border-[var(--eh-border-subtle)]",
                      active ? "bg-[var(--eh-pressed)]" : "hover:bg-[var(--eh-hover)]",
                    )}
                  >
                    <CastTile
                      role={isMain ? "lead" : castRoleFor({ id: agent.id, name: agent.name })}
                      size={40}
                      radius={12}
                      state={!agent.enabled ? "resting" : status?.tone === "needs" ? "waiting" : "idle"}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-baseline gap-2">
                        <span className="truncate text-row font-semibold text-[var(--eh-text)]">{agent.name}</span>
                        {isMain && <span className="shrink-0 text-caption text-[var(--eh-text-faint)]">Main assistant</span>}
                      </div>
                      <p className="truncate text-caption text-[var(--eh-text-muted)]">{roleLine}</p>
                      {status && (
                        <div
                          data-testid={`teammate-status-${agent.id}`}
                          className="mt-0.5 flex items-center gap-1.5 text-caption font-medium"
                        >
                          {status.tone === "needs" && (
                            <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--eh-sun)]" />
                          )}
                          <span className={status.tone === "needs" ? "text-[var(--eh-text)]" : "text-[var(--eh-text-faint)]"}>
                            {status.label}
                          </span>
                        </div>
                      )}
                    </div>
                    <Button
                      size="sm"
                      variant="secondary"
                      data-testid={`teammate-chat-${agent.id}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        onOpenChat(agent.room);
                      }}
                    >
                      Chat
                    </Button>
                  </div>
                );
              })
            )}
          </div>
        </section>
      ))}

      <div className="flex flex-col items-center gap-1.5 pt-1">
        <Button
          size="sm"
          variant="secondary"
          className="w-full"
          data-testid="space-teammates-new"
          iconLeft={<Icon name="plus" className="h-3.5 w-3.5" aria-hidden="true" />}
          onClick={onNewTeammate}
        >
          New teammate
        </Button>
        <span className="text-caption text-[var(--eh-text-faint)]">Or tell {chief.name} who you need</span>
      </div>
    </div>
  );
}
