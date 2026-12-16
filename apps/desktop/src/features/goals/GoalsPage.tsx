import { useMemo, useState } from "react";
import type { Goal } from "@/api/types.ts";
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
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { ProgressRing } from "./ProgressRing.tsx";

function goalAccentVar(rank: number): string {
  const idx = ((Math.max(1, rank) - 1) % 7) + 1;
  return `var(--eh-goal-${idx})`;
}

/** Goals ranked overview featuring ultimate concern banner, weekly progress rings, live status lines, and create/edit/drop controls. */
export function GoalsPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [editorOpen, setEditorOpen] = useState(false);
  const [editingGoal, setEditingGoal] = useState<Goal | null>(null);
  const [titleInput, setTitleInput] = useState("");
  const [whyInput, setWhyInput] = useState("");
  const [statusInput, setStatusInput] = useState("");
  const [dropCandidate, setDropCandidate] = useState<Goal | null>(null);

  const goals = useMemo(() => [...(state?.goals ?? [])].sort((a, b) => a.rank - b.rank), [state?.goals]);
  const todos = useMemo(() => state?.todos ?? [], [state?.todos]);
  const projects = useMemo(() => state?.projects ?? [], [state?.projects]);
  const concern = state?.report?.concern ?? null;

  const openCreate = () => {
    setEditingGoal(null);
    setTitleInput("");
    setWhyInput("");
    setStatusInput("");
    setEditorOpen(true);
  };

  const openEdit = (goal: Goal) => {
    setEditingGoal(goal);
    setTitleInput(goal.title);
    setWhyInput(goal.why);
    setStatusInput(goal.status ?? "");
    setEditorOpen(true);
  };

  const saveGoal = async () => {
    const cleanTitle = titleInput.trim();
    if (!cleanTitle) return;
    const client = store.getState().getClient();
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
          week: { owner: 0, assistant: 0 },
        };
        return { state: { ...prev.state, goals: [...current, created] } };
      });
      pushToast({ title: isEdit ? `Updated goal "${cleanTitle}"` : `Added goal "${cleanTitle}"`, tone: "success" });
    } else {
      const verb = editingGoal ? `Update goal #${editingGoal.id} ("${editingGoal.title}")` : "Create a new ranked goal";
      await client.postTalk({
        room: 1,
        text: `${verb}: title "${cleanTitle}", why "${whyInput.trim()}"${statusInput.trim() ? `, status "${statusInput.trim()}"` : ""}.`,
        files: [],
      });
      await store.getState().refreshRoomState();
      pushToast({ title: "Sent goal update to Ember", tone: "success" });
    }
    setEditorOpen(false);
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
      <div className="mx-auto flex w-full max-w-[960px] flex-col gap-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Goals</h1>
            <p className="text-caption text-[var(--eh-text-muted)]">
              Ranked weekly targets, progress rings, live status lines, and aligned projects.
            </p>
          </div>
          <Button size="sm" variant="primary" iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />} onClick={openCreate}>
            New Goal
          </Button>
        </div>

        {/* Ultimate Concern Banner */}
        <Card className="border-[var(--eh-text)]/30 bg-[var(--eh-selected-bg)]">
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

        {goals.length === 0 ? (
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
            {goals.map((goal) => {
              const goalTodos = todos.filter((t) => t.goal === goal.id);
              const done = goalTodos.filter((t) => Boolean(t.done)).length;
              const total = goalTodos.length;
              const aligned = projects.filter((p) => p.goal === goal.id && p.status !== "archived");
              const color = goalAccentVar(goal.rank);

              return (
                <Card key={goal.id} interactive data-testid={`goal-card-${goal.id}`}>
                  <CardHeader>
                    <button
                      type="button"
                      onClick={() => store.getState().navigate({ kind: "goal", goalId: goal.id })}
                      className="flex min-w-0 flex-1 items-center gap-3 text-left"
                    >
                      <ProgressRing
                        value={done}
                        max={total || 1}
                        size={46}
                        strokeWidth={5.5}
                        color={color}
                        label={`${goal.title}: ${done} of ${total}`}
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-2">
                          <Badge tone="neutral" variant="outline">
                            #{goal.rank}
                          </Badge>
                          <CardTitle className="truncate">{goal.title}</CardTitle>
                        </div>
                        <div className="mt-0.5 text-caption tabular-nums text-[var(--eh-text-muted)]">
                          {total > 0 ? `${done} of ${total} todos` : "No tasks yet"} · {goal.week.owner} by you · {goal.week.assistant} by
                          Ember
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
                        onClick={() => setDropCandidate(goal)}
                      />
                    </div>
                  </CardHeader>

                  <CardBody className="flex flex-col gap-2 pt-1">
                    {goal.status && <div className="text-caption font-medium text-[var(--eh-text)]">{goal.status}</div>}
                    <p className="text-caption text-[var(--eh-text-muted)]">{goal.why}</p>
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
