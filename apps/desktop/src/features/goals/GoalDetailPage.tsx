import { useCallback, useEffect, useMemo, useState } from "react";
import type { CompassGoal, DriftNudge, GoalHealth, GoalLinkKind, GoalLinkRef, SettingsChange, Todo } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, EmptyState, Select, cn, useToast, Icon } from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { usePhase3Client } from "@/features/phase3Data.ts";
import { useTasksState } from "@/plugins/tasks/tasksStateStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { MomentumSparkline, ProgressRing } from "./ProgressRing.tsx";
import { WarmPage } from "@/design-system/warm/Warm.tsx";
import { WorkHeader } from "./WorkHeader.tsx";

function nextWeekMidnightIso(): string {
  const d = new Date();
  d.setDate(d.getDate() + 7);
  d.setHours(0, 0, 0, 0);
  return d.toISOString();
}

function formatWeekday(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return d.toLocaleDateString(undefined, { weekday: "short" });
}

function healthTone(health: GoalHealth): "success" | "warn" | "neutral" {
  if (health === "moving") return "success";
  if (health === "drifting") return "warn";
  return "neutral";
}

function healthLabel(health: GoalHealth): string {
  if (health === "moving") return "Moving";
  if (health === "drifting") return "Drifting";
  if (health === "quiet") return "Quiet";
  return health;
}

function linkIcon(kind: GoalLinkKind) {
  if (kind === "channel") return "hash" as const;
  if (kind === "task") return "check-square" as const;
  return "folder" as const;
}

export interface GoalDetailPageProps {
  goalId: number;
}

