// License: PolyForm-Noncommercial-1.0.0

import { Suspense, lazy, useState, type ComponentType, type ReactNode } from "react";
import {
  CONTRIBUTION_POINT_AVATAR_DECORATORS,
  CONTRIBUTION_POINT_MESSAGE_DECORATORS,
  CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES,
  HOST_HTTP_TOKEN,
  HOST_MESSAGE_BLOCKS_TOKEN,
  HOST_NAVIGATION_TOKEN,
  HOST_UI_TOKEN,
  type ClientKernel,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientPluginManifest,
  type HostHttpClient,
} from "@opensecond/client-kernel";
import type { ChatMsg, RoomRow, SettingsRequest } from "@opensecond/api-types";
import { createTasksDomainApi } from "@opensecond/ext-tasks/api";
import {
  BranchTaskDialog,
  GoalDetailPage,
  GoalsPage,
  IssueDetailPanel,
  IssuesBoardView,
  NeedsYouPage,
  NewTabPage,
  ProjectDetailPage,
  ProjectsPage,
  SessionPage,
  TASKS_DESKTOP_ROUTE_IDS,
  TaskDetailPage,
  TaskLauncherModal,
  TasksDesktopHostProvider,
  TasksPage,
  WeeklyReportPage,
  WorkingPage,
  createTasksDesktopContributions,
  isIssuesTrackerRoom,
  type TaskLauncherRequest,
  type TasksDesktopHostBridge,
  type TasksDesktopStateSnapshot,
  type TasksDesktopThreadTarget,
  type TasksOwnerTab,
} from "@opensecond/ext-tasks/desktop";
import { TASKS_PLUGIN_ID } from "@opensecond/ext-tasks/manifest";
import { createTasksExtension } from "@opensecond/ext-tasks/plugin";
import type { StoreApi } from "zustand/vanilla";
import { Icon, IconButton, Markdown } from "@/design-system/index.ts";
import { openRoomSidebarThread } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { DESKTOP_STORE_TOKEN, getDesktopHostHttpForClient } from "@/plugins/kernel.ts";
import { createDesktopHostUi } from "@/plugins/hostUi.ts";
import type { PluginRouteComponentProps } from "@/plugins/PluginRouteView.tsx";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import type { WorkspaceState } from "@/state/workspaceStore/types.ts";
import { tasksStateStore, useTasksState } from "./tasksStateStore.ts";

const LazyScheduledPage = lazy(() => import("@/features/scheduled/ScheduledPage.tsx").then((m) => ({ default: m.ScheduledPage })));
const LazyTaskSplitThreadPane = lazy(() =>
  import("@/features/chat/sidebar/RoomRightSidebar.tsx").then((m) => ({ default: m.TaskSplitThreadPane })),
);

type DesktopSlotComponent = ComponentType<PluginSlotComponentProps>;
type DesktopRouteComponent = ComponentType<PluginRouteComponentProps>;

function parseNumericId(raw: string | undefined): number {
  if (!raw) return 0;
  const cleaned = raw.trim().replace(/^T-/i, "");
  const parsed = Number.parseInt(cleaned, 10);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : 0;
}

function toTasksConnectionMode(mode: WorkspaceState["connectionMode"]): "live" | "preview" | "offline" {
  if (mode === "preview") return "preview";
  if (mode === "offline" || mode === "no_internet" || mode === "signed_out") return "offline";
  return "live";
}

