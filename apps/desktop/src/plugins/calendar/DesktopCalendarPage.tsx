import { useCallback, useMemo } from "react";
import { CalendarPage } from "@opensecond/ext-calendar/desktop";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { PREVIEW_CALENDAR, PREVIEW_SCHEDULED } from "@/features/phase4PreviewData.ts";
import { createDesktopHostHttp } from "@/plugins/hostHttp.ts";
import { createDesktopHostUi } from "@/plugins/hostUi.ts";
import { navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** Desktop host adapter wiring `@opensecond/ext-calendar/desktop` onto the workspace store and host SDK. */
export function DesktopCalendarPage() {
  const store = useWorkspaceStoreApi();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const demo = useWarmDemo();

  const http = useMemo(() => (isPreview ? undefined : createDesktopHostHttp(() => store.getState().getClient())), [isPreview, store]);
  const ui = useMemo(() => createDesktopHostUi(), []);

  const handleOpenTask = useCallback(
    (taskId: number) => {
      openThreadInPane(store, { kind: "task", taskId });
    },
    [store],
  );

  const handleOpenProject = useCallback(
    (projectId: number) => {
      navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.projectDetail, { projectId: String(projectId) });
    },
    [store],
  );

  const handleOpenConnections = useCallback(() => {
    store.getState().navigate({ kind: "connections" });
  }, [store]);

  const listScheduled = useCallback(
    (signal?: AbortSignal) => {
      const client = store.getState().getClient();
      if (!client) return Promise.resolve({ items: [] });
      return client.listScheduled(signal);
    },
    [store],
  );

  const sendPrompt = useCallback(
    (room: number, text: string) => {
      const client = store.getState().getClient();
      if (!client) return Promise.reject(new Error("Assistant is not connected"));
      return client.postTalk({ room, text, files: [] });
    },
    [store],
  );

  return (
    <CalendarPage
      http={http}
      ui={ui}
      preview={isPreview}
      demo={demo}
      previewPage={PREVIEW_CALENDAR}
      previewScheduled={PREVIEW_SCHEDULED.items}
      listScheduled={isPreview ? undefined : listScheduled}
      sendPrompt={isPreview ? undefined : sendPrompt}
      onOpenTask={handleOpenTask}
      onOpenProject={handleOpenProject}
      onOpenConnections={handleOpenConnections}
    />
  );
}

export default DesktopCalendarPage;
