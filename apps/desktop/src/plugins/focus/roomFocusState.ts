import { useEffect, useMemo, useSyncExternalStore } from "react";
import type { HostHttpClient } from "@opensecond/client-kernel/host";
import { extractEventRoomId, isStepDone, previewFocusState } from "@opensecond/ext-focus/model";
import { createFocusRoomStore, type RoomFocusStateProvider } from "@opensecond/ext-focus/store";
import type { FocusRoomStateResponse, PluginLiveEvent } from "@/api/types.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

export { extractEventRoomId, isStepDone, previewFocusState };

const EMPTY_EVENTS: readonly PluginLiveEvent[] = [];

let boundGetHttp: (() => HostHttpClient | undefined) | null = null;
let boundIsPreview: (() => boolean) | null = null;
let fallbackHttp: HostHttpClient | undefined;
let fallbackPreview = false;

/** Connects the shared Focus room store singleton to the active Desktop kernel's HTTP and preview mode providers. */
export function bindDesktopFocusRoomStore(options: {
  readonly getHttp: () => HostHttpClient | undefined;
  readonly isPreview: () => boolean;
}): void {
  boundGetHttp = options.getHttp;
  boundIsPreview = options.isPreview;
}

/**
 * Shared singleton holding one copy of each room's Focus state, consumed by `FocusRightRail`,
 * `@opensecond/ext-focus` live events, and the room work strip contribution.
 */
export const desktopFocusRoomStore: RoomFocusStateProvider = createFocusRoomStore(() => boundGetHttp?.() ?? fallbackHttp, {
  preview: () => boundIsPreview?.() ?? fallbackPreview,
});

const subscribeDesktopFocusRoom = (listener: () => void): (() => void) => desktopFocusRoomStore.subscribe(listener);

/** Sets a room's Focus state for everyone reading it. */
export function publishRoomFocusState(roomId: number, state: FocusRoomStateResponse | null): void {
  desktopFocusRoomStore.publishRoomState(roomId, state);
}

/** Forgets every room's Focus state (tests). */
export function resetRoomFocusStates(): void {
  fallbackHttp = undefined;
  fallbackPreview = false;
  desktopFocusRoomStore.reset();
}

/** The newest Focus event for a room (or for every room), as a key that changes whenever a new one arrives. */
export function latestRoomEventKey(events: readonly PluginLiveEvent[], roomId: number): string {
  for (let i = events.length - 1; i >= 0; i -= 1) {
    const evt = events[i];
    if (!evt || evt.pluginId !== "focus") continue;
    const evtRoom = extractEventRoomId(evt);
    if (evtRoom !== undefined && evtRoom !== roomId) continue;
    return `${evt.emittedAt}:${evt.topic}:${i}`;
  }
  return "";
}

/**
 * A room's Focus state, loaded once per new Focus event and shared with the Focus rail; null while Focus is off, still
 * loading, or unreachable.
 */
export function useRoomFocusState(roomId: number, enabled: boolean): FocusRoomStateResponse | null {
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const events = useWorkspace((s) => s.pluginEvents ?? EMPTY_EVENTS);
  const eventKey = useMemo(() => latestRoomEventKey(events, roomId), [events, roomId]);
  const state = useSyncExternalStore(
    subscribeDesktopFocusRoom,
    () => desktopFocusRoomStore.getRoomState(roomId),
    () => desktopFocusRoomStore.getRoomState(roomId),
  );

  useEffect(() => {
    if (!enabled) return;
    if (!boundIsPreview) fallbackPreview = preview;
    if (!boundGetHttp) fallbackHttp = client ? getDesktopHostHttpForClient(client) : undefined;
    if (preview) {
      if (!desktopFocusRoomStore.getRoomState(roomId)) {
        publishRoomFocusState(roomId, previewFocusState(roomId));
      }
      return;
    }
    if (!client) return;
    desktopFocusRoomStore.refreshRoom(roomId).catch(() => undefined);
  }, [client, enabled, eventKey, preview, roomId]);

  return enabled ? state : null;
}