function snapshotFromStores(ws: WorkspaceState, ts: ReturnType<typeof tasksStateStore.getState>): TasksDesktopStateSnapshot {
  const st = ws.state;
  return {
    rooms: st?.rooms ?? [],
    agents: st?.agents ?? [],
    issues: st?.issues ?? [],
    projects: st?.projects ?? [],
    areas: st?.areas ?? [],
    goals: st?.goals ?? [],
    todos: st?.todos ?? [],
    approvals: st?.approvals ?? [],
    executions: st?.executions ?? [],
    working: st?.working ?? [],
    sessions: [...(st?.sessions ?? []), ...(st?.mySessions ?? [])],
    taskThreads: st?.taskThreads ?? [],
    taskViews: st?.taskViews ?? [],
    report: st?.report ?? null,
    emberName: st?.emberName?.name ?? null,
    spaces: ws.spaces.map((s) => ({ id: s.id, name: s.name })),
    activeSpaceId: ws.activeSpaceId,
    activeRoomId: ws.activeRoom,
    history: ws.history.map((entry) => ({
      kind: entry.kind,
      ...(entry.kind === "room" ? { roomId: entry.roomId } : {}),
      ...(entry.kind === "extension" && entry.routeId === TASKS_DESKTOP_ROUTE_IDS.taskDetail && entry.params?.taskId
        ? { taskId: parseNumericId(entry.params.taskId) }
        : {}),
    })),
    pluginState: ws.pluginState,
    taskLiveById: ts.taskLiveById,
    goalsVersion: ts.goalsVersion,
    connectionMode: toTasksConnectionMode(ws.connectionMode),
    isMac: typeof navigator !== "undefined" && /Mac|iPhone|iPad/i.test(navigator.platform ?? ""),
  };
}

function resolveKernelHttp(kernel: ClientKernel): HostHttpClient | null {
  const store = kernel.getService(DESKTOP_STORE_TOKEN);
  if (store) {
    const ws = store.getState();
    if (ws.connectionMode === "preview") return null;
    const client = ws.getClient();
    if (client) return getDesktopHostHttpForClient(client);
  }
  return kernel.getService(HOST_HTTP_TOKEN) ?? null;
}

const EMPTY_SNAPSHOT: TasksDesktopStateSnapshot = {
  rooms: [],
  agents: [],
  issues: [],
  projects: [],
  areas: [],
  goals: [],
  todos: [],
  approvals: [],
  executions: [],
  working: [],
  sessions: [],
  taskThreads: [],
  taskViews: [],
  report: null,
  emberName: null,
  spaces: [],
  activeSpaceId: 1,
  activeRoomId: 1,
  history: [],
  pluginState: {},
  taskLiveById: {},
  goalsVersion: 0,
  connectionMode: "preview",
  isMac: false,
};

