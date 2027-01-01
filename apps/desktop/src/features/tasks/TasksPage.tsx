import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { ConnectionView, Issue, Project, TaskPage, TaskStatus } from "@/api/types.ts";
import { Badge, Button, CastTile, EmptyState, Icon, IconButton, Select, cn, useToast } from "@/design-system/index.ts";
import { WarmButton, WarmDot, WarmLabel } from "@/design-system/warm/Warm.tsx";
import { PREVIEW_ISSUES, fireAndForget, goalDotVar, todayIsoDay, usePhase3Client } from "@/features/phase3Data.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { WarmPageHeader } from "@/features/shell/WarmPageHeader.tsx";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { canonicalThreadRef, tryThreadRoute } from "@/features/chat/sidebar/sendToThread.ts";
import { threadDetailToTaskPage } from "@/features/chat/sidebar/threadModel.ts";
import { tasksStateStore, useTasksState } from "@/plugins/tasks/tasksStateStore.ts";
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
import { TasksW4Detail, type W4DetailModel } from "./TasksW4Detail.tsx";
import {
  W4_DEMO_COUNTS,
  W4_DEMO_DETAIL,
  W4_DEMO_DONE_WEEK,
  W4_DEMO_DUE,
  W4_DEMO_RUNNING,
  W4_DEMO_WAITING,
  type W4DemoRow,
} from "./tasksW4Demo.ts";
import { liveDetailModel, taskTeammate } from "./tasksW4Live.ts";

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

/** Fold row: a chevron, then whatever it hides (a bigger piece of work, or what finished today). */
function Fold({ open, onToggle, children, testId }: { open: boolean; onToggle: () => void; children: ReactNode; testId: string }) {
  return (
    <button type="button" data-testid={testId} aria-expanded={open} onClick={onToggle} className="tw-row tw-more">
      <span className="tw-mk">
        <Icon name="chevron-right" className={cn("h-3.5 w-3.5 transition-transform", open && "rotate-90")} />
      </span>
      {children}
    </button>
  );
}

/**
 * Tasks (W4.1): the list on the left (what waits on you, what the teammates are running, what is due, bigger work and
 * what finished), the open task on the right with its result rounds, the question it waits on and its plan. Upcoming,
 * Anytime and Done list the person's own tasks. New task opens the quick-add line.
 */
