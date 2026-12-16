import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { Issue, Project, TaskStatus } from "@/api/types.ts";
import { EmptyState, Icon, SegmentedControl, Select, useToast } from "@/design-system/index.ts";
import { PREVIEW_ISSUES, fireAndForget, goalDotVar, todayIsoDay, usePhase3Client } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { HandoffDialog } from "./HandoffDialog.tsx";
import { PersonalTaskRow } from "./PersonalTaskRow.tsx";
import {
  bucketCount,
  bucketPersonalTasks,
  dayForChoice,
  isPersonalTask,
  projectOf,
  upcomingDayLabel,
  type DateChoice,
  type PersonalView,
} from "./personalTasks.ts";
import { QuickAddBar, type QuickAddDraft } from "./QuickAddBar.tsx";
import { applyTaskLiveOverlay } from "./taskHierarchy.ts";

const EMPTY_ISSUES: readonly Issue[] = [];
const EMPTY_PROJECTS: readonly Project[] = [];

/** The statuses of a task that isn't finished. */
const OPEN_TASK_STATUSES: TaskStatus[] = ["todo", "working", "waiting"];
/** The server's most per request. */
const TASKS_PAGE_LIMIT = 200;

const VIEWS: readonly PersonalView[] = ["today", "upcoming", "anytime", "done"];
const VIEW_LABELS: Record<PersonalView, string> = { today: "Today", upcoming: "Upcoming", anytime: "Anytime", done: "Done" };

const EMPTY_COPY: Record<PersonalView, { icon: "sun" | "calendar" | "list" | "check-circle"; title: string; description: string }> = {
  today: {
    icon: "sun",
    title: "A clear day",
    description: "Nothing is due today. Add something above, or bring a task in from Anytime.",
  },
  upcoming: {
    icon: "calendar",
    title: "Nothing scheduled ahead",
    description: "Give a task a day and it waits here until then.",
  },
  anytime: {
    icon: "list",
    title: "Your backlog is clear",
    description: "Things to do someday, with no day yet, gather here.",
  },
  done: {
    icon: "check-circle",
    title: "Nothing finished yet",
    description: "Tasks you check off are kept here.",
  },
};

function viewFromId(id: string | undefined): PersonalView | null {
  return id && (VIEWS as readonly string[]).includes(id) ? (id as PersonalView) : null;
}

export interface TasksPageProps {
  /** Opens on a view: today, upcoming, anytime or done. */
  initialViewId?: string;
  /** Kept so older links still open: Tasks shows only your own tasks, whatever it says. */
  initialOwner?: "owner" | "assistant";
}

/**
 * Tasks: only the person's own work (Things-style Today / Upcoming / Anytime / Done), with one quick-add line and a
 * one-way hand-off to the assistant. The assistant's work lives in its Rooms and the live pill, never here.
 */
