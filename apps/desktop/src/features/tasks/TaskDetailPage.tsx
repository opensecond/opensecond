import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ApiError } from "@/api/client.ts";
import type {
  ChatMsg,
  ComputePreviewResponse,
  ConnectionView,
  FailoverEventView,
  Issue,
  NodeCard,
  NodeLink,
  Project,
  RoomRow,
  RunnerSession,
  TaskArtifact,
  TaskPage,
} from "@/api/types.ts";
import type { Author } from "@/api/wire.ts";
import {
  Badge,
  Button,
  DropdownMenu,
  IconButton,
  Card,
  CardBody,
  EmptyState,
  Input,
  Markdown,
  Section,
  SegmentedControl,
  Select,
  Switch,
  Textarea,
  useToast,
  Icon,
  cn,
  type IconName,
} from "@/design-system/index.ts";
import { XReplyCard } from "@/features/chat/XReplyCard.tsx";
import { DecisionCard } from "@/features/needsYou/DecisionCard.tsx";
import { NodeContextPanel } from "@/features/projects/NodeContextPanel.tsx";
import { Composer } from "@/features/chat/Composer.tsx";
import { useComposerFiles, type ComposerTarget, type UploadComposerFile } from "@/features/chat/composerTarget.ts";
import {
  PREVIEW_ISSUES,
  PREVIEW_SESSIONS,
  fireAndForget,
  formatDayLabel,
  formatRelativeTime,
  resolvePreviewTaskPage,
  usePhase3Client,
  todayIsoDay,
} from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { assistantName } from "@/features/shell/channels.ts";
import { agentTaskRoomId } from "@/features/shell/liveAgentWork.ts";
import { HandoffDialog } from "./HandoffDialog.tsx";
import { TaskPlanChecklist } from "./TaskPlanChecklist.tsx";
import { collectBlockedConnections, connectionOutageLabel } from "./connectionBlocking.ts";
import { Disclosure, ExecutionTrace, LiveActivityCard, OutputSummary, ParallelRun, stepOf } from "./ThreadHero.tsx";
import { MediaGallery } from "./MediaGallery.tsx";
import { groupResultRounds } from "./resultRounds.ts";
import { HtmlPreviewCard, OutputFiles } from "./TaskOutputs.tsx";
import { isTraceMoment, journeySteps, splitOutputs, threadState } from "./threadState.ts";
import { TaskThreadPanel } from "./TaskThreadPanel.tsx";
import { finishStripTask, openSplit, reopenStripTask } from "@/features/workStrip/workStripStore.ts";
import {
  applyTaskLiveOverlay,
  deriveTaskIdleDiagnostic,
  taskBreadcrumb,
  getTaskLiveActivityLine,
  type TaskIdleActionKind,
} from "./taskHierarchy.ts";

const EMPTY_ISSUES: readonly Issue[] = [];
const EMPTY_PROJECTS: readonly Project[] = [];
const EMPTY_SESSIONS: readonly RunnerSession[] = [];
const EMPTY_ROOMS: readonly RoomRow[] = [];
/** The page's width at which the outputs and the rail sit side by side; below it they stack in one column. */
export const SPLIT_MIN_WIDTH = 860;

function shortDay(day: string): string {
  const d = new Date(`${day}T12:00:00Z`);
  return Number.isNaN(d.getTime())
    ? day
    : d.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short", timeZone: "UTC" });
}

/** "today 09:12", "yesterday 18:40", else "Fri 18 Dec": the frames' clock times. */
function clockWhen(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(d).setHours(0, 0, 0, 0)) / 86_400_000);
  const time = d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  if (days === 0) return `today ${time}`;
  if (days === 1) return `yesterday ${time}`;
  return d.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });
}

/** " · took 18 min" from the first line of the task's history to when it finished; nothing when either is missing. */
function tookLabel(from: string | undefined, to: string | null | undefined): string {
  if (!from || !to) return "";
  const min = Math.round((Date.parse(to) - Date.parse(from)) / 60_000);
  if (!(min > 0)) return "";
  return min < 60 ? ` · took ${min} min` : ` · took ${Math.round(min / 6) / 10} h`;
}