/** Creates a live, memoized `TasksDesktopHostBridge` backed by Desktop's `workspaceStore` and `tasksStateStore`. */
export function createDesktopTasksHostBridge(kernel: ClientKernel): TasksDesktopHostBridge {
  let cachedStore: StoreApi<WorkspaceState> | undefined;
  let cachedWs: WorkspaceState | undefined;
  let cachedTs: ReturnType<typeof tasksStateStore.getState> | undefined;
  let cachedSnapshot: TasksDesktopStateSnapshot = EMPTY_SNAPSHOT;

  const getStore = (): StoreApi<WorkspaceState> | undefined => kernel.getService(DESKTOP_STORE_TOKEN);

  const getState = (): TasksDesktopStateSnapshot => {
    const store = getStore();
    if (!store) return EMPTY_SNAPSHOT;
    const ws = store.getState();
    const ts = tasksStateStore.getState();
    if (store === cachedStore && ws === cachedWs && ts === cachedTs) {
      return cachedSnapshot;
    }
    cachedStore = store;
    cachedWs = ws;
    cachedTs = ts;
    cachedSnapshot = snapshotFromStores(ws, ts);
    return cachedSnapshot;
  };

  const subscribeState = (listener: () => void): (() => void) => {
    const store = getStore();
    const unsubWs = store?.subscribe(() => listener());
    const unsubTs = tasksStateStore.subscribe(() => listener());
    return () => {
      unsubWs?.();
      unsubTs();
    };
  };

  const getClient = () => {
    const store = getStore();
    if (!store) return null;
    const ws = store.getState();
    if (ws.connectionMode === "preview") return null;
    return ws.getClient();
  };

  const http = resolveKernelHttp(kernel);
  const domainApi = http ? createTasksDomainApi(http) : null;
  const ui = kernel.getService(HOST_UI_TOKEN) ?? createDesktopHostUi();

  const navigate = (routeId: string, params?: Readonly<Record<string, unknown>>): void => {
    const nav = kernel.getService(HOST_NAVIGATION_TOKEN);
    if (nav) {
      nav.openRoute(routeId, params);
      return;
    }
    const store = getStore();
    if (!store) return;
    const strParams: Record<string, string> = {};
    if (params) {
      for (const [k, v] of Object.entries(params)) {
        if (typeof v === "string") strParams[k] = v;
        else if (typeof v === "number" || typeof v === "boolean") strParams[k] = String(v);
      }
    }
    store.getState().navigate({
      kind: "extension",
      routeId,
      ...(Object.keys(strParams).length > 0 ? { params: strParams } : {}),
    });
  };

  const openThread = (target: TasksDesktopThreadTarget): void => {
    const store = getStore();
    if (!store) return;
    openThreadInPane(store, target);
  };

  return {
    http,
    domainApi,
    ui,
    state: getState(),
    getState,
    subscribeState,
    actions: {
      navigate,
      openRoom: (roomId: number) => {
        getStore()?.getState().selectRoom(roomId);
      },
      openThread,
      openApproval: (approvalId: number | string) => {
        const id = typeof approvalId === "number" ? approvalId : parseNumericId(approvalId);
        if (id > 0) {
          getStore()?.getState().navigate({ kind: "approval", approvalId: id });
        } else {
          getStore()?.getState().navigate({ kind: "approvals" });
        }
      },
      openSettings: (target) => {
        kernel.getService(HOST_NAVIGATION_TOKEN)?.openSettings(target ?? {});
      },
      refreshState: async (roomId?: number) => {
        await getStore()?.getState().refreshRoomState(roomId);
      },
      openTaskLauncher: (launcher: TaskLauncherRequest | null) => {
        if (!launcher) {
          tasksStateStore.getState().openTaskLauncher(null);
          return;
        }
        tasksStateStore.getState().openTaskLauncher(
          launcher.mode === "create"
            ? { mode: "create", ...(launcher.owner ? { owner: launcher.owner } : {}) }
            : {
                mode: "run",
                ...(launcher.taskId != null ? { taskId: launcher.taskId } : {}),
                ...(launcher.title ? { title: launcher.title } : {}),
              },
        );
      },
      sendMessage: async (roomId: number, text: string) => {
        await getStore()?.getState().sendPrompt(roomId, text);
      },
      openExternal: (url: string) => {
        getDesktopBridge()
          .shell.openExternal(url)
          .catch(() => undefined);
      },
      openFileViewer: (file) => {
        const kind = file.kind === "image" || file.kind === "video" || file.kind === "audio" || file.kind === "file" ? file.kind : "file";
        getStore()?.getState().openFileViewer({ name: file.name, url: file.url, kind }, "modal");
      },
      openReport: (title: string, url: string) => {
        getStore()
          ?.getState()
          .openReport(title, url)
          .catch(() => undefined);
      },
      openQuickNote: () => {
        getStore()?.getState().setQuickNoteOpen(true);
      },
      applySettings: async (change: SettingsRequest) => {
        const client = getClient();
        if (!client) return undefined;
        return client.applySettings(change);
      },
      decideApproval: async (id: number | string, decision: "approve" | "reject" | "deny") => {
        const client = getClient();
        const numericId = typeof id === "number" ? id : parseNumericId(id);
        const approval = getStore()
          ?.getState()
          .state?.approvals?.find((a) => a.id === numericId);
        if (!client || numericId <= 0 || !approval?.payloadHash) return undefined;
        const normalized = decision === "approve" ? "approve" : "reject";
        return client.decideApproval(numericId, normalized, approval.payloadHash);
      },
      listJobs: async (options) => {
        const client = getClient();
        if (!client) return { at: new Date().toISOString(), jobs: [], mac: { ok: true } };
        return client.listJobs(undefined, options);
      },
      stopJob: async (id: string) => {
        const client = getClient();
        if (!client) return undefined;
        return client.stopJob({ id });
      },
      clearJob: async (id: string) => {
        const client = getClient();
        if (!client) return undefined;
        return client.clearJob(id);
      },
      listThreads: async (query) => {
        const client = getClient();
        if (!client?.listThreads) return { threads: [] };
        return client.listThreads(query);
      },
      createThread: async (request) => {
        const client = getClient();
        if (!client?.createThread) return undefined;
        return client.createThread(request);
      },
      sendThreadMessage: async (threadId, body) => {
        const client = getClient();
        if (!client?.sendThreadMessage) return undefined;
        return client.sendThreadMessage(threadId, body);
      },
      branchMessage: async (messageId, body) => {
        const client = getClient();
        if (!client) {
          throw new Error("Assistant is not connected");
        }
        return client.branchMessage(messageId, body);
      },
      startSession: async (request) => {
        const client = getClient();
        if (!client) return {};
        const text = request.prompt ?? request.title ?? "Work on task";
        const reply = await client.startSession({
          text,
          ...(request.title ? { title: request.title } : {}),
          ...(request.machine ? { machine: request.machine } : {}),
          ...(request.taskId != null ? { task: request.taskId } : {}),
        });
        return { ...(reply.id ? { sessionId: reply.id } : {}) };
      },
      patchLocalState: (updater) => {
        const store = getStore();
        if (!store) return;
        const prevSnapshot = getState();
        const patch = updater(prevSnapshot);
        store.setState((cur) => {
          if (!cur.state) return cur;
          return {
            state: {
              ...cur.state,
              ...(patch.issues !== undefined ? { issues: [...patch.issues] } : {}),
              ...(patch.projects !== undefined ? { projects: [...patch.projects] } : {}),
              ...(patch.goals !== undefined ? { goals: [...patch.goals] } : {}),
              ...(patch.todos !== undefined ? { todos: [...patch.todos] } : {}),
              ...(patch.approvals !== undefined ? { approvals: [...patch.approvals] } : {}),
              ...(patch.working !== undefined ? { working: [...patch.working] } : {}),
            },
          };
        });
      },
    },
    customRenderers: {
      renderMarkdown: (source: string): ReactNode => <Markdown source={source} />,
      renderScheduledTab: (): ReactNode => (
        <Suspense fallback={null}>
          <LazyScheduledPage embedded />
        </Suspense>
      ),
      renderThreadPane: ({ roomId, taskId, onClose, onExpand }): ReactNode => (
        <Suspense fallback={null}>
          <LazyTaskSplitThreadPane
            roomId={roomId}
            taskId={taskId}
            onClose={onClose}
            onToggleExpand={onExpand}
            onOpenExternal={(url) => {
              getDesktopBridge()
                .shell.openExternal(url)
                .catch(() => undefined);
            }}
          />
        </Suspense>
      ),
    },
  };
}

