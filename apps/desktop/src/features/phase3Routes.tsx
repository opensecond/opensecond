import { lazy, type ReactNode } from "react";
import type { DesktopRoute } from "@/app/routes.ts";

const ApprovalDetailPage = lazy(() =>
  import("@/features/approvals/ApprovalDetailPage.tsx").then((m) => ({ default: m.ApprovalDetailPage })),
);
const ApprovalsPage = lazy(() => import("@/features/approvals/ApprovalsPage.tsx").then((m) => ({ default: m.ApprovalsPage })));

export type Phase3Route = Extract<DesktopRoute, { kind: "approvals" | "approval" }>;

export interface Phase3RouteRenderProps {
  isMac: boolean;
  onOpenExternal: (url: string) => void;
}

/** Single disjoint route registry for Core Phase 3 approval views. */
export function renderPhase3Route(route: Phase3Route): ReactNode {
  switch (route.kind) {
    case "approvals":
      return <ApprovalsPage agentId={route.agentId} />;
    case "approval":
      return <ApprovalDetailPage approvalId={route.approvalId} />;
  }
}
