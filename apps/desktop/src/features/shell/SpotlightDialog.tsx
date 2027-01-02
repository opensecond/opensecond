import type { MirrorMessageSearchHit } from "@opensecond/client-sync/mirrorDb";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode } from "react";
import { PHASE_ROUTE_META, type DesktopRoute, type RouteKind, type SettingsPane } from "@/app/routes.ts";
import { CastTile, Dialog, Icon, InitialsTile, cn, useTheme, type IconName } from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { desktopPerf } from "@/state/clientPerf.ts";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { isAgentsPluginEnabled, TEAMMATES_PAGE_ROUTE_ID } from "@/plugins/agents/agentsRouteIds.ts";
import { BROWSER_PAGE_ROUTE_ID, isBrowserPluginEnabled } from "@/plugins/browser/index.ts";
import { CALENDAR_PAGE_ROUTE_ID, isCalendarPluginEnabled } from "@/plugins/calendar/index.ts";
import { DIARY_PAGE_ROUTE_ID, DIARY_QUICK_NOTE_ROUTE_ID, isDiaryPluginEnabled } from "@/plugins/diary/index.ts";
import { getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import { isJobqPluginEnabled, JOBQ_PAGE_ROUTE_ID } from "@/plugins/jobq/jobqRouteIds.ts";
import { isLabPluginEnabled, LAB_PAGE_ROUTE_ID } from "@/plugins/lab/labRouteIds.ts";
import { isMemoryPluginEnabled, MEMORY_PAGE_ROUTE_ID } from "@/plugins/memory/memoryRouteIds.ts";
import { isOnboardingPluginEnabled, ONBOARDING_PAGE_ROUTE_ID } from "@/plugins/onboarding/onboardingRouteIds.ts";
import { isTasksPluginEnabled, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { tasksStateStore } from "@/plugins/tasks/tasksStateStore.ts";
import { listSidebarRooms } from "./sidebarRooms.ts";
import type { RecallDemo, RecallDemoRow } from "./spotlightRecallDemo.ts";
import "./spotlight.css";

interface SpotlightEntry {
  id: string;
  section: "Channels" | "Messages" | "Commands" | "Tasks" | "Projects & Goals" | "Views";
  label: string;
  subtitle?: string;
  keywords?: string;
  badge?: string;
  icon: ReactNode;
  run: () => void;
}

const SECTION_ORDER: SpotlightEntry["section"][] = ["Channels", "Messages", "Commands", "Tasks", "Projects & Goals", "Views"];

/** How each group reads in Search & Recall (W4.4). */
const SECTION_LABEL: Record<SpotlightEntry["section"], string> = {
  Channels: "Chats",
  Messages: "Messages",
  Commands: "Commands",
  Tasks: "Tasks",
  "Projects & Goals": "Projects & goals",
  Views: "Pages",
};

const MAX_MESSAGE_HITS = 8;
const MESSAGE_SEARCH_DEBOUNCE_MS = 80;

/** The filter pills. Notes, People and Files need Recall's own search, which only the preview draws for now. */
type RecallFilter = "all" | "chats" | "notes" | "tasks" | "people" | "files";
const LIVE_FILTERS: readonly RecallFilter[] = ["all", "chats", "tasks"];
const DEMO_FILTERS: readonly RecallFilter[] = ["all", "chats", "notes", "tasks", "people", "files"];
const FILTER_LABEL: Record<RecallFilter, string> = {
  all: "All",
  chats: "Chats",
  notes: "Notes",
  tasks: "Tasks",
  people: "People",
  files: "Files",
};

function inFilter(section: SpotlightEntry["section"], filter: RecallFilter): boolean {
  if (filter === "all") return true;
  if (filter === "chats") return section === "Channels" || section === "Messages";
  if (filter === "tasks") return section === "Tasks" || section === "Projects & Goals";
  return false;
}

function buildMessageSnippet(text: string, query: string, maxLen = 140): string {
  const s = text.replace(/\s+/g, " ").trim();
  if (s.length <= maxLen) return s;
  const lower = s.toLowerCase();
  let at = -1;
  for (const t of query
    .toLowerCase()
    .split(/\s+/)
    .filter((w) => w.length >= 2)) {
    const i = lower.indexOf(t);
    if (i !== -1 && (at === -1 || i < at)) at = i;
  }
  if (at === -1) return `${s.slice(0, maxLen - 1).trimEnd()}…`;
  const start = Math.max(0, at - 46);
  const end = Math.min(s.length, start + maxLen);
  return `${start > 0 ? "…" : ""}${s.slice(start, end).trim()}${end < s.length ? "…" : ""}`;
}

function demoRowInFilter(row: RecallDemoRow, filter: RecallFilter): boolean {
  return filter === "all" || row.kind === filter;
}

/** Marks the words you typed (or the frame's phrase) in a result line. */
function Marked({ text, phrase, query }: { text: string; phrase?: string; query: string }) {
  const needles = phrase
    ? [phrase]
    : query
        .toLowerCase()
        .split(/\s+/)
        .filter((w) => w.length >= 2);
  if (needles.length === 0) return <>{text}</>;
  const escaped = needles.map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const parts = text.split(new RegExp(`(${escaped.join("|")})`, "gi"));
  return <>{parts.map((part, i) => (i % 2 === 1 ? <mark key={i}>{part}</mark> : part))}</>;
}

function DemoFace({ face }: { face: RecallDemoRow["face"] }) {
  if ("role" in face) return <CastTile role={face.role} size={32} radius={10} />;
  if ("initials" in face) return <InitialsTile name={face.initials.split("").join(" ")} size={32} radius={16} />;
  return (
    <span className="sp-tl" aria-hidden="true">
      <Icon name={face.icon} className="h-4 w-4" />
    </span>
  );
}

function fuzzyMatch(query: string, haystacks: readonly (string | undefined | null)[]): boolean {
  if (!query) return true;
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const joined = haystacks.filter(Boolean).join(" ").toLowerCase();
  return words.every((w) => joined.includes(w));
}

export interface SpotlightDialogProps {
  isMac: boolean;
  devToolsEnabled?: boolean;
}

/** `Cmd/Ctrl+K` quick-jump spotlight palette across rooms, commands, tasks, projects, and views. */
export function SpotlightDialog({ isMac, devToolsEnabled = false }: SpotlightDialogProps) {
  const store = useWorkspaceStoreApi();
  const open = useWorkspace((s) => s.spotlightOpen);
  const primaryUrl = useWorkspace((s) => s.primaryUrl);
  const state = useWorkspace((s) => s.state);
  const roomNotificationsByRoom = useWorkspace((s) => s.roomNotificationsByRoom);
  const busySendMode = useWorkspace((s) => s.busySendMode);
  const showContextIndicator = useWorkspace((s) => s.showContextIndicator);
  const developerMode = useWorkspace((s) => s.developerMode);
  const plugins = useWorkspace((s) => s.plugins);
  const pluginsLoaded = useWorkspace((s) => s.pluginsLoaded);
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const { scheme, setAppearance } = useTheme();

  const [query, setQuery] = useState("");
  const [selectedIdx, setSelectedIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const [filter, setFilter] = useState<RecallFilter>("all");
  const demo = useWarmDemo();
  const [recallDemo, setRecallDemo] = useState<RecallDemo | null>(null);
  const [messageHits, setMessageHits] = useState<Array<MirrorMessageSearchHit & { snippet: string }>>([]);
  const searchSeqRef = useRef(0);
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);

  // The preview's Recall answer loads only when the preview asks for it.
  useEffect(() => {
    if (!demo || !open || recallDemo) return;
    let live = true;
    import("./spotlightRecallDemo.ts")
      .then((m) => {
        if (live) setRecallDemo(m.RECALL_DEMO);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [demo, open, recallDemo]);

  useEffect(() => {
    if (!open) return undefined;
    setQuery("");
    setSelectedIdx(0);
    setFilter("all");
    const id = requestAnimationFrame(() => inputRef.current?.focus());
    return () => cancelAnimationFrame(id);
  }, [open]);

  const close = useCallback(() => store.getState().setSpotlightOpen(false), [store]);
  const go = useCallback(
    (route: DesktopRoute) => {
      store.getState().navigate(route);
      close();
    },
    [close, store],
  );
  const openRoom = useCallback(
    (roomId: number) => {
      store.getState().selectRoom(roomId);
      close();
    },
    [close, store],
  );
  const roomBadge = useCallback(
    (id: number, name: string, notif?: { icon?: Parameters<typeof RoomIconBadge>[0]["icon"] } | null) => (
      <RoomIconBadge icon={(roomNotificationsByRoom[id] ?? notif ?? null)?.icon} roomName={name} roomKey={String(id)} size="xs" />
    ),
    [roomNotificationsByRoom],
  );
  const mutedIcon = (name: IconName) => <Icon name={name} className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />;

  const allItems = useMemo<SpotlightEntry[]>(() => {
    const items: SpotlightEntry[] = [];
    for (const room of state?.rooms ?? []) {
      const device = room.deviceName?.trim() || (room.deviceIsCloud ? "Cloud" : "");
      const pr = room.prNumber != null ? `#${room.prNumber}` : "";
      const meta = [room.projectName?.trim(), device, room.branch?.trim(), pr].filter(Boolean);
      const base = room.doing ?? (room.unread > 0 ? `${room.unread} unread` : null);
      items.push({
        id: `room-${room.id}`,
        section: "Channels",
        label: room.name,
        subtitle: [base, meta.join(" · ")].filter(Boolean).join(" · ") || "Channel",
        keywords: room.prNumber != null ? `${room.prNumber} ${pr}` : undefined,
        badge: room.busy ? "Active" : undefined,
        icon: roomBadge(room.id, room.name, room.notifications),
        run: () => openRoom(room.id),
      });
    }

    items.push(
      {
        id: "cmd-new-thread",
        section: "Commands",
        label: "New Thread",
        subtitle: "Start a new thread with a chosen project, device, and model",
        badge: isMac ? "⌘N" : "Ctrl+N",
        icon: <Icon name="square-pen" className="h-3.5 w-3.5 text-[var(--eh-text)]" />,
        run: () => go({ kind: "newThread", spaceId: activeSpaceId ?? undefined }),
      },
      ...(isTasksPluginEnabled()
        ? [
            {
              id: "cmd-new-task",
              section: "Commands" as const,
              label: "New Task",
              subtitle: "Add a task to your own list",
              icon: <Icon name="plus" className="h-3.5 w-3.5 text-[var(--eh-text)]" />,
              run: () => {
                close();
                tasksStateStore.getState().openTaskLauncher({ mode: "create" });
              },
            },
            {
              id: "cmd-run-task-on-device",
              section: "Commands" as const,
              label: "Run on Device",
              subtitle: "Start agent work on one of your devices, in a channel, folder or worktree",
              icon: <Icon name="laptop" className="h-3.5 w-3.5 text-[var(--eh-text)]" />,
              run: () => {
                close();
                tasksStateStore.getState().openTaskLauncher({ mode: "run" });
              },
            },
          ]
        : []),
      {
        id: "cmd-sidebar",
        section: "Commands",
        label: "Toggle sidebar",
        subtitle: "Collapse or reveal the navigation sidebar",
        badge: isMac ? "⌘\\" : "Ctrl+\\",
        icon: mutedIcon("panel-left"),
        run: () => {
          store.getState().toggleSidebar();
          close();
        },
      },
      {
        id: "cmd-theme",
        section: "Commands",
        label: scheme === "dark" ? "Switch to Morning" : "Switch to Evening",
        subtitle: "Morning is light, Evening is dark",
        icon: mutedIcon(scheme === "dark" ? "sun" : "moon"),
        run: () => {
          const next = scheme === "dark" ? "light" : "dark";
          setAppearance(next);
          store
            .getState()
            .syncThemeToServer({ appearance: next })
            .catch(() => undefined);
          close();
        },
      },
      {
        id: "cmd-busy-mode",
        section: "Commands",
        label: `Message queue mode: ${busySendMode === "interrupt" ? "Switch to Queue" : "Switch to Interrupt & send"}`,
        subtitle: "Control what Enter does while an answer is streaming",
        icon: mutedIcon("command"),
        run: () => {
          store
            .getState()
            .setBusySendMode(busySendMode === "interrupt" ? "queue" : "interrupt")
            .catch(() => undefined);
          close();
        },
      },
      {
        id: "cmd-context-indicator",
        section: "Commands",
        label: `Context indicator: ${showContextIndicator ? "Hide" : "Show"}`,
        subtitle: "Toggle the compact context window ring in the composer",
        icon: mutedIcon("command"),
        run: () => {
          store
            .getState()
            .setShowContextIndicator(!showContextIndicator)
            .catch(() => undefined);
          close();
        },
      },
      {
        id: "cmd-connect",
        section: "Commands",
        label: "Connect or switch device…",
        subtitle: "Open device pairing and local service settings",
        icon: mutedIcon("plug-zap"),
        run: () => go({ kind: "connect" }),
      },
      ...(devToolsEnabled
        ? [
            {
              id: "cmd-gallery",
              section: "Commands" as const,
              label: "Open Design System Gallery",
              subtitle: "Inspect semantic tokens and interactive components",
              icon: <Icon name="palette" className="h-3.5 w-3.5 text-[var(--eh-text)]" />,
              run: () => go({ kind: "gallery" }),
            },
          ]
        : []),
    );

    const tasksEnabled = isTasksPluginEnabled();
    if (tasksEnabled) {
      for (const issue of state?.issues ?? []) {
        items.push({
          id: `task-${issue.id}`,
          section: "Tasks",
          label: `${issue.key} · ${issue.title}`,
          subtitle: issue.project ?? issue.status,
          badge: issue.status,
          icon: mutedIcon("check-square"),
          run: () => {
            openThreadInPane(store, { kind: "task", taskId: issue.id });
            close();
          },
        });
      }

      for (const project of state?.projects ?? []) {
        items.push({
          id: `project-${project.id}`,
          section: "Projects & Goals",
          label: project.name,
          subtitle: `${project.open} open tasks · ${project.status}`,
          icon: mutedIcon("folder-kanban"),
          run: () => go({ kind: "extension", routeId: TASKS_ROUTE_IDS.projectDetail, params: { projectId: String(project.id) } }),
        });
      }

      for (const goal of state?.goals ?? []) {
        items.push({
          id: `goal-${goal.id}`,
          section: "Projects & Goals",
          label: goal.title,
          subtitle: goal.why,
          icon: mutedIcon("target"),
          run: () => go({ kind: "extension", routeId: TASKS_ROUTE_IDS.goalDetail, params: { goalId: String(goal.id) } }),
        });
      }
    }

    const emberName = state?.emberName?.name?.trim() || "OpenSecond";
    items.push({
      id: "view-agent-activity",
      section: "Views",
      label: `What ${emberName} is doing`,
      subtitle: "Running and scheduled agent work, across channels",
      icon: mutedIcon("activity"),
      run: () => go({ kind: "settings", pane: "activity" }),
    });
    if (tasksEnabled) {
      items.push(
        {
          id: "view-my-tasks",
          section: "Views",
          label: "Today",
          subtitle: "Your tasks pinned, due today or late",
          icon: mutedIcon("sun"),
          run: () => go({ kind: "extension", routeId: TASKS_ROUTE_IDS.tasks, params: { viewId: "today" } }),
        },
        {
          id: "view-needs",
          section: "Views",
          label: "Needs You",
          subtitle: "Prioritized decisions, asks, and inline approval cards grouped by urgency.",
          icon: mutedIcon("arrow-right"),
          run: () => go({ kind: "extension", routeId: TASKS_ROUTE_IDS.needsYou }),
        },
        {
          id: "view-tasks",
          section: "Views",
          label: "Tasks",
          subtitle: "Your own tasks: Today, Upcoming, Anytime and Done.",
          icon: mutedIcon("arrow-right"),
          run: () => go({ kind: "extension", routeId: TASKS_ROUTE_IDS.tasks }),
        },
        {
          id: "view-projects",
          section: "Views",
          label: "Projects",
          subtitle: "Active, paused, and archived projects with areas, priorities, and deadlines.",
          icon: mutedIcon("arrow-right"),
          run: () => go({ kind: "extension", routeId: TASKS_ROUTE_IDS.projects }),
        },
        {
          id: "view-goals",
          section: "Views",
          label: "Goals",
          subtitle: "Ultimate concern and ranked goals with weekly progress rings.",
          icon: mutedIcon("arrow-right"),
          run: () => go({ kind: "extension", routeId: TASKS_ROUTE_IDS.goals }),
        },
        {
          id: "view-report",
          section: "Views",
          label: "Weekly Report",
          subtitle: "Eight-week throughput trend, goal rollups, and finished work.",
          icon: mutedIcon("arrow-right"),
          run: () => go({ kind: "extension", routeId: TASKS_ROUTE_IDS.weekly }),
        },
      );
    }

    const agentsEnabled = isAgentsPluginEnabled();
    // Settings panes that used to sit in the sidebar: each opens straight to its pane.
    const settingsPanes: Array<[SettingsPane, string, string, IconName]> = [
      ["extensions", "Extensions", "Enable or disable official extensions like Tasks, Calendar, Diary, Browser, and Focus.", "layers"],
      ["connections", "Connections", "Connected apps, model accounts, plugins, and integrations.", "plug-zap"],
      ["devices", "Devices & servers", "Your home device, paired computers, and pairing codes.", "laptop"],
      ...(agentsEnabled
        ? ([["agents", "Teammates & approvals", "Teammates and agents, approval policies, trusted approvers.", "bot"]] as Array<
            [SettingsPane, string, string, IconName]
          >)
        : []),
      ["aboutYou", "Memory", "What OpenSecond remembers about you, lessons, and exports.", "heart-handshake"],
      ["activity", "Activity & scheduled", "Background jobs, workers, services, watches, and scheduled runs.", "activity"],
    ];
    if (agentsEnabled) {
      items.push({
        id: "view-teammates",
        section: "Views",
        label: "Teammates",
        subtitle: "Who works with you, what each one knows, and what it may do.",
        icon: mutedIcon("users"),
        run: () => go({ kind: "extension", routeId: TEAMMATES_PAGE_ROUTE_ID }),
      });
    }
    for (const [pane, label, subtitle, icon] of settingsPanes) {
      items.push({
        id: pane === "connections" ? "view-connections" : `settings-${pane}`,
        section: "Views",
        label,
        subtitle,
        icon: mutedIcon(icon),
        run: () => go({ kind: "settings", pane }),
      });
    }

    void kernelVersion;
    const loadedPlugins = pluginsLoaded ? plugins : null;
    const isServerPluginActive = (pluginId: string): boolean => {
      if (!loadedPlugins || loadedPlugins.length === 0) return true;
      const found = loadedPlugins.find((p) => p.id === pluginId);
      return found ? found.enabled : true;
    };
    if (isCalendarPluginEnabled() && isServerPluginActive("calendar")) {
      items.push({
        id: "view-calendar",
        section: "Views",
        label: "Calendar",
        subtitle: "Day, week, and month view of calendar events and task deadlines.",
        icon: mutedIcon("arrow-right"),
        run: () => go({ kind: "extension", routeId: CALENDAR_PAGE_ROUTE_ID }),
      });
    }
    if (isDiaryPluginEnabled() && isServerPluginActive("notes") && isServerPluginActive("diary")) {
      items.push(
        {
          id: "view-diary",
          section: "Views",
          label: "Diary",
          subtitle: "Daily notes and assistant journal entries.",
          icon: mutedIcon("arrow-right"),
          run: () => go({ kind: "extension", routeId: DIARY_PAGE_ROUTE_ID }),
        },
        {
          id: "view-note",
          section: "Views",
          label: "Quick Note",
          subtitle: "Fast distraction-free note capture saved directly to the diary.",
          icon: mutedIcon("arrow-right"),
          run: () => go({ kind: "extension", routeId: DIARY_QUICK_NOTE_ROUTE_ID }),
        },
      );
    }
    if (isBrowserPluginEnabled() && isServerPluginActive("hands") && isServerPluginActive("browser")) {
      items.push({
        id: "view-browser",
        section: "Views",
        label: "Live Browser",
        subtitle: "Remote browser viewport with live frames and Take Over controls.",
        icon: mutedIcon("arrow-right"),
        run: () => go({ kind: "extension", routeId: BROWSER_PAGE_ROUTE_ID }),
      });
    }
    if (isMemoryPluginEnabled() && isServerPluginActive("memory")) {
      items.push({
        id: "view-memory",
        section: "Views",
        label: "Memory",
        subtitle: "What OpenSecond knows, what waits for a check, and what it is learning.",
        icon: mutedIcon("arrow-right"),
        run: () => go({ kind: "extension", routeId: MEMORY_PAGE_ROUTE_ID }),
      });
    }
    if (isOnboardingPluginEnabled() && isServerPluginActive("onboarding")) {
      items.push({
        id: "view-onboarding",
        section: "Views",
        label: "Setup Wizard",
        subtitle: "Guided setup for your Home device, remote pairing, model provider, and mobile reach.",
        icon: mutedIcon("arrow-right"),
        run: () => go({ kind: "extension", routeId: ONBOARDING_PAGE_ROUTE_ID }),
      });
    }
    if (isJobqPluginEnabled() && isServerPluginActive("jobq")) {
      items.push({
        id: "view-jobq",
        section: "Views",
        label: "Job Queue",
        subtitle: "Multi-machine distributed build, test, Playwright, mobile, and GPU batch queue.",
        icon: mutedIcon("activity"),
        run: () => go({ kind: "extension", routeId: JOBQ_PAGE_ROUTE_ID }),
      });
    }
    if (developerMode && isLabPluginEnabled() && isServerPluginActive("lab")) {
      items.push({
        id: "view-lab",
        section: "Views",
        label: "Lab",
        subtitle: "Developer Mode: the math behind each gate, the scoreboard, labels and a 7-day replay.",
        icon: mutedIcon("arrow-right"),
        run: () => go({ kind: "extension", routeId: LAB_PAGE_ROUTE_ID }),
      });
    }
    const simpleViews: RouteKind[] = ["approvals", "people", "environment", "settings"];
    for (const kind of simpleViews) {
      const meta = PHASE_ROUTE_META[kind];
      items.push({
        id: `view-${kind}`,
        section: "Views",
        label: meta.label,
        subtitle: meta.summary,
        icon: mutedIcon(kind === "settings" ? "settings" : "arrow-right"),
        run: () => go({ kind } as DesktopRoute),
      });
    }

    return items;
  }, [
    state,
    roomBadge,
    openRoom,
    isMac,
    scheme,
    busySendMode,
    showContextIndicator,
    setAppearance,
    store,
    close,
    go,
    devToolsEnabled,
    developerMode,
    activeSpaceId,
    plugins,
    pluginsLoaded,
    kernelVersion,
  ]);

  const trimmedQuery = query.trim();
  const canSearchMessages = open && !demo && Boolean(primaryUrl) && trimmedQuery.length >= 2 && (filter === "all" || filter === "chats");
  const showRecall = Boolean(
    demo && recallDemo && trimmedQuery.length >= 3 && recallDemo.triggers.some((t) => trimmedQuery.toLowerCase().includes(t)),
  );

  useEffect(() => {
    searchSeqRef.current += 1;
    const reqId = searchSeqRef.current;
    if (!canSearchMessages || !primaryUrl) {
      setMessageHits([]);
      return undefined;
    }
    let cancelled = false;
    const timer = setTimeout(() => {
      const searchFn = getDesktopBridge().mirror?.searchMessages;
      if (!searchFn) {
        if (!cancelled && reqId === searchSeqRef.current) setMessageHits([]);
        return;
      }
      const endSearch = desktopPerf.startSpan("fts_search", { queryLen: trimmedQuery.length });
      searchFn(primaryUrl, trimmedQuery)
        .then((hits) => {
          endSearch({
            hitCount: Array.isArray(hits) ? hits.length : 0,
            stale: cancelled || reqId !== searchSeqRef.current,
          });
          if (cancelled || reqId !== searchSeqRef.current) return;
          setMessageHits(
            Array.isArray(hits)
              ? hits.slice(0, MAX_MESSAGE_HITS).map((hit) => ({
                  ...hit,
                  snippet: buildMessageSnippet(hit.text, trimmedQuery),
                }))
              : [],
          );
        })
        .catch(() => {
          endSearch({ hitCount: 0, error: true });
          if (!cancelled && reqId === searchSeqRef.current) setMessageHits([]);
        });
    }, MESSAGE_SEARCH_DEBOUNCE_MS);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [canSearchMessages, primaryUrl, trimmedQuery]);

  const messageEntries = useMemo<SpotlightEntry[]>(() => {
    if (!canSearchMessages || messageHits.length === 0) return [];
    const roomsById = new Map((state?.rooms ?? []).map((room) => [room.id, room]));
    return messageHits.map((hit) => {
      const room = roomsById.get(hit.roomId);
      const roomName = room?.name ?? (hit.roomId === 1 ? "OpenSecond" : `Room #${hit.roomId}`);
      return {
        id: `msg-${hit.roomId}-${hit.messageId}`,
        section: "Messages",
        label: roomName,
        subtitle: hit.snippet,
        icon: roomBadge(hit.roomId, roomName, room?.notifications),
        run: () => openRoom(hit.roomId),
      };
    });
  }, [canSearchMessages, messageHits, openRoom, roomBadge, state?.rooms]);

  const filtered = useMemo(() => {
    const trimmed = query.trim();
    if (!trimmed) {
      const preferredIds = [
        "cmd-new-thread",
        "room-1",
        "cmd-new-task",
        "cmd-run-task-on-device",
        "view-needs",
        "view-tasks",
        ...(devToolsEnabled ? ["view-settings", "cmd-gallery"] : ["settings-devices", "view-note"]),
      ];
      const byId = new Map(allItems.map((item) => [item.id, item]));
      const curated: SpotlightEntry[] = [];
      for (const id of preferredIds) {
        const hit = byId.get(id);
        if (hit) curated.push(hit);
      }
      if (curated.length < 8) {
        for (const item of allItems) {
          if (curated.length >= 8) break;
          if (!curated.some((c) => c.id === item.id)) {
            curated.push(item);
          }
        }
      }
      return curated.slice(0, 8).filter((item) => inFilter(item.section, filter));
    }
    const matched = allItems.filter(
      (item) => inFilter(item.section, filter) && fuzzyMatch(trimmed, [item.label, item.subtitle, item.keywords, item.section, item.badge]),
    );
    return matched.slice(0, 24);
  }, [allItems, devToolsEnabled, filter, query]);

  const displayedEntries = useMemo(() => {
    const combined = messageEntries.length > 0 ? [...filtered, ...messageEntries] : filtered;
    return SECTION_ORDER.flatMap((section) => combined.filter((item) => item.section === section));
  }, [filtered, messageEntries]);

  // In the preview, Recall's answer and what it found come first; the usual results follow.
  const demoRows = useMemo<{ label: string; rows: RecallDemoRow[] }[]>(
    () =>
      showRecall && recallDemo
        ? recallDemo.groups
            .map((g) => ({ label: g.label, rows: g.rows.filter((r) => demoRowInFilter(r, filter)) }))
            .filter((g) => g.rows.length > 0)
        : [],
    [filter, recallDemo, showRecall],
  );
  const demoFlat = useMemo(() => demoRows.flatMap((g) => g.rows), [demoRows]);
  const shownCount = demoFlat.length + (showRecall ? 0 : displayedEntries.length);
  const safeIdx = shownCount === 0 ? -1 : Math.min(selectedIdx, shownCount - 1);

  useEffect(() => {
    if (!open || safeIdx < 0) return;
    const el = listRef.current?.querySelector<HTMLElement>(`[data-spotlight-idx="${safeIdx}"]`);
    el?.scrollIntoView?.({ block: "nearest" });
  }, [open, safeIdx]);

  const openDemoRow = (row: RecallDemoRow) => {
    const st = store.getState();
    if (row.open.kind === "person") st.navigate({ kind: "person", personId: row.open.personId });
    else if (row.open.kind === "room") st.selectRoom(row.open.roomId);
    else st.navigate(row.open);
    close();
  };

  /** ⌘↵: ask the Lead in its own chat, with the question already written. */
  const askLead = () => {
    if (!trimmedQuery) return;
    const st = store.getState();
    const mainId = listSidebarRooms(st.state?.rooms ?? [], st.state?.agents).mainRoom?.id ?? 1;
    st.selectRoom(mainId);
    st.setDraft(mainId, trimmedQuery);
    close();
  };

  const runAt = (idx: number) => {
    if (idx < 0) return;
    if (idx < demoFlat.length) openDemoRow(demoFlat[idx]!);
    else displayedEntries[idx - demoFlat.length]?.run();
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (shownCount > 0) setSelectedIdx((prev) => (prev + 1) % shownCount);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (shownCount > 0) setSelectedIdx((prev) => (prev - 1 + shownCount) % shownCount);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (e.metaKey || e.ctrlKey) askLead();
      else runAt(safeIdx);
    }
  };

  const tasksEnabled = !pluginsLoaded || isTasksPluginEnabled();
  const filters = demo ? DEMO_FILTERS : tasksEnabled ? LIVE_FILTERS : LIVE_FILTERS.filter((f) => f !== "tasks");
  const scope =
    demo && recallDemo
      ? recallDemo.scope
      : activeSpaceId > 1
        ? (spaces.find((sp) => sp.id === activeSpaceId)?.name ?? "This space")
        : spaces.length > 1
          ? "All spaces"
          : null;

  let runningFlatIdx = demoFlat.length - 1;
  let demoIdx = -1;

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) close();
      }}
      size="lg"
      className="eh-palette-enter sp-box"
    >
      <div onKeyDown={handleKeyDown} data-testid="spotlight-dialog" data-look="w4.4" className="flex flex-col">
        <div className="sp-q">
          <Icon name="search" className="h-[18px] w-[18px] shrink-0" aria-hidden="true" />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelectedIdx(0);
            }}
            placeholder={
              tasksEnabled ? "Search or ask: chats, notes, tasks, people, files" : "Search or ask: chats, commands, pages, settings"
            }
            aria-label="Search channels, commands, tasks, projects, and views"
            data-testid="spotlight-input"
          />
          <button type="button" className="sp-ks" aria-label="Close search" onClick={close}>
            esc
          </button>
        </div>

        <div className="sp-f">
          <div role="radiogroup" aria-label="Search in" className="sp-seg" data-testid="spotlight-filters">
            {filters.map((f) => (
              <button
                key={f}
                type="button"
                role="radio"
                aria-checked={filter === f}
                data-testid={`spotlight-filter-${f}`}
                onClick={() => {
                  setFilter(f);
                  setSelectedIdx(0);
                  inputRef.current?.focus();
                }}
              >
                {FILTER_LABEL[f]}
              </button>
            ))}
          </div>
          {scope && (
            <span className="sp-xs ml-auto" data-testid="spotlight-scope">
              {scope}
            </span>
          )}
        </div>

        {showRecall && recallDemo && filter === "all" && (
          <section aria-label="Answer" data-testid="spotlight-answer" className="sp-ans">
            <div className="flex items-center gap-2.5">
              <CastTile role="lead" size={24} radius={7} />
              <b className="text-list">Answer</b>
              <span className="sp-xs">{recallDemo.answer.from}</span>
            </div>
            <p>{recallDemo.answer.parts.map((part, i) => (part.bold ? <b key={i}>{part.text}</b> : <span key={i}>{part.text}</span>))}</p>
            <div className="mt-2.5 flex flex-wrap gap-1.5">
              {recallDemo.sources.map((src) => (
                <span key={src.label} className="sp-src">
                  <Icon name={src.icon} className="h-3.5 w-3.5" aria-hidden="true" />
                  {src.label}
                </span>
              ))}
            </div>
          </section>
        )}

        <div ref={listRef} className="sp-list" role="listbox" aria-label="Spotlight results">
          {demoRows.map((g) => (
            <div key={g.label}>
              <div className="sp-lbl">{g.label}</div>
              {g.rows.map((row) => {
                demoIdx += 1;
                const idx = demoIdx;
                const active = idx === safeIdx;
                return (
                  <button
                    key={row.id}
                    type="button"
                    role="option"
                    aria-selected={active}
                    data-spotlight-idx={idx}
                    data-testid={`spotlight-recall-${row.id}`}
                    onMouseEnter={() => setSelectedIdx(idx)}
                    onClick={() => openDemoRow(row)}
                    className="sp-row"
                  >
                    <DemoFace face={row.face} />
                    <span className="min-w-0 flex-1">
                      <b>{row.title}</b>
                      <small>
                        <Marked text={row.detail} phrase={row.hl} query="" />
                      </small>
                    </span>
                    <span className="sp-xs">{active && !row.meta ? "↵" : row.meta}</span>
                  </button>
                );
              })}
            </div>
          ))}

          {!showRecall &&
            (displayedEntries.length === 0 ? (
              <div className="px-4 py-8 text-center text-list text-[var(--eh-text-faint)]">
                {trimmedQuery ? `No matches for “${trimmedQuery}”.` : "Nothing here yet."}
              </div>
            ) : (
              SECTION_ORDER.map((section) => {
                const entries = displayedEntries.filter((item) => item.section === section);
                if (entries.length === 0) return null;
                return (
                  <div key={section}>
                    <div className="sp-lbl">{SECTION_LABEL[section]}</div>
                    {entries.map((item) => {
                      runningFlatIdx += 1;
                      const idx = runningFlatIdx;
                      const active = idx === safeIdx;
                      return (
                        <button
                          key={item.id}
                          type="button"
                          role="option"
                          aria-selected={active}
                          data-spotlight-idx={idx}
                          data-testid={item.section === "Messages" ? `spotlight-${item.id}` : undefined}
                          onMouseEnter={() => setSelectedIdx(idx)}
                          onClick={item.run}
                          className="sp-row"
                        >
                          <span className="sp-tl" aria-hidden="true">
                            {item.icon}
                          </span>
                          <span className="min-w-0 flex-1">
                            <b>
                              <Marked text={item.label} query={trimmedQuery} />
                            </b>
                            {item.subtitle && (
                              <small>
                                <Marked text={item.subtitle} query={trimmedQuery} />
                              </small>
                            )}
                          </span>
                          <span className="sp-xs">{item.badge ?? (active ? "↵" : "")}</span>
                        </button>
                      );
                    })}
                  </div>
                );
              })
            ))}
          {trimmedQuery.length > 0 && <PluginSlot slot="command.palette" context={{ query, onClose: close }} className="mt-2" />}
        </div>

        <div className="sp-ft">
          <span className="sp-xs flex items-center gap-1">
            <span className="sp-ks">↑</span> <span className="sp-ks">↓</span> move
          </span>
          <span className="sp-xs flex items-center gap-1">
            <span className="sp-ks">↵</span> open
          </span>
          <button
            type="button"
            data-testid="spotlight-ask"
            disabled={!trimmedQuery}
            onClick={askLead}
            className={cn("sp-xs flex items-center gap-1", trimmedQuery && "hover:text-[var(--eh-text)]")}
          >
            <span className="sp-ks">{isMac ? "⌘↵" : "Ctrl+↵"}</span> ask OpenSecond
          </button>
          <span className="sp-xs ml-auto">Recall searches chats, notes, tasks, people and files</span>
          <span className="sr-only" aria-live="polite">
            {shownCount} shown
          </span>
        </div>
      </div>
    </Dialog>
  );
}