function TasksProviderShell({ getBridge, children }: { getBridge: () => TasksDesktopHostBridge; children: ReactNode }) {
  return <TasksDesktopHostProvider bridge={getBridge()}>{children}</TasksDesktopHostProvider>;
}

function TasksLauncherOverlay({ getBridge }: { getBridge: () => TasksDesktopHostBridge }) {
  const launcher = useTasksState((s) => s.taskLauncher);
  if (!launcher) return null;
  const req: TaskLauncherRequest =
    launcher.mode === "create"
      ? { mode: "create", ...(launcher.owner ? { owner: launcher.owner } : {}) }
      : {
          mode: "run",
          ...(launcher.taskId != null ? { taskId: launcher.taskId } : {}),
          ...(launcher.title ? { title: launcher.title } : {}),
        };
  return <TaskLauncherModal launcher={req} host={getBridge()} onClose={() => tasksStateStore.getState().openTaskLauncher(null)} />;
}

function createTasksRoutes(getBridge: () => TasksDesktopHostBridge): Record<string, DesktopRouteComponent> {
  const wrap = (render: (props: PluginRouteComponentProps) => ReactNode): DesktopRouteComponent => {
    const RouteComponent: DesktopRouteComponent = (props) => <TasksProviderShell getBridge={getBridge}>{render(props)}</TasksProviderShell>;
    return RouteComponent;
  };

  return {
    [TASKS_DESKTOP_ROUTE_IDS.tasks]: wrap(({ params }) => {
      const ownerParam = params?.owner;
      const initialOwner: TasksOwnerTab | undefined =
        ownerParam === "owner" || ownerParam === "assistant" || ownerParam === "all" ? ownerParam : undefined;
      return <TasksPage initialViewId={params?.viewId ?? params?.view} initialOwner={initialOwner} />;
    }),
    [TASKS_DESKTOP_ROUTE_IDS.taskDetail]: wrap(({ params }) => {
      const taskId = parseNumericId(params?.taskId ?? params?.id);
      return <TaskDetailPage taskId={taskId} />;
    }),
    [TASKS_DESKTOP_ROUTE_IDS.issues]: wrap(({ params }) => {
      const roomId = params?.roomId ? parseNumericId(params.roomId) : undefined;
      return <IssuesBoardView roomId={roomId || undefined} showHeader />;
    }),
    [TASKS_DESKTOP_ROUTE_IDS.issueDetail]: wrap(({ params }) => {
      const threadId = parseNumericId(params?.threadId ?? params?.id);
      const hostRoomId = parseNumericId(params?.roomId) || 1;
      return <IssueDetailPanel threadId={threadId} hostRoomId={hostRoomId} standalone />;
    }),
    [TASKS_DESKTOP_ROUTE_IDS.projects]: wrap(() => <ProjectsPage />),
    [TASKS_DESKTOP_ROUTE_IDS.projectDetail]: wrap(({ params }) => {
      const projectId = parseNumericId(params?.projectId ?? params?.id);
      return <ProjectDetailPage projectId={projectId} />;
    }),
    [TASKS_DESKTOP_ROUTE_IDS.goals]: wrap(() => <GoalsPage />),
    [TASKS_DESKTOP_ROUTE_IDS.goalDetail]: wrap(({ params }) => {
      const goalId = parseNumericId(params?.goalId ?? params?.id);
      return <GoalDetailPage goalId={goalId} />;
    }),
    [TASKS_DESKTOP_ROUTE_IDS.weekly]: wrap(() => <WeeklyReportPage />),
    [TASKS_DESKTOP_ROUTE_IDS.needsYou]: wrap(({ params }) => <NeedsYouPage agentId={params?.agentId} />),
    [TASKS_DESKTOP_ROUTE_IDS.working]: wrap(({ params }) => {
      const tab = params?.tab;
      const initialTab = tab === "running" || tab === "sessions" || tab === "services" || tab === "scheduled" ? tab : undefined;
      return <WorkingPage initialTab={initialTab} embedded={params?.embedded === "true"} />;
    }),
    [TASKS_DESKTOP_ROUTE_IDS.newTab]: wrap(({ params }) => {
      const roomId = parseNumericId(params?.roomId) || 1;
      return <NewTabPage roomId={roomId} />;
    }),
    [TASKS_DESKTOP_ROUTE_IDS.session]: wrap(({ params }) => <SessionPage sessionId={params?.sessionId ?? params?.id ?? ""} />),
  };
}