export interface TaskDetailPageProps {
  taskId: number;
  isMac: boolean;
  onOpenExternal: (url: string) => void;
  /** Docked beside the room's chat (Chat ◫ Task): a compact header whose × closes only the split. */
  docked?: { onClose: () => void; onExpand: () => void };
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

function landedTone(landed?: string | null): "success" | "warn" | "danger" | "neutral" {
  switch (landed) {
    case "landed":
      return "success";
    case "partly":
      return "warn";
    case "not_landed":
      return "danger";
    default:
      return "neutral";
  }
}

/**
 * One task, as one Task Thread (ADR 0038): a header with where it sits (Room › Parent › Task), its live plan, then a single
 * timeline of its conversation, its runs on devices, its files and pull requests and its subtasks, and one composer. There
 * is no thread/session switch: a run opens in place, and its Reply points the composer at it.
 */
export function TaskDetailPage({ taskId, isMac, onOpenExternal, docked }: TaskDetailPageProps) {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();

  const connectionMode = useWorkspace((s) => s.connectionMode);
  const emberName = useWorkspace((s) => assistantName(s.state));
  const taskLive = useWorkspace((s) => s.taskLiveById[taskId]);
  const storeIssues = useWorkspace((s) => s.state?.issues ?? EMPTY_ISSUES);
  const storeProjects = useWorkspace((s) => s.state?.projects ?? EMPTY_PROJECTS);
  const storeSessions = useWorkspace((s) => s.state?.sessions ?? EMPTY_SESSIONS);
  const storeMySessions = useWorkspace((s) => s.state?.mySessions ?? EMPTY_SESSIONS);
  const storeRooms = useWorkspace((s) => s.state?.rooms ?? EMPTY_ROOMS);
  const storeTaskThreads = useWorkspace((s) => s.state?.taskThreads);
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const connectionsCache = useWorkspace((s) => s.connectionsCache);
  const connectionsVersion = useWorkspace((s) => s.connectionsVersion);

  const isPreview = connectionMode === "preview";

  const [fetchedPage, setFetchedPage] = useState<TaskPage | null>(null);
  const [fetchedSessions, setFetchedSessions] = useState<RunnerSession[]>([]);
  const [fetchedConnections, setFetchedConnections] = useState<Record<string, ConnectionView>>({});
  const [resumingConnId, setResumingConnId] = useState<string | null>(null);
  const [computePreview, setComputePreview] = useState<ComputePreviewResponse | null>(null);
  const [failoverEvents, setFailoverEvents] = useState<FailoverEventView[]>([]);
  const prevConnVersionRef = useRef(connectionsVersion);
  const [replyTo, setReplyTo] = useState<string | null>(null);
  const [localThreadMsgs, setLocalThreadMsgs] = useState<ChatMsg[]>([]);
  const [nodeContextSeed, setNodeContextSeed] = useState<{ card?: NodeCard | null; links?: NodeLink[] }>({});
  const [loadError, setLoadError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const [renaming, setRenaming] = useState(false);
  const [titleDraft, setTitleDraft] = useState("");
  const [editingBody, setEditingBody] = useState(false);
  const [bodyDraft, setBodyDraft] = useState("");
  const [confirmStop, setConfirmStop] = useState(false);
  const [handoffOpen, setHandoffOpen] = useState(false);
  const [latestReply, setLatestReply] = useState<ChatMsg | null>(null);
  const [editingDetails, setEditingDetails] = useState(false);
  const composerBoxRef = useRef<HTMLDivElement>(null);

  const [replyText, setReplyText] = useState("");
  const uploadReplyFile = useMemo<UploadComposerFile | null>(
    () => (client ? (data, name, mimeType) => client.uploadFile(data, name, mimeType) : null),
    [client],
  );
  const onReplyUploadFailed = useCallback(
    (name: string) => pushToast({ tone: "danger", title: "Upload failed", description: name }),
    [pushToast],
  );
  const replyAttachments = useComposerFiles(uploadReplyFile, onReplyUploadFailed);
  const replyFiles = replyAttachments.files;
  const voiceSupported = useWorkspace((s) => s.state?.voice !== false);
  const [sendingReply, setSendingReply] = useState(false);
  const [submittingDecision, setSubmittingDecision] = useState(false);
  const briefSectionRef = useRef<HTMLDivElement | null>(null);
  const lastLiveUpdatedRef = useRef<string | null>(null);
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const canvasScrollRef = useRef<HTMLDivElement | null>(null);
  const galleryRef = useRef<HTMLDivElement | null>(null);
  // The result round the gallery shows (none: the latest); a round in the conversation picks it.
  const [galleryRound, setGalleryRound] = useState<number | null>(null);
  useEffect(() => setGalleryRound(null), [taskId]);
  const [wide, setWide] = useState(false);

  const refreshTaskAndSessions = useCallback(() => {
    if (!client) return;
    client
      .getTask(taskId)
      .then((fresh) => setFetchedPage(fresh))
      .catch(() => undefined);
    if (typeof client.listSessions === "function") {
      client
        .listSessions({ task: taskId })
        .then((list) => setFetchedSessions(Array.isArray(list) ? list : []))
        .catch(() => undefined);
    }
  }, [client, taskId]);

  useEffect(() => {
    setRenaming(false);
    setEditingBody(false);
    setConfirmStop(false);
    setLoadError(null);
    setFetchedSessions([]);
    setReplyTo(null);
    setLocalThreadMsgs([]);
    setNodeContextSeed({});
    if (!client) {
      setFetchedPage(null);
      return undefined;
    }
    const ctrl = new AbortController();
    setLoading(true);
    client
      .getTask(taskId, ctrl.signal)
      .then((page) => {
        if (!ctrl.signal.aborted) {
          setFetchedPage(page);
          setLoading(false);
        }
      })
      .catch((err: unknown) => {
        if (!ctrl.signal.aborted) {
          // A task that isn't there (a mention of a number that was never a task) is "not found", not a failure.
          if (err instanceof ApiError && err.status === 404) setFetchedPage(null);
          else setLoadError(err instanceof Error ? err.message : "Could not load task");
          setLoading(false);
        }
      });
    if (typeof client.listSessions === "function") {
      client
        .listSessions({ task: taskId })
        .then((list) => {
          if (!ctrl.signal.aborted) setFetchedSessions(Array.isArray(list) ? list : []);
        })
        .catch(() => undefined);
    }
    return () => ctrl.abort();
  }, [client, taskId]);

  useEffect(() => {
    if (!client || !taskLive?.updatedAt) return undefined;
    if (lastLiveUpdatedRef.current === taskLive.updatedAt) return undefined;
    lastLiveUpdatedRef.current = taskLive.updatedAt;
    const timer = setTimeout(refreshTaskAndSessions, 300);
    return () => clearTimeout(timer);
  }, [client, refreshTaskAndSessions, taskLive?.updatedAt]);

  useEffect(() => {
    if (prevConnVersionRef.current !== connectionsVersion) {
      prevConnVersionRef.current = connectionsVersion;
      if (client) refreshTaskAndSessions();
    }
  }, [client, connectionsVersion, refreshTaskAndSessions]);

  const previewFallback = useMemo(
    () =>
      resolvePreviewTaskPage(
        taskId,
        isPreview ? [...storeIssues, ...PREVIEW_ISSUES] : storeIssues,
        isPreview && storeSessions.length <= 1 ? PREVIEW_SESSIONS : storeSessions,
      ),
    [isPreview, storeIssues, storeSessions, taskId],
  );

  const rawTask: TaskPage | null = fetchedPage ?? previewFallback;
  const task: TaskPage | null = rawTask ? applyTaskLiveOverlay(rawTask, taskLive) : null;

  const mergedConnections = useMemo(() => {
    const byId = new Map<string, ConnectionView>();
    for (const c of connectionsCache) byId.set(c.id, c);
    for (const c of Object.values(fetchedConnections)) byId.set(c.id, c);
    return [...byId.values()];
  }, [connectionsCache, fetchedConnections]);

  const blockedConnections = useMemo(() => collectBlockedConnections(task, mergedConnections), [mergedConnections, task]);

  const missingBlockerIdsKey = useMemo(
    () =>
      blockedConnections
        .filter((bc) => !bc.connection)
        .map((bc) => bc.connectionId)
        .sort()
        .join(","),
    [blockedConnections],
  );

  useEffect(() => {
    if (!client || isPreview || !missingBlockerIdsKey) return undefined;
    const ids = missingBlockerIdsKey.split(",").filter(Boolean);
    const ctrl = new AbortController();
    for (const connId of ids) {
      client
        .getConnection(connId, ctrl.signal)
        .then((conn) => {
          if (!ctrl.signal.aborted) {
            setFetchedConnections((prev) => ({ ...prev, [conn.id]: conn }));
          }
        })
        .catch(() => undefined);
    }
    return () => ctrl.abort();
  }, [client, isPreview, missingBlockerIdsKey]);

  const linkedSessions = useMemo(() => {
    const candidates: RunnerSession[] = [
      ...fetchedSessions,
      ...(task?.sessions ?? []),
      ...storeSessions.filter((s) => s.tasks.includes(taskId)),
      ...storeMySessions.filter((s) => s.tasks.includes(taskId)),
      ...(isPreview ? PREVIEW_SESSIONS.filter((s) => s.tasks.includes(taskId)) : []),
    ];
    const byId = new Map<string, RunnerSession>();
    for (const s of candidates) {
      if (!byId.has(s.id)) byId.set(s.id, s);
    }
    const stubSession = (sid: string, running: boolean, title?: string | null, place?: string | null, since?: string | null) => {
      if (byId.has(sid)) return;
      byId.set(sid, {
        id: sid,
        machine: place ?? "hut",
        place: place ?? "Workstation",
        title: title ?? sid,
        project: task?.project ?? "Workspace",
        status: running ? "running" : "idle",
        updatedAt: task?.updated ?? new Date().toISOString(),
        doing: null,
        account: null,
        accountName: null,
        cwd: null,
        branch: null,
        ask: null,
        last: null,
        statusLine: null,
        since: since ?? null,
        direct: false,
        model: null,
        effort: null,
        question: null,
        tasks: [taskId],
        room: task?.threadRoom ?? task?.thread?.room ?? 0,
      });
    };
    if (task?.live?.run?.session) {
      stubSession(
        task.live.run.session,
        task.live.state === "running",
        task.live.run.title ?? undefined,
        task.live.run.place ?? task.live.run.machine ?? undefined,
        task.live.since,
      );
    }
    for (const run of task?.runs ?? []) {
      if (run.session) {
        stubSession(run.session, run.status === "running", run.title, run.machine, run.started);
      }
    }
    return [...byId.values()];
  }, [fetchedSessions, isPreview, storeMySessions, storeSessions, task, taskId]);

  // Every task has its own Scope (`threadRoom`): its chat posts there like any Channel. Older servers may not send one.
  const threadRoomId = task ? (task.threadRoom ?? task.thread?.room ?? null) : null;
  const currentTaskId = task?.id ?? null;
  const taskSpaceId = task?.spaceId ?? activeSpaceId;

  useEffect(() => {
    if (!client || isPreview || currentTaskId === null) {
      setComputePreview(null);
      setFailoverEvents([]);
      return undefined;
    }
    const ctrl = new AbortController();
    client
      .previewCompute({ spaceId: taskSpaceId, actor: { kind: "task_worker", profile: "coding", taskId: currentTaskId } }, ctrl.signal)
      .then((res) => {
        if (!ctrl.signal.aborted && res?.selected && res?.directive) setComputePreview(res);
      })
      .catch(() => {
        if (!ctrl.signal.aborted) setComputePreview(null);
      });
    client
      .getFailoverHistory({ ...(threadRoomId !== null ? { room: threadRoomId } : {}), limit: 5 }, ctrl.signal)
      .then((page) => {
        if (!ctrl.signal.aborted && Array.isArray(page?.events)) setFailoverEvents(page.events);
      })
      .catch(() => {
        if (!ctrl.signal.aborted) setFailoverEvents([]);
      });
    return () => ctrl.abort();
  }, [client, currentTaskId, isPreview, taskSpaceId, threadRoomId]);

  // A run picked with its Reply takes the next message; everything else goes into the task's Scope.
  const replyRun = replyTo ? (linkedSessions.find((s) => s.id === replyTo) ?? null) : null;

  const patchLocalTask = (patch: Partial<TaskPage>) => {
    setFetchedPage((prev) => {
      const base = prev ?? task;
      return base ? { ...base, ...patch } : null;
    });
  };

  const clearLive = (): Partial<TaskPage> => (task?.live ? { live: { ...task.live, state: "idle", run: null, doing: null } } : {});

  const handleToggleDone = async () => {
    if (!task) return;
    const nextDone = task.status !== "done";
    patchLocalTask({
      status: nextDone ? "done" : "todo",
      section: nextDone ? "done" : "not_started",
      ...(nextDone ? clearLive() : {}),
    });
    // Done takes its tab off the room's strip (and closes a split on it); reopened, it may come back.
    if (nextDone) finishStripTask(task.id, (open) => store.getState().setSidebarOpen(open));
    else reopenStripTask(task.id);
    try {
      if (client) {
        await client.applySettings({ todoDone: task.id, done: nextDone });
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "success", title: nextDone ? "Task completed" : "Task reopened", description: task.key });
    } catch (err: unknown) {
      pushToast({ tone: "danger", title: "Update failed", description: err instanceof Error ? err.message : "Error" });
    }
  };

  const handlePark = async () => {
    if (!task) return;
    const until = new Date(Date.now() + 3 * 86_400_000).toISOString();
    patchLocalTask({ status: "waiting", section: "idle", ...clearLive() });
    try {
      if (client) {
        await client.applySettings({ todoPark: task.id, until });
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "info", title: "Parked for 3 days", description: task.key });
    } catch (err: unknown) {
      pushToast({ tone: "danger", title: "Could not park task", description: err instanceof Error ? err.message : "Error" });
    }
  };

