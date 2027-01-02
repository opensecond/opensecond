import { createElement, useCallback, useMemo } from "react";
import { HOST_UI_TOKEN } from "@opensecond/client-kernel";
import {
  MemorySettingsPanel as ExtMemorySettingsPanel,
  MemorySidebarSection as ExtMemorySidebarSection,
  type MemoryNavigationTarget,
} from "@opensecond/ext-memory/desktop";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { getDesktopHostHttpForClient } from "./hostHttp.ts";
import { createDesktopHostUi } from "./hostUi.ts";
import { getDesktopKernel } from "./kernelRef.ts";
import { desktopMemorySummaryStore } from "./memory/memorySummaryCache.ts";
import type { PluginSlotComponentProps } from "./registry.ts";

export { default as ExternalSlotView } from "./external/ExternalSlotView.tsx";
export { HealthSettingsPanel } from "./health/HealthSettingsPanel.tsx";
export { HealthSidebarSection } from "./health/HealthSidebarSection.tsx";
export { JisrSettingsPanel } from "./jisr/JisrSettingsPanel.tsx";

function resolveDesktopUi() {
  return getDesktopKernel()?.getService(HOST_UI_TOKEN) ?? createDesktopHostUi();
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
