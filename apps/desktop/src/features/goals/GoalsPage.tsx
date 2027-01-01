import { useCallback, useEffect, useMemo, useState } from "react";
import type { CompassGoal, Goal, GoalCompass, GoalLinkRef } from "@/api/types.ts";
import { Button, Dialog, EmptyState, Input, Textarea, useToast, Icon, type TeammateRole } from "@/design-system/index.ts";
import { WarmButton, WarmPage } from "@/design-system/warm/Warm.tsx";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { usePhase3Client } from "@/features/phase3Data.ts";
import { formatShortDay } from "@/features/projects/DeadlinePopover.tsx";
import { useTasksState } from "@/plugins/tasks/tasksStateStore.ts";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { GoalCard, GoalTool, trendBars, type GoalFeed } from "./GoalCard.tsx";
import { W3_DEMO_DRIFT, W3_DEMO_GOALS } from "./w3Demo.ts";
import { WorkGreeting } from "./WorkGreeting.tsx";
import { WorkHeader } from "./WorkHeader.tsx";

/** The teammate whose colours draw a live goal: the cast in rank order, as the frames pair them. */
const GOAL_ROLES: readonly TeammateRole[] = ["coder", "everyday", "guard", "scout", "lead"];
function liveGoalRole(rank: number): TeammateRole {
  return GOAL_ROLES[(Math.max(1, rank) - 1) % GOAL_ROLES.length]!;
}

