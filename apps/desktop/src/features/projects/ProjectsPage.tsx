import { useMemo, useState } from "react";
import type { AreaTree, Project, SettingsChange } from "@/api/types.ts";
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
  ProgressBar,
  SegmentedControl,
  Select,
  Switch,
  cn,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { ProgressRing } from "@/features/goals/ProgressRing.tsx";
import { formatShortDay } from "./DeadlinePopover.tsx";
import { PauseProjectDialog } from "./PauseProjectDialog.tsx";

const PRIORITY_META: Record<number, { label: string; tone: "danger" | "warn" | "info" | "neutral" }> = {
  1: { label: "Urgent", tone: "danger" },
  2: { label: "High", tone: "warn" },
  3: { label: "Medium", tone: "info" },
  4: { label: "Low", tone: "neutral" },
  0: { label: "None", tone: "neutral" },
};

const HEALTH_META: Record<"on_track" | "at_risk" | "late", { label: string; tone: "success" | "warn" | "danger" }> = {
  on_track: { label: "On track", tone: "success" },
  at_risk: { label: "At risk", tone: "warn" },
  late: { label: "Late", tone: "danger" },
};

function openFindingsForProject(areas: readonly AreaTree[], projectId: number): number {
  return areas
    .filter((a) => a.pid === projectId)
    .reduce((sum, a) => sum + (a.findings?.notLanded ?? 0) + (a.findings?.partly ?? 0) + (a.findings?.unchecked ?? 0), 0);
}

