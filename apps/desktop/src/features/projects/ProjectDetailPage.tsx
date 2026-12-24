import { useEffect, useMemo, useState } from "react";
import type { AreaNode, AreaState, AreaTree, Issue, Project, SettingsChange } from "@/api/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  Dialog,
  DropdownMenu,
  EmptyState,
  Input,
  ProgressBar,
  SegmentedControl,
  Select,
  cn,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { ProgressRing } from "@/features/goals/ProgressRing.tsx";
import { AreaStageIcon, AreaTreeView, unwrapAreaNodes, type AreaFilterOwner, type AreaFilterStage } from "./AreaTreeView.tsx";
import { DeadlinePopover, formatShortDay } from "./DeadlinePopover.tsx";
import { PauseProjectDialog } from "./PauseProjectDialog.tsx";

const PRIORITY_OPTIONS = [
  { value: "1", label: "Urgent" },
  { value: "2", label: "High" },
  { value: "3", label: "Medium" },
  { value: "4", label: "Low" },
  { value: "0", label: "No priority" },
] as const;

const BOARD_STAGES: Array<{ key: AreaState; label: string }> = [
  { key: "needs_you", label: "Needs you" },
  { key: "not_started", label: "Not started" },
  { key: "working", label: "Working" },
  { key: "scheduled", label: "Scheduled" },
  { key: "done", label: "Done" },
];

export interface ProjectDetailPageProps {
  projectId: number;
}

