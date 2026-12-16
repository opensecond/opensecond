import { useMemo } from "react";
import { Badge, Button, Card, CardBody, CardHeader, CardTitle, EmptyState, cn, Icon } from "@/design-system/index.ts";
import { ProgressRing } from "@/features/goals/ProgressRing.tsx";
import { formatShortDay } from "@/features/projects/DeadlinePopover.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { WeeklyTrendChart } from "./WeeklyTrendChart.tsx";

/** Weekly executive summary with 8-week trend, goal movement, finished steps, and next-week plan. */
export function WeeklyReportPage() {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);

  const report = state?.report ?? null;
  const goals = useMemo(() => state?.goals ?? [], [state?.goals]);
  const todos = useMemo(() => state?.todos ?? [], [state?.todos]);
  const projects = useMemo(() => state?.projects ?? [], [state?.projects]);

  const nextWeekProjects = useMemo(
    () =>
      projects
        .filter((p) => p.status === "active")
        .sort((a, b) => {
          if (a.deadline && b.deadline) return a.deadline.localeCompare(b.deadline);
          if (a.deadline) return -1;
          if (b.deadline) return 1;
          return (a.priority || 99) - (b.priority || 99);
        }),
    [projects],
  );

  if (!state) {
    return <div className="p-8 text-list text-[var(--eh-text-muted)]">Loading…</div>;
  }

  if (!report) {
    return (
      <div className="flex flex-1 items-center justify-center p-8">
        <EmptyState
          icon={<Icon name="compass" className="h-5 w-5 text-[var(--eh-text)]" />}
          title="No weekly report yet"
          description="Complete tasks or sync with your hut to build weekly history."
          action={
            state.ui?.hideGoals ? undefined : (
              <Button
                size="sm"
                variant="secondary"
                data-testid="weekly-report-goals"
                iconLeft={<Icon name="target" className="h-3.5 w-3.5" />}
                onClick={() => store.getState().navigate({ kind: "goals" })}
              >
                Goals
              </Button>
            )
          }
        />
      </div>
    );
  }

  const thisWeekCount = report.weeks[report.weeks.length - 1] ?? 0;

  return (
    <div data-testid="weekly-report-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      <div className="mx-auto flex w-full max-w-[960px] flex-col gap-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Weekly report</h1>
            <p className="text-caption text-[var(--eh-text-muted)]">
              {thisWeekCount} finished this week · last {report.weeks.length} weeks
              {report.since ? ` · tracked since ${formatShortDay(report.since)}` : ""}
            </p>
          </div>
          {!state.ui?.hideGoals && (
            <Button
              size="sm"
              variant="secondary"
              data-testid="weekly-report-goals"
              iconLeft={<Icon name="target" className="h-3.5 w-3.5" />}
              onClick={() => store.getState().navigate({ kind: "goals" })}
            >
              Goals{goals.length > 0 ? ` · ${goals.length}` : ""}
            </Button>
          )}
        </div>

        {/* Ultimate Concern */}
        <Card className="border-[var(--eh-warn)]/35 bg-[var(--eh-warn-soft)]">
          <CardBody className="flex flex-wrap items-center justify-between gap-3 py-3.5">
            <div className="min-w-0 flex-1">
              <div className="text-micro font-semibold uppercase tracking-[0.06em] text-[var(--eh-warn-text)]">Ultimate Concern</div>
              {report.concern ? (
                <>
                  <div className="mt-0.5 text-body font-semibold text-[var(--eh-text)]">{report.concern.title}</div>
                  <div className="text-caption text-[var(--eh-text-muted)]">{report.concern.why}</div>
                </>
              ) : (
                <div className="mt-0.5 text-list text-[var(--eh-text-muted)]">Not set yet.</div>
              )}
            </div>
            {!report.concern && (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  const room = store.getState().activeRoom;
                  store.getState().setDraft(room, "Let's put my ultimate concern into words: ");
                  store.getState().selectRoom(room);
                }}
              >
                Put it into words with Ember
              </Button>
            )}
          </CardBody>
        </Card>

        {/* 8-week trend visualization */}
        {report.weeks.length > 0 && (
          <Card>
            <CardHeader>
              <CardTitle>8-Week Throughput Trend</CardTitle>
              <Badge tone="accent" variant="soft">
                {thisWeekCount} this week
              </Badge>
            </CardHeader>
            <CardBody>
              <WeeklyTrendChart weeks={report.weeks} weekStarts={report.weekStarts} since={report.since} />
            </CardBody>
          </Card>
        )}

        {/* Per-goal rings & stuck/movement summary */}
        {!state.ui?.hideGoals && goals.length > 0 && (
          <Card>
            <CardHeader>
              <CardTitle>Goal Movement &amp; Health</CardTitle>
              <span className="text-caption text-[var(--eh-text-faint)]">Click any goal or project to drill in</span>
            </CardHeader>
            <CardBody className="flex flex-col gap-4">
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                {goals.map((g) => {
                  const gTodos = todos.filter((t) => t.goal === g.id);
                  const done = gTodos.filter((t) => Boolean(t.done)).length;
                  const total = gTodos.length;
                  const color = `var(--eh-goal-${((Math.max(1, g.rank) - 1) % 7) + 1})`;
                  return (
                    <button
                      key={g.id}
                      type="button"
                      onClick={() => store.getState().navigate({ kind: "goal", goalId: g.id })}
                      className="flex items-center gap-3 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3 text-left transition-colors hover:bg-[var(--eh-hover)]"
                    >
                      <ProgressRing value={done} max={total || 1} size={46} strokeWidth={5.5} color={color} />
                      <div className="min-w-0">
                        <div className="truncate text-list font-semibold text-[var(--eh-text)]">{g.short ?? g.title}</div>
                        <div className="text-caption tabular-nums text-[var(--eh-text-muted)]">
                          {total > 0 ? `${done} of ${total}` : "Nothing yet"}
                        </div>
                      </div>
                    </button>
                  );
                })}
              </div>

              {!state.ui?.hideProjects && report.goals.length > 0 && (
                <div className="flex flex-col gap-3">
                  {report.goals.map((rg) => (
                    <div key={rg.id} className="rounded-[10px] border border-[var(--eh-border-subtle)] p-3">
                      <button
                        type="button"
                        onClick={() => store.getState().navigate({ kind: "goal", goalId: rg.id })}
                        className="mb-2 flex w-full items-center justify-between text-left"
                      >
                        <span className="text-list font-semibold text-[var(--eh-text)]">{rg.title}</span>
                        <Badge tone={rg.done > 0 ? "success" : "warn"} variant="soft">
                          {rg.done > 0 ? `${rg.done} done` : "Stuck · 0 done"}
                        </Badge>
                      </button>
                      <div className="flex flex-col gap-1">
                        {rg.projects.map((rp) => (
                          <button
                            key={rp.id}
                            type="button"
                            onClick={() => store.getState().navigate({ kind: "project", projectId: rp.id })}
                            className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-sm)] px-2 py-1.5 text-left hover:bg-[var(--eh-hover)]"
                          >
                            <span className="flex items-center gap-2 text-caption text-[var(--eh-text)]">
                              <span
                                aria-hidden="true"
                                className={cn(
                                  "h-2 w-2 rounded-full",
                                  rp.health === "late"
                                    ? "bg-[var(--eh-danger)]"
                                    : rp.health === "at_risk"
                                      ? "bg-[var(--eh-warn)]"
                                      : "bg-[var(--eh-success)]",
                                )}
                              />
                              <span>{rp.name}</span>
                              {(rp.health === "late" || rp.health === "at_risk") && (
                                <Icon name="alert-triangle" className="h-3 w-3 text-[var(--eh-warn)]" />
                              )}
                            </span>
                            <span className="text-caption tabular-nums text-[var(--eh-text-muted)]">
                              {rp.doneWeek} done · {rp.open} open
                            </span>
                          </button>
                        ))}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </CardBody>
          </Card>
        )}

        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          {/* Finished this week */}
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <Icon name="check-circle" className="h-4 w-4 text-[var(--eh-success)]" />
                <span>Finished this week</span>
              </CardTitle>
              <Badge tone="success">{report.done.length}</Badge>
            </CardHeader>
            <CardBody className="flex flex-col gap-1.5">
              {report.done.length === 0 ? (
                <p className="text-caption text-[var(--eh-text-muted)]">No completed items logged this week yet.</p>
              ) : (
                report.done.map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => store.getState().navigate({ kind: "task", taskId: item.id })}
                    className="flex items-start justify-between gap-2 rounded-[var(--eh-radius-row)] px-2 py-1.5 text-left hover:bg-[var(--eh-hover)]"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="text-caption font-medium text-[var(--eh-text)]">{item.title}</div>
                      {!state.ui?.hideProjects && item.project && (
                        <div className="text-micro text-[var(--eh-text-faint)]">{item.project}</div>
                      )}
                    </div>
                    <Badge tone={item.owner !== "assistant" ? "info" : "warn"} variant="soft">
                      {item.owner !== "assistant" ? "You" : "Ember"}
                    </Badge>
                  </button>
                ))
              )}
            </CardBody>
          </Card>

          {/* Next-week plan by project & deadline */}
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <Icon name="calendar" className="h-4 w-4 text-[var(--eh-text)]" />
                <span>Next-week plan by project &amp; deadline</span>
              </CardTitle>
            </CardHeader>
            <CardBody className="flex flex-col gap-1.5">
              {nextWeekProjects.length === 0 ? (
                <p className="text-caption text-[var(--eh-text-muted)]">No active projects queued for next week.</p>
              ) : (
                nextWeekProjects.map((proj) => (
                  <button
                    key={proj.id}
                    type="button"
                    onClick={() => store.getState().navigate({ kind: "project", projectId: proj.id })}
                    className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-2.5 py-2 text-left hover:bg-[var(--eh-hover)]"
                  >
                    <div className="min-w-0">
                      <div className="truncate text-list font-medium text-[var(--eh-text)]">{proj.name}</div>
                      <div className="text-caption tabular-nums text-[var(--eh-text-muted)]">
                        {proj.open} open · {proj.hoursLeft}h est
                        {proj.deadline ? ` · Due ${formatShortDay(proj.deadline)}${proj.hard ? " (hard)" : ""}` : ""}
                      </div>
                    </div>
                    <Icon name="arrow-right" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" />
                  </button>
                ))
              )}
            </CardBody>
          </Card>
        </div>
      </div>
    </div>
  );
}
