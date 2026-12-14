import { useMemo, useState } from "react";
import type { Plan, PlanStep, PlanSummary } from "@/api/types.ts";
import { cn, Icon } from "@/design-system/index.ts";
import { formatElapsedSince, formatRelativeTime } from "@/features/phase3Data.ts";
import { computePlanBreakdown } from "./taskHierarchy.ts";

export interface TaskPlanChecklistProps {
  plan?: Plan | null;
  summary?: PlanSummary | null;
  isRunning: boolean;
  /** The task waits on its owner: the live step reads as held for them, not spinning. */
  waiting?: boolean;
  /** Open on first render (the rail opens it while work is live). */
  defaultOpen?: boolean;
  onOpenExternal: (url: string) => void;
}

const MUTED_TIME = "shrink-0 text-caption tabular-nums text-[var(--eh-text-faint)]";

function StepMark({ state, isRunning, waiting }: { state: string; isRunning: boolean; waiting: boolean }) {
  switch (state) {
    case "done":
      return <Icon name="check" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />;
    case "doing":
      if (waiting) return <Icon name="circle-dot" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-status-warning)]" aria-hidden="true" />;
      return isRunning ? (
        <Icon name="loader" className="h-3.5 w-3.5 shrink-0 animate-spin text-[var(--eh-text)]" aria-hidden="true" />
      ) : (
        <Icon name="pause-circle" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
      );
    case "blocked":
      return <Icon name="alert-octagon" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-danger)]" aria-hidden="true" />;
    case "skipped":
      return <Icon name="minus" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />;
    default:
      return <Icon name="circle" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />;
  }
}

function OutputLink({ url, onOpenExternal }: { url: string; onOpenExternal: (url: string) => void }) {
  return (
    <button
      type="button"
      onClick={() => onOpenExternal(url)}
      className="inline-flex shrink-0 items-center gap-1 rounded-[var(--eh-radius-sm)] px-1 text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
    >
      Output
      <Icon name="arrow-up-right" className="h-3 w-3" aria-hidden="true" />
    </button>
  );
}

/** A settled or waiting step: one truncated line, its note in the tooltip. */
function CompactRow({
  step,
  substeps,
  isRunning,
  waiting,
  onOpenExternal,
}: {
  step: PlanStep;
  substeps: readonly PlanStep[];
  isRunning: boolean;
  waiting: boolean;
  onOpenExternal: (url: string) => void;
}) {
  const isSkipped = step.state === "skipped";
  const isDone = step.state === "done";
  const subsDone = substeps.filter((s) => s.state === "done").length;
  return (
    <li
      data-testid={`plan-step-${step.id}`}
      data-state={step.state}
      title={step.note ? `${step.title}\n${step.note}` : step.title}
      className="flex items-center gap-2.5 rounded-[var(--eh-radius-row)] px-1 py-1 transition-colors hover:bg-[var(--eh-hover)]"
    >
      <span className="flex w-4 shrink-0 justify-center">
        <StepMark state={step.state} isRunning={isRunning} waiting={waiting} />
      </span>
      <span className="flex min-w-0 flex-1 items-baseline gap-1.5 text-list">
        <span
          className={cn(
            "truncate",
            isDone ? "text-[var(--eh-text-muted)]" : isSkipped ? "text-[var(--eh-text-faint)]" : "text-[var(--eh-text)]",
          )}
        >
          {step.title}
        </span>
        {isSkipped && <span className="shrink-0 text-caption text-[var(--eh-text-faint)]">Skipped</span>}
      </span>
      <span className="flex shrink-0 items-center gap-1.5">
        {substeps.length > 0 && (
          <span className={MUTED_TIME}>
            {subsDone}/{substeps.length}
          </span>
        )}
        {step.link && <OutputLink url={step.link} onOpenExternal={onOpenExternal} />}
      </span>
    </li>
  );
}

