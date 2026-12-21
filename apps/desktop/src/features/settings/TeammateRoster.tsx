import type { Agent } from "@/api/types.ts";
import { Badge, Icon, TeammateAvatar, cn, type TeammateRole } from "@/design-system/index.ts";
import { teammateRoleFor } from "@/features/connections/ImportTeammateDialog.tsx";

/** The main assistant is the Lead; every other teammate keeps the same character for the same id. */
export function rosterRoleFor(agent: Pick<Agent, "id" | "principal">): TeammateRole {
  if (agent.id === "main" || agent.principal === "owner") return "lead";
  const role = teammateRoleFor(agent.id);
  // The Lead's look stays the main assistant's, so another teammate never looks like it.
  return role === "lead" ? "scout" : role;
}

function statusOf(agent: Agent): { tone: "waiting" | "paused" | "quiet"; text: string } {
  if (!agent.enabled) return { tone: "paused", text: "Paused" };
  if (agent.pendingApprovals > 0) {
    const n = agent.pendingApprovals;
    return { tone: "waiting", text: `${n} ${n === 1 ? "thing" : "things"} waiting for your yes` };
  }
  return { tone: "quiet", text: "All quiet" };
}

export interface TeammateRosterProps {
  agents: readonly Agent[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  onNew: () => void;
  spaceLabel: (agent: Agent) => string;
}

/** Who works with you: one card per teammate, drawn as its character, with what waits on you; picking one opens its setup below. */
export function TeammateRoster({ agents, selectedId, onSelect, onNew, spaceLabel }: TeammateRosterProps) {
  return (
    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3" data-testid="teammate-roster">
      {agents.map((agent) => {
        const role = rosterRoleFor(agent);
        const status = statusOf(agent);
        const active = agent.id === selectedId;
        return (
          <button
            key={agent.id}
            type="button"
            data-testid={`teammate-card-${agent.id}`}
            aria-pressed={active}
            onClick={() => onSelect(agent.id)}
            className={cn(
              "flex min-w-0 flex-col gap-3 rounded-[var(--eh-radius-card)] border bg-[var(--eh-surface-raised)] p-4 text-left transition-colors",
              "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
              active
                ? "border-[var(--eh-text)] shadow-[var(--eh-shadow-xs)]"
                : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
            )}
          >
            <div className="flex min-w-0 items-center gap-3">
              <span className="grid h-11 w-11 shrink-0 place-items-center rounded-[var(--eh-radius-md)] bg-[var(--eh-inset-bg)]">
                <TeammateAvatar
                  role={role}
                  state={!agent.enabled ? "resting" : status.tone === "waiting" ? "waiting" : "idle"}
                  size={36}
                  decorative
                />
              </span>
              <span className="min-w-0 flex-1">
                <span className="flex min-w-0 items-center gap-1.5">
                  <span className="truncate text-body font-semibold text-[var(--eh-text)]">{agent.name}</span>
                  {agent.relation === "guest" && <Badge tone="neutral">Guest</Badge>}
                  {agent.principalKind === "external_principal" && <Badge tone="warn">External</Badge>}
                </span>
                <span className="block truncate text-caption text-[var(--eh-text-muted)]">
                  {agent.persona?.trim() || (role === "lead" ? "Plans, hands off, and keeps you posted" : "A teammate")}
                </span>
              </span>
            </div>
            <span className="flex items-center gap-2 text-list text-[var(--eh-text)]" data-testid={`teammate-status-${agent.id}`}>
              <span
                aria-hidden="true"
                className={cn(
                  "h-2 w-2 shrink-0 rounded-full",
                  status.tone === "waiting"
                    ? "bg-[var(--eh-sun)]"
                    : status.tone === "paused"
                      ? "bg-[var(--eh-text-faint)]"
                      : "bg-[var(--eh-success)]",
                )}
              />
              <span className={cn("truncate", status.tone === "waiting" ? "font-medium" : "text-[var(--eh-text-muted)]")}>
                {status.text}
              </span>
            </span>
            <span className="flex items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-2.5 text-caption text-[var(--eh-text-muted)]">
              <span className="truncate">{spaceLabel(agent)}</span>
              <span className="shrink-0 font-medium text-[var(--eh-text)]">{active ? "Setting up" : "Setup"}</span>
            </span>
          </button>
        );
      })}
      <button
        type="button"
        data-testid="teammate-card-new"
        onClick={onNew}
        className="flex min-h-[148px] flex-col items-center justify-center gap-2 rounded-[var(--eh-radius-card)] border border-dashed border-[var(--eh-border-heavy)] p-4 text-center transition-colors hover:bg-[var(--eh-hover)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
      >
        <span className="grid h-9 w-9 place-items-center rounded-[var(--eh-radius-md)] border border-[var(--eh-border)]">
          <Icon name="plus" className="h-4 w-4 text-[var(--eh-text)]" aria-hidden="true" />
        </span>
        <span className="text-list font-semibold text-[var(--eh-text)]">New teammate</span>
        <span className="text-caption text-[var(--eh-text-muted)]">Describe one, or import one from a code</span>
      </button>
    </div>
  );
}
