import { lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import { Skeleton, SplitPane } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { closeSplit } from "./workStripStore.ts";

const TaskDetailPage = lazy(() => import("@/features/tasks/TaskDetailPage.tsx").then((m) => ({ default: m.TaskDetailPage })));

/** Each side keeps at least this much; the task starts at half the width. */
const MIN_CHAT_PX = 380;
const MIN_TASK_PX = 360;

/** A callback ref and the width of the box it is set on, kept current (0 until measured). */
function useMeasuredWidth(): [(node: HTMLDivElement | null) => void, number] {
  const [node, setNode] = useState<HTMLDivElement | null>(null);
  const [width, setWidth] = useState(0);
  useEffect(() => {
    if (!node || typeof ResizeObserver === "undefined") return undefined;
    const observer = new ResizeObserver(() => setWidth(node.clientWidth));
    observer.observe(node);
    setWidth(node.clientWidth);
    return () => observer.disconnect();
  }, [node]);
  return [setNode, width];
}

export interface TaskSplitPaneProps {
  roomId: number;
  taskId: number;
  isMac: boolean;
  onOpenExternal: (url: string) => void;
  /** The chat column. */
  children: ReactNode;
}

/**
 * Chat ◫ Task: a task docked live beside the room's chat on a resizable hairline. Its × closes only the split; its
 * expand opens the task full; neither touches the task itself.
 */
export function TaskSplitPane({ roomId, taskId, isMac, onOpenExternal, children }: TaskSplitPaneProps) {
  const store = useWorkspaceStoreApi();
  const [boxRef, measured] = useMeasuredWidth();
  const [paneWidth, setPaneWidth] = useState<number | null>(null);
  const total = measured > 0 ? measured : 1100;
  const width = paneWidth ?? Math.round(total / 2);
  const unsplit = () => closeSplit(roomId, (open) => store.getState().setSidebarOpen(open));

  return (
    <div ref={boxRef} className="flex min-h-0 min-w-0 flex-1 overflow-hidden">
      <SplitPane
        side="right"
        widthPx={width}
        onWidthChange={setPaneWidth}
        minPx={MIN_TASK_PX}
        maxPx={Math.max(MIN_TASK_PX, total - MIN_CHAT_PX)}
        defaultPx={Math.round(total / 2)}
        minOtherPx={MIN_CHAT_PX}
        paneLabel="Resize the docked task"
        className="min-w-0 flex-1"
        pane={
          <div data-testid="task-split-pane" className="flex h-full min-h-0 flex-col overflow-hidden bg-[var(--eh-surface)]">
            <Suspense
              fallback={
                <div className="flex flex-col gap-3 p-6">
                  <Skeleton className="h-6 w-2/3" />
                  <Skeleton className="h-4 w-full" />
                </div>
              }
            >
              <TaskDetailPage
                taskId={taskId}
                isMac={isMac}
                onOpenExternal={onOpenExternal}
                docked={{
                  onClose: unsplit,
                  onExpand: () => {
                    unsplit();
                    store.getState().navigate({ kind: "task", taskId });
                  },
                }}
              />
            </Suspense>
          </div>
        }
      >
        {children}
      </SplitPane>
    </div>
  );
}
