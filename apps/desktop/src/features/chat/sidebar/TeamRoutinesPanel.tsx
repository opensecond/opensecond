import { useMemo, useState } from "react";
import { CastTile, Icon, IconButton, Switch, type IconName } from "@/design-system/index.ts";
import { roomRoster } from "@/features/shell/channels.ts";
import { W1_TEAM_ROUTINES } from "@/state/w1Fixtures.sidebar.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { roleForWho } from "./castWho.ts";
import { isW1SidebarDemo, useRoomSidebar } from "./roomSidebarStore.ts";

/** One routine a teammate keeps: when it runs, and what it does then. */
export interface TeamRoutine {
  id: string;
  icon: Extract<IconName, "git-branch" | "clock" | "repeat">;
  when: string;
  what: string;
  on: boolean;
}

/** A teammate in a channel: what it owns, and its routines. */
export interface TeamRoutineGroup {
  agent: string;
  name: string;
  owns: string;
  routines: readonly TeamRoutine[];
}

export interface TeamRoutinesPanelProps {
  roomId: number;
  onClose: () => void;
}

/**
 * W1.5: what a channel's teammates own, and the routines each keeps, with a switch per routine. Adding someone opens
 * Import a teammate; anything else changes by asking in the chat.
 */
export function TeamRoutinesPanel({ roomId, onClose }: TeamRoutinesPanelProps) {
  const store = useWorkspaceStoreApi();
  const room = useWorkspace((s) => s.state?.rooms?.find((r) => r.id === roomId));
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const demoVariant = useRoomSidebar((s) => s.demoVariant);
  const isDemo = connectionMode === "preview" && isW1SidebarDemo(demoVariant);
  const [off, setOff] = useState<ReadonlySet<string>>(() => new Set());

  const groups = useMemo<readonly TeamRoutineGroup[]>(() => {
    if (isDemo) return W1_TEAM_ROUTINES;
    return roomRoster(room)
      .filter((member) => member.agent !== "main")
      .map((member) => ({ agent: member.agent, name: member.name?.trim() || member.agent, owns: "Works in this channel", routines: [] }));
  }, [isDemo, room]);

  return (
    <div data-testid="team-routines-panel" className="flex min-h-0 flex-1 flex-col overflow-y-auto pb-6">
      <div className="mt-1.5 flex h-[60px] shrink-0 items-center justify-between pr-5 pl-6">
        <h2 className="text-chat font-semibold tracking-[-0.012em] text-[var(--eh-text)]">What they own &amp; routines</h2>
        <IconButton
          size="sm"
          variant="ghost"
          data-testid="team-routines-close"
          aria-label="Close panel"
          icon={<Icon name="x" className="h-4 w-4" />}
          onClick={onClose}
        />
      </div>

      {groups.map((group) => (
        <section
          key={group.agent}
          data-testid={`team-routines-${group.agent}`}
          className="mx-6 border-t border-[var(--eh-border-subtle)] pt-4 pb-3"
        >
          <div className="flex items-center gap-3">
            <CastTile role={roleForWho(group.agent)} size={40} radius={12} />
            <div className="min-w-0">
              <div className="truncate text-chat leading-[1.35] font-semibold text-[var(--eh-text)]">{group.name}</div>
              <p className="truncate text-tab leading-[1.4] text-[var(--eh-text-muted)]">{group.owns}</p>
            </div>
          </div>
          {group.routines.length > 0 && (
            <div className="mt-1.5">
              {group.routines.map((routine) => {
                const on = routine.on !== off.has(routine.id);
                return (
                  <div key={routine.id} className="ml-[52px] flex min-h-[34px] items-center gap-2.5 text-tab">
                    <Icon name={routine.icon} className="h-4 w-4 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                    <div className="min-w-0 flex-1 truncate">
                      <span className="font-medium text-[var(--eh-text)]">{routine.when}</span>{" "}
                      <span className="text-[var(--eh-text-muted)]">{routine.what}</span>
                    </div>
                    <Switch
                      checked={on}
                      aria-label={`${routine.when} ${routine.what}`}
                      onCheckedChange={() =>
                        setOff((prev) => {
                          const next = new Set(prev);
                          if (next.has(routine.id)) next.delete(routine.id);
                          else next.add(routine.id);
                          return next;
                        })
                      }
                      className="shrink-0"
                    />
                  </div>
                );
              })}
            </div>
          )}
        </section>
      ))}

      <button
        type="button"
        data-testid="team-routines-add"
        onClick={() => store.getState().openTeammateImport()}
        className="mx-6 mt-2 flex h-12 shrink-0 items-center justify-center gap-2 rounded-[14px] border border-dashed border-[var(--eh-border-heavy)] text-body font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-text)] hover:text-[var(--eh-text)]"
      >
        <Icon name="plus" className="h-4 w-4" aria-hidden="true" />
        Add teammate
      </button>
      <p className="mt-3.5 text-center text-list text-[var(--eh-text-faint)]">Change any of this by asking in the chat.</p>
    </div>
  );
}
