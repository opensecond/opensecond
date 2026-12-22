import { lazy, type ReactNode } from "react";
import type { DesktopRoute } from "@/app/routes.ts";
const NeedsYouPage = lazy(() => import("@/features/needsYou/NeedsYouPage.tsx").then((m) => ({ default: m.NeedsYouPage })));

const ApprovalDetailPage = lazy(() =>
  import("@/features/approvals/ApprovalDetailPage.tsx").then((m) => ({ default: m.ApprovalDetailPage })),
);
const ApprovalsPage = lazy(() => import("@/features/approvals/ApprovalsPage.tsx").then((m) => ({ default: m.ApprovalsPage })));
const SessionDetailPage = lazy(() => import("@/features/sessions/SessionDetailPage.tsx").then((m) => ({ default: m.SessionDetailPage })));
const TaskDetailPage = lazy(() => import("@/features/tasks/TaskDetailPage.tsx").then((m) => ({ default: m.TaskDetailPage })));
const TasksPage = lazy(() => import("@/features/tasks/TasksPage.tsx").then((m) => ({ default: m.TasksPage })));

export type Phase3Route = Extract<DesktopRoute, { kind: "needs" | "tasks" | "task" | "session" | "approvals" | "approval" }>;

export interface Phase3RouteRenderProps {
  isMac: boolean;
  onOpenExternal: (url: string) => void;
}

/** Single disjoint route registry for all Phase 3 productivity views. */
export function renderPhase3Route(route: Phase3Route, { isMac, onOpenExternal }: Phase3RouteRenderProps): ReactNode {
  switch (route.kind) {
    case "needs":
      return <NeedsYouPage agentId={route.agentId} onOpenExternal={onOpenExternal} />;
    case "tasks":
      return <TasksPage initialViewId={route.viewId} initialOwner={route.owner} />;
    case "task":
      return <TaskDetailPage taskId={route.taskId} isMac={isMac} onOpenExternal={onOpenExternal} />;
    case "session":
      return (
        <SessionDetailPage
          sessionId={route.sessionId}
          agentId={route.agentId}
          transcript={route.transcript}
          isMac={isMac}
          onOpenExternal={onOpenExternal}
        />
      );
    case "approvals":
      return <ApprovalsPage agentId={route.agentId} />;
    case "approval":
      return <ApprovalDetailPage approvalId={route.approvalId} />;
  }
}