export function TasksPage({ initialViewId }: TasksPageProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();

  const connectionMode = useWorkspace((s) => s.connectionMode);
  const emberName = useWorkspace((s) => s.state?.emberName?.name?.trim() || "Ember");
  const storeIssues = useWorkspace((s) => s.state?.issues ?? EMPTY_ISSUES);
  const storeProjects = useWorkspace((s) => s.state?.projects ?? EMPTY_PROJECTS);
  const taskLiveById = useWorkspace((s) => s.taskLiveById);
  const creating = useWorkspace((s) => s.taskLauncher?.mode === "create");
  const isPreview = connectionMode === "preview";

  const [view, setView] = useState<PersonalView>(() => viewFromId(initialViewId) ?? "today");
  const [projectFilter, setProjectFilter] = useState<string>("all");
  const [remoteOpen, setRemoteOpen] = useState<Issue[] | null>(null);
  const [remoteDone, setRemoteDone] = useState<Issue[] | null>(null);
  const [overrides, setOverrides] = useState<Record<number, Partial<Issue>>>({});
  const [created, setCreated] = useState<Issue[]>([]);
  const [handoffTask, setHandoffTask] = useState<Issue | null>(null);
  const quickAddRef = useRef<HTMLInputElement | null>(null);
  const today = todayIsoDay();

  // "New task" (from the command palette) lands here with the quick-add line focused.
  useEffect(() => {
    if (!creating) return;
    setView((v) => (v === "done" ? "today" : v));
    requestAnimationFrame(() => quickAddRef.current?.focus());
    store.getState().openTaskLauncher(null);
  }, [creating, store]);

  useEffect(() => {
    const next = viewFromId(initialViewId);
    if (next) setView(next);
  }, [initialViewId]);

  // Live: the open personal tasks; the finished ones only once Done is opened.
  useEffect(() => {
    if (!client) return undefined;
    const ctrl = new AbortController();
    client
      .listTasks({ owner: "owner", status: OPEN_TASK_STATUSES, limit: TASKS_PAGE_LIMIT })
      .then((tasks) => {
        if (!ctrl.signal.aborted) setRemoteOpen(tasks);
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [client]);

  useEffect(() => {
    if (!client || view !== "done") return undefined;
    const ctrl = new AbortController();
    client
      .listTasks({ owner: "owner", closed: true, limit: TASKS_PAGE_LIMIT })
      .then((tasks) => {
        if (!ctrl.signal.aborted) setRemoteDone(tasks);
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [client, view]);

  const allTasks = useMemo(() => {
    const storeById = new Map(storeIssues.map((i) => [i.id, i]));
    const base = remoteOpen
      ? remoteOpen.map((iss) => {
          const fresh = storeById.get(iss.id);
          return fresh && Date.parse(fresh.updated) >= Date.parse(iss.updated) ? fresh : iss;
        })
      : isPreview && storeIssues.filter(isPersonalTask).length === 0
        ? PREVIEW_ISSUES
        : storeIssues;
    const merged = [...(remoteDone ?? []), ...created, ...base];
    const seen = new Set<number>();
    const out: Issue[] = [];
    for (const raw of merged) {
      if (seen.has(raw.id)) continue;
      seen.add(raw.id);
      const withLive = applyTaskLiveOverlay(raw, taskLiveById[raw.id]);
      const ov = overrides[raw.id];
      const task = ov ? { ...withLive, ...ov } : withLive;
      // Only the person's own work: anything handed to the assistant leaves this list.
      if (isPersonalTask(task)) out.push(task);
    }
    return out;
  }, [created, isPreview, overrides, remoteDone, remoteOpen, storeIssues, taskLiveById]);

  const buckets = useMemo(() => bucketPersonalTasks(allTasks, today), [allTasks, today]);

  const patch = (id: number, change: Partial<Issue>) => setOverrides((prev) => ({ ...prev, [id]: { ...prev[id], ...change } }));
  const unpatch = (id: number) =>
    setOverrides((prev) => {
      const next = { ...prev };
      delete next[id];
      return next;
    });

  const failed = (title: string, err: unknown) =>
    pushToast({ tone: "danger", title, description: err instanceof Error ? err.message : "Server error." });

  const handleToggleDone = async (task: Issue) => {
    const nextDone = task.status !== "done";
    patch(task.id, {
      status: nextDone ? "done" : "todo",
      section: nextDone ? "done" : "not_started",
      doneAt: nextDone ? new Date().toISOString() : null,
    });
    try {
      if (client) {
        await client.applySettings({ todoDone: task.id, done: nextDone });
        await store.getState().refreshRoomState();
      }
    } catch (err: unknown) {
      unpatch(task.id);
      failed("Could not update task", err);
    }
  };

  const handleSchedule = async (task: Issue, choice: DateChoice) => {
    const day = dayForChoice(choice, today);
    patch(task.id, { deadline: day, due: null, today: choice === "today" ? true : choice === "none" ? task.today && !day : false });
    try {
      if (client) {
        await client.applySettings({ taskSet: { id: task.id, deadline: day } });
        await store.getState().refreshRoomState();
      }
    } catch (err: unknown) {
      unpatch(task.id);
      failed("Could not reschedule", err);
    }
  };

  const handlePark = async (task: Issue) => {
    patch(task.id, { status: "waiting", section: "idle" });
    try {
      if (client) {
        await client.applySettings({ todoPark: task.id, until: new Date(Date.now() + 3 * 86_400_000).toISOString() });
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "info", title: "Set aside for 3 days", description: task.title });
    } catch (err: unknown) {
      unpatch(task.id);
      failed("Could not set it aside", err);
    }
  };

  const handleArchive = async (task: Issue) => {
    patch(task.id, { section: "archived", status: "canceled" });
    try {
      if (client) {
        await client.applySettings({ taskArchive: task.id });
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "info", title: "Archived", description: task.title });
    } catch (err: unknown) {
      unpatch(task.id);
      failed("Could not archive", err);
    }
  };

  const handleAdd = async (draft: QuickAddDraft): Promise<boolean> => {
    const deadline = dayForChoice(draft.date, today);
    const project = draft.projectId != null ? storeProjects.find((p) => p.id === draft.projectId) : undefined;
    try {
      let made: Issue | undefined;
      if (client) {
        const res = await client.applySettings({
          taskCreate: draft.title,
          owner: "owner",
          ...(project ? { project: project.id } : {}),
          ...(draft.effort ? { size: draft.effort } : {}),
          ...(deadline ? { deadline } : {}),
        });
        made = (res.issues ?? []).filter((i) => i.title === draft.title && i.owner === "owner").sort((a, b) => b.id - a.id)[0];
        await store.getState().refreshRoomState();
      } else {
        const id = Math.max(900, ...allTasks.map((t) => t.id)) + 1;
        made = {
          id,
          key: `E-${id}`,
          title: draft.title,
          owner: "owner",
          status: "todo",
          section: "not_started",
          priority: 2,
          today: draft.date === "today",
          pid: project?.id ?? null,
          project: project?.name ?? null,
          size: draft.effort,
          deadline,
          updated: new Date().toISOString(),
        };
      }
      if (made) setCreated((prev) => [made, ...prev.filter((t) => t.id !== made.id)]);
      return true;
    } catch (err: unknown) {
      failed("Could not add the task", err);
      return false;
    }
  };

  const renderRow = (task: Issue, hideProject = false) => (
    <PersonalTaskRow
      key={task.id}
      task={task}
      project={projectOf(task, storeProjects)}
      today={today}
      emberName={emberName}
      hideProject={hideProject}
      onOpen={() => store.getState().navigate({ kind: "task", taskId: task.id })}
      onToggleDone={() => fireAndForget(handleToggleDone(task))}
      onSchedule={(choice) => fireAndForget(handleSchedule(task, choice))}
      onHandoff={() => setHandoffTask(task)}
      onPark={() => fireAndForget(handlePark(task))}
      onArchive={() => fireAndForget(handleArchive(task))}
    />
  );

  const group = (key: string, heading: ReactNode, tasks: readonly Issue[], hideProject = false) => (
    <section key={key} data-testid={`personal-group-${key}`} className="flex flex-col gap-1">
      <h2 className="flex items-center gap-2 border-b border-[var(--eh-border-subtle)] px-3 pb-1.5 text-caption font-semibold text-[var(--eh-text-muted)]">
        {heading}
        <span className="font-normal tabular-nums text-[var(--eh-text-faint)]">{tasks.length}</span>
      </h2>
      <div className="flex flex-col">{tasks.map((t) => renderRow(t, hideProject))}</div>
    </section>
  );

  const anytimeProjects = useMemo(() => {
    const groups = new Map<string, { project: Project | null; name: string; tasks: Issue[] }>();
    for (const task of buckets.anytime) {
      const project = projectOf(task, storeProjects);
      const key = project ? `p-${project.id}` : task.project ? `n-${task.project}` : "none";
      if (projectFilter !== "all" && key !== projectFilter) continue;
      const entry = groups.get(key) ?? { project, name: project?.name ?? task.project ?? "No project", tasks: [] };
      entry.tasks.push(task);
      groups.set(key, entry);
    }
    return [...groups.entries()].sort(([a], [b]) => (a === "none" ? 1 : b === "none" ? -1 : 0));
  }, [buckets.anytime, projectFilter, storeProjects]);

  const anytimeFilterOptions = useMemo(() => {
    const seen = new Map<string, string>();
    for (const task of buckets.anytime) {
      const project = projectOf(task, storeProjects);
      if (project) seen.set(`p-${project.id}`, project.name);
      else if (task.project) seen.set(`n-${task.project}`, task.project);
    }
    return [{ value: "all", label: "All projects" }, ...[...seen.entries()].map(([value, label]) => ({ value, label }))];
  }, [buckets.anytime, storeProjects]);

  const empty = bucketCount(buckets, view) === 0 || (view === "anytime" && anytimeProjects.length === 0);
  const emptyCopy = EMPTY_COPY[view];
  const dateLine = new Date().toLocaleDateString("en-US", { weekday: "long", month: "long", day: "numeric" });

  return (
    <div data-testid="tasks-page" data-view={view} className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex w-full max-w-[780px] flex-col gap-5 px-8 pt-8 pb-16">
          <header className="flex flex-wrap items-end justify-between gap-3">
            <div className="flex flex-col gap-0.5">
              <h1 className="text-page-title font-semibold tracking-[-0.02em] text-[var(--eh-text)]">Tasks</h1>
              <p className="text-caption text-[var(--eh-text-faint)]">{dateLine}</p>
            </div>
            <SegmentedControl
              size="sm"
              aria-label="Task view"
              value={view}
              onChange={setView}
              options={VIEWS.map((v) => {
                const count = v === "done" ? 0 : bucketCount(buckets, v);
                return {
                  value: v,
                  label: (
                    <span className="inline-flex items-center gap-1.5">
                      {VIEW_LABELS[v]}
                      {count > 0 && <span className="tabular-nums opacity-60">{count}</span>}
                    </span>
                  ),
                };
              })}
            />
          </header>

          {view !== "done" && (
            <QuickAddBar
              projects={storeProjects}
              defaultDate={view === "today" ? "today" : view === "upcoming" ? "tomorrow" : "none"}
              onAdd={handleAdd}
              inputRef={quickAddRef}
            />
          )}

          {view === "anytime" && anytimeFilterOptions.length > 2 && (
            <div className="flex justify-end">
              <div className="w-48">
                <Select aria-label="Filter by project" value={projectFilter} onChange={setProjectFilter} options={anytimeFilterOptions} />
              </div>
            </div>
          )}

          {empty ? (
            <div data-testid={`tasks-empty-${view}`}>
              <EmptyState
                icon={<Icon name={emptyCopy.icon} className="h-5 w-5" />}
                title={emptyCopy.title}
                description={emptyCopy.description}
              />
            </div>
          ) : view === "today" ? (
            <div data-testid="personal-list-today" className="flex flex-col">
              {buckets.today.map((t) => renderRow(t))}
            </div>
          ) : view === "upcoming" ? (
            <div className="flex flex-col gap-5">{buckets.upcoming.map((g) => group(g.day, upcomingDayLabel(g.day, today), g.tasks))}</div>
          ) : view === "anytime" ? (
            <div className="flex flex-col gap-5">
              {anytimeProjects.map(([key, g]) =>
                group(
                  key,
                  <span className="inline-flex items-center gap-2">
                    <span aria-hidden="true" className="h-2 w-2 rounded-full" style={{ backgroundColor: goalDotVar(g.project?.goal) }} />
                    {g.name}
                  </span>,
                  g.tasks,
                  true,
                ),
              )}
            </div>
          ) : (
            <div data-testid="personal-list-done" className="flex flex-col">
              {buckets.done.map((t) => renderRow(t))}
            </div>
          )}
        </div>
      </div>

      <HandoffDialog
        task={handoffTask}
        onClose={() => setHandoffTask(null)}
        onHandedOff={(taskId) => patch(taskId, { owner: "assistant" })}
      />
    </div>
  );
}