/** The live step: its title, elapsed time, real note and substeps, together in one soft borderless band. */
function ActiveBand({
  step,
  substeps,
  isRunning,
  waiting,
  onOpenExternal,
}: {
  step: PlanStep;
  substeps: readonly PlanStep[];
  isRunning: boolean;
  waiting: boolean;
  onOpenExternal: (url: string) => void;
}) {
  const isBlocked = step.state === "blocked";
  const live = isRunning && !waiting;
  return (
    <li
      data-testid={`plan-step-${step.id}`}
      data-state={step.state}
      data-active-band="true"
      className="my-1 flex gap-2.5 rounded-[12px] bg-[var(--eh-soft-1)] px-3 pt-2.5 pb-3"
    >
      <span className="mt-0.5 flex w-4 shrink-0 justify-center">
        <StepMark state={step.state} isRunning={isRunning} waiting={waiting} />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-2">
        <div className="flex items-start gap-2.5">
          <span
            className={cn(
              "min-w-0 flex-1 text-list font-semibold leading-snug",
              isBlocked ? "text-[var(--eh-danger-text)]" : "text-[var(--eh-text)]",
            )}
          >
            {step.title}
          </span>
          <span className="mt-0.5 flex shrink-0 items-center gap-1.5">
            {live && step.state === "doing" && step.started && <span className={MUTED_TIME}>{formatElapsedSince(step.started)}</span>}
            {step.link && <OutputLink url={step.link} onOpenExternal={onOpenExternal} />}
          </span>
        </div>
        {step.note && (
          <p
            className={cn(
              "-mt-1 whitespace-pre-wrap text-caption leading-relaxed",
              isBlocked ? "text-[var(--eh-danger-text)]" : "text-[var(--eh-text-faint)]",
            )}
          >
            {step.note}
          </p>
        )}
        {substeps.map((sub) => {
          const doing = sub.state === "doing";
          const blocked = sub.state === "blocked";
          return (
            <div key={sub.id} data-testid={`plan-step-${sub.id}`} data-state={sub.state} className="flex items-start gap-2">
              <span className="mt-0.5 flex w-3.5 shrink-0 justify-center">
                <StepMark state={sub.state} isRunning={isRunning} waiting={waiting} />
              </span>
              <span className="min-w-0 flex-1">
                <span
                  className={cn(
                    "block text-list leading-snug",
                    doing
                      ? "font-medium text-[var(--eh-text)]"
                      : blocked
                        ? "font-medium text-[var(--eh-danger-text)]"
                        : sub.state === "skipped"
                          ? "text-[var(--eh-text-faint)] line-through"
                          : "text-[var(--eh-text-muted)]",
                  )}
                >
                  {sub.title}
                </span>
                {sub.note && (doing || blocked) && (
                  <span
                    className={cn(
                      "mt-0.5 block whitespace-pre-wrap text-caption leading-relaxed",
                      blocked ? "text-[var(--eh-danger-text)]" : "text-[var(--eh-text-faint)]",
                    )}
                  >
                    {sub.note}
                  </span>
                )}
              </span>
              {((live && doing && sub.started && !step.started) || sub.link) && (
                <span className="mt-0.5 flex shrink-0 items-center gap-1.5">
                  {live && doing && sub.started && !step.started && <span className={MUTED_TIME}>{formatElapsedSince(sub.started)}</span>}
                  {sub.link && <OutputLink url={sub.link} onOpenExternal={onOpenExternal} />}
                </span>
              )}
            </div>
          );
        })}
      </div>
    </li>
  );
}

/** A step that is live (or stuck): it, or one of its substeps, is being done or is blocked. */
const isFocus = (item: { step: PlanStep; substeps: readonly PlanStep[] }) =>
  item.step.state === "doing" ||
  item.step.state === "blocked" ||
  item.substeps.some((sub) => sub.state === "doing" || sub.state === "blocked");

/**
 * The Plan, unboxed on the rail: one collapsible `Plan  done of total` header, settled steps as compact one-line rows,
 * and only the live step (with its substeps) gathered in one soft tonal band.
 */