function createTasksSlots(getBridge: () => TasksDesktopHostBridge): Record<string, DesktopSlotComponent> {
  const SidebarSlot: DesktopSlotComponent = () => {
    const bridge = getBridge();
    return (
      <TasksProviderShell getBridge={getBridge}>
        <div data-testid="tasks-sidebar-slot" className="flex flex-col gap-0.5">
          <button
            type="button"
            data-testid="tasks-sidebar-open-tasks"
            onClick={() => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.tasks)}
            className="flex h-8 w-full items-center gap-2 rounded-[10px] px-2.5 text-meta font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
          >
            <Icon name="check-square" className="h-4 w-4 shrink-0" aria-hidden="true" />
            <span className="truncate">Tasks</span>
          </button>
          <TasksLauncherOverlay getBridge={getBridge} />
        </div>
      </TasksProviderShell>
    );
  };

  const ChatHeaderSlot: DesktopSlotComponent = ({ context }) => {
    const room = context?.room as RoomRow | undefined;
    if (!isIssuesTrackerRoom(room)) return null;
    const bridge = getBridge();
    return (
      <TasksProviderShell getBridge={getBridge}>
        <button
          type="button"
          data-testid="tasks-header-new-issue"
          onClick={() => bridge.actions.openTaskLauncher?.({ mode: "create", owner: "assistant", roomId: room?.id })}
          className="inline-flex h-8 items-center gap-1.5 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 text-caption font-medium text-[var(--eh-text)] transition-colors hover:border-[var(--eh-border-heavy)]"
        >
          <Icon name="plus" className="h-3.5 w-3.5" aria-hidden="true" />
          <span>New issue</span>
        </button>
      </TasksProviderShell>
    );
  };

  const ComposerActionSlot: DesktopSlotComponent = ({ context }) => {
    const roomId = typeof context?.roomId === "number" ? context.roomId : undefined;
    const roomName = typeof context?.roomName === "string" ? context.roomName : "";
    if (!roomId || roomName.trim().toLowerCase().replace(/^#\s*/, "") !== "issues") return null;
    const bridge = getBridge();
    return (
      <TasksProviderShell getBridge={getBridge}>
        <IconButton
          size="sm"
          variant="ghost"
          data-testid="tasks-composer-new-issue"
          aria-label="New task"
          tooltip="New task"
          icon={<Icon name="check-square" className="h-4 w-4" />}
          onClick={() => bridge.actions.openTaskLauncher?.({ mode: "create", owner: "assistant", roomId })}
        />
      </TasksProviderShell>
    );
  };

  const MessageActionSlot: DesktopSlotComponent = ({ context }) => {
    const message = context?.message as ChatMsg | undefined;
    const roomId = typeof context?.roomId === "number" ? context.roomId : undefined;
    const [branchOpen, setBranchOpen] = useState(false);
    if (!message || message.event || message.id <= 0) return null;
    const bridge = getBridge();
    const linkedTaskId =
      message.threads?.find((t) => t.task > 0)?.task ??
      message.refs?.find((r) => r.kind === "task" && typeof r.task === "number" && r.task > 0)?.task ??
      null;

    const handleTrack = () => {
      if (linkedTaskId != null && roomId != null) {
        openRoomSidebarThread(roomId, `task:${linkedTaskId}`);
        return;
      }
      if (bridge.domainApi) {
        bridge.domainApi.issues
          .track({
            messageId: message.id,
            text: message.text,
            spaceId: bridge.state.activeSpaceId ?? 1,
            channelId: roomId ?? 1,
            forceNew: false,
          })
          .then((res) => {
            bridge.actions.refreshState?.(roomId).catch(() => undefined);
            bridge.ui?.notify({ title: res.key ? `Logged as ${res.key}` : "Logged in # issues", tone: "success" });
          })
          .catch(() => {
            bridge.ui?.notify({ title: "Could not track issue", tone: "danger" });
          });
      } else {
        setBranchOpen(true);
      }
    };

    return (
      <TasksProviderShell getBridge={getBridge}>
        <IconButton
          size="sm"
          variant="ghost"
          data-testid={`tasks-branch-message-btn-${message.id}`}
          aria-label="Branch as task"
          tooltip="Branch as task"
          icon={<Icon name="git-branch" className="h-3.5 w-3.5" />}
          onClick={() => setBranchOpen(true)}
        />
        <IconButton
          size="sm"
          variant="ghost"
          data-testid={`track-issue-btn-${message.id}`}
          aria-label={linkedTaskId != null ? `Open T-${linkedTaskId}` : "Track as issue"}
          tooltip={linkedTaskId != null ? `Open T-${linkedTaskId}` : "Track as issue"}
          icon={<Icon name="check-square" className="h-3.5 w-3.5" />}
          onClick={handleTrack}
        />
        {branchOpen && <BranchTaskDialog message={message} roomId={roomId} host={bridge} onClose={() => setBranchOpen(false)} />}
      </TasksProviderShell>
    );
  };

  const CommandPaletteSlot: DesktopSlotComponent = ({ context }) => {
    const query = typeof context?.query === "string" ? context.query.trim().toLowerCase() : "";
    const onClose = typeof context?.onClose === "function" ? (context.onClose as () => void) : undefined;
    const bridge = getBridge();
    const state = bridge.getState ? bridge.getState() : bridge.state;

    const entries: Array<{ id: string; label: string; subtitle: string; run: () => void }> = [
      {
        id: "tasks-list",
        label: "Tasks",
        subtitle: "Your tasks: Today, Upcoming, Anytime and Done",
        run: () => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.tasks),
      },
      {
        id: "tasks-needs-you",
        label: "Needs You",
        subtitle: "Prioritized decisions, asks, and approvals",
        run: () => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.needsYou),
      },
      {
        id: "tasks-projects",
        label: "Projects",
        subtitle: "Active, paused, and archived projects",
        run: () => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.projects),
      },
      {
        id: "tasks-goals",
        label: "Goals",
        subtitle: "Ultimate concern and ranked goals with weekly rings",
        run: () => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.goals),
      },
      {
        id: "tasks-weekly",
        label: "Weekly Report",
        subtitle: "8-week throughput trend, goal rollups, and finished work",
        run: () => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.weekly),
      },
      ...(state.issues ?? []).slice(0, 8).map((iss) => ({
        id: `task-${iss.id}`,
        label: `${iss.key} · ${iss.title}`,
        subtitle: iss.project ?? iss.status,
        run: () => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.taskDetail, { taskId: iss.id }),
      })),
      ...(state.projects ?? []).slice(0, 6).map((p) => ({
        id: `project-${p.id}`,
        label: p.name,
        subtitle: `${p.open} open tasks · ${p.status}`,
        run: () => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.projectDetail, { projectId: p.id }),
      })),
      ...(state.goals ?? []).slice(0, 6).map((g) => ({
        id: `goal-${g.id}`,
        label: g.title,
        subtitle: g.why ?? "Goal",
        run: () => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.goalDetail, { goalId: g.id }),
      })),
    ];

    const matched = query
      ? entries.filter((e) => e.label.toLowerCase().includes(query) || e.subtitle.toLowerCase().includes(query))
      : entries.slice(0, 5);
    if (matched.length === 0) return null;

    return (
      <div data-testid="tasks-command-palette-slot" className="flex flex-col gap-0.5">
        <div className="px-2 py-1 text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">Tasks &amp; Goals</div>
        {matched.slice(0, 8).map((item) => (
          <button
            key={item.id}
            type="button"
            data-testid={`tasks-cmd-${item.id}`}
            onClick={() => {
              item.run();
              onClose?.();
            }}
            className="flex w-full items-center justify-between gap-2 rounded-[var(--eh-radius-md)] px-2.5 py-1.5 text-left text-list text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-hover)]"
          >
            <span className="min-w-0 flex-1 truncate font-medium">{item.label}</span>
            <span className="truncate text-caption text-[var(--eh-text-faint)]">{item.subtitle}</span>
          </button>
        ))}
      </div>
    );
  };

  const SettingsPanelSlot: DesktopSlotComponent = () => {
    const bridge = getBridge();
    const state = bridge.getState ? bridge.getState() : bridge.state;
    const openCount = (state.issues ?? []).filter((i) => i.status !== "done" && i.status !== "canceled").length;
    const goalsCount = state.goals?.length ?? 0;
    return (
      <div
        data-testid="tasks-settings-panel"
        className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--eh-radius-lg)] border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-4 py-3.5"
      >
        <div className="min-w-0 flex-1">
          <div className="text-list font-semibold text-[var(--eh-text)]">Tasks, Issues &amp; Goals</div>
          <p className="mt-0.5 text-caption text-[var(--eh-text-muted)]">
            {openCount} open items · {goalsCount} goals
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            data-testid="tasks-settings-open-tasks"
            onClick={() => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.tasks)}
            className="rounded-full border border-[var(--eh-border)] px-3 py-1 text-caption font-medium text-[var(--eh-text)] hover:bg-[var(--eh-hover)]"
          >
            Tasks
          </button>
          <button
            type="button"
            data-testid="tasks-settings-open-goals"
            onClick={() => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.goals)}
            className="rounded-full border border-[var(--eh-border)] px-3 py-1 text-caption font-medium text-[var(--eh-text)] hover:bg-[var(--eh-hover)]"
          >
            Goals
          </button>
          <button
            type="button"
            data-testid="tasks-settings-open-weekly"
            onClick={() => bridge.actions.navigate(TASKS_DESKTOP_ROUTE_IDS.weekly)}
            className="rounded-full border border-[var(--eh-border)] px-3 py-1 text-caption font-medium text-[var(--eh-text)] hover:bg-[var(--eh-hover)]"
          >
            Weekly Report
          </button>
        </div>
      </div>
    );
  };

  return {
    "tasks-sidebar": SidebarSlot,
    "tasks-chat-header": ChatHeaderSlot,
    "tasks-composer-action": ComposerActionSlot,
    "tasks-message-action": MessageActionSlot,
    "tasks-commands": CommandPaletteSlot,
    "tasks-settings": SettingsPanelSlot,
  };
}

