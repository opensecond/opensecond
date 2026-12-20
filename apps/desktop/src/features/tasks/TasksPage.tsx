import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { ConnectionView, Issue, Project, TaskStatus } from "@/api/types.ts";
import { Badge, Button, EmptyState, Icon, Select, cn, useToast } from "@/design-system/index.ts";
import { PREVIEW_ISSUES, fireAndForget, goalDotVar, todayIsoDay, usePhase3Client } from "@/features/phase3Data.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { connectionOutageLabel } from "./connectionBlocking.ts";
import { HandoffDialog } from "./HandoffDialog.tsx";
import { PersonalTaskRow } from "./PersonalTaskRow.tsx";
import {
  bucketCount,
  bucketPersonalTasks,
  dayForChoice,
  deadlineLabel,
  isClosedTask,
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

/** One view tab: quiet text, the current one on a lifted pill. */
function ViewTab({ on, label, count, onSelect }: { on: boolean; label: string; count: number; onSelect: () => void }) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={on}
      onClick={onSelect}
      className={cn(
        "inline-flex h-[30px] items-center gap-1.5 rounded-full border px-3 text-list whitespace-nowrap transition-colors",
        on
          ? "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] font-medium text-[var(--eh-text)]"
          : "border-transparent text-[var(--eh-text-faint)] hover:text-[var(--eh-text)]",
      )}
    >
      {label}
      {count > 0 && <i className="text-micro text-[var(--eh-text-faint)] not-italic tabular-nums">{count}</i>}
    </button>
  );
}

/** Fold row: a chevron, then whatever it hides (a bigger piece of work, or what finished today). */
function Fold({ open, onToggle, children, testId }: { open: boolean; onToggle: () => void; children: ReactNode; testId: string }) {
  return (
    <button
      type="button"
      data-testid={testId}
      aria-expanded={open}
      onClick={onToggle}
      className="flex w-full items-center gap-3.5 px-4 py-3 text-left text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-surface-raised)]"
    >
      <Icon
        name="chevron-right"
        className={cn("h-[18px] w-[18px] shrink-0 text-[var(--eh-text-faint)] transition-transform", open && "rotate-90")}
      />
      {children}
    </button>
  );
}

const GROUP = "mt-8 mb-1.5 px-4 text-list font-medium text-[var(--eh-text-faint)] first:mt-3";

/**
 * Tasks & calendar: Today shows what the assistant is running, what is due, bigger work as folds and what finished.
 * Upcoming, Anytime and Done list the person's own tasks. New task opens the quick-add line.
 */