/** Project detail surface with list/board views, area findings, priority/deadline editors, and pause/archive controls. */
export function ProjectDetailPage({ projectId }: ProjectDetailPageProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [layout, setLayout] = useState<"board" | "list">("list");
  const [areaFilter, setAreaFilter] = useState<string>("all");
  const [stageFilter, setStageFilter] = useState<AreaFilterStage>("all");
  const [ownerFilter, setOwnerFilter] = useState<AreaFilterOwner>("all");
  const [doneIssues, setDoneIssues] = useState<Issue[]>([]);
  const [pauseOpen, setPauseOpen] = useState(false);
  const [addAreaOpen, setAddAreaOpen] = useState(false);
  const [newAreaName, setNewAreaName] = useState("");
  const [newAreaAbout, setNewAreaAbout] = useState("");
  const [quietAreasOpen, setQuietAreasOpen] = useState(false);
  const [boardDoneOpen, setBoardDoneOpen] = useState(false);
  const [expandedSteps, setExpandedSteps] = useState<Record<number, boolean>>({});

  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") return;
    client
      .listTasks({ project: projectId, closed: true, limit: 200 })
      .then(setDoneIssues)
      .catch(() => undefined);
  }, [projectId, connectionMode, store]);

  const project = useMemo(() => (state?.projects ?? []).find((p) => p.id === projectId), [state?.projects, projectId]);
  const allAreas = useMemo(() => (state?.areas ?? []).filter((a) => a.pid === projectId), [state?.areas, projectId]);
  const activeAreas = useMemo(() => allAreas.filter((a) => a.status === "active"), [allAreas]);
  const quietAreas = useMemo(() => allAreas.filter((a) => a.status !== "active"), [allAreas]);
  const goal = useMemo(() => (state?.goals ?? []).find((g) => g.id === project?.goal), [state?.goals, project?.goal]);
  const roomForProject = useMemo(() => (state?.rooms ?? []).find((r) => r.project === projectId), [state?.rooms, projectId]);

  const scheduledIds = useMemo(() => {
    const set = new Set<number>();
    for (const issue of state?.issues ?? []) {
      if (issue.live?.state === "scheduled") set.add(issue.id);
    }
    return set;
  }, [state?.issues]);

  const projectNeeds = useMemo(
    () => (state?.working ?? []).filter((w) => w.pid === projectId && w.state === "waiting"),
    [state?.working, projectId],
  );

  const looseTasks = useMemo(() => {
    const base = state?.issues ?? [];
    const merged = new Map<number, Issue>();
    for (const i of [...base, ...doneIssues]) {
      if (i.pid === projectId && !i.area && !i.parent && i.kind !== "finding") {
        merged.set(i.id, i);
      }
    }
    return [...merged.values()];
  }, [state?.issues, doneIssues, projectId]);

  if (!state) {
    return <div className="p-8 text-list text-[var(--eh-text-muted)]">Loading…</div>;
  }

  if (!project) {
    return (
      <div className="flex flex-1 items-center justify-center p-8">
        <EmptyState
          title="Project removed"
          description="This project is no longer present in workspace state."
          action={
            <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "projects" })}>
              Back to Projects
            </Button>
          }
        />
      </div>
    );
  }

  const doneCount = activeAreas.reduce((sum, a) => sum + (a.counts?.done ?? 0), 0) + project.doneWeek;
  const openCount =
    project.open +
    activeAreas.reduce((sum, a) => sum + (a.counts?.working ?? 0) + (a.counts?.needsYou ?? 0) + (a.counts?.notStarted ?? 0), 0);
  const totalCount = doneCount + openCount;
  const pct = totalCount > 0 ? Math.round((doneCount / totalCount) * 100) : 0;

  const updateProject = async (patch: NonNullable<SettingsChange["projectSet"]>) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      store.setState((prev) =>
        prev.state
          ? {
              state: {
                ...prev.state,
                projects: (prev.state.projects ?? []).map((p) =>
                  p.id === patch.id
                    ? {
                        ...p,
                        ...(patch.priority !== undefined ? { priority: patch.priority ?? p.priority } : {}),
                        ...(patch.deadline !== undefined ? { deadline: patch.deadline } : {}),
                        ...(patch.hard !== undefined ? { hard: patch.hard ?? p.hard } : {}),
                        ...(patch.status !== undefined ? { status: patch.status as Project["status"] } : {}),
                        ...(patch.pausedUntil !== undefined ? { pausedUntil: patch.pausedUntil } : {}),
                      }
                    : p,
                ),
              },
            }
          : prev,
      );
      return;
    }
    await client.applySettings({ projectSet: patch });
    await store.getState().refreshRoomState();
  };

  const handleCreateArea = async () => {
    const name = newAreaName.trim();
    if (!name) return;
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      const created: AreaTree = {
        id: Date.now(),
        pid: projectId,
        name,
        about: newAreaAbout.trim() || undefined,
        status: "active",
        state: "not_started",
        counts: { done: 0, working: 0, needsYou: 0, notStarted: 0, total: 0 },
        questions: [],
        findings: { total: 0, landed: 0, partly: 0, notLanded: 0, superseded: 0, unchecked: 0, open: 0, unlanded: [] },
        tree: [],
      };
      store.setState((prev) => (prev.state ? { state: { ...prev.state, areas: [...(prev.state.areas ?? []), created] } } : prev));
      pushToast({ title: `Added area "${name}"`, tone: "success" });
    } else {
      await client.postTalk({
        room: roomForProject?.id ?? 1,
        text: `Add a new area named "${name}" to project "${project.name}"${newAreaAbout.trim() ? ` (${newAreaAbout.trim()})` : ""}.`,
        files: [],
      });
      await store.getState().refreshRoomState();
      pushToast({ title: "Sent area creation to assistant", tone: "success" });
    }
    setAddAreaOpen(false);
    setNewAreaName("");
    setNewAreaAbout("");
  };

  const visibleAreas = areaFilter === "all" ? activeAreas : activeAreas.filter((a) => String(a.id) === areaFilter);

  const stageForNode = (n: AreaNode): AreaState => (n.state === "working" && scheduledIds.has(n.id) ? "scheduled" : n.state);

  return (
    <div data-testid="project-detail-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      <div className="mx-auto flex w-full max-w-[1080px] flex-col gap-5">
        {/* Header */}
        <div className="flex flex-col gap-3 border-b border-[var(--eh-border-subtle)] pb-4">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="flex flex-col gap-1.5">
              <div className="flex flex-wrap items-center gap-2">
                <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">{project.name}</h1>
                <Badge tone={project.status === "active" ? "success" : project.status === "paused" ? "warn" : "neutral"} variant="soft">
                  {project.status}
                </Badge>
                {project.health && (
                  <Badge tone={project.health === "late" ? "danger" : project.health === "at_risk" ? "warn" : "success"} dot>
                    {project.health === "late" ? "Late" : project.health === "at_risk" ? "At risk" : "On track"}
                  </Badge>
                )}
              </div>
              <div className="flex flex-wrap items-center gap-3 text-caption text-[var(--eh-text-muted)]">
                <div className="w-[180px]">
                  <ProgressBar value={pct} size="sm" tone={project.health === "late" ? "danger" : "success"} />
                </div>
                <span className="tabular-nums">
                  {doneCount} of {totalCount} done · {project.hoursLeft}h left
                </span>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <div className="w-[136px]">
                <Select
                  value={String(project.priority)}
                  onChange={(val) => {
                    updateProject({ id: projectId, priority: Number.parseInt(val, 10) }).catch((err) => {
                      pushToast({
                        title: "Project not changed",
                        description: err instanceof Error ? err.message : "Error",
                        tone: "danger",
                      });
                    });
                  }}
                  options={[...PRIORITY_OPTIONS]}
                />
              </div>

              {goal && (
                <button
                  type="button"
                  onClick={() => store.getState().navigate({ kind: "goal", goalId: goal.id })}
                  className="inline-flex items-center gap-1.5 rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2.5 py-1 text-caption font-medium text-[var(--eh-text)] hover:bg-[var(--eh-hover)]"
                >
                  <ProgressRing
                    value={(goal.week?.owner ?? 0) + (goal.week?.assistant ?? 0)}
                    max={Math.max(1, (goal.week?.owner ?? 0) + (goal.week?.assistant ?? 0) + 4)}
                    size={13}
                    strokeWidth={2.5}
                    color={`var(--eh-goal-${((goal.rank - 1) % 7) + 1})`}
                  />
                  <span>{goal.short ?? goal.title}</span>
                </button>
              )}

              {project.kind !== "ongoing" && (
                <DeadlinePopover
                  deadline={project.deadline}
                  hard={project.hard}
                  late={project.health === "late"}
                  onUpdate={(deadline, hard) => updateProject({ id: projectId, deadline, hard })}
                />
              )}

              <Button
                size="sm"
                variant="secondary"
                iconLeft={<Icon name="folder-plus" className="h-3.5 w-3.5" />}
                onClick={() => setAddAreaOpen(true)}
              >
                New Area
              </Button>

              <DropdownMenu
                align="end"
                aria-label="Project actions"
                trigger={({ toggle, ...aria }) => (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={toggle}
                    iconLeft={<Icon name="more-horizontal" className="h-4 w-4" />}
                    {...aria}
                  >
                    More
                  </Button>
                )}
                items={[
                  {
                    id: "talk",
                    label: `Talk about ${project.name}`,
                    icon: <Icon name="message" className="h-3.5 w-3.5" />,
                    onSelect: () => {
                      if (roomForProject) {
                        store.getState().selectRoom(roomForProject.id);
                      } else {
                        const activeRoom = store.getState().activeRoom;
                        store.getState().setDraft(activeRoom, `About the ${project.name} project: `);
                        store.getState().selectRoom(activeRoom);
                      }
                    },
                  },
                  ...(project.status === "active"
                    ? [
                        {
                          id: "pause",
                          label: "Pause until…",
                          icon: <Icon name="pause" className="h-3.5 w-3.5" />,
                          onSelect: () => setPauseOpen(true),
                        },
                        {
                          id: "archive",
                          label: "Archive project",
                          icon: <Icon name="archive" className="h-3.5 w-3.5" />,
                          onSelect: () => {
                            updateProject({ id: projectId, status: "archived" }).catch(() => undefined);
                          },
                        },
                      ]
                    : project.status === "paused"
                      ? [
                          {
                            id: "resume",
                            label: "Resume now",
                            icon: <Icon name="play" className="h-3.5 w-3.5" />,
                            onSelect: () => {
                              updateProject({ id: projectId, status: "active" }).catch(() => undefined);
                            },
                          },
                          {
                            id: "pause-other",
                            label: "Pause until another day…",
                            icon: <Icon name="pause" className="h-3.5 w-3.5" />,
                            onSelect: () => setPauseOpen(true),
                          },
                          {
                            id: "archive",
                            label: "Archive project",
                            icon: <Icon name="archive" className="h-3.5 w-3.5" />,
                            onSelect: () => {
                              updateProject({ id: projectId, status: "archived" }).catch(() => undefined);
                            },
                          },
                        ]
                      : [
                          {
                            id: "unarchive",
                            label: "Unarchive project",
                            icon: <Icon name="rotate-ccw" className="h-3.5 w-3.5" />,
                            onSelect: () => {
                              updateProject({ id: projectId, status: "active" }).catch(() => undefined);
                            },
                          },
                        ]),
                ]}
              />
            </div>
          </div>

          {/* Filter + Layout Bar */}
          <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
            <div className="flex flex-wrap items-center gap-2">
              {activeAreas.length > 0 && (
                <div className="w-[180px]">
                  <Select
                    value={areaFilter}
                    onChange={setAreaFilter}
                    options={[
                      { value: "all", label: "Area: All areas" },
                      ...activeAreas.map((a) => ({ value: String(a.id), label: a.name })),
                    ]}
                  />
                </div>
              )}
              <div className="w-[155px]">
                <Select
                  value={stageFilter}
                  onChange={setStageFilter}
                  options={[
                    { value: "all", label: "Status: All" },
                    { value: "needs_you", label: "Needs you" },
                    { value: "working", label: "Working" },
                    { value: "not_started", label: "Not started" },
                    { value: "done", label: "Done" },
                  ]}
                />
              </div>
              <div className="w-[140px]">
                <Select
                  value={ownerFilter}
                  onChange={setOwnerFilter}
                  options={[
                    { value: "all", label: "Owner: All" },
                    { value: "owner", label: "Yours" },
                    { value: "assistant", label: "Assistant's" },
                  ]}
                />
              </div>
            </div>

            <SegmentedControl
              aria-label="Project layout"
              size="sm"
              value={layout}
              onChange={setLayout}
              options={[
                { value: "list", label: "List", icon: <Icon name="list" className="h-3.5 w-3.5" /> },
                { value: "board", label: "Board", icon: <Icon name="layout-grid" className="h-3.5 w-3.5" /> },
              ]}
            />
          </div>
        </div>

        {/* Needs you inbox */}
        {projectNeeds.length > 0 && (
          <Card>
            <CardBody className="flex flex-col gap-1.5 py-2.5">
              <div className="flex items-center gap-1.5 text-caption font-semibold text-[var(--eh-text)]">
                <Icon name="hand" className="h-3.5 w-3.5" />
                <span>Needs you · {projectNeeds.length}</span>
              </div>
              {projectNeeds.map((row) => (
                <button
                  key={row.id}
                  type="button"
                  onClick={() => {
                    if (row.task) openThreadInPane(store, { kind: "task", taskId: row.task });
                  }}
                  className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-2 py-1.5 text-left hover:bg-[var(--eh-hover)]"
                >
                  <div className="min-w-0">
                    <div className="truncate text-list font-medium text-[var(--eh-text)]">{row.action ?? row.ask ?? row.title}</div>
                    <div className="truncate text-caption text-[var(--eh-text-muted)]">{row.title}</div>
                  </div>
                  {row.decideBy && <Badge tone="accent">{formatShortDay(row.decideBy)}</Badge>}
                </button>
              ))}
            </CardBody>
          </Card>
        )}

        {/* List or Board View */}
        {layout === "list" ? (
          <div className="flex flex-col gap-3">
            {visibleAreas.map((area) => (
              <AreaTreeView
                key={area.id}
                area={area}
                stageFilter={stageFilter}
                ownerFilter={ownerFilter}
                scheduledIds={scheduledIds}
                onOpenTask={(taskId) => openThreadInPane(store, { kind: "task", taskId })}
              />
            ))}

            {areaFilter === "all" && looseTasks.length > 0 && (
              <Card>
                <CardBody className="flex flex-col gap-1.5">
                  <h3 className="text-list font-semibold text-[var(--eh-text)]">{activeAreas.length === 0 ? "Tasks" : "Not in an area"}</h3>
                  {looseTasks.map((task) => (
                    <button
                      key={task.id}
                      type="button"
                      onClick={() => openThreadInPane(store, { kind: "task", taskId: task.id })}
                      className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-2 py-1.5 text-left hover:bg-[var(--eh-hover)]"
                    >
                      <span className={cn("truncate text-list", task.status === "done" && "text-[var(--eh-text-faint)] line-through")}>
                        {task.title}
                      </span>
                      <span className="font-mono text-micro text-[var(--eh-text-faint)]">{task.key}</span>
                    </button>
                  ))}
                </CardBody>
              </Card>
            )}

            {visibleAreas.length === 0 && looseTasks.length === 0 && (
              <EmptyState title="Nothing open" description="No tasks match the current area or status filter." />
            )}
          </div>
        ) : (
          <div className="flex flex-col gap-4">
            {visibleAreas.map((area) => {
              const items = unwrapAreaNodes(area.tree ?? []);
              return (
                <div key={area.id} className="flex flex-col gap-2">
                  <div className="flex items-center gap-2">
                    <AreaStageIcon state={area.state} />
                    <h3 className="text-list font-semibold text-[var(--eh-text)]">{area.name}</h3>
                  </div>
                  <div className="flex gap-3 overflow-x-auto pb-2">
                    {BOARD_STAGES.map((col) => {
                      const colItems = items.filter((item) => stageForNode(item) === col.key);
                      const isDoneCol = col.key === "done";
                      const folded = isDoneCol && !boardDoneOpen;
                      return (
                        <div
                          key={col.key}
                          className={cn(
                            "flex shrink-0 flex-col gap-2 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-2.5",
                            folded ? "w-[130px]" : "w-[235px]",
                          )}
                        >
                          <button
                            type="button"
                            onClick={() => {
                              if (isDoneCol) setBoardDoneOpen((v) => !v);
                            }}
                            className="flex items-center justify-between text-left text-caption font-semibold text-[var(--eh-text)]"
                          >
                            <span className="flex items-center gap-1.5">
                              {col.key === "done" ? (
                                <Icon name="check-circle" className="h-3.5 w-3.5 text-[var(--eh-success)]" />
                              ) : col.key === "scheduled" ? (
                                <Icon name="clock" className="h-3.5 w-3.5 text-[var(--eh-info)]" />
                              ) : (
                                <AreaStageIcon state={col.key} />
                              )}
                              <span>{col.label}</span>
                            </span>
                            <span className="tabular-nums text-micro text-[var(--eh-text-faint)]">{colItems.length}</span>
                          </button>
                          {!folded && (
                            <div className="flex flex-col gap-1.5">
                              {colItems.map((card) => {
                                const stepsOpen = Boolean(expandedSteps[card.id]);
                                return (
                                  <div
                                    key={card.id}
                                    className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] p-2.5 shadow-[var(--eh-shadow-sm)]"
                                  >
                                    <button
                                      type="button"
                                      onClick={() => openThreadInPane(store, { kind: "task", taskId: card.id })}
                                      className="flex flex-col gap-1 text-left"
                                    >
                                      <div className="flex items-center justify-between text-micro font-mono text-[var(--eh-text-faint)]">
                                        <span>E-{card.id}</span>
                                        {card.due && <span>{formatShortDay(card.due)}</span>}
                                      </div>
                                      <div className="line-clamp-3 text-caption font-medium text-[var(--eh-text)]">{card.title}</div>
                                      {card.action && <div className="line-clamp-2 text-micro text-[var(--eh-text)]">{card.action}</div>}
                                    </button>
                                    {(card.kids ?? []).length > 0 && (
                                      <div className="border-t border-[var(--eh-border-subtle)] pt-1.5">
                                        <button
                                          type="button"
                                          onClick={() => setExpandedSteps((prev) => ({ ...prev, [card.id]: !prev[card.id] }))}
                                          className="flex items-center gap-1 text-micro text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                                        >
                                          {stepsOpen ? (
                                            <Icon name="chevron-down" className="h-3 w-3" />
                                          ) : (
                                            <Icon name="chevron-right" className="h-3 w-3" />
                                          )}
                                          <span>
                                            {(card.kids ?? []).filter((k) => k.state === "done").length}/{(card.kids ?? []).length} steps
                                          </span>
                                        </button>
                                        {stepsOpen && (
                                          <div className="mt-1 flex flex-col gap-1 pl-2">
                                            {(card.kids ?? []).map((step) => (
                                              <button
                                                key={step.id}
                                                type="button"
                                                onClick={() => openThreadInPane(store, { kind: "task", taskId: step.id })}
                                                className="flex items-center gap-1.5 text-left text-caption text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                                              >
                                                <AreaStageIcon state={step.state} />
                                                <span className="truncate">{step.title}</span>
                                              </button>
                                            ))}
                                          </div>
                                        )}
                                      </div>
                                    )}
                                  </div>
                                );
                              })}
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {/* Quiet areas fold */}
        {areaFilter === "all" && quietAreas.length > 0 && (
          <div className="rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2">
            <button
              type="button"
              onClick={() => setQuietAreasOpen((v) => !v)}
              className="flex w-full items-center justify-between text-caption font-medium text-[var(--eh-text-muted)]"
            >
              <span>Paused and done areas · {quietAreas.length}</span>
              {quietAreasOpen ? (
                <Icon name="chevron-down" className="h-3.5 w-3.5" />
              ) : (
                <Icon name="chevron-right" className="h-3.5 w-3.5" />
              )}
            </button>
            {quietAreasOpen && (
              <div className="mt-2 flex flex-col gap-1">
                {quietAreas.map((qa) => (
                  <div key={qa.id} className="flex items-center justify-between text-caption text-[var(--eh-text-muted)]">
                    <span>{qa.name}</span>
                    <Badge tone="neutral" variant="soft">
                      {qa.status}
                    </Badge>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>

      <PauseProjectDialog
        open={pauseOpen}
        onOpenChange={setPauseOpen}
        projectName={project.name}
        initialDate={project.pausedUntil}
        onConfirm={async (untilDay) => {
          await updateProject({ id: projectId, status: "paused", pausedUntil: untilDay });
          pushToast({ title: `Paused ${project.name} until ${formatShortDay(untilDay)}`, tone: "info" });
        }}
      />

      <Dialog
        open={addAreaOpen}
        onOpenChange={setAddAreaOpen}
        title={`New area in ${project.name}`}
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setAddAreaOpen(false)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={!newAreaName.trim()}
              onClick={() => {
                handleCreateArea().catch(() => undefined);
              }}
            >
              Add Area
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <Input
            label="Area name"
            value={newAreaName}
            onChange={(e) => setNewAreaName(e.target.value)}
            placeholder="e.g. Verification & QA"
          />
          <Input
            label="Description (optional)"
            value={newAreaAbout}
            onChange={(e) => setNewAreaAbout(e.target.value)}
            placeholder="Scope of work"
          />
        </div>
      </Dialog>
    </div>
  );
}