  const handleArchive = async () => {
    if (!task) return;
    patchLocalTask({ section: "archived", ...clearLive() });
    try {
      if (client) {
        await client.applySettings({ taskArchive: task.id });
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "info", title: "Task archived", description: task.key });
    } catch (err: unknown) {
      pushToast({ tone: "danger", title: "Could not archive task", description: err instanceof Error ? err.message : "Error" });
    }
  };

  // Task keyboard shortcuts (`Cmd/Ctrl+D`, `Cmd/Ctrl+L`, `Ctrl+Cmd+A` / `Ctrl+Alt+A`).
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (isEditableTarget(e.target)) return;
      const mod = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
      const lower = e.key.toLowerCase();
      if (mod && !e.shiftKey && lower === "d") {
        e.preventDefault();
        fireAndForget(handleToggleDone());
      } else if (mod && !e.shiftKey && lower === "l") {
        e.preventDefault();
        fireAndForget(handlePark());
      } else if ((isMac ? e.ctrlKey && e.metaKey : e.ctrlKey && e.altKey) && lower === "a") {
        e.preventDefault();
        fireAndForget(handleArchive());
      }
    };
    const onMenuTaskShortcut = (e: Event) => {
      const detail = (e as CustomEvent<{ kind?: string }>).detail;
      if (detail?.kind === "taskMainAction") fireAndForget(handleToggleDone());
      else if (detail?.kind === "taskNotNow") fireAndForget(handlePark());
      else if (detail?.kind === "taskArchive") fireAndForget(handleArchive());
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("opensecond:task-shortcut", onMenuTaskShortcut);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("opensecond:task-shortcut", onMenuTaskShortcut);
    };
  });

  const hasTask = task !== null;
  useLayoutEffect(() => {
    const el = bodyRef.current;
    if (!el) return undefined;
    const measure = () => setWide(el.getBoundingClientRect().width >= SPLIT_MIN_WIDTH);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [hasTask]);

  if (!task) {
    return (
      <div className="flex min-h-0 flex-1 items-center justify-center bg-[var(--eh-bg)] p-8">
        <EmptyState
          title={loading ? "Loading task…" : loadError ? "Could not load task" : `Task #${taskId} not found`}
          description={loadError ?? "Select another task from Tasks or return to the previous page."}
          action={
            <Button size="sm" variant="secondary" onClick={() => store.getState().goBack()}>
              Back
            </Button>
          }
        />
      </div>
    );
  }

  // One honest state for the whole page: never "Starting…" or a Stop button beside a finished plan.
  const status = threadState(task);
  const isLiveRunning = status.state === "running";
  const activityLine = isLiveRunning ? getTaskLiveActivityLine(task) : null;
  const idleDiagnostic =
    status.state === "failed" || (status.state === "ready" && !status.complete) ? deriveTaskIdleDiagnostic(task, emberName) : null;
  const steps = journeySteps(task.fullPlan?.steps);
  const stepTitle =
    task.plan?.current?.title ??
    task.fullPlan?.summary.current?.title ??
    steps[status.planDone]?.title ??
    (activityLine && !/^starting\b/i.test(activityLine) ? activityLine : null);
  const dialogueMoments = (task.history ?? []).filter((m) => !isTraceMoment(m));
  const traceMoments = (task.history ?? []).filter((m) => isTraceMoment(m));
  // The result: the assistant's latest word, from the thread or the task's own record.
  const latestMoment = [...dialogueMoments].reverse().find((m) => m.who !== "owner") ?? null;
  const resultText = latestReply?.text ?? latestMoment?.text ?? task.last ?? null;
  const resultAt = latestReply?.at ?? latestMoment?.at ?? null;
  const outputs = splitOutputs(task.artifacts);
  const rounds = groupResultRounds(outputs.media);
  const latestRound = rounds.at(-1);
  // A task that published rounds of screens asks you to keep the latest or ask for changes.
  const roundsAsk = rounds.length > 1 && (!task.decision || task.decision.kind === "do");
  const focusRound = (n: number) => {
    setGalleryRound(n === rounds[rounds.length - 1]?.n ? null : n);
    const el = galleryRef.current;
    if (el && typeof el.scrollIntoView === "function") el.scrollIntoView({ block: "start", behavior: "smooth" });
  };
  // Outputs first, in every state: the summary shows whenever there are words to show, or the work is over.
  // While a run streams into the thread, its latest reply is already in the conversation below.
  const showSummary = isLiveRunning || Boolean(resultText) || status.state === "ready" || status.state === "done";
  const shownDialogue = showSummary && !latestReply && latestMoment ? dialogueMoments.filter((m) => m !== latestMoment) : dialogueMoments;
  const otherRuns = (task.runs ?? []).filter((r) => !r.session);
  const activityCount = traceMoments.length + outputs.logs.length + otherRuns.length;
  const modLabel = isMac ? "⌘" : "Ctrl+";

  const handleSaveRename = async () => {
    const next = titleDraft.trim();
    if (!next || next === task.title) {
      setRenaming(false);
      return;
    }
    patchLocalTask({ title: next });
    setRenaming(false);
    if (client) {
      await client.renameTask(task.id, next).catch(() => undefined);
    }
    pushToast({ tone: "success", title: "Title updated", description: task.key });
  };

  const handleSaveBody = async () => {
    patchLocalTask({ body: bodyDraft });
    setEditingBody(false);
    if (client) {
      await client.applySettings({ taskSet: { id: task.id, body: bodyDraft } }).catch(() => undefined);
      const fresh = await client.getTask(task.id).catch(() => null);
      if (fresh) setFetchedPage(fresh);
      await store.getState().refreshRoomState();
    }
    pushToast({ tone: "success", title: "Brief saved" });
  };

  const handleTaskSet = async (patch: {
    size?: string | null;
    deadline?: string | null;
    decideBy?: string | null;
    project?: number;
    ultra?: boolean;
    owner?: Author;
  }) => {
    const projectObj = patch.project !== undefined ? storeProjects.find((p) => p.id === patch.project) : undefined;
    patchLocalTask({
      ...(patch.size !== undefined ? { size: patch.size } : {}),
      ...(patch.deadline !== undefined ? { deadline: patch.deadline } : {}),
      ...(patch.decideBy !== undefined ? { decideBy: patch.decideBy } : {}),
      ...(patch.ultra !== undefined ? { ultra: patch.ultra } : {}),
      ...(patch.owner !== undefined ? { owner: patch.owner } : {}),
      ...(patch.project !== undefined ? { pid: patch.project, project: projectObj?.name ?? task.project } : {}),
    });
    if (client) {
      await client.applySettings({ taskSet: { id: task.id, ...patch } }).catch(() => undefined);
      const fresh = await client.getTask(task.id).catch(() => null);
      if (fresh) setFetchedPage(fresh);
      await store.getState().refreshRoomState();
    }
  };

  const handleOwnershipChange = async (nextSpaceId: number, nextChannelId: number | null) => {
    patchLocalTask({ spaceId: nextSpaceId, channelId: nextChannelId });
    if (client) {
      try {
        await client.patchTask(task.id, { spaceId: nextSpaceId, channelId: nextChannelId });
        const fresh = await client.getTask(task.id).catch(() => null);
        if (fresh) setFetchedPage(fresh);
        await store.getState().refreshRoomState();
        pushToast({ tone: "success", title: "Task ownership updated", description: task.key });
      } catch (err: unknown) {
        pushToast({
          tone: "danger",
          title: "Could not move task",
          description: err instanceof Error ? err.message : "Server refused the update.",
        });
      }
    }
  };

  const handleResumeConnection = async (connectionId: string, conn?: ConnectionView) => {
    if (!client) {
      store.getState().navigate({ kind: "connections" });
      return;
    }
    setResumingConnId(connectionId);
    try {
      if (conn?.state === "paused") {
        await client.patchConnection(connectionId, { paused: false });
        await store.getState().refreshConnections();
        refreshTaskAndSessions();
        pushToast({
          tone: "success",
          title: `Resumed ${conn.label}`,
          description: "Blocked steps will carry on automatically.",
        });
      } else {
        const flow = await client.reauthConnection(connectionId);
        onOpenExternal(flow.authorizeUrl);
        pushToast({
          tone: "info",
          title: `Sign in to ${conn?.label ?? connectionId}`,
          description: "Blocked steps resume automatically once signed in.",
        });
      }
    } catch (err: unknown) {
      pushToast({
        tone: "danger",
        title: "Could not resume connection",
        description: err instanceof Error ? err.message : "Open Connections to finish reconnecting.",
      });
      store.getState().navigate({ kind: "connections" });
    } finally {
      setResumingConnId(null);
    }
  };

  const handleStartWorker = async () => {
    if (task.owner !== "assistant") return;
    patchLocalTask({
      status: "working",
      section: "running",
      live: { ...(task.live ?? { alarm: false }), state: "running", doing: "Starting worker…", idle: null },
    });
    try {
      if (client) {
        await client.applySettings({ taskStart: task.id });
        const fresh = await client.getTask(task.id).catch(() => null);
        if (fresh) setFetchedPage(fresh);
        await store.getState().refreshRoomState();
      }
      pushToast({ tone: "success", title: "Worker started", description: task.key });
    } catch (err: unknown) {
      if (client) {
        const fresh = await client.getTask(task.id).catch(() => null);
        if (fresh) setFetchedPage(fresh);
      }
      pushToast({
        tone: "danger",
        title: "Could not start worker",
        description: err instanceof Error ? err.message : "Worker could not start.",
      });
    }
  };

  const handleIdleAction = (actionKind: TaskIdleActionKind) => {
    switch (actionKind) {
      case "add_brief":
        setBodyDraft(task.body ?? "");
        setEditingBody(true);
        briefSectionRef.current?.scrollIntoView?.({ behavior: "smooth", block: "center" });
        break;
      case "start_now":
        fireAndForget(handleStartWorker());
        break;
      case "open_setup":
        store.getState().navigate({ kind: "onboarding" });
        break;
      case "check_claude":
        store.getState().navigate({ kind: "settings", pane: "credentials" });
        break;
      case "open_huts":
        store.getState().navigate({ kind: "machines" });
        break;
      case "open_agents":
        store.getState().navigate({ kind: "settings", pane: "agents" });
        break;
    }
  };

  const handleStopWorker = async () => {
    setConfirmStop(false);
    patchLocalTask({ status: "waiting", section: "idle", ...clearLive() });
    if (client) {
      await client.applySettings({ taskStop: task.id }).catch(() => undefined);
    }
    pushToast({ tone: "info", title: "Stopped active worker", description: task.key });
  };

  const handleSubmitDecision = async (choice: string) => {
    setSubmittingDecision(true);
    try {
      if (client) {
        await client.applySettings({ taskDecide: task.id, choice });
        const fresh = await client.getTask(task.id).catch(() => null);
        if (fresh) setFetchedPage(fresh);
      } else {
        patchLocalTask({
          status: "working",
          section: "running",
          decision: null,
          history: [...(task.history ?? []), { at: new Date().toISOString(), who: "owner", text: `Decided: ${choice}` }],
        });
      }
      pushToast({ tone: "success", title: "Decision sent", description: task.key });
    } catch (err: unknown) {
      pushToast({ tone: "danger", title: "Failed to decide", description: err instanceof Error ? err.message : "Error" });
    } finally {
      setSubmittingDecision(false);
    }
  };

  const handleMarkXPosted = async (artifactId: number, optionIndex: number) => {
    if (client) {
      await client.applySettings({ xPosted: artifactId, option: optionIndex });
      const fresh = await client.getTask(task.id).catch(() => null);
      if (fresh) setFetchedPage(fresh);
      await store.getState().refreshRoomState();
      return;
    }
    patchLocalTask({
      artifacts: (task.artifacts ?? []).map((art) =>
        art.id === artifactId && art.x
          ? {
              ...art,
              x: {
                ...art.x,
                posted: {
                  option: optionIndex,
                  text: art.x.replies[optionIndex]?.text ?? "",
                  at: new Date().toISOString(),
                },
              },
            }
          : art,
      ),
    });
  };

  // Follow the conversation to its end: at once after a send, and while it streams if the person is already near the end.
  const scrollToEnd = (force: boolean) => {
    const el = canvasScrollRef.current;
    if (!el) return;
    const near = el.scrollHeight - el.scrollTop - el.clientHeight < 240;
    if (!force && !near) return;
    if (typeof el.scrollTo === "function") el.scrollTo({ top: el.scrollHeight, behavior: force ? "smooth" : "auto" });
    else el.scrollTop = el.scrollHeight;
  };

  /**
   * One way to talk to a task, the same as a Channel: the words show at once as the person's bubble, then go into the
   * task's Scope, whose turn streams back live into the conversation. A run picked with its Reply gets them instead (the
   * bubble stays). A server without task Scopes takes them as a task message.
   */
  const handleSendReply = async () => {
    const text = replyText.trim();
    if (!text && replyFiles.length === 0) return;
    const files = [...replyFiles];
    const at = new Date().toISOString();
    const localId = -Date.now();
    setLocalThreadMsgs((prev) => [
      ...prev,
      { id: localId, mine: true, text, time: "Now", at, files: files.length > 0 ? files : undefined },
    ]);
    setReplyText("");
    replyAttachments.clear();
    requestAnimationFrame(() => scrollToEnd(true));
    if (!client) return;
    setSendingReply(true);
    try {
      if (replyRun) {
        await client.sendToSession(replyRun.id, text, files);
      } else if (threadRoomId !== null) {
        const reply = await client.postTalk({ room: threadRoomId, text, files });
        // The server's own id: its copy on the live stream then replaces this bubble instead of doubling it.
        const serverId = reply?.id;
        if (typeof serverId === "number") {
          setLocalThreadMsgs((prev) => prev.map((m) => (m.id === localId ? { ...m, id: serverId } : m)));
        }
      } else {
        await client.messageTask(task.id, { text, files });
      }
    } catch (err: unknown) {
      // Not sent: take the bubble back and give the words back to the composer.
      setLocalThreadMsgs((prev) => prev.filter((m) => m.id !== localId));
      setReplyText(text);
      pushToast({ tone: "danger", title: "Could not send", description: err instanceof Error ? err.message : "Error" });
    } finally {
      setSendingReply(false);
    }
  };

  const briefBlock = (
    <div ref={briefSectionRef} data-testid="task-thread-brief" className="flex flex-col gap-1">
      <div className="flex items-center justify-end gap-2">
        {!editingBody && (
          <Button
            size="sm"
            variant="ghost"
            iconLeft={<Icon name="edit" className="h-3 w-3" aria-hidden="true" />}
            onClick={() => {
              setBodyDraft(task.body ?? "");
              setEditingBody(true);
            }}
          >
            Edit
          </Button>
        )}
      </div>
      {editingBody ? (
        <div className="flex flex-col gap-2.5">
          <Textarea
            aria-label="Task brief"
            value={bodyDraft}
            onChange={(e) => setBodyDraft(e.target.value)}
            rows={5}
            maxRows={12}
            autoFocus
          />
          <div className="flex justify-end gap-2">
            <Button size="sm" variant="ghost" onClick={() => setEditingBody(false)}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" onClick={() => fireAndForget(handleSaveBody())}>
              Save brief
            </Button>
          </div>
        </div>
      ) : task.body ? (
        <Markdown source={task.body} onOpenLink={onOpenExternal} />
      ) : (
        <p className="text-caption text-[var(--eh-text-faint)]">No brief written yet.</p>
      )}
    </div>
  );

  // A file, link or pull request in the thread; an X reply set keeps its own card unless the decision above shows it.
  const renderArtifact = (art: TaskArtifact) => {
    if (art.x && !(task.decision && task.status === "waiting")) {
      return <XReplyCard artifact={art} compact={false} onOpenExternal={onOpenExternal} onMarkPosted={handleMarkXPosted} />;
    }
    const isWeb = /^https?:\/\//i.test(art.url) && !art.url.includes("/uploads/");
    const isPr = isWeb && /\/pull\/\d+/.test(art.url);
    return (
      <button
        type="button"
        data-testid={`task-thread-artifact-${art.id}`}
        disabled={!art.url}
        onClick={() =>
          isWeb
            ? onOpenExternal(art.url)
            : store.getState().openFileViewer({ name: art.name, url: art.url, kind: "file", path: art.url }, "modal")
        }
        className="flex w-full items-start gap-2.5 rounded-[10px] border border-[var(--eh-border-subtle)] px-3 py-2 text-left transition-colors hover:bg-[var(--eh-hover)]"
      >
        <Icon name={isPr ? "git-branch" : "file-code"} className="mt-0.5 h-4 w-4 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
        <span className="min-w-0 flex-1">
          <span className="block truncate text-list font-medium text-[var(--eh-text)]">{art.name}</span>
          {art.caption && <span className="block text-caption text-[var(--eh-text-muted)]">{art.caption}</span>}
        </span>
        <span className="shrink-0 text-micro text-[var(--eh-text-faint)]">{formatRelativeTime(art.at)}</span>
      </button>
    );
  };

  // The one action the state calls for (Stop, while running, is drawn on its own with a confirm).
  // A decision is answered in the rail, so a waiting task with one has no header action of its own.
  const primary: { label: string; icon: IconName; variant: "primary" | "secondary"; shortcut?: string; run: () => void } | null =
    status.state === "waiting" && task.decision
      ? null
      : status.state === "failed"
        ? { label: "Run again", icon: "refresh", variant: "primary", run: () => fireAndForget(handleStartWorker()) }
        : {
            label: status.state === "done" ? "Reopen" : "Mark done",
            icon: status.state === "done" ? "play" : "check-circle",
            variant: status.state === "done" ? "secondary" : "primary",
            shortcut: `${modLabel}D`,
            run: () => fireAndForget(handleToggleDone()),
          };
  const openArtifact = (art: TaskArtifact) => {
    const isWeb = /^https?:\/\//i.test(art.url) && !art.url.includes("/uploads/");
    if (isWeb) onOpenExternal(art.url);
    else store.getState().openFileViewer({ name: art.name, url: art.url, kind: "file", path: art.url }, "modal");
  };

  // Personal tasks live in Tasks; the assistant's threads live in their Room, so Back goes where the work lives.
  const isPersonal = task.owner === "owner";
  const backRoomId = isPersonal ? null : (task.thread?.parent ?? agentTaskRoomId(task, storeRooms, storeTaskThreads));
  const backLabel = isPersonal
    ? (task.project ?? "Tasks")
    : ((task.thread?.parent === backRoomId ? task.thread?.parentName : null) ??
      storeRooms.find((r) => r.id === backRoomId)?.name ??
      emberName);
  const goBackToHome = () => {
    if (backRoomId == null) store.getState().navigate({ kind: "tasks" });
    else store.getState().selectRoom(backRoomId);
  };
  const allCrumbs = taskBreadcrumb(task, storeIssues, storeRooms, emberName);
  // The back link already names the home, so the trail starts at the parent task.
  const crumbs = allCrumbs.slice(1);
  const openCrumb = (idx: number) => {
    const crumb = crumbs[idx];
    if (!crumb) return;
    if (crumb.task != null) store.getState().navigate({ kind: "task", taskId: crumb.task });
    else if (crumb.room != null && task.thread?.anchor && task.thread.parent === crumb.room)
      fireAndForget(store.getState().jumpToMessage(crumb.room, task.thread.anchor));
    else if (crumb.room != null) store.getState().selectRoom(crumb.room);
  };

  const metaBits = [
    task.project && task.project !== backLabel ? task.project : null,
    task.decision?.asked
      ? `Asked ${formatRelativeTime(task.decision.asked)}`
      : isLiveRunning && (task.live?.since ?? task.live?.run?.started)
        ? `Started ${formatRelativeTime(task.live?.since ?? task.live?.run?.started)}`
        : status.state === "done"
          ? `Finished ${clockWhen(task.doneAt ?? task.updated)}${tookLabel(task.history?.[0]?.at, task.doneAt)}`
          : roundsAsk
            ? `Round ${latestRound!.n} published ${clockWhen(latestRound!.at)} · ${rounds.length} rounds`
            : `Updated ${formatRelativeTime(task.updated)}`,
    task.decideBy ? `Decide by ${shortDay(task.decideBy)}` : task.deadline ? `Due ${shortDay(task.deadline)}` : null,
  ].filter((b): b is string => Boolean(b));

  const titleBlock = renaming ? (
    <div className="flex items-center gap-2">
      <Input
        value={titleDraft}
        onChange={(e) => setTitleDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") fireAndForget(handleSaveRename());
          if (e.key === "Escape") setRenaming(false);
        }}
        autoFocus
      />
      <Button
        size="sm"
        variant="primary"
        onClick={() => fireAndForget(handleSaveRename())}
        iconLeft={<Icon name="check" className="h-3.5 w-3.5" />}
      >
        Save
      </Button>
      <Button size="sm" variant="ghost" onClick={() => setRenaming(false)} iconLeft={<Icon name="x" className="h-3.5 w-3.5" />} />
    </div>
  ) : (
    <h1>
      <button
        type="button"
        data-testid="task-title"
        onClick={() => {
          setTitleDraft(task.title);
          setRenaming(true);
        }}
        className="group/title inline-flex max-w-[760px] items-center gap-2 text-left text-screen-title leading-[1.25] font-semibold tracking-[-0.02em] text-[var(--eh-text)] hover:text-[var(--eh-text)] focus-visible:outline-none focus-visible:underline"
      >
        <span>{task.title}</span>
        <Icon
          name="edit"
          className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)] opacity-0 transition-opacity group-hover/title:opacity-100"
          aria-hidden="true"
        />
      </button>
    </h1>
  );

  // The output canvas: what the task produced, first, in every state.
  const taskSpaceName =
    spaces.find((s) => s.id === (task.spaceId ?? 1))?.name ?? ((task.spaceId ?? 1) === 1 ? "Personal" : `Space ${task.spaceId}`);
  const taskChannel = task.channelId != null ? (storeRooms.find((r) => r.id === task.channelId) ?? null) : null;
  const scopedChannelOptions = storeRooms.filter((r) => !r.task && r.status !== "archived" && (r.space ?? 1) === (task.spaceId ?? 1));
  const latestFailover = failoverEvents[0] ?? null;
  const showHandoffBadge = Boolean(computePreview?.requiresCrossEngineHandoff || computePreview?.directive?.handoff || latestFailover);

  const canvas = (
    <>
      {blockedConnections.length > 0 && (
        <Card data-testid="task-connection-blocker">
          <CardBody className="flex flex-col gap-3 p-4">
            {blockedConnections.map((bc) => {
              const conn = bc.connection;
              const isPaused = conn?.state === "paused";
              const label = conn?.label ?? bc.connectionId;
              return (
                <div key={bc.connectionId} className="flex flex-wrap items-start justify-between gap-3">
                  <div className="flex min-w-0 flex-1 items-start gap-2.5">
                    <Icon name="plug-zap" className="mt-0.5 h-4 w-4 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-list font-semibold text-[var(--eh-text)]">Paused on {label}</span>
                        <Badge tone={conn?.state === "needs_you" ? "warn" : "neutral"}>{connectionOutageLabel(conn)}</Badge>
                      </div>
                      {bc.steps.length > 0 && (
                        <p className="mt-0.5 text-caption text-[var(--eh-text-muted)]">
                          Waiting steps: {bc.steps.map((s) => s.title).join(", ")}
                        </p>
                      )}
                      {bc.note && <p className="mt-0.5 text-caption text-[var(--eh-text-faint)]">{bc.note}</p>}
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <Button
                      size="sm"
                      variant="primary"
                      data-testid={isPaused ? `task-resume-connection-${bc.connectionId}` : `task-reauth-connection-${bc.connectionId}`}
                      loading={resumingConnId === bc.connectionId}
                      onClick={() => fireAndForget(handleResumeConnection(bc.connectionId, conn))}
                    >
                      {isPaused ? "Resume connection" : "Sign in & resume"}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => store.getState().navigate({ kind: "connections" })}>
                      Open Connections
                    </Button>
                  </div>
                </div>
              );
            })}
          </CardBody>
        </Card>
      )}

      {idleDiagnostic && (
        <Card data-testid="task-idle-diagnostic">
          <CardBody className="flex flex-wrap items-center justify-between gap-3 p-4">
            <div className="flex min-w-0 flex-1 items-start gap-2.5">
              <Icon
                name={
                  idleDiagnostic.code === "no_brief" || idleDiagnostic.code === "no_agent" || idleDiagnostic.code === "provider_not_ready"
                    ? "alert-triangle"
                    : "info"
                }
                className="mt-0.5 h-4 w-4 shrink-0 text-[var(--eh-warn)]"
                aria-hidden="true"
              />
              <div className="min-w-0">
                <div className="text-list font-semibold text-[var(--eh-text)]">{idleDiagnostic.title}</div>
                <p className="mt-0.5 text-caption text-[var(--eh-text-muted)]">{idleDiagnostic.message}</p>
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              {(idleDiagnostic.code === "no_agent" || idleDiagnostic.code === "provider_not_ready") && (
                <Button size="sm" variant="secondary" onClick={() => handleIdleAction("check_claude")}>
                  Check Claude
                </Button>
              )}
              {idleDiagnostic.actionLabel && idleDiagnostic.actionKind && (
                <Button size="sm" variant="primary" onClick={() => handleIdleAction(idleDiagnostic.actionKind!)}>
                  {idleDiagnostic.actionLabel}
                </Button>
              )}
            </div>
          </CardBody>
        </Card>
      )}

      {showSummary && (
        <OutputSummary
          status={status}
          emberName={emberName}
          text={isLiveRunning && latestReply ? null : resultText}
          at={resultAt}
          live={
            isLiveRunning
              ? [stepTitle, status.planTotal ? `step ${stepOf(status)} of ${status.planTotal}` : null].filter(Boolean).join(" · ")
              : null
          }
          onOpenExternal={onOpenExternal}
        />
      )}

      {outputs.preview && <HtmlPreviewCard artifact={outputs.preview} onOpen={() => openArtifact(outputs.preview!)} />}

      <div ref={galleryRef} className="scroll-mt-4">
        <MediaGallery
          items={outputs.media}
          rounds={rounds}
          logCount={outputs.logs.length}
          onOpen={openArtifact}
          round={galleryRound}
          onRoundChange={setGalleryRound}
        />
      </div>

      <OutputFiles
        files={outputs.files}
        logCount={outputs.media.length > 0 ? 0 : outputs.logs.length}
        onOpen={openArtifact}
        onCopied={(name) => pushToast({ tone: "success", title: "Copied", description: name })}
      />

      {outputs.x.map((art) => (
        <XReplyCard key={art.id} artifact={art} compact={false} onOpenExternal={onOpenExternal} onMarkPosted={handleMarkXPosted} />
      ))}

      {task.findings && task.findings.length > 0 && (
        <Section title="Findings" count={task.findings.length} collapsible defaultExpanded>
          <div className="overflow-x-auto rounded-[12px] border border-[var(--eh-border)]">
            <table className="w-full border-collapse text-left text-caption">
              <thead className="bg-[var(--eh-surface-raised)] text-caption font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-muted)]">
                <tr>
                  <th className="border-b border-[var(--eh-border)] px-3.5 py-2">Finding</th>
                  <th className="border-b border-[var(--eh-border)] px-3.5 py-2">Status</th>
                  <th className="border-b border-[var(--eh-border)] px-3.5 py-2">Fix</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--eh-border-subtle)] bg-[var(--eh-bg)]">
                {task.findings.map((finding) => (
                  <tr key={finding.id} className="hover:bg-[var(--eh-hover)]/45">
                    <td className="px-3.5 py-2.5">
                      <span className="mr-2 font-mono text-micro text-[var(--eh-text-faint)]">{finding.key}</span>
                      <span className="font-medium text-[var(--eh-text)]">{finding.title}</span>
                    </td>
                    <td className="px-3.5 py-2.5">
                      <Badge tone={landedTone(finding.landed)}>{finding.landed ?? finding.status}</Badge>
                    </td>
                    <td className="px-3.5 py-2.5">
                      {finding.fixedBy ? (
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() => store.getState().navigate({ kind: "task", taskId: finding.fixedBy! })}
                          iconRight={<Icon name="arrow-up-right" className="h-3 w-3" aria-hidden="true" />}
                        >
                          #{finding.fixedBy}
                        </Button>
                      ) : (
                        <span className="text-[var(--eh-text-faint)]">—</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Section>
      )}
    </>
  );

  // The rail, a tactile soft-surface stack: the one thing that matters now (the decision, or the live step with its
  // parallel run) in one borderless tonal surface, then the plan unboxed on the canvas, then the folds on hairlines.
  const ultraRun = task.ultraRun?.on ? task.ultraRun : null;
  const waitingNow = status.state === "waiting";
  const finishedNow = status.state === "done" || status.state === "ready";
  const showTopSurface = waitingNow || isLiveRunning || finishedNow || ultraRun !== null;
  const finishedAt = task.doneAt ?? task.updated;
  const rail = (
    <div data-testid="task-rail" className="flex flex-col gap-5">
      {showTopSurface && (
        <section
          data-testid="task-rail-surface"
          data-state={status.state}
          className="flex flex-col gap-3 rounded-[14px] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] p-5"
        >
          {waitingNow &&
            (task.decision && task.decision.kind !== "do" ? (
              <div id={`task-decision-${task.id}`}>
                <DecisionCard
                  flat
                  taskId={task.id}
                  title={task.title}
                  decideBy={task.decideBy}
                  hardBy={task.hardDeadline}
                  asked={task.decision.asked}
                  decision={task.decision}
                  artifacts={(task.artifacts ?? []).filter((a) => !a.x)}
                  submitting={submittingDecision}
                  onOpenExternal={onOpenExternal}
                  onOpenFile={(file) =>
                    store.getState().openFileViewer({ name: file.name, url: file.url, kind: "file", path: file.url }, "modal")
                  }
                  onSubmitChoice={handleSubmitDecision}
                  onMarkXPosted={handleMarkXPosted}
                />
              </div>
            ) : (
              <section data-testid="task-waiting-ask" className="flex flex-col gap-3">
                <span className="inline-flex items-center gap-2 text-caption font-semibold text-[var(--eh-text)]">
                  <span aria-hidden="true" className="h-[7px] w-[7px] rounded-full bg-[var(--eh-text)]" />
                  Needs you
                  {roundsAsk && !task.decideBy ? ` · ${clockWhen(latestRound!.at).replace(/^today /, "")}` : ""}
                  {task.decideBy ? ` · ${task.decideBy === todayIsoDay() ? "today" : `by ${shortDay(task.decideBy)}`}` : ""}
                </span>
                <p className="text-body-lg leading-[1.4] font-semibold tracking-[-0.01em] text-[var(--eh-text)]">
                  {task.action ?? task.decision?.question ?? task.plan?.blocker ?? stepTitle ?? "Your word is needed"}
                </p>
                {task.decision?.context && <p className="text-list leading-[1.55] text-[var(--eh-text-muted)]">{task.decision.context}</p>}
                {roundsAsk && !task.decision && (
                  <>
                    <p className="text-list leading-[1.55] text-[var(--eh-text-muted)]">
                      Older rounds stay in the round list above the media.
                    </p>
                    <div
                      data-testid="task-staged"
                      className="flex flex-col gap-2.5 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3.5"
                    >
                      <span className="text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
                        Already staged
                      </span>
                      <span className="flex gap-2.5 text-caption leading-[1.5] text-[var(--eh-text)]">
                        <Icon name="check" className="mt-0.5 h-[15px] w-[15px] shrink-0" aria-hidden="true" />
                        {latestRound!.frames.length} {latestRound!.frames.length === 1 ? "screen" : "screens"} ready:{" "}
                        {latestRound!.frames.map((f) => f.title).join(", ")}.
                      </span>
                    </div>
                  </>
                )}
                {(Boolean(task.decision?.brief?.length) || task.decision?.kind === "do") && (
                  <div
                    data-testid="task-staged"
                    className="flex flex-col gap-2.5 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3.5"
                  >
                    {Boolean(task.decision?.brief?.length) && (
                      <>
                        <span className="text-micro font-semibold tracking-[0.06em] text-[var(--eh-text-faint)] uppercase">
                          Already staged
                        </span>
                        {task.decision!.brief!.map((line) => (
                          <span key={line} className="flex gap-2.5 text-caption leading-[1.5] text-[var(--eh-text)]">
                            <Icon name="check" className="mt-0.5 h-[15px] w-[15px] shrink-0" aria-hidden="true" />
                            {line}
                          </span>
                        ))}
                      </>
                    )}
                    {task.decision?.kind === "do" && (
                      <span
                        className={cn(
                          "flex gap-2.5 text-caption leading-[1.5] text-[var(--eh-text-muted)]",
                          Boolean(task.decision.brief?.length) && "border-t border-[var(--eh-border-subtle)] pt-2.5",
                        )}
                      >
                        <Icon name="lock" className="mt-0.5 h-[15px] w-[15px] shrink-0" aria-hidden="true" />
                        Only you can do this step. Your assistant waits until you hand it back.
                      </span>
                    )}
                  </div>
                )}
                <div className="flex flex-wrap justify-end gap-2">
                  {roundsAsk ? (
                    <>
                      <Button
                        size="lg"
                        variant="secondary"
                        data-testid="task-ask-changes"
                        onClick={() => composerBoxRef.current?.querySelector<HTMLElement>("textarea, [contenteditable=true]")?.focus()}
                      >
                        Ask for changes
                      </Button>
                      <Button size="lg" variant="primary" data-testid="task-keep-round" onClick={() => fireAndForget(handleToggleDone())}>
                        Keep Round {latestRound!.n}
                      </Button>
                    </>
                  ) : (
                    <>
                      {isPreview && (
                        <Button
                          size="lg"
                          variant="secondary"
                          data-testid="task-block-time"
                          onClick={() =>
                            pushToast({
                              tone: "info",
                              title: "Block time",
                              description: "Putting it in your calendar comes with the server work.",
                            })
                          }
                        >
                          Block time
                        </Button>
                      )}
                      <Button size="lg" variant="secondary" data-testid="task-later" onClick={() => fireAndForget(handlePark())}>
                        Later
                      </Button>
                      <Button size="lg" variant="primary" data-testid="task-needs-done" onClick={() => fireAndForget(handleToggleDone())}>
                        Done
                      </Button>
                    </>
                  )}
                </div>
                <div className="flex justify-between text-caption text-[var(--eh-text-faint)]">
                  <span>Or reply in the conversation</span>
                  {task.decision?.asked ? (
                    <span>Asked {formatRelativeTime(task.decision.asked)}</span>
                  ) : roundsAsk ? (
                    <span>Asked {formatRelativeTime(latestRound!.at)}</span>
                  ) : null}
                </div>
              </section>
            ))}
          {finishedNow && (
            <section data-testid="task-finished-card" className="flex flex-col gap-3">
              <span className="text-caption font-semibold text-[var(--eh-text)]">
                {status.state === "done" ? `Done · ${clockWhen(finishedAt)}` : "Ready for review"}
              </span>
              <p className="text-body-lg leading-[1.4] font-semibold tracking-[-0.01em] text-[var(--eh-text)]">
                {status.state === "done" ? "Finished. Nothing left for you to do." : "Look it over, then mark it done."}
              </p>
              {status.state === "done" && (
                <p className="text-list leading-[1.55] text-[var(--eh-text-muted)]">If anything changes, I will flag it in Needs you.</p>
              )}
              <div className="flex flex-wrap justify-end gap-2">
                {status.state === "done" ? (
                  <>
                    <Button size="lg" variant="ghost" data-testid="task-primary-action" onClick={() => fireAndForget(handleToggleDone())}>
                      Reopen
                    </Button>
                    <Button size="lg" variant="secondary" data-testid="task-archive" onClick={() => fireAndForget(handleArchive())}>
                      Archive
                    </Button>
                  </>
                ) : (
                  <Button
                    size="lg"
                    variant="primary"
                    data-testid="task-primary-action"
                    shortcut={`${modLabel}D`}
                    onClick={() => fireAndForget(handleToggleDone())}
                  >
                    Mark done
                  </Button>
                )}
              </div>
              {status.state === "done" && (
                <span className="text-caption text-[var(--eh-text-faint)]">Finished {formatRelativeTime(finishedAt)}</span>
              )}
            </section>
          )}
          {isLiveRunning && (
            <LiveActivityCard
              status={status}
              stepTitle={stepTitle}
              since={task.live?.since ?? task.live?.run?.started ?? null}
              emberName={emberName}
              eta={task.plan?.eta ?? task.fullPlan?.summary.eta ?? null}
              actions={
                confirmStop ? (
                  <>
                    <span className="mr-auto self-center text-caption font-medium text-[var(--eh-text)]">Pause this run?</span>
                    <Button size="lg" variant="ghost" onClick={() => setConfirmStop(false)}>
                      Keep going
                    </Button>
                    <Button size="lg" variant="secondary" data-testid="task-stop-confirm" onClick={() => fireAndForget(handleStopWorker())}>
                      Pause
                    </Button>
                  </>
                ) : (
                  <>
                    <Button size="lg" variant="secondary" data-testid="task-primary-action" onClick={() => setConfirmStop(true)}>
                      Pause
                    </Button>
                    {isPreview && (
                      <Button
                        size="lg"
                        variant="secondary"
                        data-testid="task-take-over"
                        onClick={() =>
                          pushToast({ tone: "info", title: "Take over", description: "Taking over a live run comes with the server work." })
                        }
                      >
                        Take over
                      </Button>
                    )}
                  </>
                )
              }
            />
          )}
          {ultraRun && (
            <ParallelRun
              run={ultraRun}
              onOpenAgent={(viewer) => store.getState().navigate({ kind: "session", sessionId: viewer, transcript: true })}
            />
          )}
        </section>
      )}

      {status.planTotal > 0 && (
        <TaskPlanChecklist
          key={isLiveRunning || waitingNow ? "live" : "settled"}
          plan={task.fullPlan}
          summary={task.plan ?? task.fullPlan?.summary}
          connections={mergedConnections}
          isRunning={isLiveRunning}
          waiting={waitingNow}
          defaultOpen={isLiveRunning || waitingNow || status.state === "done"}
          onOpenExternal={onOpenExternal}
        />
      )}

      {(computePreview || latestFailover) && (
        <section
          data-testid="task-compute-status"
          className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3.5 text-caption"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="inline-flex items-center gap-1.5 font-semibold text-[var(--eh-text)]">
              <Icon name="cpu" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              Compute &amp; handoff
            </span>
            {computePreview?.directive.strictDirective && <Badge tone="neutral">Strict directive</Badge>}
          </div>
          {computePreview && (
            <div className="flex flex-wrap items-center gap-1.5 text-[var(--eh-text-muted)]">
              <span className="font-medium text-[var(--eh-text)]">
                {computePreview.selected.driver} · {computePreview.selected.model}
              </span>
              <span>on {computePreview.selected.device}</span>
              <Badge tone="neutral">{computePreview.selected.continuationFamily}</Badge>
              {computePreview.selected.costClass && <Badge tone="neutral">{computePreview.selected.costClass.replace(/_/g, " ")}</Badge>}
              {computePreview.swarm && (
                <Badge tone={computePreview.swarm.requiresOwnerApproval ? "warn" : "neutral"}>
                  {computePreview.swarm.mode.mode.replace(/_/g, " ")}
                </Badge>
              )}
            </div>
          )}
          {showHandoffBadge && (
            <div data-testid="task-handoff-status" className="flex flex-col gap-1 border-t border-[var(--eh-border-subtle)] pt-2">
              <Badge tone="warn" className="w-fit">
                Lossless cross-engine handoff
              </Badge>
              {computePreview?.directive.handoff?.fromTarget && computePreview.directive.handoff.toTarget && (
                <span className="text-[var(--eh-text-muted)]">
                  {computePreview.directive.handoff.fromTarget.join(":")} to {computePreview.directive.handoff.toTarget.join(":")}
                </span>
              )}
              {(computePreview?.directive.handoff?.branch || computePreview?.directive.handoff?.worktreePath) && (
                <span className="font-mono text-micro text-[var(--eh-text-faint)]">
                  {[computePreview.directive.handoff.branch, computePreview.directive.handoff.worktreePath].filter(Boolean).join(" · ")}
                </span>
              )}
              {latestFailover && !computePreview?.directive.handoff && (
                <span className="text-[var(--eh-text-muted)]">
                  Last handoff: {latestFailover.fromLabel ?? latestFailover.fromInstance} to{" "}
                  {latestFailover.toLabel ?? latestFailover.toInstance ?? "next tier"} ({latestFailover.outcome})
                </span>
              )}
            </div>
          )}
        </section>
      )}

      <div data-testid="task-folds" className="mt-1">
        <Disclosure label="Brief" testId="task-brief-fold" defaultOpen={editingBody} key={editingBody ? "editing" : "reading"}>
          {briefBlock}
        </Disclosure>
        <Disclosure label="Activity & logs" count={activityCount} testId="task-trace" defaultOpen={isLiveRunning}>
          <div className="flex flex-col gap-3">
            <ExecutionTrace moments={traceMoments} />
            {outputs.logs.map((art) => (
              <div key={art.id}>{renderArtifact(art)}</div>
            ))}
            {otherRuns.map((run) => (
              <div
                key={run.id}
                data-testid={`task-run-${run.id}`}
                className="flex items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3 py-2 text-caption"
              >
                <div className="min-w-0">
                  <div className="truncate font-semibold text-[var(--eh-text)]">{run.title ?? run.answer ?? `Run ${run.id}`}</div>
                  <div className="truncate text-[var(--eh-text-muted)]">{[run.machine, run.outcome].filter(Boolean).join(" · ")}</div>
                </div>
                <Badge tone={run.status === "running" ? "info" : "neutral"} dot={run.status === "running"}>
                  {run.status ?? run.outcome ?? "run"}
                </Badge>
              </div>
            ))}
          </div>
        </Disclosure>
        <Disclosure label="Details" testId="task-details-fold" defaultOpen={status.state === "done" || roundsAsk}>
          <div className="flex flex-col gap-3.5">
            <dl className="flex flex-col text-caption">
              {[
                ...(spaces.length > 1 || (task.spaceId ?? 1) > 1 ? ([["Space", taskSpaceName]] as const) : []),
                taskChannel
                  ? ([
                      "Channel",
                      <button
                        key="ch-link"
                        type="button"
                        onClick={() => store.getState().navigate({ kind: "room", roomId: taskChannel.id })}
                        className="underline decoration-[var(--eh-border-heavy)] underline-offset-[3px] hover:text-[var(--eh-text)]"
                      >
                        {taskChannel.name}
                      </button>,
                    ] as const)
                  : ([isPersonal ? "List" : "Channel", backLabel] as const),
                ...(task.project ? ([["Project", task.project]] as const) : []),
                ["Task", task.key] as const,
                ["Updated", formatRelativeTime(task.updated)] as const,
              ].map(([k, v]) => (
                <div key={k} className="flex justify-between gap-3 py-[5px]">
                  <dt className="text-[var(--eh-text-faint)]">{k}</dt>
                  <dd className="truncate text-right text-[var(--eh-text)]">{v}</dd>
                </div>
              ))}
            </dl>
            <button
              type="button"
              data-testid="task-edit-details"
              aria-expanded={editingDetails}
              onClick={() => setEditingDetails(!editingDetails)}
              className="self-start text-caption text-[var(--eh-text-muted)] underline decoration-[var(--eh-border-heavy)] underline-offset-[3px] hover:text-[var(--eh-text)]"
            >
              {editingDetails ? "Done editing" : "Edit details"}
            </button>
            {editingDetails && (
              <>
                <div className="flex flex-col gap-1.5">
                  <span className="text-caption font-medium text-[var(--eh-text)]">Assigned to</span>
                  <SegmentedControl
                    size="sm"
                    fullWidth
                    aria-label="Assigned to"
                    value={task.owner === "owner" ? "owner" : "assistant"}
                    onChange={(v) => fireAndForget(handleTaskSet({ owner: v }))}
                    options={[
                      { value: "assistant", label: emberName },
                      { value: "owner", label: "Me" },
                    ]}
                  />
                </div>
                {spaces.length > 1 && (
                  <div data-testid="task-detail-space-select">
                    <Select
                      label="Space"
                      value={String(task.spaceId ?? 1)}
                      onChange={(v) => fireAndForget(handleOwnershipChange(Number.parseInt(v, 10), null))}
                      options={spaces.map((sp) => ({ value: String(sp.id), label: sp.name }))}
                    />
                  </div>
                )}
                {scopedChannelOptions.length > 0 && (
                  <div data-testid="task-detail-channel-select">
                    <Select
                      label="Channel"
                      value={task.channelId != null ? String(task.channelId) : "none"}
                      onChange={(v) =>
                        fireAndForget(handleOwnershipChange(task.spaceId ?? 1, v === "none" ? null : Number.parseInt(v, 10)))
                      }
                      options={[
                        { value: "none", label: "No channel" },
                        ...scopedChannelOptions.map((r) => ({ value: String(r.id), label: r.name })),
                      ]}
                    />
                  </div>
                )}
                <Select
                  label="Project"
                  value={task.pid ? String(task.pid) : "none"}
                  onChange={(v) => fireAndForget(handleTaskSet({ project: v === "none" ? undefined : Number.parseInt(v, 10) }))}
                  options={[{ value: "none", label: "No project" }, ...storeProjects.map((p) => ({ value: String(p.id), label: p.name }))]}
                />
                <div className="flex flex-col gap-1.5">
                  <span className="text-caption font-medium text-[var(--eh-text)]">Size</span>
                  <SegmentedControl
                    size="sm"
                    fullWidth
                    aria-label="Task size"
                    value={task.size ?? "none"}
                    onChange={(v) => fireAndForget(handleTaskSet({ size: v === "none" ? null : v }))}
                    options={[
                      { value: "none", label: "—" },
                      { value: "S", label: "S" },
                      { value: "M", label: "M" },
                      { value: "L", label: "L" },
                    ]}
                  />
                </div>
                <div className="flex flex-col gap-1.5">
                  <label htmlFor="task-deadline-input" className="text-caption font-medium text-[var(--eh-text)]">
                    Deadline {task.deadline ? `(${formatDayLabel(task.deadline)})` : ""}
                  </label>
                  <input
                    id="task-deadline-input"
                    type="date"
                    value={task.deadline ?? ""}
                    onChange={(e) => fireAndForget(handleTaskSet({ deadline: e.target.value || null }))}
                    className="h-9 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-2.5 text-list text-[var(--eh-text)] focus:border-[var(--eh-text)] focus:outline-none focus:ring-2 focus:ring-[var(--eh-focus-ring)]"
                  />
                </div>
                <Switch
                  checked={Boolean(task.ultra)}
                  onCheckedChange={(checked) => fireAndForget(handleTaskSet({ ultra: checked }))}
                  label="Ultra swarm"
                  description={task.model ?? undefined}
                />
              </>
            )}
            {threadRoomId !== null && (
              <NodeContextPanel roomId={threadRoomId} compact initialCard={nodeContextSeed.card} initialLinks={nodeContextSeed.links} />
            )}
          </div>
        </Disclosure>
      </div>
    </div>
  );

  // The one composer, the room's own 2-zone card: it steers the thread (or the run picked with its Reply), and with a
  // thread room its model, context and queue mode show in its toolbar.
  const composerTarget: ComposerTarget = {
    label: "Message or steer task",
    draft: replyText,
    onDraftChange: setReplyText,
    attachments: replyAttachments.attachments,
    onAttach: replyAttachments.attach,
    onRemoveAttachment: replyAttachments.remove,
    sending: sendingReply,
    onSend: () => fireAndForget(handleSendReply()),
    onStop: isLiveRunning ? () => setConfirmStop(true) : undefined,
    note: isLiveRunning ? "Your message waits until this step ends" : null,
    hint: replyRun ? `Replying to ${replyRun.title && replyRun.title !== replyRun.id ? replyRun.title : "a run"}` : null,
  };

  // The conversation: real words only — lifecycle lines and logs live in Activity & logs.
  const conversation = (
    <TaskThreadPanel
      taskKey={task.key}
      threadRoomId={threadRoomId}
      linkedSessions={linkedSessions}
      replyTo={replyRun?.id ?? null}
      onReplyTo={setReplyTo}
      localThreadMessages={localThreadMsgs}
      onTimelineGrow={() => scrollToEnd(false)}
      history={shownDialogue}
      rounds={rounds}
      onFocusRound={focusRound}
      artifacts={[]}
      subtasks={task.subtasks ?? []}
      renderArtifact={renderArtifact}
      onTaskRefresh={refreshTaskAndSessions}
      onContextLoaded={(card, links) => setNodeContextSeed({ card, links })}
      onLatestReply={setLatestReply}
      onOpenExternal={onOpenExternal}
    />
  );

  return (
    <div data-testid={`task-detail-${task.id}`} className="flex min-h-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
      {/* One header row: where it sits, its key and state, a few facts, and the actions. */}
      <div
        data-testid="task-header"
        className="flex shrink-0 items-center gap-2.5 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-8 py-4"
      >
        {docked ? (
          <span data-testid="task-split-title" className="flex min-w-0 shrink items-center gap-1.5 text-caption">
            <Icon name="columns" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
            <span className="shrink-0 whitespace-nowrap font-mono font-semibold text-[var(--eh-text-muted)]">{task.key}</span>
            <span className="truncate font-semibold text-[var(--eh-text)]">{task.title}</span>
          </span>
        ) : (
          <nav aria-label="Task location" data-testid="task-breadcrumb" className="flex min-w-0 shrink items-center gap-1 text-list">
            <button
              type="button"
              data-testid="task-back-home"
              onClick={goBackToHome}
              className="inline-flex min-w-0 items-center gap-2.5 rounded-[var(--eh-radius-sm)] py-0.5 text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
            >
              <Icon name="chevron-left" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span className="truncate">{backLabel}</span>
            </button>
            {crumbs.map((crumb, idx) => (
              <span key={`${crumb.label}-${idx}`} className="inline-flex min-w-0 items-center gap-1">
                <Icon name="chevron-right" className="mx-1 h-3.5 w-3.5 shrink-0 text-[var(--eh-text-muted)]" aria-hidden="true" />
                {crumb.room != null || crumb.task != null ? (
                  <button
                    type="button"
                    data-testid={crumb.room != null ? "task-breadcrumb-room" : `task-breadcrumb-task-${crumb.task}`}
                    onClick={() => openCrumb(idx)}
                    className="truncate rounded-[var(--eh-radius-sm)] py-0.5 text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                  >
                    {crumb.label}
                  </button>
                ) : (
                  <span className="font-semibold text-[var(--eh-text)]">{crumb.label}</span>
                )}
              </span>
            ))}
          </nav>
        )}

        <span
          data-testid="task-status-badge"
          data-state={status.state}
          className={cn(
            "inline-flex h-[26px] shrink-0 items-center gap-1.5 rounded-full border px-2.5 text-caption font-medium whitespace-nowrap",
            status.state === "waiting"
              ? "border-[var(--eh-text)] bg-[var(--eh-text)] text-[var(--eh-bg)]"
              : status.state === "running" || status.state === "done"
                ? "border-[var(--eh-border)] text-[var(--eh-text)]"
                : "border-[var(--eh-border)] text-[var(--eh-text-muted)]",
          )}
        >
          {status.state === "running" && <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-success)]" />}
          {status.state === "waiting" && <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full bg-current" />}
          {status.state === "done" && <Icon name="check" className="h-3 w-3" aria-hidden="true" />}
          {status.label}
        </span>
        {isPreview && (status.state === "running" || status.state === "waiting") && (
          <span className="inline-flex h-[26px] shrink-0 items-center rounded-full border border-[var(--eh-border)] px-2.5 text-caption font-medium text-[var(--eh-text-muted)]">
            Focus · {status.state === "waiting" ? "100" : "60"}%
          </span>
        )}
        <PluginSlot slot="task.badge" inline context={{ taskId: task.id, task }} />
        <span data-testid="task-meta" className="ml-1 min-w-0 flex-1 truncate text-caption text-[var(--eh-text-faint)]">
          {docked ? null : metaBits.join(" · ")}
        </span>

        <div className="flex shrink-0 items-center gap-2">
          {isPreview && !docked && status.state === "running" && (
            <Button
              size="lg"
              variant="secondary"
              data-testid="task-watch-browser"
              onClick={() =>
                pushToast({ tone: "info", title: "Watch in browser", description: "The live browser view comes with the server work." })
              }
            >
              Watch in browser
            </Button>
          )}
          {/* One click docks this task beside its room's chat; the strip's ◫ and ⌥-click do the same. */}
          {!docked && backRoomId != null && (
            <Button
              size="lg"
              variant="secondary"
              data-testid="task-split-with-chat"
              title="Split beside chat (⌥-click its tab)"
              onClick={() => {
                const s = store.getState();
                openSplit(backRoomId, task.id, { open: s.sidebarOpen, setOpen: (open) => s.setSidebarOpen(open) });
                s.selectRoom(backRoomId);
              }}
            >
              Split with chat
            </Button>
          )}

          {!docked && isPersonal && status.state !== "done" && (
            <Button size="lg" variant="secondary" data-testid="task-handoff" onClick={() => setHandoffOpen(true)}>
              Hand off to {emberName}
            </Button>
          )}

          {/* One action, the one this state calls for; a decision is answered in the rail. */}
          {status.state === "running" || finishedNow || roundsAsk ? null : primary ? (
            <Button
              size="sm"
              variant={primary.variant}
              data-testid="task-primary-action"
              shortcut={primary.shortcut}
              iconLeft={<Icon name={primary.icon} className="h-3.5 w-3.5" aria-hidden="true" />}
              onClick={primary.run}
            >
              {primary.label}
            </Button>
          ) : null}

          <DropdownMenu
            align="end"
            aria-label="More task actions"
            items={[
              {
                id: "edit-brief",
                label: "Edit brief",
                icon: <Icon name="edit" className="h-3.5 w-3.5" />,
                onSelect: () => {
                  setBodyDraft(task.body ?? "");
                  setEditingBody(true);
                },
              },
              ...(status.state === "waiting" && task.decision
                ? [
                    {
                      id: "mark-done",
                      label: "Mark done",
                      shortcut: `${modLabel}D`,
                      icon: <Icon name="check-circle" className="h-3.5 w-3.5" />,
                      onSelect: () => fireAndForget(handleToggleDone()),
                    },
                  ]
                : []),
              ...(isPersonal
                ? [
                    {
                      id: "not-now",
                      label: "Not now",
                      shortcut: `${modLabel}L`,
                      icon: <Icon name="pause-circle" className="h-3.5 w-3.5" />,
                      onSelect: () => fireAndForget(handlePark()),
                    },
                  ]
                : [
                    {
                      id: "run-on-device",
                      label: "Run on device…",
                      icon: <Icon name="laptop" className="h-3.5 w-3.5" />,
                      onSelect: () => store.getState().openTaskLauncher({ mode: "run", taskId: task.id, title: task.title }),
                    },
                  ]),
              { kind: "separator" as const, id: "sep" },
              {
                id: "archive",
                label: "Archive",
                icon: <Icon name="archive" className="h-3.5 w-3.5" />,
                onSelect: () => fireAndForget(handleArchive()),
              },
            ]}
            trigger={({ toggle, ...aria }) => (
              <IconButton
                size="sm"
                variant="ghost"
                data-testid="task-more-actions"
                aria-label="More task actions"
                icon={<Icon name="more-horizontal" className="h-3.5 w-3.5" />}
                onClick={toggle}
                {...aria}
              />
            )}
          />
          {docked && (
            <>
              <IconButton
                size="sm"
                variant="ghost"
                data-testid="task-split-expand"
                aria-label="Open the task full"
                tooltip="Open full"
                icon={<Icon name="maximize" className="h-3.5 w-3.5" />}
                onClick={docked.onExpand}
              />
              <IconButton
                size="sm"
                variant="ghost"
                data-testid="task-split-close"
                aria-label="Close the split"
                tooltip="Close the split (keeps the task)"
                icon={<Icon name="x" className="h-3.5 w-3.5" />}
                onClick={docked.onClose}
              />
            </>
          )}
        </div>
      </div>

      {/* Split workspace: the output canvas and the conversation on the left, the sticky rail on the right; one column when narrow. */}
      <div ref={bodyRef} data-testid="task-workspace" data-layout={wide ? "split" : "stacked"} className="flex min-h-0 flex-1">
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          <div ref={canvasScrollRef} data-testid="task-canvas-scroll" className="min-h-0 flex-1 overflow-y-auto">
            <div data-testid="task-canvas" className="flex max-w-[840px] flex-col gap-6 px-10 pt-7 pb-10">
              {titleBlock}
              {canvas}
              {!wide && rail}
              {conversation}
            </div>
          </div>
          <div ref={composerBoxRef} className="max-w-[840px] px-6">
            <Composer
              roomId={threadRoomId}
              roomName={task.title}
              isMac={isMac}
              isWorking={isLiveRunning}
              voiceSupported={voiceSupported}
              placeholder={status.state === "running" ? "Add something while it works…" : "Ask for a change or a follow-up…"}
              target={composerTarget}
            />
          </div>
        </div>
        {wide && (
          <aside
            aria-label="Decision and details"
            className="min-h-0 w-[420px] shrink-0 overflow-y-auto border-l border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] p-6"
          >
            {rail}
          </aside>
        )}
      </div>
      {isPersonal && (
        <HandoffDialog
          task={handoffOpen ? task : null}
          onClose={() => setHandoffOpen(false)}
          onHandedOff={() => fireAndForget(refreshTaskAndSessions())}
        />
      )}
    </div>
  );
}
