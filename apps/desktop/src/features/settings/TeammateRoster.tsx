import type { Agent } from "@/api/types.ts";
import { Badge, Button, Icon, TeammateAvatar, cn, type TeammateRole } from "@/design-system/index.ts";
import { teammateRoleFor } from "@/features/connections/ImportTeammateDialog.tsx";
import { friendlyStatus, friendlyWorksWithLine } from "./agentFriendly.ts";
import { CAP_CLS, FOCUS_CLS, H3_CLS } from "./TeammateSections.tsx";

/** The main assistant is the Lead; every other teammate keeps the same character for the same id. */
export function rosterRoleFor(agent: Pick<Agent, "id" | "principal">): TeammateRole {
  if (agent.id === "main" || agent.principal === "owner") return "lead";
  const role = teammateRoleFor(agent.id);
  // The Lead's look stays the main assistant's, so another teammate never looks like it.
  return role === "lead" ? "scout" : role;
}

export interface TeammateRosterProps {
  agents: readonly Agent[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  onNew: () => void;
  spaceLabel: (agent: Agent) => string;
  onOpenChat?: (roomId: number) => void;
}

/** Calm roster cards: avatar, name, 1-line summary, status badge, chevron, and a single Chat button. */
export function TeammateRoster({ agents, selectedId, onSelect, onNew, spaceLabel, onOpenChat }: TeammateRosterProps) {
  return (
    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3" data-testid="teammate-roster">
      {agents.map((agent) => {
        const role = rosterRoleFor(agent);
        const status = friendlyStatus(agent);
        const active = agent.id === selectedId;
        const summary = friendlyWorksWithLine(agent, agents);
        return (
          <div
            key={agent.id}
            data-testid={`teammate-card-${agent.id}`}
            className={cn(
              "flex min-w-0 flex-col gap-3 rounded-[var(--eh-radius-card)] border bg-[var(--eh-surface-raised)] p-4 transition-colors",
              active
                ? "border-[var(--eh-text)] shadow-[var(--eh-shadow-xs)]"
                : "border-[var(--eh-border)] hover:border-[var(--eh-border-heavy)]",
            )}
          >
            <button
              type="button"
              aria-pressed={active}
              onClick={() => onSelect(agent.id)}
              className={cn("flex min-w-0 items-center gap-3 text-left", FOCUS_CLS)}
            >
              <span className="grid h-11 w-11 shrink-0 place-items-center rounded-[var(--eh-radius-md)] bg-[var(--eh-inset-bg)]">
                <TeammateAvatar
                  role={role}
                  state={!agent.enabled ? "resting" : status.tone === "warn" || status.tone === "danger" ? "waiting" : "idle"}
                  size={36}
                  decorative
                />
              </span>
              <span className="min-w-0 flex-1">
                <span className="flex min-w-0 flex-wrap items-center gap-1.5">
                  <span className="truncate text-body font-semibold text-[var(--eh-text)]">{agent.name}</span>
                  <span data-testid={`teammate-status-${agent.id}`}>
                    <Badge tone={status.tone}>{status.label}</Badge>
                  </span>
                </span>
                <span className={cn("block truncate", CAP_CLS)}>{summary}</span>
              </span>
              <Icon name="chevron-right" className="h-4 w-4 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
            </button>

            <div className="flex items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-2.5 text-caption text-[var(--eh-text-muted)]">
              <span className="truncate">{spaceLabel(agent)}</span>
              {onOpenChat && (
                <Button size="sm" variant="secondary" data-testid={`teammate-chat-${agent.id}`} onClick={() => onOpenChat(agent.room)}>
                  Chat
                </Button>
              )}
            </div>
          </div>
        );
      })}
      <button
        type="button"
        data-testid="teammate-card-new"
        onClick={onNew}
        className={cn(
          "flex min-h-[140px] flex-col items-center justify-center gap-2 rounded-[var(--eh-radius-card)] border border-dashed border-[var(--eh-border-heavy)] p-4 text-center hover:bg-[var(--eh-hover)]",
          FOCUS_CLS,
        )}
      >
        <span className="grid h-9 w-9 place-items-center rounded-[var(--eh-radius-md)] border border-[var(--eh-border)]">
          <Icon name="plus" className="h-4 w-4 text-[var(--eh-text)]" aria-hidden="true" />
        </span>
        <span className={H3_CLS}>Add teammate</span>
        <span className={CAP_CLS}>Describe one, or import one from a code</span>
      </button>
    </div>
  );
}