export function TasksPage({ initialViewId }: TasksPageProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();

  const connectionMode = useWorkspace((s) => s.connectionMode);
  const emberName = useWorkspace((s) => s.state?.emberName?.name?.trim() || "Ember");
  const storeIssues = useWorkspace((s) => s.state?.issues ?? EMPTY_ISSUES);
  const storeProjects = useWorkspace((s) => s.state?.projects ?? EMPTY_PROJECTS);
  const storeRooms = useWorkspace((s) => s.state?.rooms ?? []);
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const connectionsCache = useWorkspace((s) => s.connectionsCache);
  const taskLiveById = useWorkspace((s) => s.taskLiveById);
  const creating = useWorkspace((s) => s.taskLauncher?.mode === "create");
  const isPreview = connectionMode === "preview";

  const [view, setView] = useState<PersonalView>(() => viewFromId(initialViewId) ?? "today");
  const [spaceFilter, setSpaceFilter] = useState<number | "all">(() => (activeSpaceId > 1 ? activeSpaceId : "all"));
  const [channelFilter, setChannelFilter] = useState<number | "all">("all");
  const [projectFilter, setProjectFilter] = useState<string>("all");
  const [filterOpen, setFilterOpen] = useState(false);
  const [resumingConnId, setResumingConnId] = useState<string | null>(null);
  const prevActiveSpaceRef = useRef(activeSpaceId);

  useEffect(() => {
    if (prevActiveSpaceRef.current !== activeSpaceId) {
      prevActiveSpaceRef.current = activeSpaceId;
      setSpaceFilter(activeSpaceId > 1 ? activeSpaceId : "all");
      setChannelFilter("all");
    }
  }, [activeSpaceId]);

  const scopeChannels = useMemo(
    () => storeRooms.filter((r) => !r.task && r.status !== "archived" && (spaceFilter === "all" || (r.space ?? 1) === spaceFilter)),
    [spaceFilter, storeRooms],
  );
  const spaceNameById = useMemo(() => new Map(spaces.map((s) => [s.id, s.name])), [spaces]);
  const channelNameById = useMemo(() => new Map(storeRooms.map((r) => [r.id, r.name])), [storeRooms]);
  const outageConnections = useMemo(
    () =>
      connectionsCache.filter(
        (c) => (c.state === "paused" || c.state === "needs_you") && ((c.dependents?.tasks ?? 0) > 0 || (c.dependents?.steps ?? 0) > 0),
      ),
    [connectionsCache],
  );
  const [remoteOpen, setRemoteOpen] = useState<Issue[] | null>(null);
  const [remoteDone, setRemoteDone] = useState<Issue[] | null>(null);
  const [overrides, setOverrides] = useState<Record<number, Partial<Issue>>>({});
  const [created, setCreated] = useState<Issue[]>([]);
  const [handoffTask, setHandoffTask] = useState<Issue | null>(null);
  const [adding, setAdding] = useState(false);
  const [openFold, setOpenFold] = useState<string | null>(null);
  const quickAddRef = useRef<HTMLInputElement | null>(null);
  const today = todayIsoDay();

  // "New task" (from the command palette) lands here with the quick-add line focused.
  useEffect(() => {
    if (!creating) return;
    setView((v) => (v === "done" ? "today" : v));
    setAdding(true);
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
      .listTasks({
        owner: "owner",
        status: OPEN_TASK_STATUSES,
        limit: TASKS_PAGE_LIMIT,
        ...(spaceFilter !== "all" ? { spaceId: spaceFilter } : {}),
        ...(channelFilter !== "all" ? { channelId: channelFilter } : {}),
      })
      .then((tasks) => {
        if (!ctrl.signal.aborted) setRemoteOpen(tasks);
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [channelFilter, client, spaceFilter]);

  useEffect(() => {
    if (!client || view !== "done") return undefined;
    const ctrl = new AbortController();
    client
      .listTasks({
        owner: "owner",
        closed: true,
        limit: TASKS_PAGE_LIMIT,
        ...(spaceFilter !== "all" ? { spaceId: spaceFilter } : {}),
        ...(channelFilter !== "all" ? { channelId: channelFilter } : {}),
      })
      .then((tasks) => {
        if (!ctrl.signal.aborted) setRemoteDone(tasks);
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [channelFilter, client, spaceFilter, view]);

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
      if (!isPersonalTask(task)) continue;
      if (spaceFilter !== "all" && (task.spaceId ?? 1) !== spaceFilter) continue;
      if (channelFilter !== "all" && task.channelId !== channelFilter) continue;
      out.push(task);
    }
    return out;
  }, [channelFilter, created, isPreview, overrides, remoteDone, remoteOpen, spaceFilter, storeIssues, taskLiveById]);

  const buckets = useMemo(() => bucketPersonalTasks(allTasks, today), [allTasks, today]);

  // What the assistant is running right now: shown on Today so you can see it without opening a room.
  const running = useMemo(() => {
    const source = isPreview && storeIssues.length === 0 ? PREVIEW_ISSUES : storeIssues;
    return source
      .map((i) => applyTaskLiveOverlay(i, taskLiveById[i.id]))
      .filter((i) => {
        if (isPersonalTask(i) || i.parent || i.status !== "working") return false;
        if (spaceFilter !== "all" && (i.spaceId ?? 1) !== spaceFilter) return false;
        if (channelFilter !== "all" && i.channelId !== channelFilter) return false;
        return true;
      });
  }, [channelFilter, isPreview, spaceFilter, storeIssues, taskLiveById]);

  // Bigger work: active projects with a deadline, with how many of their tasks are done.
  const bigger = useMemo(() => {
    const everyone = [...allTasks, ...running];
    return storeProjects
      .filter((p) => p.status === "active" && p.deadline)
      .map((p) => {
        const tasks = everyone.filter((t) => t.pid === p.id && !t.parent);
        return { project: p, tasks, done: tasks.filter(isClosedTask).length };
      })
      .filter((b) => b.tasks.length > 0);
  }, [allTasks, running, storeProjects]);
  const finishedToday = buckets.done.filter((t) => t.doneAt?.slice(0, 10) === today);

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

  const handleResumeConnection = async (conn: ConnectionView) => {
    if (!client) {
      store.getState().navigate({ kind: "connections" });
      return;
    }
    setResumingConnId(conn.id);
    try {
      if (conn.state === "paused") {
        await client.patchConnection(conn.id, { paused: false });
        await store.getState().refreshConnections();
        pushToast({ tone: "success", title: `Resumed ${conn.label}`, description: "Paused steps will carry on automatically." });
      } else {
        const flow = await client.reauthConnection(conn.id);
        await getDesktopBridge()
          .shell.openExternal(flow.authorizeUrl)
          .catch(() => undefined);
        pushToast({ tone: "info", title: `Sign in to ${conn.label}`, description: "Paused steps resume automatically once signed in." });
      }
    } catch (err: unknown) {
      failed("Could not resume connection", err);
      store.getState().navigate({ kind: "connections" });
    } finally {
      setResumingConnId(null);
    }
  };

  const handleAdd = async (draft: QuickAddDraft): Promise<boolean> => {
    const deadline = dayForChoice(draft.date, today);
    const project = draft.projectId != null ? storeProjects.find((p) => p.id === draft.projectId) : undefined;
    const effectiveSpaceId = spaceFilter !== "all" ? spaceFilter : activeSpaceId > 1 ? activeSpaceId : undefined;
    const effectiveChannelId = draft.channelId ?? (channelFilter !== "all" ? channelFilter : undefined);
    try {
      let made: Issue | undefined;
      if (client) {
        const res = await client.applySettings({
          taskCreate: draft.title,
          owner: "owner",
          ...(project ? { project: project.id } : {}),
          ...(effectiveSpaceId ? { spaceId: effectiveSpaceId } : {}),
          ...(effectiveChannelId ? { channelId: effectiveChannelId } : {}),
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
          spaceId: effectiveSpaceId ?? 1,
          channelId: effectiveChannelId ?? null,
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
      channelName={task.channelId ? (channelNameById.get(task.channelId) ?? null) : null}
      spaceName={spaceFilter === "all" && task.spaceId && task.spaceId > 1 ? (spaceNameById.get(task.spaceId) ?? null) : null}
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
      <h2 className="flex items-center gap-2 px-4 pb-1.5 text-list font-medium text-[var(--eh-text-faint)]">
        {heading}
        <span className="tabular-nums">{tasks.length}</span>
      </h2>
      <div className="-mx-4 flex flex-col px-4">{tasks.map((t) => renderRow(t, hideProject))}</div>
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
  const summary = [running.length > 0 && `${running.length} running now`, `${buckets.today.length} due today`].filter(Boolean).join(", ");
  const openAdd = () => {
    setView((v) => (v === "done" ? "today" : v));
    setAdding(true);
    requestAnimationFrame(() => quickAddRef.current?.focus());
  };
  const runningMeta = (t: Issue) => {
    const plan = t.plan;
    const step = plan?.current ? `step ${plan.done + 1} of ${plan.total}, ${plan.current.title.toLowerCase()}` : null;
    return [t.project, step].filter(Boolean).join(" · ");
  };

  return (
    <div data-testid="tasks-page" data-view={view} className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      <div className="min-h-0 flex-1 overflow-y-auto">
        <header className="flex flex-wrap items-end justify-between gap-6 px-8 pt-7 pb-6">
          <div>
            <h1 className="text-screen-title font-semibold tracking-[-0.025em] text-[var(--eh-text)]">Tasks &amp; calendar</h1>
            <p className="mt-1 text-list text-[var(--eh-text-faint)]">{summary}</p>
          </div>
          <div className="flex items-center gap-2">
            <div
              role="radiogroup"
              aria-label="Tasks or calendar"
              className="flex h-10 items-center rounded-full border border-[var(--eh-border)] p-1"
            >
              {(["list", "calendar"] as const).map((v) => (
                <button
                  key={v}
                  type="button"
                  role="radio"
                  aria-checked={v === "list"}
                  onClick={() => v === "calendar" && store.getState().navigate({ kind: "calendar" })}
                  className={cn(
                    "h-[30px] rounded-full px-3.5 text-list transition-colors",
                    v === "list"
                      ? "bg-[var(--eh-surface-raised)] font-semibold text-[var(--eh-text)]"
                      : "text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
                  )}
                >
                  {v === "list" ? "List" : "Calendar"}
                </button>
              ))}
            </div>
            <button
              type="button"
              aria-label="Filter by project"
              aria-pressed={filterOpen}
              data-testid="tasks-filter"
              onClick={() => {
                if (!filterOpen) setView("anytime");
                else setProjectFilter("all");
                setFilterOpen(!filterOpen);
              }}
              className="grid h-[38px] w-[38px] place-items-center rounded-full border border-[var(--eh-border)] text-[var(--eh-text)] transition-colors hover:text-[var(--eh-text)]"
            >
              <Icon name="sliders" className="h-4 w-4" aria-hidden="true" />
            </button>
            <Button variant="primary" size="lg" data-testid="tasks-new" onClick={openAdd}>
              New task
            </Button>
          </div>
        </header>
        <div className="flex w-full max-w-[880px] flex-col gap-5 px-8 pt-1 pb-16">
          <div className="-mt-1 flex flex-wrap items-center justify-between gap-2">
            <div role="radiogroup" aria-label="Task view" className="flex gap-1.5">
              {VIEWS.map((v) => (
                <ViewTab
                  key={v}
                  on={view === v}
                  label={VIEW_LABELS[v]}
                  count={v === "done" ? buckets.done.length : bucketCount(buckets, v)}
                  onSelect={() => setView(v)}
                />
              ))}
            </div>
            {(spaces.length > 1 || scopeChannels.length > 0) && (
              <div className="flex items-center gap-2">
                {spaces.length > 1 && (
                  <div className="w-36" data-testid="tasks-space-filter">
                    <Select
                      aria-label="Space"
                      value={spaceFilter === "all" ? "all" : String(spaceFilter)}
                      onChange={(v) => {
                        setSpaceFilter(v === "all" ? "all" : Number.parseInt(v, 10));
                        setChannelFilter("all");
                      }}
                      options={[{ value: "all", label: "All spaces" }, ...spaces.map((s) => ({ value: String(s.id), label: s.name }))]}
                    />
                  </div>
                )}
                {scopeChannels.length > 0 && (
                  <div className="w-40" data-testid="tasks-channel-filter">
                    <Select
                      aria-label="Channel"
                      value={channelFilter === "all" ? "all" : String(channelFilter)}
                      onChange={(v) => setChannelFilter(v === "all" ? "all" : Number.parseInt(v, 10))}
                      options={[
                        { value: "all", label: "All channels" },
                        ...scopeChannels.map((r) => ({ value: String(r.id), label: r.name })),
                      ]}
                    />
                  </div>
                )}
              </div>
            )}
          </div>

          {outageConnections.length > 0 && (
            <div
              data-testid="tasks-outage-banner"
              className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-4 py-3"
            >
              {outageConnections.map((conn) => {
                const tasksCount = conn.dependents?.tasks ?? 0;
                const stepsCount = conn.dependents?.steps ?? 0;
                return (
                  <div key={conn.id} className="flex flex-wrap items-center justify-between gap-2 text-caption">
                    <div className="flex min-w-0 items-center gap-2">
                      <Icon name="plug-zap" className="h-4 w-4 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
                      <Badge tone={conn.state === "needs_you" ? "warn" : "neutral"}>{connectionOutageLabel(conn)}</Badge>
                      <span className="truncate font-medium text-[var(--eh-text)]">{conn.label}</span>
                      <span className="text-[var(--eh-text-muted)]">
                        {tasksCount > 0 ? `${tasksCount} ${tasksCount === 1 ? "task" : "tasks"}` : null}
                        {tasksCount > 0 && stepsCount > 0 ? " · " : null}
                        {stepsCount > 0 ? `${stepsCount} ${stepsCount === 1 ? "step" : "steps"} paused` : null}
                      </span>
                    </div>
                    <Button
                      size="sm"
                      variant="secondary"
                      data-testid={`tasks-resume-connection-${conn.id}`}
                      loading={resumingConnId === conn.id}
                      onClick={() => fireAndForget(handleResumeConnection(conn))}
                    >
                      {conn.state === "paused" ? "Resume" : "Sign in to resume"}
                    </Button>
                  </div>
                );
              })}
            </div>
          )}

          {view !== "done" && adding && (
            <QuickAddBar
              projects={storeProjects}
              channels={scopeChannels}
              defaultChannelId={channelFilter !== "all" ? channelFilter : null}
              defaultDate={view === "today" ? "today" : view === "upcoming" ? "tomorrow" : "none"}
              onAdd={handleAdd}
              inputRef={quickAddRef}
            />
          )}

          {view === "anytime" && filterOpen && (
            <div className="flex justify-end">
              <div className="w-48">
                <Select aria-label="Project" value={projectFilter} onChange={setProjectFilter} options={anytimeFilterOptions} />
              </div>
            </div>
          )}

          {view === "today" ? (
            <div data-testid="personal-list-today" className="-mx-4 flex flex-col">
              {running.length > 0 && (
                <>
                  <h2 className={GROUP}>Running</h2>
                  <div>
                    {running.map((t) => (
                      <button
                        key={t.id}
                        type="button"
                        data-testid={`running-task-${t.id}`}
                        onClick={() => store.getState().navigate({ kind: "task", taskId: t.id })}
                        className="flex w-full items-center gap-3.5 px-4 py-3 text-left transition-colors hover:bg-[var(--eh-surface-raised)]"
                      >
                        <span
                          aria-hidden="true"
                          className="h-[18px] w-[18px] shrink-0 rounded-[6px] border-[1.5px] border-dashed border-[var(--eh-border-heavy)]"
                        />
                        <span className="min-w-0 flex-1">
                          <span className="block truncate text-body leading-[1.35] text-[var(--eh-text)]">{t.title}</span>
                          <span className="mt-0.5 block truncate text-caption text-[var(--eh-text-faint)]">{runningMeta(t)}</span>
                        </span>
                        <span className="flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
                          <span aria-hidden="true" className="h-1.5 w-1.5 animate-pulse rounded-full bg-[var(--eh-text)]" />
                          Assistant working
                        </span>
                        <span className="min-w-16 shrink-0 text-right text-caption text-[var(--eh-text-faint)]">
                          {t.deadline ? deadlineLabel(t.deadline, today) : ""}
                        </span>
                      </button>
                    ))}
                  </div>
                </>
              )}
              {buckets.today.length > 0 && (
                <>
                  <h2 className={GROUP}>Due today</h2>
                  <div>{buckets.today.map((t) => renderRow(t))}</div>
                </>
              )}
              {bigger.length > 0 && (
                <>
                  <h2 className={GROUP}>Bigger work</h2>
                  {bigger.map(({ project, tasks, done }) => {
                    const key = `p-${project.id}`;
                    return (
                      <div key={key}>
                        <Fold
                          testId={`tasks-bigger-${project.id}`}
                          open={openFold === key}
                          onToggle={() => setOpenFold(openFold === key ? null : key)}
                        >
                          <span className="min-w-0 flex-1">
                            <span className="block truncate text-body leading-[1.35]">{project.name}</span>
                            <span className="mt-0.5 block truncate text-caption text-[var(--eh-text-faint)]">
                              {project.open} open · {project.doneWeek} done this week
                            </span>
                          </span>
                          <span className="flex items-center gap-2.5 text-caption text-[var(--eh-text-muted)] tabular-nums">
                            <span className="h-1 w-[72px] overflow-hidden rounded-full bg-[var(--eh-border)]">
                              <i
                                className="block h-full bg-[var(--eh-text)]"
                                style={{ width: `${Math.round((done / tasks.length) * 100)}%` }}
                              />
                            </span>
                            {done} of {tasks.length}
                          </span>
                          <span className="min-w-16 text-right text-caption text-[var(--eh-text-faint)]">
                            {project.deadline ? deadlineLabel(project.deadline, today) : ""}
                          </span>
                        </Fold>
                        {openFold === key && (
                          <div className="pl-8">{tasks.filter((t) => isPersonalTask(t)).map((t) => renderRow(t, true))}</div>
                        )}
                      </div>
                    );
                  })}
                </>
              )}
              {finishedToday.length > 0 && (
                <div className="mt-6">
                  <Fold
                    testId="tasks-finished-today"
                    open={openFold === "done"}
                    onToggle={() => setOpenFold(openFold === "done" ? null : "done")}
                  >
                    <span className="text-list font-medium text-[var(--eh-text-faint)]">{finishedToday.length} finished today</span>
                  </Fold>
                  {openFold === "done" && <div>{finishedToday.map((t) => renderRow(t))}</div>}
                </div>
              )}
              {running.length + buckets.today.length + bigger.length + finishedToday.length === 0 && (
                <div data-testid="tasks-empty-today">
                  <EmptyState
                    icon={<Icon name={emptyCopy.icon} className="h-5 w-5" />}
                    title={emptyCopy.title}
                    description={emptyCopy.description}
                  />
                </div>
              )}
            </div>
          ) : empty ? (
            <div data-testid={`tasks-empty-${view}`}>
              <EmptyState
                icon={<Icon name={emptyCopy.icon} className="h-5 w-5" />}
                title={emptyCopy.title}
                description={emptyCopy.description}
              />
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
            <div data-testid="personal-list-done" className="-mx-4 flex flex-col">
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