/** Projects directory with priority, kind, health, deadlines, areas tree preview, and create/edit/pause actions. */
export function ProjectsPage() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [layout, setLayout] = useState<"grid" | "list">("grid");
  const [statusFilter, setStatusFilter] = useState<"all" | "active" | "paused" | "archived">("active");
  const [query, setQuery] = useState("");
  const [pauseTarget, setPauseTarget] = useState<Project | null>(null);
  const [createOpen, setCreateOpen] = useState(false);
  const [newName, setNewName] = useState("");
  const [newKind, setNewKind] = useState<"deliverable" | "ongoing">("deliverable");
  const [newPriority, setNewPriority] = useState("2");
  const [newDeadline, setNewDeadline] = useState("");
  const [newHard, setNewHard] = useState(false);
  const [newAreaName, setNewAreaName] = useState("");

  const projects = useMemo(() => state?.projects ?? [], [state?.projects]);
  const areas = useMemo(() => state?.areas ?? [], [state?.areas]);
  const goals = useMemo(() => state?.goals ?? [], [state?.goals]);

  const filteredProjects = useMemo(() => {
    const q = query.trim().toLowerCase();
    return projects
      .filter((p) => (statusFilter === "all" ? true : p.status === statusFilter))
      .filter((p) => !q || p.name.toLowerCase().includes(q))
      .sort((a, b) => (a.priority || 99) - (b.priority || 99) || a.id - b.id);
  }, [projects, statusFilter, query]);

  const applyProjectChange = async (change: NonNullable<SettingsChange["projectSet"]>) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      store.setState((prev) => {
        if (!prev.state) return prev;
        return {
          state: {
            ...prev.state,
            projects: (prev.state.projects ?? []).map((p) =>
              p.id === change.id
                ? {
                    ...p,
                    ...(change.priority !== undefined ? { priority: change.priority ?? p.priority } : {}),
                    ...(change.deadline !== undefined ? { deadline: change.deadline } : {}),
                    ...(change.hard !== undefined ? { hard: change.hard ?? p.hard } : {}),
                    ...(change.status !== undefined ? { status: change.status as Project["status"] } : {}),
                    ...(change.pausedUntil !== undefined ? { pausedUntil: change.pausedUntil } : {}),
                  }
                : p,
            ),
          },
        };
      });
      return;
    }
    await client.applySettings({ projectSet: change });
    await store.getState().refreshRoomState();
  };

  const handleCreateProject = async () => {
    const cleanName = newName.trim();
    if (!cleanName) return;
    const priorityNum = Number.parseInt(newPriority, 10) || 2;
    const client = store.getState().getClient();

    if (!client || connectionMode === "preview") {
      const nextId = Math.max(20, ...projects.map((p) => p.id)) + 1;
      const created: Project = {
        id: nextId,
        name: cleanName,
        goal: goals[0]?.id ?? null,
        priority: priorityNum,
        kind: newKind,
        deadline: newKind === "deliverable" && newDeadline ? newDeadline : null,
        hard: newKind === "deliverable" && newDeadline ? newHard : false,
        status: "active",
        open: 0,
        doneWeek: 0,
        health: "on_track",
        hoursLeft: 4,
      };
      const nextArea: AreaTree | null = newAreaName.trim()
        ? {
            id: Date.now(),
            pid: nextId,
            name: newAreaName.trim(),
            status: "active",
            state: "not_started",
            counts: { done: 0, working: 0, needsYou: 0, notStarted: 0, total: 0 },
            questions: [],
            findings: { total: 0, landed: 0, partly: 0, notLanded: 0, superseded: 0, unchecked: 0, open: 0, unlanded: [] },
            tree: [],
          }
        : null;

      store.setState((prev) =>
        prev.state
          ? {
              state: {
                ...prev.state,
                projects: [...(prev.state.projects ?? []), created],
                areas: nextArea ? [...(prev.state.areas ?? []), nextArea] : prev.state.areas,
              },
            }
          : prev,
      );
      pushToast({ title: `Created project "${cleanName}"`, tone: "success" });
    } else {
      const deadlineClause = newKind === "deliverable" && newDeadline ? ` with ${newHard ? "hard" : "soft"} deadline ${newDeadline}` : "";
      const areaClause = newAreaName.trim() ? ` and initial area "${newAreaName.trim()}"` : "";
      await client.postTalk({
        room: 1,
        text: `Create a ${newKind} project named "${cleanName}" (priority ${priorityNum})${deadlineClause}${areaClause}.`,
        files: [],
      });
      await store.getState().refreshRoomState();
      pushToast({ title: "Sent project creation to assistant", tone: "success" });
    }

    setCreateOpen(false);
    setNewName("");
    setNewAreaName("");
    setNewDeadline("");
    setNewHard(false);
  };

  return (
    <div data-testid="projects-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      <div className="mx-auto flex w-full max-w-[1040px] flex-col gap-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Projects</h1>
            <p className="text-caption text-[var(--eh-text-muted)]">
              Track project health, priorities, hard/soft deadlines, areas, and open verification findings.
            </p>
          </div>
          <div className="flex items-center gap-2">
            {!state?.ui?.hideGoals && (
              <Button
                size="sm"
                variant="secondary"
                data-testid="projects-goals"
                iconLeft={<Icon name="target" className="h-3.5 w-3.5" />}
                onClick={() => store.getState().navigate({ kind: "goals" })}
              >
                Goals
              </Button>
            )}
            <Button size="sm" variant="primary" iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />} onClick={() => setCreateOpen(true)}>
              New Project
            </Button>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2">
            <SegmentedControl
              aria-label="Filter project status"
              size="sm"
              value={statusFilter}
              onChange={setStatusFilter}
              options={[
                { value: "active", label: `Active (${projects.filter((p) => p.status === "active").length})` },
                { value: "paused", label: `Paused (${projects.filter((p) => p.status === "paused").length})` },
                { value: "archived", label: `Archived (${projects.filter((p) => p.status === "archived").length})` },
                { value: "all", label: "All" },
              ]}
            />
            <div className="w-[210px]">
              <Input
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onClear={() => setQuery("")}
                placeholder="Filter projects…"
                inputSize="sm"
                leading={<Icon name="search" className="h-3.5 w-3.5" />}
              />
            </div>
          </div>

          <SegmentedControl
            aria-label="Projects layout"
            size="sm"
            value={layout}
            onChange={setLayout}
            options={[
              { value: "grid", label: "Cards", icon: <Icon name="layout-grid" className="h-3.5 w-3.5" /> },
              { value: "list", label: "List", icon: <Icon name="list" className="h-3.5 w-3.5" /> },
            ]}
          />
        </div>

        {filteredProjects.length === 0 ? (
          <Card>
            <CardBody>
              <EmptyState
                icon={<Icon name="folder-kanban" className="h-5 w-5 text-[var(--eh-text)]" />}
                title="No matching projects"
                description="Create a new project or adjust your status filter."
                action={
                  <Button size="sm" variant="primary" onClick={() => setCreateOpen(true)}>
                    New Project
                  </Button>
                }
              />
            </CardBody>
          </Card>
        ) : (
          <div className={cn(layout === "grid" ? "grid grid-cols-1 gap-4 md:grid-cols-2" : "flex flex-col gap-2.5")}>
            {filteredProjects.map((project) => {
              const priority = PRIORITY_META[project.priority] ?? PRIORITY_META[0]!;
              const health =
                project.health && project.health in HEALTH_META ? HEALTH_META[project.health as keyof typeof HEALTH_META] : null;
              const goal = goals.find((g) => g.id === project.goal);
              const projectAreas = areas.filter((a) => a.pid === project.id);
              const findingsCount = openFindingsForProject(areas, project.id);
              const doneTotal = project.doneWeek + projectAreas.reduce((s, a) => s + (a.counts?.done ?? 0), 0);
              const allTotal = doneTotal + project.open;
              const pct = allTotal > 0 ? Math.round((doneTotal / allTotal) * 100) : 0;

              return (
                <Card key={project.id} interactive data-testid={`project-card-${project.id}`}>
                  <CardHeader className="pb-2">
                    <button
                      type="button"
                      onClick={() => store.getState().navigate({ kind: "project", projectId: project.id })}
                      className="flex min-w-0 flex-1 flex-col gap-1 text-left"
                    >
                      <div className="flex flex-wrap items-center gap-2">
                        <CardTitle className="truncate">{project.name}</CardTitle>
                        <Badge tone={priority.tone} variant="soft">
                          {priority.label}
                        </Badge>
                        <Badge tone="neutral" variant="outline">
                          {project.kind}
                        </Badge>
                        {health && (
                          <Badge tone={health.tone} variant="soft" dot>
                            {health.label}
                          </Badge>
                        )}
                      </div>
                      <div className="flex flex-wrap items-center gap-2 text-caption text-[var(--eh-text-muted)]">
                        {goal && (
                          <span className="inline-flex items-center gap-1.5">
                            <ProgressRing
                              value={(goal.week?.owner ?? 0) + (goal.week?.assistant ?? 0)}
                              max={Math.max(1, (goal.week?.owner ?? 0) + (goal.week?.assistant ?? 0) + 4)}
                              size={14}
                              strokeWidth={2.5}
                              color={`var(--eh-goal-${((goal.rank - 1) % 7) + 1})`}
                            />
                            <span>{goal.short ?? goal.title}</span>
                          </span>
                        )}
                        <span className="inline-flex items-center gap-1 tabular-nums">
                          <Icon name="clock" className="h-3 w-3" />
                          {project.hoursLeft}h left
                        </span>
                        {project.deadline && (
                          <span className={cn("tabular-nums", project.hard ? "font-medium text-[var(--eh-danger)]" : "")}>
                            Due {formatShortDay(project.deadline)}
                            {project.hard ? " (hard)" : " (soft)"}
                          </span>
                        )}
                        {project.status === "paused" && project.pausedUntil && (
                          <span className="text-[var(--eh-warn)]">Paused until {formatShortDay(project.pausedUntil)}</span>
                        )}
                      </div>
                    </button>

                    <div className="flex shrink-0 items-center gap-1">
                      {project.status === "active" ? (
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label={`Pause ${project.name}`}
                          iconLeft={<Icon name="pause" className="h-3 w-3" />}
                          onClick={() => setPauseTarget(project)}
                        >
                          Pause
                        </Button>
                      ) : (
                        <Button
                          size="sm"
                          variant="ghost"
                          iconLeft={<Icon name="play" className="h-3 w-3" />}
                          onClick={() => {
                            applyProjectChange({ id: project.id, status: "active" }).catch(() => undefined);
                          }}
                        >
                          Resume
                        </Button>
                      )}
                      {project.status !== "archived" && (
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label={`Archive ${project.name}`}
                          iconLeft={<Icon name="archive" className="h-3 w-3" />}
                          onClick={() => {
                            applyProjectChange({ id: project.id, status: "archived" }).catch(() => undefined);
                          }}
                        />
                      )}
                    </div>
                  </CardHeader>

                  <CardBody className="flex flex-col gap-3 pt-1">
                    <ProgressBar
                      value={pct}
                      tone={project.health === "late" ? "danger" : project.health === "at_risk" ? "warn" : "success"}
                      size="sm"
                      label={`${project.open} open · ${project.doneWeek} done this week`}
                      showValue
                    />

                    {projectAreas.length > 0 && (
                      <div className="flex flex-col gap-1 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-2">
                        <div className="flex items-center justify-between text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">
                          <span>Areas ({projectAreas.length})</span>
                          {findingsCount > 0 && <span className="text-[var(--eh-warn)]">{findingsCount} open findings</span>}
                        </div>
                        <div className="flex flex-wrap gap-1.5">
                          {projectAreas.map((area) => {
                            const areaOpen = (area.counts?.working ?? 0) + (area.counts?.needsYou ?? 0) + (area.counts?.notStarted ?? 0);
                            const areaFindings =
                              (area.findings?.notLanded ?? 0) + (area.findings?.partly ?? 0) + (area.findings?.unchecked ?? 0);
                            return (
                              <button
                                key={area.id}
                                type="button"
                                onClick={() => store.getState().navigate({ kind: "project", projectId: project.id })}
                                className="inline-flex items-center gap-1.5 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-2 py-1 text-caption text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-hover)]"
                              >
                                <span className="truncate font-medium">{area.name}</span>
                                <span className="tabular-nums text-micro text-[var(--eh-text-faint)]">{areaOpen}</span>
                                {areaFindings > 0 && (
                                  <Badge tone="warn" variant="soft">
                                    {areaFindings}f
                                  </Badge>
                                )}
                              </button>
                            );
                          })}
                        </div>
                      </div>
                    )}
                  </CardBody>
                </Card>
              );
            })}
          </div>
        )}
      </div>

      {pauseTarget && (
        <PauseProjectDialog
          open={Boolean(pauseTarget)}
          onOpenChange={(open) => {
            if (!open) setPauseTarget(null);
          }}
          projectName={pauseTarget.name}
          initialDate={pauseTarget.pausedUntil}
          onConfirm={async (untilDay) => {
            await applyProjectChange({ id: pauseTarget.id, status: "paused", pausedUntil: untilDay });
            pushToast({ title: `Paused ${pauseTarget.name} until ${formatShortDay(untilDay)}`, tone: "info" });
          }}
        />
      )}

      <Dialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        title="New Project & Area"
        description="Create a project with priority, deadline policy, and optional initial area."
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setCreateOpen(false)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={!newName.trim()}
              iconLeft={<Icon name="folder-plus" className="h-3.5 w-3.5" />}
              onClick={() => {
                handleCreateProject().catch(() => undefined);
              }}
            >
              Create Project
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <Input label="Project name" value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="e.g. Packaging & Cutover" />
          <div className="grid grid-cols-2 gap-3">
            <Select
              label="Kind"
              value={newKind}
              onChange={setNewKind}
              options={[
                { value: "deliverable", label: "Deliverable" },
                { value: "ongoing", label: "Ongoing" },
              ]}
            />
            <Select
              label="Priority"
              value={newPriority}
              onChange={setNewPriority}
              options={[
                { value: "1", label: "Urgent" },
                { value: "2", label: "High" },
                { value: "3", label: "Medium" },
                { value: "4", label: "Low" },
              ]}
            />
          </div>
          {newKind === "deliverable" && (
            <div className="flex flex-col gap-2">
              <Input type="date" label="Deadline (optional)" value={newDeadline} onChange={(e) => setNewDeadline(e.target.value)} />
              {newDeadline && <Switch label="Hard deadline" checked={newHard} onCheckedChange={setNewHard} />}
            </div>
          )}
          <Input
            label="Initial area (optional)"
            value={newAreaName}
            onChange={(e) => setNewAreaName(e.target.value)}
            placeholder="e.g. Verification & QA"
          />
        </div>
      </Dialog>
    </div>
  );
}
