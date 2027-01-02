import { useCallback, useEffect, useMemo, useSyncExternalStore } from "react";
import { useStore } from "zustand";
import { createStore } from "zustand/vanilla";
import type { PluginDescriptor } from "@/api/types.ts";

export interface RoomFocusStateProvider {
  subscribe(listener: () => void): () => void;
  getRoomState(roomId: number): unknown;
  ensureRoomLoaded(roomId: number): void;
}
import { getDesktopKernel, getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const FOCUS_OPEN_KEY = "opensecond:chat-focus-inspector";
const ROOM_FOCUS_CONTRIBUTION_POINT = "work_strip.room_focus";
const NOOP_SUBSCRIBE = () => () => undefined;
const NULL_SNAPSHOT = () => null;
const EMPTY_PLUGINS: readonly PluginDescriptor[] = [];

function readStorage(key: string): string | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(key, value);
  } catch {
    // Storage can be unavailable in restricted contexts.
  }
}

export interface FocusRailState {
  focusOpen: boolean;
}

function initialFocusRailState(): FocusRailState {
  return { focusOpen: readStorage(FOCUS_OPEN_KEY) === "true" };
}

export const focusRailStore = createStore<FocusRailState>()(() => initialFocusRailState());

export function resetFocusRailState(): void {
  focusRailStore.setState(initialFocusRailState(), true);
}

export function useFocusRailOpen(): boolean {
  return useStore(focusRailStore, (s) => s.focusOpen);
}

export function setFocusOpen(open: boolean): void {
  writeStorage(FOCUS_OPEN_KEY, open ? "true" : "false");
  focusRailStore.setState({ focusOpen: open });
}

/** Whether a right-rail plugin (such as Focus) is currently enabled. */
export function useFocusAvailable(): boolean {
  const plugins = useWorkspace((s) => s.plugins ?? EMPTY_PLUGINS);
  return plugins.some((p) => p.enabled && Array.isArray(p.uiSlots) && p.uiSlots.some((slot) => slot.slot === "chat.rightRail"));
}

/**
 * Resolves the highest-priority `work_strip.room_focus` kernel contribution without importing any extension directly.
 * Returns `null` when the kernel has not booted or the contributing extension is disabled/unregistered.
 */
export function useKernelRoomFocusState(roomId: number, enabled: boolean): unknown {
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const client = useWorkspace((s) => s.getClient());

  const provider = useMemo(() => {
    void kernelVersion;
    return getDesktopKernel()?.resolveContributions<RoomFocusStateProvider>(ROOM_FOCUS_CONTRIBUTION_POINT)[0]?.value ?? null;
  }, [kernelVersion]);

  const subscribe = useCallback((listener: () => void) => (provider ? provider.subscribe(listener) : NOOP_SUBSCRIBE()), [provider]);
  const getSnapshot = provider ? () => provider.getRoomState(roomId) : NULL_SNAPSHOT;
  const state = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);

  useEffect(() => {
    if (!enabled || !provider) return;
    provider.ensureRoomLoaded(roomId);
  }, [enabled, provider, roomId, connectionMode, client]);

  return enabled && provider ? state : null;
}
