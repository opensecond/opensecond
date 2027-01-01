import { Suspense, lazy, useEffect } from "react";
import { tasksStateStore, useTasksState } from "@/plugins/tasks/tasksStateStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const RunOnDeviceDialog = lazy(() => import("./RunOnDeviceDialog.tsx").then((m) => ({ default: m.RunOnDeviceDialog })));

/**
 * The app-wide launcher, opened from the command palette, a room's menu and a task's header. "New task" opens Tasks with
 * its quick-add line ready (a personal task; the assistant's work starts in a room); "Run on device" opens its dialog.
 */
export function TaskLauncherHost() {
  const store = useWorkspaceStoreApi();
  const launcher = useTasksState((s) => s.taskLauncher);
  const routeKind = useWorkspace((s) => s.route.kind);
  const creating = launcher?.mode === "create";
  useEffect(() => {
    if (creating && routeKind !== "tasks") store.getState().navigate({ kind: "tasks" });
  }, [creating, routeKind, store]);
  if (!launcher || launcher.mode === "create") return null;
  return (
    <Suspense fallback={null}>
      <RunOnDeviceDialog
        open
        onOpenChange={(open) => {
          if (!open) tasksStateStore.getState().openTaskLauncher(null);
        }}
        taskId={launcher.taskId}
        taskTitle={launcher.title}
      />
    </Suspense>
  );
}
