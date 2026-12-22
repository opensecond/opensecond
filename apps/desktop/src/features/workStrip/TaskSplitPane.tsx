import { lazy, Suspense, useEffect, useState, type ReactNode } from "react";
import { Skeleton, SplitPane } from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { closeSplit } from "./workStripStore.ts";

const LazyTaskSplitThreadPane = lazy(() =>
  import("@/features/chat/sidebar/RoomRightSidebar.tsx").then((m) => ({ default: m.TaskSplitThreadPane })),
);

/** Each side keeps at least this much; the thread starts at half the width. */
const MIN_CHAT_PX = 380;
const MIN_THREAD_PX = 360;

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
 * Chat ◫ Thread: a unified ThreadPane docked live beside the room's chat on a resizable hairline.
 * Its × closes only the split; its expand opens the ThreadPane full width; neither touches the underlying work.
 */
export function TaskSplitPane({ roomId, taskId, onOpenExternal, children }: TaskSplitPaneProps) {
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
        minPx={MIN_THREAD_PX}
        maxPx={Math.max(MIN_THREAD_PX, total - MIN_CHAT_PX)}
        defaultPx={Math.round(total / 2)}
        minOtherPx={MIN_CHAT_PX}
        paneLabel="Resize the docked thread"
        className="min-w-0 flex-1"
        pane={
          <div data-testid="task-split-pane" className="flex h-full min-h-0 flex-col overflow-hidden bg-[var(--eh-bg)]">
            <Suspense
              fallback={
                <div className="flex flex-col gap-3 p-6">
                  <Skeleton className="h-6 w-2/3" />
                  <Skeleton className="h-4 w-full" />
                </div>
              }
            >
              <LazyTaskSplitThreadPane
                roomId={roomId}
                taskId={taskId}
                onToggleExpand={() => {
                  unsplit();
                  openThreadInPane(store, { kind: "task", taskId, roomId, expanded: true });
                }}
                onClose={unsplit}
                onOpenExternal={onOpenExternal}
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