export function TaskPlanChecklist({
  plan,
  summary,
  isRunning,
  waiting = false,
  defaultOpen = true,
  onOpenExternal,
}: TaskPlanChecklistProps) {
  const [open, setOpen] = useState(defaultOpen);
  const [showEarlier, setShowEarlier] = useState(false);
  const [showLater, setShowLater] = useState(false);

  const breakdown = useMemo(() => computePlanBreakdown(plan?.steps ?? []), [plan?.steps]);
  const effectiveSummary = plan?.summary ?? summary;
  const hasSteps = (plan?.steps?.length ?? 0) > 0;
  const doneCount = hasSteps ? breakdown.done : (effectiveSummary?.done ?? 0);
  const totalCount = hasSteps ? breakdown.total : (effectiveSummary?.total ?? 0);

  // Fold earlier/later steps automatically on very long plans (> 8 top-level steps).
  const { earlierHidden, visibleSlice, laterHidden } = useMemo(() => {
    const items = breakdown.topLevel;
    if (items.length <= 8) {
      return { earlierHidden: [], visibleSlice: items, laterHidden: [] };
    }
    const focusIdx = Math.max(0, items.findIndex(isFocus));
    const startIdx = showEarlier ? 0 : Math.max(0, focusIdx - 1);
    const endIdx = showLater ? items.length : Math.min(items.length, focusIdx + 4);
    return {
      earlierHidden: items.slice(0, startIdx),
      visibleSlice: items.slice(startIdx, endIdx),
      laterHidden: items.slice(endIdx),
    };
  }, [breakdown.topLevel, showEarlier, showLater]);

  if (!hasSteps && totalCount === 0) {
    return (
      <div data-testid="task-plan-empty" className="px-1 text-caption text-[var(--eh-text-muted)]">
        <span>No plan written yet.</span>
        {effectiveSummary?.unplannedTurn && (
          <span className="ml-1.5 text-[var(--eh-text-faint)]">
            Last worker turn completed {formatRelativeTime(effectiveSummary.unplannedTurn)} without a structured plan.
          </span>
        )}
      </div>
    );
  }

  const stats = [
    isRunning && !waiting && breakdown.doing > 0 ? `${breakdown.doing} active` : null,
    waiting && breakdown.doing > 0 ? `${breakdown.doing} waiting` : null,
    breakdown.blocked > 0 ? `${breakdown.blocked} blocked` : null,
    breakdown.skipped > 0 ? `${breakdown.skipped} skipped` : null,
  ].filter((b): b is string => Boolean(b));

  const foldButton =
    "self-start rounded-[var(--eh-radius-sm)] px-1 py-0.5 text-caption text-[var(--eh-text-faint)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]";

  return (
    <section data-testid="task-plan-checklist" data-open={open} className="flex flex-col gap-1.5">
      <button
        type="button"
        data-testid="task-plan-toggle"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className="group/fold flex w-full min-w-0 items-baseline gap-2 rounded-[var(--eh-radius-sm)] px-1 text-left"
      >
        <span className="text-list font-semibold tracking-[-0.01em] text-[var(--eh-text)]">Plan</span>
        <span className="text-caption tabular-nums text-[var(--eh-text-faint)]">
          {doneCount} of {totalCount}
        </span>
        <span className="min-w-0 flex-1 truncate text-right text-caption text-[var(--eh-text-faint)]">{stats.join(" · ")}</span>
        <Icon
          name="chevron-right"
          aria-hidden="true"
          className={cn(
            "h-3 w-3 shrink-0 self-center text-[var(--eh-text-faint)] transition-transform group-hover/fold:text-[var(--eh-text)]",
            open && "rotate-90",
          )}
        />
      </button>

      {open && breakdown.topLevel.length > 0 && (
        <ol className="flex flex-col gap-px">
          {earlierHidden.length > 0 && (
            <li>
              <button type="button" className={foldButton} onClick={() => setShowEarlier(true)}>
                Show {earlierHidden.length} earlier {earlierHidden.length === 1 ? "step" : "steps"}
              </button>
            </li>
          )}

          {visibleSlice.map((item) =>
            isFocus(item) ? (
              <ActiveBand
                key={item.step.id}
                step={item.step}
                substeps={item.substeps}
                isRunning={isRunning}
                waiting={waiting}
                onOpenExternal={onOpenExternal}
              />
            ) : (
              <CompactRow
                key={item.step.id}
                step={item.step}
                substeps={item.substeps}
                isRunning={isRunning}
                waiting={waiting}
                onOpenExternal={onOpenExternal}
              />
            ),
          )}

          {laterHidden.length > 0 && (
            <li>
              <button type="button" className={foldButton} onClick={() => setShowLater(true)}>
                Show {laterHidden.length} later {laterHidden.length === 1 ? "step" : "steps"}
              </button>
            </li>
          )}
        </ol>
      )}
    </section>
  );
}
