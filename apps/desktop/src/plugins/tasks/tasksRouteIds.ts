// License: PolyForm-Noncommercial-1.0.0

import type { ClientActivationEvent, ClientRouteDecl, ClientUiSlotDecl } from "@opensecond/client-kernel";
import type { DesktopRoute } from "@/app/routes.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

/** Canonical extension route identifiers registered by the Tasks Desktop plugin. */
export const TASKS_ROUTE_IDS = {
  tasks: "tasks.list",
  taskDetail: "tasks.detail",
  issues: "tasks.issues",
  issueDetail: "tasks.issue-detail",
  projects: "tasks.projects",
  projectDetail: "tasks.project-detail",
  goals: "tasks.goals",
  goalDetail: "tasks.goal-detail",
  weekly: "tasks.weekly",
  needsYou: "tasks.needs-you",
  working: "tasks.working",
  newTab: "tasks.new-tab",
  session: "tasks.session",
} as const;

export type TasksRouteId = (typeof TASKS_ROUTE_IDS)[keyof typeof TASKS_ROUTE_IDS];

const TASKS_ROUTE_ID_SET: ReadonlySet<string> = new Set(Object.values(TASKS_ROUTE_IDS));

/** Full manifest route declarations and deep-link aliases for all Tasks Desktop screens. */
export const TASKS_MANIFEST_ROUTES: readonly (ClientRouteDecl & { readonly aliases: readonly string[] })[] = [
  {
    routeId: TASKS_ROUTE_IDS.tasks,
    title: "Tasks",
    presentation: "screen",
    aliases: ["tasks", "tasks/:viewId", "task", "with-agent", "my-tasks", "sessions", "session"],
  },
  {
    routeId: TASKS_ROUTE_IDS.taskDetail,
    title: "Task Detail",
    presentation: "screen",
    aliases: ["task/:taskId", "tasks/item/:taskId"],
  },
  {
    routeId: TASKS_ROUTE_IDS.issues,
    title: "Issues",
    presentation: "screen",
    aliases: ["issues", "issues/board"],
  },
  {
    routeId: TASKS_ROUTE_IDS.issueDetail,
    title: "Issue",
    presentation: "screen",
    aliases: ["issues/:threadId"],
  },
  {
    routeId: TASKS_ROUTE_IDS.projects,
    title: "Projects",
    presentation: "screen",
    aliases: ["projects", "project"],
  },
  {
    routeId: TASKS_ROUTE_IDS.projectDetail,
    title: "Project",
    presentation: "screen",
    aliases: ["project/:projectId", "projects/:projectId"],
  },
  {
    routeId: TASKS_ROUTE_IDS.goals,
    title: "Goals",
    presentation: "screen",
    aliases: ["goals", "goal", "goals/compass"],
  },
  {
    routeId: TASKS_ROUTE_IDS.goalDetail,
    title: "Goal",
    presentation: "screen",
    aliases: ["goal/:goalId", "goals/:goalId"],
  },
  {
    routeId: TASKS_ROUTE_IDS.weekly,
    title: "Weekly Report",
    presentation: "screen",
    aliases: ["report", "weekly", "review"],
  },
  {
    routeId: TASKS_ROUTE_IDS.needsYou,
    title: "Needs You",
    presentation: "screen",
    aliases: ["needs", "needs-you", "waiting"],
  },
  {
    routeId: TASKS_ROUTE_IDS.working,
    title: "Working",
    presentation: "screen",
    aliases: ["working"],
  },
  {
    routeId: TASKS_ROUTE_IDS.newTab,
    title: "New Tab",
    presentation: "screen",
    aliases: ["new-tab", "new-tab/:roomId"],
  },
  {
    routeId: TASKS_ROUTE_IDS.session,
    title: "Device Run",
    presentation: "screen",
    aliases: ["session/:sessionId"],
  },
];

/** UI slots contributed by the Tasks Desktop plugin. */
export const TASKS_MANIFEST_SLOTS: readonly ClientUiSlotDecl[] = [
  { slot: "sidebar_section", slotId: "tasks-sidebar", title: "Tasks", priority: 65 },
  { slot: "chat_header_action", slotId: "tasks-chat-header", title: "Tasks Header Actions", priority: 50 },
  { slot: "composer_action", slotId: "tasks-composer-action", title: "Tasks Composer Actions", priority: 50 },
  { slot: "chat_message_action", slotId: "tasks-message-action", title: "Branch & Track Issue", priority: 60 },
  { slot: "command_palette", slotId: "tasks-commands", title: "Tasks & Goals", priority: 75 },
  { slot: "settings_panel", slotId: "tasks-settings", title: "Tasks & Goals", priority: 55 },
];

/** Lazy activation triggers ensuring `@opensecond/ext-tasks/desktop` stays out of Entry JS until needed. */
export const TASKS_ACTIVATION_EVENTS: readonly ClientActivationEvent[] = [
  "onSlot:sidebar_section",
  "onSlot:chat_header_action",
  "onSlot:composer_action",
  "onSlot:chat_message_action",
  "onSlot:command_palette",
  "onSlot:settings_panel",
  "onEvent:tasks.*",
  ...TASKS_MANIFEST_ROUTES.map((r): ClientActivationEvent => `onRoute:${r.routeId}`),
];

/** Returns `true` when the Tasks plugin is registered and currently enabled on the active Desktop kernel. */
export function isTasksPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled("tasks") ?? false;
}

/** Returns `true` when `route` is an extension route owned by the Tasks plugin. */
export function isTasksExtensionRoute(route: DesktopRoute): boolean {
  return route.kind === "extension" && TASKS_ROUTE_ID_SET.has(route.routeId);
}

/** Navigates to a Tasks extension route only when the Tasks plugin is enabled; returns whether navigation occurred. */
export function navigateToTasksRoute(
  navigate: (route: DesktopRoute) => void,
  routeId: TasksRouteId,
  params?: Record<string, string>,
): boolean {
  if (!isTasksPluginEnabled()) return false;
  navigate({
    kind: "extension",
    routeId,
    ...(params && Object.keys(params).length > 0 ? { params } : {}),
  });
  return true;
}
