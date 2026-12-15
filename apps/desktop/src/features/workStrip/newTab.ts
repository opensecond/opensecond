import type { StoreApi } from "zustand";
import type { WorkspaceState } from "@/state/workspaceStore.ts";
import { setNewTabOpen } from "./workStripStore.ts";

/** The New tab's id on the strip (it stands in for `activeId` while it is the page open). */
export const NEW_TAB_ID = "new-tab";
/** Asks an open New tab page to put the cursor back in its search field (⌘T or + with one already open). */
export const NEW_TAB_FOCUS_EVENT = "opensecond:new-tab-focus";

type Store = StoreApi<WorkspaceState>;

/** The New tab of this channel is the page open now. */
export function onNewTab(store: Store, roomId: number): boolean {
  const { route } = store.getState();
  return route.kind === "newTab" && route.roomId === roomId;
}

/**
 * Opens the channel strip's New tab (the + button, ⌘T, Ctrl+T off the Mac). With one already open it is shown again and
 * its search field takes the cursor, so pressing it twice never stacks a second New tab.
 */
export function openNewTab(store: Store, roomId: number): void {
  setNewTabOpen(roomId, true);
  if (onNewTab(store, roomId)) {
    window.dispatchEvent(new Event(NEW_TAB_FOCUS_EVENT));
    return;
  }
  store.getState().navigate({ kind: "newTab", roomId });
}

/** Closes the New tab (its ×, a middle click, ⌘W or Ctrl+W); showing it, you land back on the channel's Chat. */
export function closeNewTab(store: Store, roomId: number): void {
  setNewTabOpen(roomId, false);
  if (onNewTab(store, roomId)) store.getState().selectRoom(roomId);
}