/** Goals Compass overview: ultimate concern, drift nudges, 8-week momentum rings, and linked Spaces/Channels/Tasks. */
export function GoalsPage() {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const goalsVersion = useTasksState((s) => s.goalsVersion);

  const [compass, setCompass] = useState<GoalCompass | null>(null);
  const [snoozingId, setSnoozingId] = useState<number | null>(null);
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingGoal, setEditingGoal] = useState<Goal | null>(null);
  const [titleInput, setTitleInput] = useState("");
  const [whyInput, setWhyInput] = useState("");
  const [statusInput, setStatusInput] = useState("");
  const [deadlineInput, setDeadlineInput] = useState("");
  const [dropCandidate, setDropCandidate] = useState<Goal | null>(null);
  const demo = useWarmDemo();
  const [demoDriftHidden, setDemoDriftHidden] = useState(false);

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
      pushToast({ title: "Sent the goal to OpenSecond", tone: "success" });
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
      if (Number.isFinite(taskId)) openThreadInPane(store, { kind: "task", taskId });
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
      pushToast({ title: "Asked OpenSecond to drop it", tone: "info" });
    }
    setDropCandidate(null);
  };

  const mainRoomId = 1;
  const draftInChat = (text: string) => {
    store.getState().setDraft(mainRoomId, text);
    store.getState().selectRoom(mainRoomId);
  };

  const liveCards = compassGoals.map((goal) => {
    const goalTodos = todos.filter((t) => t.goal === goal.id);
    const done = goal.momentum.doneThisWeek || goalTodos.filter((t) => Boolean(t.done)).length;
    const total = Math.max(done + goal.openTasksCount, goalTodos.length);
    const aligned = projects.filter((p) => p.goal === goal.id && p.status !== "archived");
    const deadline = goal.deadline ?? goal.nextDeadline;
    const drifting = goal.momentum.health === "drifting";
    const fedBy: GoalFeed[] = [
      ...(goal.links ?? []).map((link) => ({ label: link.key ? `${link.key} ${link.name}` : link.name, onClick: () => openLink(link) })),
      ...aligned.map((proj) => ({ label: proj.name, onClick: () => store.getState().navigate({ kind: "project", projectId: proj.id }) })),
    ];
    return (
      <GoalCard
        key={goal.id}
        id={goal.id}
        rank={goal.rank}
        title={goal.title}
        when={deadline ? `By ${formatShortDay(deadline)}` : (goal.status ?? null)}
        fedBy={fedBy}
        role={liveGoalRole(goal.rank)}
        progress={total > 0 ? Math.min(done, total) / total : 0}
        bars={trendBars(goal.momentum.weeklyTrend)}
        right={done > 0 ? `${done} done this week` : "Nothing done this week"}
        drifting={drifting ? "Drifting" : null}
        onOpen={() => store.getState().navigate({ kind: "goal", goalId: goal.id })}
        tools={
          <>
            <GoalTool label={`Edit ${goal.title}`} icon="edit" onClick={() => openEdit(goal)} />
            <GoalTool
              label={`Drop ${goal.title}`}
              icon="trash"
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
          </>
        }
      />
    );
  });

  const demoCards = W3_DEMO_GOALS.map((g) => (
    <GoalCard
      key={g.id}
      id={g.id}
      rank={g.rank}
      title={g.title}
      when={g.when}
      fedBy={g.fedBy.map((label) => ({ label }))}
      role={g.role}
      progress={g.progress}
      bars={g.bars}
      right={g.right}
      drifting={g.drifting ?? null}
    />
  ));

  return (
    <WarmPage testId="goals-page" look="w3.1">
      <WorkHeader
        active="goals"
        action={
          <WarmButton
            size="sm"
            data-testid="goals-new"
            icon={<Icon name="plus" aria-hidden="true" className="h-4 w-4" />}
            onClick={openCreate}
          >
            New goal
          </WarmButton>
        }
      />
      <div className="wk-scroll">
        <div className="wk-pg">
          <WorkGreeting />
          <h1 className="wk-h1 mt-6">Goals</h1>
          <p className="wk-sub">3 to 5 things that matter most, in order. OpenSecond checks your week against them.</p>

          {demo
            ? !demoDriftHidden && (
                <section data-testid="goals-drift-nudges" className="wk-cw w3-drift">
                  <div className="min-w-0 flex-1">
                    <span className="wk-meta wk-mt inline-flex items-center gap-[7px] font-medium">
                      <span aria-hidden="true" className="wk-dot sun" />
                      Drifting
                    </span>
                    <div className="w3-drift-t">{W3_DEMO_DRIFT.title}</div>
                    <div className="wk-sm wk-mt mt-0.5">{W3_DEMO_DRIFT.detail}</div>
                  </div>
                  <div className="flex items-center gap-2">
                    <WarmButton tone="sun" onClick={() => draftInChat(`${W3_DEMO_DRIFT.yes} for CPA exam prep.`)}>
                      {W3_DEMO_DRIFT.yes}
                    </WarmButton>
                    <WarmButton onClick={() => draftInChat("Scout, make me a study plan for the CPA exam, FAR section.")}>
                      {W3_DEMO_DRIFT.ask}
                    </WarmButton>
                    <WarmButton tone="quiet" onClick={() => setDemoDriftHidden(true)}>
                      Not this week
                    </WarmButton>
                  </div>
                </section>
              )
            : effectiveCompass.nudges.length > 0 && (
                <section data-testid="goals-drift-nudges" className="flex flex-col">
                  {effectiveCompass.nudges.map((nudge) => {
                    const target = compassGoals.find((g) => g.id === nudge.goalId);
                    return (
                      <div key={nudge.goalId} data-testid={`drift-nudge-${nudge.goalId}`} className="wk-cw w3-drift">
                        <div className="min-w-0 flex-1">
                          <span className="wk-meta wk-mt inline-flex items-center gap-[7px] font-medium">
                            <span aria-hidden="true" className="wk-dot sun" />
                            Drifting{target ? ` · ${target.title}` : ""}
                          </span>
                          <div className="w3-drift-t">{nudge.reason}</div>
                          <div className="wk-sm wk-mt mt-0.5">{nudge.suggestedAction}</div>
                        </div>
                        <div className="flex items-center gap-2">
                          <WarmButton tone="sun" onClick={() => store.getState().navigate({ kind: "goal", goalId: nudge.goalId })}>
                            Open goal
                          </WarmButton>
                          <WarmButton onClick={() => draftInChat(`Help me get "${target?.title ?? "this goal"}" moving again: `)}>
                            Ask for a plan
                          </WarmButton>
                          {nudge.canSnooze && (
                            <WarmButton
                              tone="quiet"
                              data-testid={`snooze-nudge-${nudge.goalId}`}
                              disabled={snoozingId === nudge.goalId}
                              onClick={() => {
                                handleSnoozeNudge(nudge.goalId).catch(() => undefined);
                              }}
                            >
                              Not this week
                            </WarmButton>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </section>
              )}

          {!demo && compassGoals.length === 0 ? (
            <div className="mt-[18px]">
              <EmptyState
                icon={<Icon name="target" className="h-5 w-5 text-[var(--eh-text)]" />}
                title="No ranked goals yet"
                description="Add a goal to track weekly momentum across projects."
                action={
                  <WarmButton size="sm" tone="ink" onClick={openCreate}>
                    New goal
                  </WarmButton>
                }
              />
            </div>
          ) : (
            <div className="w3-grid">{demo ? demoCards : liveCards}</div>
          )}

          <p className="wk-sm wk-ft mt-[18px]">
            {demo ? "Drag to re-rank. " : ""}You never tag tasks: OpenSecond reads where the work happened.
          </p>
          {!demo && (
            <p data-testid="goals-concern" className="wk-sm wk-ft mt-1.5">
              {concern ? (
                <>
                  Above all: <b className="text-[var(--eh-text)]">{concern.title}</b> · {concern.why}
                </>
              ) : (
                <button type="button" className="wk-lnk" onClick={() => draftInChat("Let's put my ultimate concern into words: ")}>
                  Put what matters most into words
                </button>
              )}
            </p>
          )}
        </div>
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
    </WarmPage>
  );
}
