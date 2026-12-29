import { lazy, type ReactNode } from "react";
import type { DesktopRoute } from "@/app/routes.ts";
import type { ThemePage } from "@/design-system/theme/types.ts";
import type { HutStatusSnapshot } from "@/shared/ipc.ts";

const BrowserPage = lazy(() => import("@/plugins/browser/DesktopBrowserPage.tsx").then((m) => ({ default: m.DesktopBrowserPage })));
const CalendarPage = lazy(() => import("@/plugins/calendar/DesktopCalendarPage.tsx").then((m) => ({ default: m.DesktopCalendarPage })));
const ConnectionsPage = lazy(() => import("./connections/ConnectionsPage.tsx").then((m) => ({ default: m.ConnectionsPage })));
const DiaryPage = lazy(() => import("@/plugins/diary/DesktopDiaryPage.tsx").then((m) => ({ default: m.DesktopDiaryPage })));
const GoalDetailPage = lazy(() => import("./goals/GoalDetailPage.tsx").then((m) => ({ default: m.GoalDetailPage })));
const GoalsPage = lazy(() => import("./goals/GoalsPage.tsx").then((m) => ({ default: m.GoalsPage })));
const PeoplePage = lazy(() => import("./people/PeoplePage.tsx").then((m) => ({ default: m.PeoplePage })));
const NodeDetailsView = lazy(() => import("./projects/NodeDetailsView.tsx").then((m) => ({ default: m.NodeDetailsView })));
const ProjectDetailPage = lazy(() => import("./projects/ProjectDetailPage.tsx").then((m) => ({ default: m.ProjectDetailPage })));
const ProjectsPage = lazy(() => import("./projects/ProjectsPage.tsx").then((m) => ({ default: m.ProjectsPage })));
const QuickNoteView = lazy(() => import("@/plugins/diary/DesktopQuickNote.tsx").then((m) => ({ default: m.DesktopQuickNoteView })));
const SettingsPage = lazy(() => import("./settings/SettingsPage.tsx").then((m) => ({ default: m.SettingsPage })));
const WeeklyReportPage = lazy(() => import("./weekly/WeeklyReportPage.tsx").then((m) => ({ default: m.WeeklyReportPage })));
const EnvironmentDetailPage = lazy(() => import("./working/EnvironmentDetailPage.tsx").then((m) => ({ default: m.EnvironmentDetailPage })));
const JobDetailPage = lazy(() => import("./working/JobDetailPage.tsx").then((m) => ({ default: m.JobDetailPage })));
const MemoryPage = lazy(() => import("./memory/MemoryPage.tsx").then((m) => ({ default: m.MemoryPage })));
const TeammatesPage = lazy(() => import("./teammates/TeammatesPage.tsx").then((m) => ({ default: m.TeammatesPage })));
const AppConnectPage = lazy(() => import("./connections/AppConnectPage.tsx").then((m) => ({ default: m.AppConnectPage })));
const AppAccountsPage = lazy(() => import("./connections/AppAccountsPage.tsx").then((m) => ({ default: m.AppAccountsPage })));
const SpacePage = lazy(() => import("./connections/SpacePage.tsx").then((m) => ({ default: m.SpacePage })));

export interface Phase4RouteContext {
  isMac: boolean;
  onStartHut: () => Promise<HutStatusSnapshot>;
  onStopHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
  onOpenExternal: (url: string) => void;
  onSyncServerTheme: (page: ThemePage) => void;
}

/** Renders any Phase 4 desktop route with code splitting so initial chat boot stays minimal. */
export function renderPhase4Route(route: DesktopRoute, ctx: Phase4RouteContext): ReactNode | null {
  switch (route.kind) {
    case "projects":
      return <ProjectsPage />;
    case "project":
      return <ProjectDetailPage projectId={route.projectId} />;
    case "goals":
      return <GoalsPage />;
    case "goal":
      return <GoalDetailPage goalId={route.goalId} />;
    case "people":
      return <PeoplePage />;
    case "person":
      return <PeoplePage initialPersonId={route.personId} />;
    case "report":
      return <WeeklyReportPage />;
    case "memory":
      return <MemoryPage />;
    case "teammates":
      return <TeammatesPage />;
    case "appConnect":
      return <AppConnectPage app={route.app} />;
    case "appAccounts":
      return <AppAccountsPage />;
    case "space":
      return <SpacePage spaceId={route.spaceId} />;
    case "machines":
      return (
        <SettingsPage
          initialPane="devices"
          isMac={ctx.isMac}
          onStartHut={ctx.onStartHut}
          onStopHut={ctx.onStopHut}
          onMintLocalPairCode={ctx.onMintLocalPairCode}
          onSyncServerTheme={ctx.onSyncServerTheme}
        />
      );
    case "environment":
      return <EnvironmentDetailPage environmentId={route.environmentId} />;
    case "jobs":
      return (
        <SettingsPage
          initialPane="activity"
          initialActivityTab="running"
          isMac={ctx.isMac}
          onStartHut={ctx.onStartHut}
          onStopHut={ctx.onStopHut}
          onMintLocalPairCode={ctx.onMintLocalPairCode}
          onSyncServerTheme={ctx.onSyncServerTheme}
        />
      );
    case "job":
      return <JobDetailPage jobId={route.jobId} />;
    case "scheduled":
      return (
        <SettingsPage
          initialPane="activity"
          initialActivityTab="scheduled"
          isMac={ctx.isMac}
          onStartHut={ctx.onStartHut}
          onStopHut={ctx.onStopHut}
          onMintLocalPairCode={ctx.onMintLocalPairCode}
          onSyncServerTheme={ctx.onSyncServerTheme}
        />
      );
    case "nodeDetails":
      return <NodeDetailsView roomId={route.roomId} />;
    case "settings":
      return (
        <SettingsPage
          initialPane={route.pane}
          initialPluginId={route.pluginId}
          initialAgentId={route.agentId}
          isMac={ctx.isMac}
          onStartHut={ctx.onStartHut}
          onStopHut={ctx.onStopHut}
          onMintLocalPairCode={ctx.onMintLocalPairCode}
          onSyncServerTheme={ctx.onSyncServerTheme}
        />
      );
    case "connections":
      return <ConnectionsPage />;
    case "calendar":
      return <CalendarPage />;
    case "diary":
      return <DiaryPage />;
    case "note":
      return <QuickNoteView />;
    case "browser":
      return <BrowserPage />;
    default:
      return null;
  }
}