/**
 * Instantiates the full Desktop `ClientPlugin` for `@opensecond/ext-tasks` once lazily activated.
 * Wires all routes, slots, message block renderers, room view overrides, avatar decorators, and message decorators.
 */
export function createTasksDesktopPlugin(kernel: ClientKernel, manifest: ClientPluginManifest): ClientPlugin {
  let cachedBridge: TasksDesktopHostBridge | null = null;
  let cachedHttp: HostHttpClient | null = null;
  const getBridge = (): TasksDesktopHostBridge => {
    const nextHttp = resolveKernelHttp(kernel);
    if (!cachedBridge || nextHttp !== cachedHttp) {
      cachedHttp = nextHttp;
      cachedBridge = createDesktopTasksHostBridge(kernel);
    }
    return cachedBridge;
  };

  const base = createTasksExtension<DesktopSlotComponent>({
    manifest,
    getHttp: () => resolveKernelHttp(kernel) ?? undefined,
  });

  const routeComponents = createTasksRoutes(getBridge);
  const slotComponents = createTasksSlots(getBridge);

  return {
    manifest,
    hooks: base.hooks,
    setup(ctx: ClientPluginContext) {
      base.setup?.(ctx);

      for (const [routeId, Component] of Object.entries(routeComponents)) {
        const disposable = ctx.registerRoute<DesktopRouteComponent>(routeId, () => Promise.resolve({ default: Component }));
        ctx.addDisposable(disposable);
      }

      for (const [slotId, Component] of Object.entries(slotComponents)) {
        ctx.registerSlot<DesktopSlotComponent>(slotId, () => Promise.resolve({ default: Component }));
        ctx.addDisposable(() => ctx.unregisterSlot(slotId));
      }

      const contributions = createTasksDesktopContributions(getBridge);

      for (const override of contributions.roomViewOverrides) {
        const d = ctx.registerContribution(CONTRIBUTION_POINT_ROOM_VIEW_OVERRIDES, override.id, override, 60);
        ctx.addDisposable(d);
      }

      for (const decorator of contributions.avatarDecorators) {
        const d = ctx.registerContribution(CONTRIBUTION_POINT_AVATAR_DECORATORS, decorator.id, decorator, 60);
        ctx.addDisposable(d);
      }

      for (const decorator of contributions.messageDecorators) {
        const d = ctx.registerContribution(CONTRIBUTION_POINT_MESSAGE_DECORATORS, decorator.id, decorator, 60);
        ctx.addDisposable(d);
      }

      const messageBlocks = ctx.getService(HOST_MESSAGE_BLOCKS_TOKEN);
      if (messageBlocks) {
        for (const [kind, renderer] of Object.entries(contributions.messageBlockRenderers)) {
          const unregister = messageBlocks.register(
            kind,
            (block, renderCtx) => {
              if (!kernel.isPluginEnabled(TASKS_PLUGIN_ID)) return null;
              return renderer(block, renderCtx as { roomId?: number; messageId?: number; index?: number });
            },
            TASKS_PLUGIN_ID,
          );
          ctx.addDisposable(unregister);
        }
      }
    },
    dispose() {
      cachedBridge = null;
      cachedHttp = null;
      base.dispose?.();
    },
  };
}
