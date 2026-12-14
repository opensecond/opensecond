import { lazy, type ReactNode } from "react";
import type { DesktopRoute } from "@/app/routes.ts";
import type { ThemePage } from "@/design-system/theme/types.ts";
import type { HutStatusSnapshot, SessionTokens } from "@/shared/ipc.ts";

const BrowserPage = lazy(() => import("./browser/BrowserPage.tsx").then((m) => ({ default: m.BrowserPage })));
const CalendarPage = lazy(() => import("./calendar/CalendarPage.tsx").then((m) => ({ default: m.CalendarPage })));
const DiaryPage = lazy(() => import("./diary/DiaryPage.tsx").then((m) => ({ default: m.DiaryPage })));
const GoalDetailPage = lazy(() => import("./goals/GoalDetailPage.tsx").then((m) => ({ default: m.GoalDetailPage })));
const GoalsPage = lazy(() => import("./goals/GoalsPage.tsx").then((m) => ({ default: m.GoalsPage })));
const HutsPage = lazy(() => import("./huts/HutsPage.tsx").then((m) => ({ default: m.HutsPage })));
const OnboardingFlow = lazy(() => import("./onboarding/OnboardingFlow.tsx").then((m) => ({ default: m.OnboardingFlow })));
const PeoplePage = lazy(() => import("./people/PeoplePage.tsx").then((m) => ({ default: m.PeoplePage })));
const NodeDetailsView = lazy(() => import("./projects/NodeDetailsView.tsx").then((m) => ({ default: m.NodeDetailsView })));
const ProjectDetailPage = lazy(() => import("./projects/ProjectDetailPage.tsx").then((m) => ({ default: m.ProjectDetailPage })));
const ProjectsPage = lazy(() => import("./projects/ProjectsPage.tsx").then((m) => ({ default: m.ProjectsPage })));
const QuickNoteView = lazy(() => import("./quickNote/QuickNoteModal.tsx").then((m) => ({ default: m.QuickNoteView })));
const SettingsPage = lazy(() => import("./settings/SettingsPage.tsx").then((m) => ({ default: m.SettingsPage })));
const WeeklyReportPage = lazy(() => import("./weekly/WeeklyReportPage.tsx").then((m) => ({ default: m.WeeklyReportPage })));
const EnvironmentDetailPage = lazy(() => import("./working/EnvironmentDetailPage.tsx").then((m) => ({ default: m.EnvironmentDetailPage })));
const JobDetailPage = lazy(() => import("./working/JobDetailPage.tsx").then((m) => ({ default: m.JobDetailPage })));
const WorkingPage = lazy(() => import("./working/WorkingPage.tsx").then((m) => ({ default: m.WorkingPage })));

export interface Phase4RouteContext {
  isMac: boolean;
  onStartHut: () => Promise<HutStatusSnapshot>;
  onStopHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
  onSaveSession: (tokens: SessionTokens) => Promise<void>;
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
    case "machines":
      return <HutsPage />;
    case "environment":
      return <EnvironmentDetailPage environmentId={route.environmentId} />;
    case "jobs":
      return <WorkingPage initialTab="running" />;
    case "job":
      return <JobDetailPage jobId={route.jobId} />;
    case "scheduled":
      return <WorkingPage initialTab="scheduled" />;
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
    case "calendar":
      return <CalendarPage />;
    case "diary":
      return <DiaryPage />;
    case "note":
      return <QuickNoteView />;
    case "browser":
      return <BrowserPage />;
    case "onboarding":
      return (
        <OnboardingFlow
          onStartHut={ctx.onStartHut}
          onMintLocalPairCode={ctx.onMintLocalPairCode}
          onSaveSession={ctx.onSaveSession}
          onSyncServerTheme={ctx.onSyncServerTheme}
        />
      );
    default:
      return null;
  }
}
