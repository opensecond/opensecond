import { useMemo } from "react";
import { openPersonalTasks } from "@/features/tasks/personalTasks.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

/** The counts the sidebar and its rail share: what needs you and your own open tasks (agent work lives in Rooms). */
export function useShellCounts() {
  const state = useWorkspace((s) => s.state);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);

  const openTaskCount = useMemo(() => {
    const open = openPersonalTasks(state?.issues ?? []);
    return activeSpaceId > 1 ? open.filter((i) => (i.spaceId ?? 1) === activeSpaceId).length : open.length;
  }, [activeSpaceId, state?.issues]);
  const fallbackNeedsTasks = useMemo(
    () => (state?.working ?? []).filter((w) => w.kind === "task" && !w.paused && (w.state === "needs_you" || Boolean(w.need))).length,
    [state?.working],
  );
  const pendingApprovals = useMemo(
    () => (state?.approvals ?? []).filter((a) => a.state === "pending" && a.waitsOnOwner !== false).length,
    [state?.approvals],
  );
  const needsCount = state?.needs?.total ?? fallbackNeedsTasks + pendingApprovals;

  return { openTaskCount, pendingApprovals, needsCount };
}
