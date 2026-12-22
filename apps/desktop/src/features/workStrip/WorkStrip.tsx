import { lazy, Suspense, useEffect } from "react";
import { TOP_STRIP_PX } from "@/features/shell/spaces.ts";
import { useRoomSidebar } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { NEW_TAB_ID, openNewTab } from "./newTab.ts";
import { useWorkStripItems } from "./workStripItems.ts";
import { setStripOpenRoom, useRoomStrip } from "./workStripStore.ts";

const StripTabs = lazy(() => import("./StripTabs.tsx").then((m) => ({ default: m.StripTabs })));

/** The event ⌘W sends: the strip closes its active tab and marks the event handled, or leaves it to the window. */
export const CLOSE_TAB_EVENT = "opensecond:close-tab";

/**
 * The room's working strip on the window ground above the card (Linear-style): Chat, then the room's Focus stack and
 * live work with their rings, then your pins. The active tab, or the paired Chat ◫ Task capsule while a task is docked,
 * melts into the card. With nothing at work, or off the room's pages, only the window's empty top strip stays. Empty
 * ground stays a window drag area; tabs and buttons don't. ⌘T (Ctrl+T off the Mac) opens a New tab on the strip.
 */
export function WorkStrip({ isMac }: { isMac: boolean }) {
  const store = useWorkspaceStoreApi();
  const route = useWorkspace((s) => s.route);
  const roomId = useWorkspace((s) => s.activeRoom);
  const { items, routeInRoom } = useWorkStripItems(roomId);
  const newTabFlag = useRoomStrip(roomId).newTab;
  const sidebarOpen = useRoomSidebar((s) => s.open);
  const activeThreadId = useRoomSidebar((s) => s.rooms[roomId]?.activeThreadId ?? null);
  const sidebarTaskId = sidebarOpen && activeThreadId?.startsWith("task:") ? Number(activeThreadId.slice(5)) : null;
  const onRoom = route.kind === "room" && route.roomId === roomId;
  const onNewTab = route.kind === "newTab" && route.roomId === roomId;
  const hasNewTab = newTabFlag || onNewTab;
  const open = onNewTab || ((items.length > 0 || hasNewTab) && (onRoom || routeInRoom));

  useEffect(() => {
    setStripOpenRoom(open ? roomId : null);
  }, [open, roomId]);
  useEffect(() => () => setStripOpenRoom(null), []);

  // ⌘T on the Mac, Ctrl+T elsewhere: a New tab in this channel's strip, or the open one's search field again. Calendar
  // keeps its own ⌘T (back to today).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
      if (!mod || e.shiftKey || e.altKey || e.repeat || e.key.toLowerCase() !== "t") return;
      const s = store.getState();
      if (s.route.kind === "calendar" || s.route.kind === "settings") return;
      e.preventDefault();
      openNewTab(store, s.activeRoom);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [isMac, store]);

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
  const activeId =
    onRoom && sidebarTaskId != null && Number.isFinite(sidebarTaskId) && items.some((i) => i.taskId === sidebarTaskId)
      ? `task-${sidebarTaskId}`
      : onRoom
        ? "chat"
        : onNewTab
          ? NEW_TAB_ID
          : route.kind === "task"
            ? `task-${route.taskId}`
            : null;
  return (
    <Suspense fallback={null}>
      <StripTabs isMac={isMac} roomId={roomId} items={items} onRoom={onRoom} activeId={activeId} newTab={hasNewTab} />
    </Suspense>
  );
}

/** Asks the open strip to close its active tab (⌘W); false when there was none, so the window may close instead. */
export function requestCloseTab(): boolean {
  const detail = { handled: false };
  window.dispatchEvent(new CustomEvent(CLOSE_TAB_EVENT, { detail }));
  return detail.handled;
}
