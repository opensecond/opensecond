import { useMemo, useState } from "react";
import type { SettingsChange, Todo } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, EmptyState, cn, useToast, Icon } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { ProgressRing } from "./ProgressRing.tsx";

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

export interface GoalDetailPageProps {
  goalId: number;
}

/** Goal detail surface with 52px progress ring, weekly todos, and Talk CTA. */
export function GoalDetailPage({ goalId }: GoalDetailPageProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const [hiddenIds, setHiddenIds] = useState<Set<number>>(() => new Set());

  const goal = useMemo(() => (state?.goals ?? []).find((g) => g.id === goalId), [state?.goals, goalId]);
  const goalTodos = useMemo(() => (state?.todos ?? []).filter((t) => t.goal === goalId), [state?.todos, goalId]);
  const openTodos = useMemo(() => goalTodos.filter((t) => !t.done && !hiddenIds.has(t.id)), [goalTodos, hiddenIds]);
  const doneTodos = useMemo(() => goalTodos.filter((t) => Boolean(t.done)), [goalTodos]);

  if (!state) {
    return <div className="p-8 text-list text-[var(--eh-text-muted)]">Loading…</div>;
  }

  if (!goal) {
    return (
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
    );
  }

  const color = `var(--eh-goal-${((Math.max(1, goal.rank) - 1) % 7) + 1})`;
  const doneCount = doneTodos.length;
  const totalCount = goalTodos.length;

  const dispatchTodoAction = async (todo: Todo, payload: SettingsChange, localDone = false, toastLabel = "Updated") => {
    const client = store.getState().getClient();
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
    <div data-testid="goal-detail-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      <div className="mx-auto flex w-full max-w-column flex-col gap-5">
        <div className="flex items-center gap-4 border-b border-[var(--eh-border-subtle)] pb-4">
          <ProgressRing
            value={doneCount}
            max={totalCount || 1}
            size={54}
            strokeWidth={7}
            color={color}
            label={`${goal.title}: ${doneCount} of ${totalCount} done`}
          />
          <div className="min-w-0 flex-1">
            <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">{goal.title}</h1>
            <div className="mt-0.5 text-list text-[var(--eh-text-muted)]">
              {totalCount === 0 ? "No tasks yet" : `${doneCount} of ${totalCount} done this week`} · {goal.week.owner} by you ·{" "}
              {goal.week.assistant} by Ember
            </div>
            {goal.status && <p className="mt-1.5 text-list font-medium text-[var(--eh-text)]">{goal.status}</p>}
            <p className="mt-0.5 text-caption text-[var(--eh-text-muted)]">{goal.why}</p>
          </div>
        </div>

        <Card>
          <CardBody className="flex flex-col gap-2">
            <h2 className="text-caption font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">To do</h2>
            {openTodos.length === 0 ? (
              <p className="py-2 text-list text-[var(--eh-text-muted)]">Nothing listed yet. Ask Ember what’s next.</p>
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
                            Ember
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
                      {todo.who !== "assistant" ? "You" : "Ember"}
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
            store.getState().setDraft(room, `About my goal "${goal.title}": `);
            store.getState().selectRoom(room);
          }}
        >
          Talk to Ember about this goal
        </Button>
      </div>
    </div>
  );
}