export function TasksPage({ initialViewId }: TasksPageProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();

  const connectionMode = useWorkspace((s) => s.connectionMode);
  const emberName = useWorkspace((s) => s.state?.emberName?.name?.trim() || "OpenSecond");
  const storeIssues = useWorkspace((s) => s.state?.issues ?? EMPTY_ISSUES);
  const storeProjects = useWorkspace((s) => s.state?.projects ?? EMPTY_PROJECTS);
  const storeRooms = useWorkspace((s) => s.state?.rooms ?? []);
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const connectionsCache = useWorkspace((s) => s.connectionsCache);
  const taskLiveById = useTasksState((s) => s.taskLiveById);
  const creating = useTasksState((s) => s.taskLauncher?.mode === "create");
  const agents = useWorkspace((s) => s.state?.agents);
  const isPreview = connectionMode === "preview";
  const demo = useWarmDemo();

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
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [selectedPage, setSelectedPage] = useState<{ id: number; page: TaskPage } | null>(null);
  const [demoSel, setDemoSel] = useState<string>(W4_DEMO_DETAIL.id);
  const quickAddRef = useRef<HTMLInputElement | null>(null);
  const today = todayIsoDay();

  // "New task" (from the command palette) lands here with the quick-add line focused.
  useEffect(() => {
    if (!creating) return;
    setView((v) => (v === "done" ? "today" : v));
    setAdding(true);
    requestAnimationFrame(() => quickAddRef.current?.focus());
    tasksStateStore.getState().openTaskLauncher(null);
  }, [creating]);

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

  // What waits on you: a teammate's task that stopped for your answer or your pick of a round.
  const waiting = useMemo(() => {
    const source = isPreview && storeIssues.length === 0 ? PREVIEW_ISSUES : storeIssues;
    return source
      .map((i) => {
        const withLive = applyTaskLiveOverlay(i, taskLiveById[i.id]);
        const ov = overrides[i.id];
        return ov ? { ...withLive, ...ov } : withLive;
      })
      .filter((i) => {
        if (isPersonalTask(i) || i.parent || i.status !== "waiting") return false;
        if (spaceFilter !== "all" && (i.spaceId ?? 1) !== spaceFilter) return false;
        if (channelFilter !== "all" && i.channelId !== channelFilter) return false;
        return true;
      });
  }, [channelFilter, isPreview, overrides, spaceFilter, storeIssues, taskLiveById]);

  // The open task: the one picked, else the first that waits on you, else the first running.
  const selected = useMemo(() => {
    const open = [...waiting, ...running];
    return open.find((t) => t.id === selectedId) ?? open[0] ?? null;
  }, [running, selectedId, waiting]);
  const selectedTaskId = selected?.id ?? null;
  const selectedThreadRoom = selected?.threadRoom ?? null;

  // Its whole plan comes with its thread detail (falling back to GET /api/tasks/{id} on older servers).
  useEffect(() => {
    if (!client || selectedTaskId == null || demo) return undefined;
    const ctrl = new AbortController();
    const ref = canonicalThreadRef({ threadRoomId: selectedThreadRoom, taskId: selectedTaskId });
    tryThreadRoute(
      ref,
      client.getThread &&
        ((r) =>
          client.getThread(r, ctrl.signal).then((detail) => {
            const page = threadDetailToTaskPage(detail);
            return page ?? (detail?.plan ? ({ id: selectedTaskId, fullPlan: detail.plan } as TaskPage) : null);
          })),
      () => client.getTask(selectedTaskId, ctrl.signal),
    )
      .then((page) => {
        if (!ctrl.signal.aborted && page) setSelectedPage({ id: selectedTaskId, page });
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [client, demo, selectedTaskId, selectedThreadRoom]);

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

  // Keeping the latest round is the yes the task waits on: it closes the task, the way its own page does.
  const handleKeep = async (task: Issue) => {
    patch(task.id, { status: "done", section: "done", doneAt: new Date().toISOString() });
    try {
      if (client) {
        await client.applySettings({ todoDone: task.id, done: true });
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "success", title: "Kept the latest round", description: task.title });
    } catch (err: unknown) {
      unpatch(task.id);
      failed("Could not keep it", err);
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
      onOpen={() => openThreadInPane(store, { kind: "task", taskId: task.id })}
      onToggleDone={() => fireAndForget(handleToggleDone(task))}
      onSchedule={(choice) => fireAndForget(handleSchedule(task, choice))}
      onHandoff={() => setHandoffTask(task)}
      onPark={() => fireAndForget(handlePark(task))}
      onArchive={() => fireAndForget(handleArchive(task))}
    />
  );

  const group = (key: string, heading: ReactNode, tasks: readonly Issue[], hideProject = false) => (
    <section key={key} data-testid={`personal-group-${key}`} className="flex flex-col">
      <h2 className="wk-lbl flex items-center gap-2">
        {heading}
        <span className="tabular-nums">{tasks.length}</span>
      </h2>
      <div className="tw-personal">{tasks.map((t) => renderRow(t, hideProject))}</div>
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

  const viewCount = (v: PersonalView) => (demo ? W4_DEMO_COUNTS[v] : v === "done" ? buckets.done.length : bucketCount(buckets, v));

  const agentRow = (t: Issue, kind: "waiting" | "running") => {
    const who = taskTeammate(t, agents);
    const plan = t.plan;
    const meta =
      kind === "running"
        ? [plan && plan.total > 0 ? `Step ${Math.min(plan.done + 1, plan.total)} of ${plan.total}` : t.project, who.name]
        : [t.action?.trim() || t.project, who.name];
    return (
      <button
        key={t.id}
        type="button"
        data-testid={`${kind}-task-${t.id}`}
        aria-current={selected?.id === t.id}
        onClick={() => setSelectedId(t.id)}
        onDoubleClick={() => openThreadInPane(store, { kind: "task", taskId: t.id })}
        className="tw-row"
      >
        <span className="tw-mk">
          <WarmDot tone={kind === "waiting" ? "sun" : "ok"} />
        </span>
        <span className="tw-t">
          <b>{t.title}</b>
          <p>{meta.filter(Boolean).join(" · ")}</p>
        </span>
        {kind === "running" && <span className="sr-only">Assistant working</span>}
        {t.deadline && <span className="tw-due">{deadlineLabel(t.deadline, today)}</span>}
        <CastTile role={who.role} size={26} />
      </button>
    );
  };

  const demoRow = (row: W4DemoRow, kind: "waiting" | "running" | "due") => (
    <button
      key={row.id}
      type="button"
      data-testid={`tasks-demo-${row.id}`}
      aria-current={kind !== "due" && demoSel === row.id}
      onClick={() => kind !== "due" && setDemoSel(row.id)}
      className="tw-row"
    >
      <span className="tw-mk">
        {kind === "due" ? <span className="tw-box" aria-hidden="true" /> : <WarmDot tone={kind === "waiting" ? "sun" : "ok"} />}
      </span>
      <span className="tw-t">
        <b>{row.title}</b>
        <p>{row.meta}</p>
      </span>
      {row.role && <CastTile role={row.role} size={26} />}
    </button>
  );

  const demoDetail: W4DetailModel = {
    ...W4_DEMO_DETAIL,
    ask: {
      ...W4_DEMO_DETAIL.ask,
      onYes: () => pushToast({ tone: "success", title: "Kept Round 3", description: W4_DEMO_DETAIL.title }),
      onChanges: () => pushToast({ tone: "info", title: "Tell Coder what to change", description: "Your note goes to the task's chat." }),
    },
    onOpenChat: () => pushToast({ tone: "info", title: "Opens #launch", description: W4_DEMO_DETAIL.title }),
    onOpenTask: () => pushToast({ tone: "info", title: "Opens the task", description: W4_DEMO_DETAIL.title }),
  };

  const liveModel = selected
    ? liveDetailModel(selected, {
        spaceName: selected.spaceId && selected.spaceId > 1 ? (spaceNameById.get(selected.spaceId) ?? null) : null,
        channelName: selected.channelId ? (channelNameById.get(selected.channelId) ?? null) : null,
        agents,
        page: selectedPage?.id === selected.id ? selectedPage.page : null,
        onOpenTask: () => openThreadInPane(store, { kind: "task", taskId: selected.id }),
        onOpenChat:
          (selected.threadRoom ?? selected.channelId)
            ? () => store.getState().selectRoom((selected.threadRoom ?? selected.channelId)!)
            : null,
        onKeep: () => fireAndForget(handleKeep(selected)),
      })
    : null;

  const todayList = demo ? (
    <div data-testid="personal-list-today">
      <WarmLabel>Waiting on you</WarmLabel>
      {W4_DEMO_WAITING.map((r) => demoRow(r, "waiting"))}
      <WarmLabel>Running</WarmLabel>
      {W4_DEMO_RUNNING.map((r) => demoRow(r, "running"))}
      <WarmLabel>Due today</WarmLabel>
      {W4_DEMO_DUE.map((r) => demoRow(r, "due"))}
      <button type="button" data-testid="tasks-finished-today" aria-expanded={false} className="tw-row tw-more">
        <span className="tw-mk">
          <Icon name="chevron-right" className="h-3.5 w-3.5" />
        </span>
        {W4_DEMO_DONE_WEEK} done this week
      </button>
    </div>
  ) : (
    <div data-testid="personal-list-today">
      {waiting.length > 0 && (
        <>
          <WarmLabel>Waiting on you</WarmLabel>
          {waiting.map((t) => agentRow(t, "waiting"))}
        </>
      )}
      {running.length > 0 && (
        <>
          <WarmLabel>Running</WarmLabel>
          {running.map((t) => agentRow(t, "running"))}
        </>
      )}
      {buckets.today.length > 0 && (
        <>
          <WarmLabel>Due today</WarmLabel>
          <div className="tw-personal">{buckets.today.map((t) => renderRow(t))}</div>
        </>
      )}
      {bigger.length > 0 && (
        <>
          <WarmLabel>Bigger work</WarmLabel>
          {bigger.map(({ project, tasks, done }) => {
            const key = `p-${project.id}`;
            return (
              <div key={key}>
                <Fold
                  testId={`tasks-bigger-${project.id}`}
                  open={openFold === key}
                  onToggle={() => setOpenFold(openFold === key ? null : key)}
                >
                  <span className="tw-t">
                    <b>{project.name}</b>
                    <p>
                      {project.open} open · {project.doneWeek} done this week
                      {project.deadline ? ` · ${deadlineLabel(project.deadline, today)}` : ""}
                    </p>
                  </span>
                  <span className="tw-due tabular-nums">
                    {done} of {tasks.length}
                  </span>
                </Fold>
                {openFold === key && (
                  <div className="tw-personal pl-6">{tasks.filter((t) => isPersonalTask(t)).map((t) => renderRow(t, true))}</div>
                )}
              </div>
            );
          })}
        </>
      )}
      {finishedToday.length > 0 && (
        <>
          <Fold testId="tasks-finished-today" open={openFold === "done"} onToggle={() => setOpenFold(openFold === "done" ? null : "done")}>
            {finishedToday.length} finished today
          </Fold>
          {openFold === "done" && <div className="tw-personal">{finishedToday.map((t) => renderRow(t))}</div>}
        </>
      )}
      {waiting.length + running.length + buckets.today.length + bigger.length + finishedToday.length === 0 && (
        <div data-testid="tasks-empty-today">
          <EmptyState
            icon={<Icon name={emptyCopy.icon} className="h-5 w-5" />}
            title={emptyCopy.title}
            description={emptyCopy.description}
          />
        </div>
      )}
    </div>
  );

  return (
    <div data-testid="tasks-page" data-view={view} data-look="w4.1" className="wk tw-page">
      <WarmPageHeader
        icon="check"
        title="Tasks"
        subtitle={<span className="sr-only">{summary}</span>}
        tabs={
          <div role="radiogroup" aria-label="Task view" className="wk-tabs">
            {VIEWS.map((v) => {
              const count = viewCount(v);
              return (
                <button key={v} type="button" role="radio" aria-checked={view === v} onClick={() => setView(v)} className="wk-tb">
                  {VIEW_LABELS[v]}
                  {count > 0 && <span>{count}</span>}
                </button>
              );
            })}
          </div>
        }
        actions={
          <>
            <IconButton
              size="md"
              variant="ghost"
              aria-label="Filter by project"
              aria-pressed={filterOpen}
              data-testid="tasks-filter"
              icon={<Icon name="sliders" className="h-4 w-4" aria-hidden="true" />}
              onClick={() => {
                if (!filterOpen) setView("anytime");
                else setProjectFilter("all");
                setFilterOpen(!filterOpen);
              }}
            />
            <IconButton
              size="md"
              variant="ghost"
              aria-label="Calendar"
              data-testid="tasks-calendar"
              icon={<Icon name="calendar" className="h-4 w-4" aria-hidden="true" />}
              onClick={() => store.getState().navigate({ kind: "calendar" })}
            />
            <WarmButton
              size="sm"
              data-testid="tasks-new"
              icon={<Icon name="plus" className="h-4 w-4" aria-hidden="true" />}
              onClick={openAdd}
            >
              New task
            </WarmButton>
          </>
        }
      />

      <div className="tw-body">
        <nav aria-label="Tasks" className="tw-list">
          {!demo && (spaces.length > 1 || scopeChannels.length > 0) && (
            <div className="tw-filters">
              {spaces.length > 1 && (
                <div className="flex-1" data-testid="tasks-space-filter">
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
                <div className="flex-1" data-testid="tasks-channel-filter">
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

          {outageConnections.length > 0 && (
            <div data-testid="tasks-outage-banner" className="tw-outage">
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
            <div className="tw-add">
              <QuickAddBar
                projects={storeProjects}
                channels={scopeChannels}
                defaultChannelId={channelFilter !== "all" ? channelFilter : null}
                defaultDate={view === "today" ? "today" : view === "upcoming" ? "tomorrow" : "none"}
                onAdd={handleAdd}
                inputRef={quickAddRef}
              />
            </div>
          )}

          {view === "anytime" && filterOpen && (
            <div className="tw-filters">
              <div className="flex-1">
                <Select aria-label="Project" value={projectFilter} onChange={setProjectFilter} options={anytimeFilterOptions} />
              </div>
            </div>
          )}

          {view === "today" ? (
            todayList
          ) : empty ? (
            <div data-testid={`tasks-empty-${view}`}>
              <EmptyState
                icon={<Icon name={emptyCopy.icon} className="h-5 w-5" />}
                title={emptyCopy.title}
                description={emptyCopy.description}
              />
            </div>
          ) : view === "upcoming" ? (
            <div className="flex flex-col">{buckets.upcoming.map((g) => group(g.day, upcomingDayLabel(g.day, today), g.tasks))}</div>
          ) : view === "anytime" ? (
            <div className="flex flex-col">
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
            <div data-testid="personal-list-done" className="tw-personal">
              {buckets.done.map((t) => renderRow(t))}
            </div>
          )}
        </nav>

        {demo ? (
          <TasksW4Detail model={demoDetail} />
        ) : liveModel ? (
          <TasksW4Detail model={liveModel} />
        ) : (
          <div data-testid="tasks-detail-empty" className="tw-empty">
            <div>
              <Icon name="check-circle" className="mx-auto mb-3 h-6 w-6" aria-hidden="true" />
              <p>When a teammate is running something or waits on you, it opens here with its rounds and plan.</p>
            </div>
          </div>
        )}
      </div>

      <HandoffDialog
        task={handoffTask}
        onClose={() => setHandoffTask(null)}
        onHandedOff={(taskId) => patch(taskId, { owner: "assistant" })}
      />
    </div>
  );
}
