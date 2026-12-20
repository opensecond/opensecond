import { useCallback, useEffect, useMemo, useState } from "react";
import type { CompassGoal, Goal, GoalCompass, GoalHealth, GoalLinkRef } from "@/api/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  CardHeader,
  CardTitle,
  Dialog,
  EmptyState,
  Input,
  Textarea,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { usePhase3Client } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { MomentumSparkline, ProgressRing } from "./ProgressRing.tsx";
import { WorkGreeting } from "./WorkGreeting.tsx";

function goalAccentVar(rank: number): string {
  const idx = ((Math.max(1, rank) - 1) % 7) + 1;
  return `var(--eh-goal-${idx})`;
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

function linkIcon(kind: GoalLinkRef["targetKind"]) {
  if (kind === "channel") return "hash" as const;
  if (kind === "task") return "check-square" as const;
  return "folder" as const;
}

/** Goals Compass overview: ultimate concern, drift nudges, 8-week momentum rings, and linked Spaces/Channels/Tasks. */
export function GoalsPage() {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const goalsVersion = useWorkspace((s) => s.goalsVersion);

  const [compass, setCompass] = useState<GoalCompass | null>(null);
  const [snoozingId, setSnoozingId] = useState<number | null>(null);
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingGoal, setEditingGoal] = useState<Goal | null>(null);
  const [titleInput, setTitleInput] = useState("");
  const [whyInput, setWhyInput] = useState("");
  const [statusInput, setStatusInput] = useState("");
  const [deadlineInput, setDeadlineInput] = useState("");
  const [dropCandidate, setDropCandidate] = useState<Goal | null>(null);

  const loadCompass = useCallback(
    async (signal?: AbortSignal) => {
      if (!client || connectionMode === "preview") return;
      try {
        const next = await client.getGoalsCompass(signal);
        if (!signal?.aborted) setCompass(next);
      } catch {
        // Older server without /api/goals/compass falls back to state.goals.
      }
    },
    [client, connectionMode],
  );

  useEffect(() => {
    if (!client || connectionMode === "preview") return undefined;
    const ctrl = new AbortController();
    loadCompass(ctrl.signal).catch(() => undefined);
    return () => ctrl.abort();
  }, [client, connectionMode, goalsVersion, loadCompass]);

  const goals = useMemo(() => [...(state?.goals ?? [])].sort((a, b) => a.rank - b.rank), [state?.goals]);
  const todos = useMemo(() => state?.todos ?? [], [state?.todos]);
  const projects = useMemo(() => state?.projects ?? [], [state?.projects]);

  const effectiveCompass = useMemo<GoalCompass>(() => {
    if (compass) return compass;
    const fallbackGoals: CompassGoal[] = goals.map((g) => {
      const gTodos = todos.filter((t) => t.goal === g.id);
      const done = gTodos.filter((t) => Boolean(t.done)).length;
      const open = gTodos.filter((t) => !t.done).length;
      return {
        id: g.id,
        rank: g.rank,
        title: g.title,
        short: g.short ?? null,
        why: g.why,
        status: g.status ?? null,
        deadline: g.deadline ?? null,
        nudgeSnoozedUntil: g.nudgeSnoozedUntil ?? null,
        links: [],
        momentum: {
          doneThisWeek: done,
          doneLastWeek: 0,
          weeklyTrend: [0, 0, 0, 0, 0, 0, 0, done],
          weekStarts: [],
          health: done > 0 ? "moving" : "quiet",
        },
        openTasksCount: open,
        nextDeadline: g.deadline ?? null,
      };
    });
    return {
      ultimateConcern: state?.report?.concern ?? null,
      goals: fallbackGoals,
      nudges: [],
      weekStart: "",
    };
  }, [compass, goals, state?.report?.concern, todos]);

  const compassGoals = useMemo(() => [...effectiveCompass.goals].sort((a, b) => a.rank - b.rank), [effectiveCompass.goals]);
  const concern = effectiveCompass.ultimateConcern ?? state?.report?.concern ?? null;

  const openCreate = () => {
    setEditingGoal(null);
    setTitleInput("");
    setWhyInput("");
    setStatusInput("");
    setDeadlineInput("");
    setEditorOpen(true);
  };

  const openEdit = (cg: CompassGoal) => {
    const raw = goals.find((g) => g.id === cg.id);
    setEditingGoal(
      raw ?? {
        id: cg.id,
        rank: cg.rank,
        title: cg.title,
        why: cg.why,
        status: cg.status ?? null,
        short: cg.short ?? null,
        deadline: cg.deadline ?? null,
        nudgeSnoozedUntil: cg.nudgeSnoozedUntil ?? null,
        week: { owner: cg.momentum.doneThisWeek, assistant: 0 },
      },
    );
    setTitleInput(cg.title);
    setWhyInput(cg.why);
    setStatusInput(cg.status ?? "");
    setDeadlineInput(cg.deadline ?? "");
    setEditorOpen(true);
  };

  const saveGoal = async () => {
    const cleanTitle = titleInput.trim();
    if (!cleanTitle) return;
    const isEdit = Boolean(editingGoal);

    if (!client || connectionMode === "preview") {
      store.setState((prev) => {
        if (!prev.state) return prev;
        const current = prev.state.goals ?? [];
        if (editingGoal) {
          return {
            state: {
              ...prev.state,
              goals: current.map((g) =>
                g.id === editingGoal.id
                  ? {
                      ...g,
                      title: cleanTitle,
                      why: whyInput.trim() || g.why,
                      status: statusInput.trim() || null,
                      deadline: deadlineInput.trim() || null,
                    }
                  : g,
              ),
            },
          };
        }
        const created: Goal = {
          id: Math.max(10, ...current.map((g) => g.id)) + 1,
          title: cleanTitle,
          why: whyInput.trim() || "Focused outcome",
          rank: current.length + 1,
          status: statusInput.trim() || null,
          short: cleanTitle.split(/\s+/).slice(0, 2).join(" "),
          deadline: deadlineInput.trim() || null,
          week: { owner: 0, assistant: 0 },
        };
        return { state: { ...prev.state, goals: [...current, created] } };
      });
      pushToast({ title: isEdit ? `Updated goal "${cleanTitle}"` : `Added goal "${cleanTitle}"`, tone: "success" });
    } else if (editingGoal) {
      await client.patchGoal(editingGoal.id, {
        title: cleanTitle,
        why: whyInput.trim() || editingGoal.why,
        deadline: deadlineInput.trim() || null,
      });
      await loadCompass();
      await store.getState().refreshRoomState();
      pushToast({ title: `Updated goal "${cleanTitle}"`, tone: "success" });
    } else {
      await client.postTalk({
        room: 1,
        text: `Create a new ranked goal: title "${cleanTitle}", why "${whyInput.trim()}"${statusInput.trim() ? `, status "${statusInput.trim()}"` : ""}.`,
        files: [],
      });
      await store.getState().refreshRoomState();
      pushToast({ title: "Sent goal update to Ember", tone: "success" });
    }
    setEditorOpen(false);
  };

  const handleSnoozeNudge = async (goalId: number) => {
    setSnoozingId(goalId);
    try {
      if (client && connectionMode !== "preview") {
        await client.snoozeGoalNudge(goalId, {});
        await loadCompass();
      } else {
        setCompass((prev) => (prev ? { ...prev, nudges: prev.nudges.filter((n) => n.goalId !== goalId) } : prev));
      }
      pushToast({ title: "Drift nudge snoozed for 1 week", tone: "info" });
    } catch (err) {
      pushToast({ title: "Could not snooze nudge", description: err instanceof Error ? err.message : undefined, tone: "danger" });
    } finally {
      setSnoozingId(null);
    }
  };

  const openLink = (link: GoalLinkRef) => {
    if (link.targetKind === "channel") {
      const roomId = Number.parseInt(link.targetId, 10);
      if (Number.isFinite(roomId)) store.getState().navigate({ kind: "room", roomId });
    } else if (link.targetKind === "task") {
      const taskId = Number.parseInt(link.targetId, 10);
      if (Number.isFinite(taskId)) store.getState().navigate({ kind: "task", taskId });
    } else {
      const spaceId = Number.parseInt(link.targetId, 10);
      if (Number.isFinite(spaceId)) {
        store.getState().setActiveSpaceId(spaceId);
        store.getState().navigate({ kind: "tasks" });
      }
    }
  };

  const confirmDropGoal = async (goal: Goal) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      store.setState((prev) =>
        prev.state ? { state: { ...prev.state, goals: (prev.state.goals ?? []).filter((g) => g.id !== goal.id) } } : prev,
      );
      pushToast({ title: `Dropped goal "${goal.title}"`, tone: "info" });
    } else {
      await client.postTalk({
        room: 1,
        text: `Drop goal #${goal.id} ("${goal.title}").`,
        files: [],
      });
      await store.getState().refreshRoomState();
      pushToast({ title: "Sent drop request to Ember", tone: "info" });
    }
    setDropCandidate(null);
  };

  return (
    <div data-testid="goals-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      <div className="mx-auto flex w-full max-w-[1040px] flex-col gap-5">
        <WorkGreeting />
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-screen-title font-bold tracking-[-0.03em] text-[var(--eh-text)]">Goals</h1>
            <p className="mt-1 text-list text-[var(--eh-text-muted)]">
              3 to 5 things that matter most, in order. OpenSecond checks your week against them.
            </p>
          </div>
          <Button size="sm" variant="secondary" iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />} onClick={openCreate}>
            New goal
          </Button>
        </div>

        {/* Ultimate Concern Banner */}
        <Card className="border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
          <CardBody className="flex flex-wrap items-center justify-between gap-3 py-3.5">
            <div className="flex min-w-0 items-start gap-3">
              <Icon name="compass" className="mt-0.5 h-5 w-5 shrink-0 text-[var(--eh-text)]" />
              <div className="min-w-0">
                <div className="text-micro font-semibold uppercase tracking-[0.06em] text-[var(--eh-text)]">Ultimate Concern</div>
                {concern ? (
                  <>
                    <div className="text-body font-semibold text-[var(--eh-text)]">{concern.title}</div>
                    <div className="text-caption text-[var(--eh-text-muted)]">{concern.why}</div>
                  </>
                ) : (
                  <div className="text-list text-[var(--eh-text-muted)]">Not set yet — define your guiding north star.</div>
                )}
              </div>
            </div>
            {!concern && (
              <Button
                size="sm"
                variant="secondary"
                onClick={() => {
                  const room = store.getState().activeRoom;
                  store.getState().setDraft(room, "Let's put my ultimate concern into words: ");
                  store.getState().selectRoom(room);
                }}
              >
                Put into words
              </Button>
            )}
          </CardBody>
        </Card>

        {effectiveCompass.nudges.length > 0 && (
          <section data-testid="goals-drift-nudges" className="flex flex-col gap-2">
            {effectiveCompass.nudges.map((nudge) => {
              const target = compassGoals.find((g) => g.id === nudge.goalId);
              return (
                <Card key={nudge.goalId} data-testid={`drift-nudge-${nudge.goalId}`}>
                  <CardBody className="flex flex-wrap items-center justify-between gap-3 py-3">
                    <div className="flex min-w-0 flex-1 items-start gap-2.5">
                      <Icon name="alert-circle" className="mt-0.5 h-4 w-4 shrink-0 text-[var(--eh-warn)]" aria-hidden="true" />
                      <div className="min-w-0">
                        <div className="text-list font-semibold text-[var(--eh-text)]">
                          {target ? `${target.title} needs momentum` : "Goal needs momentum"}
                        </div>
                        <p className="text-caption text-[var(--eh-text-muted)]">{nudge.reason}</p>
                        <p className="mt-0.5 text-caption text-[var(--eh-text-faint)]">{nudge.suggestedAction}</p>
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => store.getState().navigate({ kind: "goal", goalId: nudge.goalId })}
                      >
                        Open goal
                      </Button>
                      {nudge.canSnooze && (
                        <Button
                          size="sm"
                          variant="ghost"
                          data-testid={`snooze-nudge-${nudge.goalId}`}
                          loading={snoozingId === nudge.goalId}
                          onClick={() => {
                            handleSnoozeNudge(nudge.goalId).catch(() => undefined);
                          }}
                        >
                          Snooze 1 week
                        </Button>
                      )}
                    </div>
                  </CardBody>
                </Card>
              );
            })}
          </section>
        )}

        {compassGoals.length === 0 ? (
          <EmptyState
            icon={<Icon name="target" className="h-5 w-5 text-[var(--eh-text)]" />}
            title="No ranked goals yet"
            description="Add a goal to track weekly momentum across projects."
            action={
              <Button size="sm" variant="primary" onClick={openCreate}>
                New Goal
              </Button>
            }
          />
        ) : (
          <div className="grid grid-cols-1 gap-3.5 md:grid-cols-2">
            {compassGoals.map((goal) => {
              const goalTodos = todos.filter((t) => t.goal === goal.id);
              const done = goal.momentum.doneThisWeek || goalTodos.filter((t) => Boolean(t.done)).length;
              const total = Math.max(done + goal.openTasksCount, goalTodos.length);
              const aligned = projects.filter((p) => p.goal === goal.id && p.status !== "archived");
              const color = goalAccentVar(goal.rank);
              const links = goal.links ?? [];

              return (
                <Card key={goal.id} interactive data-testid={`goal-card-${goal.id}`}>
                  <CardHeader>
                    <button
                      type="button"
                      onClick={() => store.getState().navigate({ kind: "goal", goalId: goal.id })}
                      className="flex min-w-0 flex-1 items-center gap-4 text-left"
                    >
                      <span className="relative grid shrink-0 place-items-center">
                        <ProgressRing
                          value={done}
                          max={total || 1}
                          size={64}
                          strokeWidth={6}
                          color={color}
                          health={goal.momentum.health}
                          label={`${goal.title}: ${done} of ${total}`}
                        />
                        <span
                          aria-hidden="true"
                          className="absolute text-caption font-semibold tabular-nums text-[var(--eh-text)]"
                          data-testid={`goal-percent-${goal.id}`}
                        >
                          {total > 0 ? Math.round((Math.min(done, total) / total) * 100) : 0}%
                        </span>
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-2">
                          <Badge tone="neutral" variant="outline">
                            #{goal.rank}
                          </Badge>
                          <CardTitle className="truncate">{goal.title}</CardTitle>
                        </div>
                        <div className="mt-0.5 text-caption tabular-nums text-[var(--eh-text-muted)]">
                          {goal.momentum.doneThisWeek} this week · vs {goal.momentum.doneLastWeek} last · {goal.openTasksCount} open
                        </div>
                      </div>
                    </button>

                    <div className="flex shrink-0 items-center gap-1">
                      <Button
                        size="sm"
                        variant="ghost"
                        aria-label={`Edit ${goal.title}`}
                        iconLeft={<Icon name="edit" className="h-3.5 w-3.5" />}
                        onClick={() => openEdit(goal)}
                      />
                      <Button
                        size="sm"
                        variant="ghost"
                        aria-label={`Drop ${goal.title}`}
                        iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                        onClick={() =>
                          setDropCandidate(
                            goals.find((g) => g.id === goal.id) ?? {
                              id: goal.id,
                              title: goal.title,
                              why: goal.why,
                              rank: goal.rank,
                              week: { owner: 0, assistant: 0 },
                            },
                          )
                        }
                      />
                    </div>
                  </CardHeader>

                  <CardBody className="flex flex-col gap-2 pt-1">
                    <div
                      data-testid={`goal-momentum-${goal.id}`}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-2.5 py-2"
                    >
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Badge tone={healthTone(goal.momentum.health)}>{healthLabel(goal.momentum.health)}</Badge>
                        {(goal.deadline || goal.nextDeadline) && (
                          <span className="text-micro text-[var(--eh-text-faint)]">Due {goal.deadline ?? goal.nextDeadline}</span>
                        )}
                      </div>
                      <MomentumSparkline
                        trend={goal.momentum.weeklyTrend}
                        weekStarts={goal.momentum.weekStarts}
                        label={`${goal.title} 8-week momentum`}
                      />
                    </div>
                    {goal.status && <div className="text-caption font-medium text-[var(--eh-text)]">{goal.status}</div>}
                    <p className="text-caption text-[var(--eh-text-muted)]">{goal.why}</p>
                    {links.length > 0 && (
                      <div data-testid={`goal-links-${goal.id}`} className="flex flex-wrap gap-1.5 pt-1">
                        {links.map((link) => (
                          <button
                            key={`${link.targetKind}-${link.targetId}`}
                            type="button"
                            onClick={() => openLink(link)}
                            className="inline-flex items-center gap-1 rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2.5 py-0.5 text-caption text-[var(--eh-text)] hover:bg-[var(--eh-hover)]"
                          >
                            <Icon name={linkIcon(link.targetKind)} className="h-3 w-3 shrink-0" aria-hidden="true" />
                            <span>{link.key ? `${link.key} ${link.name}` : link.name}</span>
                          </button>
                        ))}
                      </div>
                    )}
                    {aligned.length > 0 && (
                      <div className="flex flex-wrap gap-1.5 pt-1">
                        {aligned.map((proj) => (
                          <button
                            key={proj.id}
                            type="button"
                            onClick={() => store.getState().navigate({ kind: "project", projectId: proj.id })}
                            className="rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2.5 py-0.5 text-caption text-[var(--eh-text)] hover:bg-[var(--eh-hover)]"
                          >
                            {proj.name}
                          </button>
                        ))}
                      </div>
                    )}
                  </CardBody>
                </Card>
              );
            })}
          </div>
        )}
      </div>

      <Dialog
        open={editorOpen}
        onOpenChange={setEditorOpen}
        title={editingGoal ? `Edit "${editingGoal.title}"` : "New Goal"}
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setEditorOpen(false)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={!titleInput.trim()}
              onClick={() => {
                saveGoal().catch(() => undefined);
              }}
            >
              {editingGoal ? "Save Goal" : "Create Goal"}
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <Input
            label="Goal title"
            value={titleInput}
            onChange={(e) => setTitleInput(e.target.value)}
            placeholder="e.g. Ship Electron Desktop"
          />
          <Textarea
            label="Why it matters"
            rows={2}
            value={whyInput}
            onChange={(e) => setWhyInput(e.target.value)}
            placeholder="Core motivation and measurable outcome"
          />
          <Input
            label="Current status line (optional)"
            value={statusInput}
            onChange={(e) => setStatusInput(e.target.value)}
            placeholder="e.g. Phase 4 verification underway"
          />
          <div className="flex flex-col gap-1">
            <label htmlFor="goal-deadline-input" className="text-caption font-medium text-[var(--eh-text)]">
              Deadline (optional)
            </label>
            <input
              id="goal-deadline-input"
              type="date"
              value={deadlineInput}
              onChange={(e) => setDeadlineInput(e.target.value)}
              className="h-9 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-2.5 text-list text-[var(--eh-text)] focus:border-[var(--eh-text)] focus:outline-none"
            />
          </div>
        </div>
      </Dialog>

      <Dialog
        open={Boolean(dropCandidate)}
        onOpenChange={(open) => {
          if (!open) setDropCandidate(null);
        }}
        size="sm"
        title={`Drop "${dropCandidate?.title ?? ""}"?`}
        description="Aligned projects keep their own tasks, while this goal is removed from your ranked list."
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setDropCandidate(null)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="danger"
              onClick={() => {
                if (dropCandidate) confirmDropGoal(dropCandidate).catch(() => undefined);
              }}
            >
              Drop Goal
            </Button>
          </>
        }
      >
        <p className="text-list text-[var(--eh-text-muted)]">You can always create a replacement goal later.</p>
      </Dialog>
    </div>
  );
}
