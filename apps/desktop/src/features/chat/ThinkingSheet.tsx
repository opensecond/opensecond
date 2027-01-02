import { useEffect, useMemo } from "react";
import type { ThinkingStepState } from "@/api/types.ts";
import { CastTile, Icon, TEAMMATE_CAST, cn, useTheme, type TeammateRole } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { MAIN_AGENT_ID } from "@/features/shell/sidebarRooms.ts";
import { useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import type { WorkingTurn } from "./agent/workingGroup.ts";

export interface ThinkingSheetProps {
  open: boolean;
  onClose: () => void;
  turns: readonly WorkingTurn[];
}

interface SheetStepRow {
  key: string;
  role: TeammateRole;
  label: string;
  state: ThinkingStepState;
}

const roleOf = (agent: WorkingTurn["agent"]): TeammateRole =>
  castRoleFor(agent.id === MAIN_AGENT_ID ? { id: agent.id, name: agent.name, principal: "owner" } : agent);

function roleAccent(role: TeammateRole) {
  const member = TEAMMATE_CAST[role];
  return {
    dot: member.deep,
    badgeBg: `color-mix(in srgb, ${member.disc} 18%, var(--eh-surface-raised))`,
    badgeLine: `color-mix(in srgb, ${member.deep} 34%, transparent)`,
  };
}

/** Calm Liquid Glass Thinking sheet rendering ONLY server-sanitized `thinkingSteps`. */
export function ThinkingSheet({ open, onClose, turns }: ThinkingSheetProps) {
  const { reducedMotion } = useTheme();
  const agentsRuntime = useAgentsRuntime();
  const LivingHairBot = agentsRuntime?.LivingHairBot;

  useEffect(() => {
    if (!open) return undefined;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose, open]);

  const isMulti = turns.length > 1;
  const cast = turns.slice(0, 3).map((turn) => ({
    key: `${turn.agent.id}:${turn.live.turn ?? 0}`,
    name: turn.agent.name,
    role: roleOf(turn.agent),
  }));

  const rows: SheetStepRow[] = useMemo(() => {
    const out: SheetStepRow[] = [];
    for (const turn of turns) {
      const role = roleOf(turn.agent);
      for (const step of turn.live.thinkingSteps ?? []) {
        const clean = step.label.trim();
        if (!clean) continue;
        const prefixed = clean.toLowerCase().startsWith(`${turn.agent.name.toLowerCase()} ·`);
        out.push({
          key: `${turn.agent.id}:${turn.live.turn ?? 0}:${step.id}`,
          role,
          state: step.state,
          label: isMulti && !prefixed ? `${turn.agent.name} · ${clean}` : clean,
        });
      }
    }
    if (out.length > 0) return out;
    if (turns.length <= 1) {
      const only = turns[0];
      return [{ key: "fallback-single", role: only ? roleOf(only.agent) : "lead", state: "doing", label: "Thinking through your request" }];
    }
    return turns.map((turn) => ({
      key: `${turn.agent.id}:${turn.live.turn ?? 0}:fallback`,
      role: roleOf(turn.agent),
      state: "doing",
      label: `${turn.agent.name} · Working on a reply`,
    }));
  }, [isMulti, turns]);

  if (!open) return null;

  return (
    <div className="fixed inset-0 z-50 flex items-end justify-center sm:items-center sm:p-4">
      <div
        data-testid="thinking-sheet-scrim"
        aria-hidden="true"
        onClick={onClose}
        className="absolute inset-0 bg-black/35 transition-opacity"
      />
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Thinking"
        data-testid="thinking-sheet"
        style={{ backdropFilter: "blur(28px) saturate(170%)", WebkitBackdropFilter: "blur(28px) saturate(170%)" }}
        className="relative z-10 flex max-h-96 min-h-72 w-full max-w-md flex-col rounded-t-3xl border border-[var(--eh-border)] bg-[var(--eh-surface-popover)]/95 px-5 pt-2.5 pb-7 shadow-xl sm:rounded-3xl"
      >
        <button
          type="button"
          aria-label="Dismiss thinking sheet"
          onClick={onClose}
          className="mx-auto mb-4 h-1 w-9 shrink-0 rounded-full bg-[var(--eh-border-heavy)]"
        />
        <div className="mb-5 flex items-center gap-3">
          <div className="flex shrink-0 items-center gap-1.5">
            {cast.map((member) => {
              const accent = roleAccent(member.role);
              return (
                <span
                  key={member.key}
                  style={{ backgroundColor: accent.badgeBg, borderColor: accent.badgeLine }}
                  className="grid h-8 w-8 place-items-center rounded-xl border"
                >
                  {LivingHairBot ? (
                    <LivingHairBot role={member.role} name={member.name} size={28} orbSize={28} showAura={false} still />
                  ) : (
                    <CastTile role={member.role} name={member.name} size={26} radius={8} />
                  )}
                </span>
              );
            })}
          </div>
          <h2 className="text-header font-bold tracking-tight text-[var(--eh-text)]">Thinking</h2>
          <button
            type="button"
            data-testid="thinking-sheet-close"
            aria-label="Close thinking"
            onClick={onClose}
            className="ml-auto grid h-7 w-7 shrink-0 place-items-center rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] text-[var(--eh-text-muted)] transition-opacity hover:opacity-80"
          >
            <Icon name="x" className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </div>
        <div data-testid="thinking-sheet-steps" className="flex flex-col gap-4 overflow-y-auto pb-1.5">
          {rows.map((row) => {
            const accent = roleAccent(row.role);
            const isDone = row.state === "done";
            const isDoing = row.state === "doing";
            return (
              <div key={row.key} data-testid={`thinking-step-${row.state}`} className="flex items-center gap-3">
                {isDone ? (
                  <span className="grid h-5 w-5 shrink-0 place-items-center rounded-full bg-[var(--eh-success)]/15 text-[var(--eh-success)]">
                    <Icon name="check" className="h-3 w-3" aria-hidden="true" />
                  </span>
                ) : isDoing ? (
                  <span
                    style={{ backgroundColor: accent.badgeBg, borderColor: accent.badgeLine }}
                    className="grid h-5 w-5 shrink-0 place-items-center rounded-full border"
                  >
                    <span
                      style={{ backgroundColor: accent.dot, color: accent.dot }}
                      className={cn("h-2 w-2 rounded-full", !reducedMotion && "eh-pulse-ring")}
                    />
                  </span>
                ) : (
                  <span className="h-5 w-5 shrink-0 rounded-full border border-[var(--eh-border-heavy)]" />
                )}
                <span
                  className={cn(
                    "text-body-lg",
                    isDoing ? "font-semibold text-[var(--eh-text)]" : "font-medium text-[var(--eh-text-muted)]",
                  )}
                >
                  {row.label}
                </span>
              </div>
            );
          })}
        </div>
        <p className="mt-auto pt-5 text-center text-caption font-medium text-[var(--eh-text-faint)]">
          Press Esc or click outside to return to chat
        </p>
      </div>
    </div>
  );
}
