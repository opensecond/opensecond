import { lazy, Suspense, useEffect } from "react";
import { TOP_STRIP_PX } from "@/features/shell/spaces.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { useWorkStripItems } from "./workStripItems.ts";
import { setStripOpenRoom } from "./workStripStore.ts";

const StripTabs = lazy(() => import("./StripTabs.tsx").then((m) => ({ default: m.StripTabs })));

/** The event ⌘W sends: the strip closes its active tab and marks the event handled, or leaves it to the window. */
export const CLOSE_TAB_EVENT = "opensecond:close-tab";

/**
 * The room's working strip on the window ground above the card (Linear-style): Chat, then the room's Focus stack and
 * live work with their rings, then your pins. The active tab, or the paired Chat ◫ Task capsule while a task is docked,
 * melts into the card. With nothing at work, or off the room's pages, only the window's empty top strip stays. Empty
 * ground stays a window drag area; tabs and buttons don't.
 */
export function WorkStrip({ isMac }: { isMac: boolean }) {
  const route = useWorkspace((s) => s.route);
  const roomId = useWorkspace((s) => s.activeRoom);
  const { items, routeInRoom } = useWorkStripItems(roomId);
  const onRoom = route.kind === "room" && route.roomId === roomId;
  const open = items.length > 0 && (onRoom || routeInRoom);

  useEffect(() => {
    setStripOpenRoom(open ? roomId : null);
  }, [open, roomId]);
  useEffect(() => () => setStripOpenRoom(null), []);

  if (!open) {
    return (
      <div
        data-testid="work-strip"
        data-state="idle"
        className="eh-drag-region shrink-0"
        style={{ height: TOP_STRIP_PX }}
        aria-hidden="true"
      />
    );
  }
  const activeId = onRoom ? "chat" : route.kind === "task" ? `task-${route.taskId}` : null;
  return (
    <Suspense fallback={null}>
      <StripTabs isMac={isMac} roomId={roomId} items={items} onRoom={onRoom} activeId={activeId} />
    </Suspense>
  );
}

/** Asks the open strip to close its active tab (⌘W); false when there was none, so the window may close instead. */
export function requestCloseTab(): boolean {
  const detail = { handled: false };
  window.dispatchEvent(new CustomEvent(CLOSE_TAB_EVENT, { detail }));
  return detail.handled;
}
