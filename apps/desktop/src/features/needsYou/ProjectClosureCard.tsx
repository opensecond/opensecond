import { Badge, Button, Icon, cn } from "@/design-system/index.ts";
import { goalDotVar } from "@/features/phase3Data.ts";
import type { ParkedProjectEntry, ParkedProjectsSummary, SessionHandledDecision } from "./needsModel.ts";

export interface ProjectClosureCardProps {
  projectName: string;
  goalId?: number | null;
  agentName: string;
  decisions: readonly SessionHandledDecision[];
  laterCount: number;
  parked: ParkedProjectsSummary;
  nextProject: ParkedProjectEntry | null;
  onContinueNext: (projectKey: string) => void;
  onDoneForNow: () => void;
  compact?: boolean;
}

/** Zeigarnik closure screen rendered when a focused project has zero active items remaining. */
export function ProjectClosureCard({
  projectName,
  goalId,
  agentName,
  decisions,
  laterCount,
  parked,
  nextProject,
  onContinueNext,
  onDoneForNow,
  compact = false,
}: ProjectClosureCardProps) {
  return (
    <div
      data-testid="project-closure-screen"
      className={cn(
        "mx-auto flex w-full max-w-[660px] flex-col items-center gap-4 rounded-[var(--eh-radius-card)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-center shadow-[var(--eh-shadow-sm)]",
        compact ? "p-5" : "my-3 px-7 py-8",
      )}
    >
      <div className="flex h-12 w-12 items-center justify-center rounded-full border border-[var(--eh-success)]/35 bg-[var(--eh-success-soft)] text-[var(--eh-success)]">
        <Icon name="check-circle" weight="duotone" className="h-6 w-6" aria-hidden="true" />
      </div>

      <Badge tone="success">
        <span aria-hidden="true" style={{ backgroundColor: goalDotVar(goalId) }} className="h-2 w-2 rounded-[2px]" />
        <span>{projectName} · Clear</span>
      </Badge>

      <div className="flex flex-col gap-1.5">
        <h2 className="text-section-title font-semibold tracking-[-0.025em] text-[var(--eh-text)]">{projectName} is clear</h2>
        <p className="max-w-[460px] text-list leading-relaxed text-[var(--eh-text-muted)]">
          {decisions.length > 0
            ? `All ${decisions.length} ${decisions.length === 1 ? "decision" : "decisions"} handled cleanly. Nothing remains blocking ${agentName} in ${projectName}.`
            : `Nothing active needs your decision in ${projectName}.`}
          {laterCount > 0 ? ` (${laterCount} non-urgent ${laterCount === 1 ? "item remains" : "items remain"} in Later.)` : ""}
        </p>
      </div>

      {decisions.length > 0 && (
        <div
          data-testid="closure-decisions-list"
          className="flex w-full flex-col overflow-hidden rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] text-left"
        >
          {decisions.map((decision) => (
            <div
              key={decision.id}
              className="flex items-center justify-between gap-3 border-b border-[var(--eh-border-subtle)] px-3.5 py-2.5 text-caption last:border-b-0"
            >
              <div className="flex min-w-0 flex-1 items-center gap-2">
                <Icon name="check-circle" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-success)]" aria-hidden="true" />
                <span className="shrink-0 font-mono text-micro text-[var(--eh-text-faint)]">{decision.key}</span>
                <span className="truncate font-medium text-[var(--eh-text)]">{decision.title}</span>
              </div>
              <span
                className="max-w-[42%] shrink-0 truncate text-right text-caption font-medium text-[var(--eh-text)]"
                title={decision.outcomeLabel}
              >
                {decision.outcomeLabel}
              </span>
            </div>
          ))}
        </div>
      )}

      <div className="flex flex-wrap items-center justify-center gap-2 text-caption text-[var(--eh-text-faint)] tabular-nums">
        <span>
          {decisions.length} {decisions.length === 1 ? "decision" : "decisions"} resolved
        </span>
        <span aria-hidden="true">·</span>
        <span>0 blocking</span>
        {parked.projectCount > 0 && (
          <>
            <span aria-hidden="true">·</span>
            <span>
              {parked.projectCount} other {parked.projectCount === 1 ? "project" : "projects"} parked ({parked.itemCount}{" "}
              {parked.itemCount === 1 ? "item" : "items"})
            </span>
          </>
        )}
      </div>

      <div className="flex flex-wrap items-center justify-center gap-2.5 pt-1">
        {nextProject ? (
          <Button
            size="md"
            variant="primary"
            data-testid="closure-next-project"
            iconRight={<Icon name="arrow-right" className="h-3.5 w-3.5" aria-hidden="true" />}
            onClick={() => onContinueNext(nextProject.projectKey)}
          >
            Continue to next project: {nextProject.name} ({nextProject.count})
          </Button>
        ) : (
          <Button size="md" variant="primary" data-testid="closure-next-project" onClick={onDoneForNow}>
            All projects clear
          </Button>
        )}
        <Button size="md" variant="secondary" data-testid="closure-done" onClick={onDoneForNow}>
          Done for now
        </Button>
      </div>
    </div>
  );
}
