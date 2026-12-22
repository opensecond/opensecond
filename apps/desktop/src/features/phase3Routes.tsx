import { lazy, type ReactNode } from "react";
import type { DesktopRoute } from "@/app/routes.ts";
import { SessionRouteRedirect, TaskRouteRedirect } from "@/features/chat/sidebar/LegacyThreadRedirect.tsx";

const NeedsYouPage = lazy(() => import("@/features/needsYou/NeedsYouPage.tsx").then((m) => ({ default: m.NeedsYouPage })));
const ApprovalDetailPage = lazy(() =>
  import("@/features/approvals/ApprovalDetailPage.tsx").then((m) => ({ default: m.ApprovalDetailPage })),
);
const ApprovalsPage = lazy(() => import("@/features/approvals/ApprovalsPage.tsx").then((m) => ({ default: m.ApprovalsPage })));
const TasksPage = lazy(() => import("@/features/tasks/TasksPage.tsx").then((m) => ({ default: m.TasksPage })));

export type Phase3Route = Extract<DesktopRoute, { kind: "needs" | "tasks" | "task" | "session" | "approvals" | "approval" }>;

export interface Phase3RouteRenderProps {
  isMac: boolean;
  onOpenExternal: (url: string) => void;
}

/** Single disjoint route registry for all Phase 3 productivity views; legacy task/session routes redirect into ThreadPane. */
export function renderPhase3Route(route: Phase3Route, { onOpenExternal }: Phase3RouteRenderProps): ReactNode {
  switch (route.kind) {
    case "needs":
      return <NeedsYouPage agentId={route.agentId} onOpenExternal={onOpenExternal} />;
    case "tasks":
      return <TasksPage initialViewId={route.viewId} initialOwner={route.owner} />;
    case "task":
      return <TaskRouteRedirect taskId={route.taskId} />;
    case "session":
      return <SessionRouteRedirect sessionId={route.sessionId} />;
    case "approvals":
      return <ApprovalsPage agentId={route.agentId} />;
    case "approval":
      return <ApprovalDetailPage approvalId={route.approvalId} />;
  }
}
