import { createElement, useCallback, useMemo } from "react";
import { HOST_UI_TOKEN } from "@opensecond/client-kernel";
import {
  FocusCommandPalette as ExtFocusCommandPalette,
  FocusRightRail as ExtFocusRightRail,
  FocusSettingsPanel as ExtFocusSettingsPanel,
  FocusTaskBadge as ExtFocusTaskBadge,
  type FocusNavigationTarget,
  type FocusRailOpenDetail,
} from "@opensecond/ext-focus/desktop";
import {
  MemorySettingsPanel as ExtMemorySettingsPanel,
  MemorySidebarSection as ExtMemorySidebarSection,
  type MemoryNavigationTarget,
} from "@opensecond/ext-memory/desktop";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { desktopFocusSummaryStore } from "./focus/focusSummaryCache.ts";
import { desktopFocusRoomStore } from "./focus/roomFocusState.ts";
import { getDesktopHostHttpForClient } from "./hostHttp.ts";
import { createDesktopHostUi } from "./hostUi.ts";
import { getDesktopKernel, isDesktopKernelBoundToStore } from "./kernelRef.ts";
import { desktopMemorySummaryStore } from "./memory/memorySummaryCache.ts";
import type { PluginSlotComponentProps } from "./registry.ts";

export { BriefingsSettingsPanel } from "./briefings/BriefingsSettingsPanel.tsx";
export { BriefingsSidebarSection } from "./briefings/BriefingsSidebarSection.tsx";
export { default as ExternalSlotView } from "./external/ExternalSlotView.tsx";
export { HealthSettingsPanel } from "./health/HealthSettingsPanel.tsx";
export { HealthSidebarSection } from "./health/HealthSidebarSection.tsx";
export { JisrSettingsPanel } from "./jisr/JisrSettingsPanel.tsx";
export { PerceiveSettingsPanel } from "./perceive/PerceiveSettingsPanel.tsx";
export { WakeSettingsPanel, resetWakeSummaryCache } from "./wake/WakeSettingsPanelView.tsx";

const FOCUS_RAIL_OPEN_EVENT = "opensecond:focus-rail-open";

function resolveDesktopUi() {
  return getDesktopKernel()?.getService(HOST_UI_TOKEN) ?? createDesktopHostUi();
}

function useFocusNavigate() {
  const store = useWorkspaceStoreApi();
  return useCallback(
    (target: FocusNavigationTarget) => {
      if (target.kind === "room") {
        store.getState().navigate({ kind: "room", roomId: target.roomId });
        return;
      }
      if (target.reveal) {
        try {
          sessionStorage.setItem("opensecond:reveal", target.reveal);
        } catch {
          // Ignore unavailable sessionStorage.
        }
      }
      store.getState().navigate({
        kind: "settings",
        pane: target.pane,
        ...(target.pluginId ? { pluginId: target.pluginId } : {}),
      });
    },
    [store],
  );
}

function useMemoryNavigate() {
  const store = useWorkspaceStoreApi();
  return useCallback(
    (target: MemoryNavigationTarget) => {
      if (target.kind === "room") {
        store.getState().navigate({ kind: "room", roomId: target.roomId });
        return;
      }
      store.getState().navigate({
        kind: "settings",
        pane: target.pane,
        ...(target.pluginId ? { pluginId: target.pluginId } : {}),
      });
    },
    [store],
  );
}

function dispatchRailOpen(detail: FocusRailOpenDetail): void {
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(FOCUS_RAIL_OPEN_EVENT, { detail }));
  }
}

export function FocusRightRail({ context, events }: PluginSlotComponentProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const hostHttp = useMemo(() => (client ? getDesktopHostHttpForClient(client) : null), [client]);
  const ui = useMemo(() => resolveDesktopUi(), []);
  const onNavigate = useFocusNavigate();
  const onOpenThread = useCallback((target: { kind: "task"; taskId: number }) => openThreadInPane(store, target), [store]);

  return createElement(ExtFocusRightRail, {
    roomId: typeof context?.roomId === "number" ? context.roomId : 1,
    store: desktopFocusRoomStore,
    client: hostHttp,
    preview,
    forceExpanded: context?.forceExpanded === true,
    initialOpenCreate: context?.openCreate === true,
    events,
    eventsBoundToStore: isDesktopKernelBoundToStore(store),
    onClose: typeof context?.onClose === "function" ? (context.onClose as () => void) : undefined,
    onNavigate,
    onOpenThread,
    ui,
  });
}

export function FocusTaskBadge({ context, events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const hostHttp = useMemo(() => (client ? getDesktopHostHttpForClient(client) : null), [client]);
  return createElement(ExtFocusTaskBadge, {
    taskId: typeof context?.taskId === "number" ? context.taskId : null,
    summaryStore: desktopFocusSummaryStore,
    client: hostHttp,
    events,
  });
}

export function FocusCommandPalette({ context, events }: PluginSlotComponentProps) {
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const client = useWorkspace((s) => s.getClient());
  const hostHttp = useMemo(() => (client ? getDesktopHostHttpForClient(client) : null), [client]);
  const onNavigate = useFocusNavigate();
  return createElement(ExtFocusCommandPalette, {
    activeRoom,
    query: typeof context?.query === "string" ? context.query : "",
    onClose: typeof context?.onClose === "function" ? (context.onClose as () => void) : undefined,
    summaryStore: desktopFocusSummaryStore,
    client: hostHttp,
    events,
    onNavigate,
    onDispatchFocusRailOpen: dispatchRailOpen,
  });
}

export function FocusSettingsPanel({ plugin, events }: PluginSlotComponentProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const hostHttp = useMemo(() => (client ? getDesktopHostHttpForClient(client) : null), [client]);
  const ui = useMemo(() => resolveDesktopUi(), []);
  const onNavigate = useFocusNavigate();
  const onRefreshPlugins = useCallback(() => store.getState().refreshPlugins(), [store]);
  return createElement(ExtFocusSettingsPanel, {
    plugin,
    client: hostHttp,
    preview,
    events,
    summaryStore: desktopFocusSummaryStore,
    onRefreshPlugins,
    onNavigate,
    ui,
  });
}

export function MemorySettingsPanel({ plugin, events }: PluginSlotComponentProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const spaces = useWorkspace((s) => s.spaces);
  const hostHttp = useMemo(() => (client ? getDesktopHostHttpForClient(client) : null), [client]);
  const ui = useMemo(() => resolveDesktopUi(), []);
  const onNavigate = useMemoryNavigate();
  const onRefreshPlugins = useCallback(() => store.getState().refreshPlugins(), [store]);
  return createElement(ExtMemorySettingsPanel, {
    plugin,
    client: hostHttp,
    summaryStore: desktopMemorySummaryStore,
    spaces,
    events,
    onRefreshPlugins,
    onNavigate,
    ui,
  });
}

export function MemorySidebarSection({ events }: PluginSlotComponentProps) {
  const client = useWorkspace((s) => s.getClient());
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const hostHttp = useMemo(() => (client ? getDesktopHostHttpForClient(client) : null), [client]);
  const onNavigate = useMemoryNavigate();
  return createElement(ExtMemorySidebarSection, {
    client: hostHttp,
    summaryStore: desktopMemorySummaryStore,
    activeSpaceId,
    events,
    onNavigate,
  });
}
