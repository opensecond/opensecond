import { useEffect } from "react";
import { Skeleton } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { openThreadInPane } from "./openThread.ts";

function RedirectFallback({ testId }: { testId: string }) {
  return (
    <div data-testid={testId} className="flex flex-1 flex-col gap-3 p-6">
      <Skeleton className="h-6 w-48" />
      <Skeleton className="h-4 w-72" />
      <Skeleton className="h-32 w-full" />
    </div>
  );
}

/** Redirects legacy task detail routes straight into the unified ThreadPane split view. */
export function TaskRouteRedirect({ taskId }: { taskId: number }) {
  const store = useWorkspaceStoreApi();
  useEffect(() => {
    openThreadInPane(store, { kind: "task", taskId, expanded: true });
  }, [store, taskId]);
  return <RedirectFallback testId="legacy-task-redirect" />;
}

/** Redirects legacy session detail routes straight into the unified ThreadPane split view. */
export function SessionRouteRedirect({ sessionId }: { sessionId: string }) {
  const store = useWorkspaceStoreApi();
  useEffect(() => {
    openThreadInPane(store, { kind: "session", sessionId, expanded: true });
  }, [store, sessionId]);
  return <RedirectFallback testId="legacy-session-redirect" />;
}