/** Goal detail surface with momentum ring, drift nudge snooze, linked Spaces/Channels/Tasks, and weekly todos. */
export function GoalDetailPage({ goalId }: GoalDetailPageProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const spaces = useWorkspace((s) => s.spaces);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const goalsVersion = useTasksState((s) => s.goalsVersion);

  const [hiddenIds, setHiddenIds] = useState<Set<number>>(() => new Set());
  const [compassGoal, setCompassGoal] = useState<CompassGoal | null>(null);
  const [nudge, setNudge] = useState<DriftNudge | null>(null);
  const [links, setLinks] = useState<GoalLinkRef[]>([]);
  const [linkKind, setLinkKind] = useState<GoalLinkKind>("space");
  const [linkTargetId, setLinkTargetId] = useState("");
  const [savingLink, setSavingLink] = useState(false);
  const [snoozing, setSnoozing] = useState(false);

  const loadLive = useCallback(
    async (signal?: AbortSignal) => {
      if (!client || connectionMode === "preview") return;
      const [compassRes, linksRes] = await Promise.allSettled([client.getGoalsCompass(signal), client.getGoalLinks(goalId, signal)]);
      if (signal?.aborted) return;
      if (compassRes.status === "fulfilled") {
        setCompassGoal(compassRes.value.goals.find((g) => g.id === goalId) ?? null);
        setNudge(compassRes.value.nudges.find((n) => n.goalId === goalId) ?? null);
      }
      if (linksRes.status === "fulfilled" && Array.isArray(linksRes.value?.links)) {
        setLinks(linksRes.value.links);
      }
    },
    [client, connectionMode, goalId],
  );

  useEffect(() => {
    if (!client || connectionMode === "preview") return undefined;
    const ctrl = new AbortController();
    loadLive(ctrl.signal).catch(() => undefined);
    return () => ctrl.abort();
  }, [client, connectionMode, goalsVersion, loadLive]);

  const goal = useMemo(() => (state?.goals ?? []).find((g) => g.id === goalId), [state?.goals, goalId]);
  const goalTodos = useMemo(() => (state?.todos ?? []).filter((t) => t.goal === goalId), [state?.todos, goalId]);
  const openTodos = useMemo(() => goalTodos.filter((t) => !t.done && !hiddenIds.has(t.id)), [goalTodos, hiddenIds]);
  const doneTodos = useMemo(() => goalTodos.filter((t) => Boolean(t.done)), [goalTodos]);

  const targetOptions = useMemo(() => {
    if (linkKind === "space") {
      return spaces.map((sp) => ({ value: String(sp.id), label: sp.name }));
    }
    if (linkKind === "channel") {
      return (state?.rooms ?? []).filter((r) => !r.task && r.status !== "archived").map((r) => ({ value: String(r.id), label: r.name }));
    }
    return (state?.issues ?? []).map((iss) => ({ value: String(iss.id), label: `${iss.key} · ${iss.title}` }));
  }, [linkKind, spaces, state?.issues, state?.rooms]);

  if (!state) {
    return (
      <WarmPage look="w3.1">
        <WorkHeader active="goals" />
        <div className="p-8 text-list text-[var(--eh-text-muted)]">Loading…</div>
      </WarmPage>
    );
  }

  if (!goal && !compassGoal) {
    return (
      <WarmPage look="w3.1">
        <WorkHeader active="goals" />
        <div className="flex flex-1 items-center justify-center p-8">
          <EmptyState
            title="Goal removed"
            description="This goal is no longer present in workspace state."
            action={
              <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "goals" })}>
                Back to Goals
              </Button>
            }
          />
        </div>
      </WarmPage>
    );
  }

  const displayTitle = compassGoal?.title ?? goal!.title;
  const displayWhy = compassGoal?.why ?? goal!.why;
  const displayStatus = compassGoal?.status ?? goal?.status ?? null;
  const displayRank = compassGoal?.rank ?? goal!.rank;
  const displayDeadline = compassGoal?.deadline ?? goal?.deadline ?? null;
  const color = `var(--eh-goal-${((Math.max(1, displayRank) - 1) % 7) + 1})`;
  const doneCount = compassGoal?.momentum.doneThisWeek ?? doneTodos.length;
  const totalCount = compassGoal ? doneCount + compassGoal.openTasksCount : goalTodos.length;
  const health: GoalHealth = compassGoal?.momentum.health ?? (doneCount > 0 ? "moving" : "quiet");
  const trend = compassGoal?.momentum.weeklyTrend ?? [0, 0, 0, 0, 0, 0, 0, doneCount];
  const weekStarts = compassGoal?.momentum.weekStarts ?? [];
  const effectiveLinks = links.length > 0 ? links : (compassGoal?.links ?? []);

  const handleDeadlineChange = async (value: string) => {
    const nextDeadline = value.trim() || null;
    if (client && connectionMode !== "preview") {
      try {
        await client.patchGoal(goalId, { deadline: nextDeadline });
        await loadLive();
        pushToast({ title: "Deadline updated", tone: "success" });
      } catch (err) {
        pushToast({ title: "Could not update deadline", description: err instanceof Error ? err.message : undefined, tone: "danger" });
      }
    } else {
      store.setState((prev) =>
        prev.state
          ? {
              state: {
                ...prev.state,
                goals: (prev.state.goals ?? []).map((g) => (g.id === goalId ? { ...g, deadline: nextDeadline } : g)),
              },
            }
          : prev,
      );
    }
  };

  const handleSnooze = async () => {
    setSnoozing(true);
    try {
      if (client && connectionMode !== "preview") {
        await client.snoozeGoalNudge(goalId, {});
        await loadLive();
      } else {
        setNudge(null);
      }
      pushToast({ title: "Drift nudge snoozed for 1 week", tone: "info" });
    } catch (err) {
      pushToast({ title: "Could not snooze nudge", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setSnoozing(false);
    }
  };

  const handleAddLink = async () => {
    const chosenId = linkTargetId || targetOptions[0]?.value;
    if (!chosenId) return;
    setSavingLink(true);
    try {
      if (client && connectionMode !== "preview") {
        const res = await client.addGoalLink(goalId, { targetKind: linkKind, targetId: chosenId });
        setLinks(res.links);
        await loadLive();
      } else {
        const opt = targetOptions.find((o) => o.value === chosenId);
        setLinks((prev) => [
          ...prev.filter((l) => !(l.targetKind === linkKind && l.targetId === chosenId)),
          { targetKind: linkKind, targetId: chosenId, name: opt?.label ?? chosenId },
        ]);
      }
      setLinkTargetId("");
      pushToast({ title: "Link added", tone: "success" });
    } catch (err) {
      pushToast({ title: "Could not add link", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setSavingLink(false);
    }
  };

  const handleRemoveLink = async (link: GoalLinkRef) => {
    try {
      if (client && connectionMode !== "preview") {
        const res = await client.deleteGoalLink(goalId, { targetKind: link.targetKind, targetId: link.targetId });
        setLinks(res.links);
        await loadLive();
      } else {
        setLinks((prev) => prev.filter((l) => !(l.targetKind === link.targetKind && l.targetId === link.targetId)));
      }
      pushToast({ title: "Link removed", tone: "info" });
    } catch (err) {
      pushToast({ title: "Could not remove link", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    }
  };

  const openLink = (link: GoalLinkRef) => {
    if (link.targetKind === "channel") {
      const roomId = Number.parseInt(link.targetId, 10);
      if (Number.isFinite(roomId)) store.getState().navigate({ kind: "room", roomId });
    } else if (link.targetKind === "task") {
      const taskId = Number.parseInt(link.targetId, 10);
      if (Number.isFinite(taskId)) openThreadInPane(store, { kind: "task", taskId });
    } else {
      const spaceId = Number.parseInt(link.targetId, 10);
      if (Number.isFinite(spaceId)) {
        store.getState().setActiveSpaceId(spaceId);
        store.getState().navigate({ kind: "tasks" });
      }
    }
  };

  const dispatchTodoAction = async (todo: Todo, payload: SettingsChange, localDone = false, toastLabel = "Updated") => {
    if (!client || connectionMode === "preview") {
      store.setState((prev) => {
        if (!prev.state) return prev;
        return {
          state: {
            ...prev.state,
            todos: localDone
              ? (prev.state.todos ?? []).map((t) => (t.id === todo.id ? { ...t, done: new Date().toISOString() } : t))
              : (prev.state.todos ?? []).filter((t) => t.id !== todo.id),
          },
        };
      });
      pushToast({ title: toastLabel, tone: "success" });
      return;
    }

    setHiddenIds((prev) => new Set(prev).add(todo.id));
    try {
      await client.applySettings(payload);
      await store.getState().refreshRoomState();
      pushToast({ title: toastLabel, tone: "success" });
    } catch (err) {
      setHiddenIds((prev) => {
        const next = new Set(prev);
        next.delete(todo.id);
        return next;
      });
      pushToast({ title: "Action failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    }
  };

  return (
    <WarmPage look="w3.1">
      <WorkHeader active="goals" />
      <div data-testid="goal-detail-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
        <div className="mx-auto flex w-full max-w-column flex-col gap-5">
          <div className="flex items-center gap-4 border-b border-[var(--eh-border-subtle)] pb-4">
            <ProgressRing
              value={doneCount}
              max={totalCount || 1}
              size={54}
              strokeWidth={7}
              color={color}
              health={health}
              label={`${displayTitle}: ${doneCount} of ${totalCount} done`}
            />
            <div className="min-w-0 flex-1">
              <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">{displayTitle}</h1>
              <div className="mt-0.5 text-list text-[var(--eh-text-muted)]">
                {totalCount === 0 ? "No tasks yet" : `${doneCount} done this week · ${Math.max(0, totalCount - doneCount)} open`}
              </div>
              {displayStatus && <p className="mt-1.5 text-list font-medium text-[var(--eh-text)]">{displayStatus}</p>}
              <p className="mt-0.5 text-caption text-[var(--eh-text-muted)]">{displayWhy}</p>
            </div>
          </div>

          <Card data-testid="goal-detail-momentum">
            <CardBody className="flex flex-col gap-3">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge tone={healthTone(health)}>{healthLabel(health)}</Badge>
                  <span className="text-caption tabular-nums text-[var(--eh-text-muted)]">
                    {compassGoal
                      ? `${compassGoal.momentum.doneThisWeek} this week vs ${compassGoal.momentum.doneLastWeek} last`
                      : `${doneCount} this week`}
                  </span>
                </div>
                <MomentumSparkline trend={trend} weekStarts={weekStarts} label={`${displayTitle} 8-week momentum`} />
              </div>
              <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
                <label htmlFor="goal-detail-deadline" className="text-caption font-medium text-[var(--eh-text-muted)]">
                  Target deadline
                </label>
                <input
                  id="goal-detail-deadline"
                  type="date"
                  value={displayDeadline ?? ""}
                  onChange={(e) => {
                    handleDeadlineChange(e.target.value).catch(() => undefined);
                  }}
                  className="h-8 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-2 text-caption text-[var(--eh-text)] focus:border-[var(--eh-text)] focus:outline-none"
                />
              </div>
              {nudge && (
                <div
                  data-testid="goal-detail-nudge"
                  className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3 py-2 text-caption"
                >
                  <div className="min-w-0 flex-1">
                    <div className="font-medium text-[var(--eh-text)]">{nudge.reason}</div>
                    <div className="text-[var(--eh-text-faint)]">{nudge.suggestedAction}</div>
                  </div>
                  {nudge.canSnooze && (
                    <Button
                      size="sm"
                      variant="secondary"
                      data-testid="goal-detail-snooze"
                      loading={snoozing}
                      onClick={() => {
                        handleSnooze().catch(() => undefined);
                      }}
                    >
                      Snooze 1 week
                    </Button>
                  )}
                </div>
              )}
            </CardBody>
          </Card>

          <Card data-testid="goal-detail-links">
            <CardBody className="flex flex-col gap-3">
              <h2 className="text-caption font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">Linked work</h2>
              {effectiveLinks.length === 0 ? (
                <p className="text-caption text-[var(--eh-text-muted)]">
                  Link a Space, Channel, or Task so its work counts toward this goal.
                </p>
              ) : (
                <div className="flex flex-wrap gap-1.5">
                  {effectiveLinks.map((link) => (
                    <span
                      key={`${link.targetKind}-${link.targetId}`}
                      className="inline-flex items-center gap-1 rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2.5 py-1 text-caption text-[var(--eh-text)]"
                    >
                      <button type="button" onClick={() => openLink(link)} className="inline-flex items-center gap-1 hover:underline">
                        <Icon name={linkIcon(link.targetKind)} className="h-3 w-3 shrink-0" aria-hidden="true" />
                        <span>{link.key ? `${link.key} ${link.name}` : link.name}</span>
                      </button>
                      <button
                        type="button"
                        aria-label={`Remove link to ${link.name}`}
                        data-testid={`remove-goal-link-${link.targetKind}-${link.targetId}`}
                        onClick={() => {
                          handleRemoveLink(link).catch(() => undefined);
                        }}
                        className="ml-0.5 text-[var(--eh-text-faint)] hover:text-[var(--eh-text)]"
                      >
                        <Icon name="x" className="h-3 w-3" aria-hidden="true" />
                      </button>
                    </span>
                  ))}
                </div>
              )}
              <div
                data-testid="goal-add-link-form"
                className="flex flex-wrap items-end gap-2 border-t border-[var(--eh-border-subtle)] pt-3"
              >
                <div className="w-32">
                  <Select
                    label="Link type"
                    value={linkKind}
                    onChange={(v) => {
                      setLinkKind(v);
                      setLinkTargetId("");
                    }}
                    options={[
                      { value: "space", label: "Space" },
                      { value: "channel", label: "Channel" },
                      { value: "task", label: "Task" },
                    ]}
                  />
                </div>
                <div className="min-w-[180px] flex-1">
                  <Select
                    label="Target"
                    value={linkTargetId || targetOptions[0]?.value || ""}
                    onChange={setLinkTargetId}
                    options={targetOptions.length > 0 ? targetOptions : [{ value: "", label: `No ${linkKind}s available` }]}
                  />
                </div>
                <Button
                  size="sm"
                  variant="secondary"
                  data-testid="goal-add-link-submit"
                  loading={savingLink}
                  disabled={!(linkTargetId || targetOptions[0]?.value)}
                  onClick={() => {
                    handleAddLink().catch(() => undefined);
                  }}
                >
                  Add link
                </Button>
              </div>
            </CardBody>
          </Card>

          <Card>
            <CardBody className="flex flex-col gap-2">
              <h2 className="text-caption font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">To do</h2>
              {openTodos.length === 0 ? (
                <p className="py-2 text-list text-[var(--eh-text-muted)]">Nothing listed yet. Ask OpenSecond what’s next.</p>
              ) : (
                <div className="flex flex-col gap-1">
                  {openTodos.map((todo) => {
                    const mine = todo.who !== "assistant";
                    return (
                      <div
                        key={todo.id}
                        className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-2 py-1.5 hover:bg-[var(--eh-hover)]"
                      >
                        <div className="flex min-w-0 flex-1 items-center gap-2.5">
                          {mine ? (
                            <button
                              type="button"
                              aria-label={`Mark "${todo.text}" done`}
                              onClick={() => {
                                dispatchTodoAction(todo, { todoDone: todo.id, done: true }, true, "Marked done").catch(() => undefined);
                              }}
                              className="text-[var(--eh-text-muted)] transition-colors hover:text-[var(--eh-success)]"
                            >
                              <Icon name="circle" className="h-4 w-4" />
                            </button>
                          ) : (
                            <Badge tone="warn" variant="soft">
                              OpenSecond
                            </Badge>
                          )}
                          <span className="truncate text-list text-[var(--eh-text)]">{todo.text}</span>
                        </div>

                        <div className="flex shrink-0 items-center gap-1">
                          <Button
                            size="sm"
                            variant="ghost"
                            title="Next week"
                            aria-label={`Defer "${todo.text}" to next week`}
                            iconLeft={<Icon name="calendar-off" className="h-3 w-3" />}
                            onClick={() => {
                              dispatchTodoAction(
                                todo,
                                { todoPark: todo.id, until: nextWeekMidnightIso() },
                                false,
                                "Moved to next week",
                              ).catch(() => undefined);
                            }}
                          />
                          <Button
                            size="sm"
                            variant="ghost"
                            title="Archive"
                            aria-label={`Archive "${todo.text}"`}
                            iconLeft={<Icon name="archive" className="h-3 w-3" />}
                            onClick={() => {
                              dispatchTodoAction(todo, { taskArchive: todo.id }, false, "Archived todo").catch(() => undefined);
                            }}
                          />
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </CardBody>
          </Card>

          {doneTodos.length > 0 && (
            <Card>
              <CardBody className="flex flex-col gap-2">
                <h2 className="text-caption font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">Done this week</h2>
                {doneTodos.map((todo) => (
                  <div key={todo.id} className="flex items-center justify-between gap-2 px-2 py-1">
                    <div className="flex min-w-0 items-center gap-2">
                      <Icon name="check-circle" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-success)]" />
                      <Badge tone={todo.who !== "assistant" ? "info" : "warn"} variant="soft">
                        {todo.who !== "assistant" ? "You" : "OpenSecond"}
                      </Badge>
                      <span className={cn("truncate text-list text-[var(--eh-text-muted)]")}>{todo.text}</span>
                    </div>
                    <span className="text-caption text-[var(--eh-text-faint)]">{formatWeekday(todo.done)}</span>
                  </div>
                ))}
              </CardBody>
            </Card>
          )}

          <Button
            size="md"
            variant="primary"
            iconLeft={<Icon name="message" className="h-4 w-4" />}
            onClick={() => {
              const room = store.getState().activeRoom;
              store.getState().setDraft(room, `About my goal "${displayTitle}": `);
              store.getState().selectRoom(room);
            }}
          >
            Talk to OpenSecond about this goal
          </Button>
        </div>
      </div>
    </WarmPage>
  );
}
