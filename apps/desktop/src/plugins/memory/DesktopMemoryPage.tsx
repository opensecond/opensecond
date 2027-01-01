// License: PolyForm-Noncommercial-1.0.0

import { useCallback, useMemo, useSyncExternalStore } from "react";
import { MemoryPage, type MemoryPageHost, type MemoryPageUiKit, type MemoryWorkTab } from "@opensecond/ext-memory/desktop";
import "@opensecond/ext-memory/desktop/memory.css";
import type { FactsPage, SettingsChange } from "@/api/types.ts";
import { CastTile, Icon, InitialsTile, useToast } from "@/design-system/index.ts";
import { WorkHeader } from "@/design-system/primitives/WorkHeader.tsx";
import { WarmButton, WarmPage, WarmProgress, WarmTag } from "@/design-system/warm/Warm.tsx";
import { bytesToBase64DataUrl } from "@/features/fileViewer/fileViewerUtils.ts";
import { PREVIEW_FACTS } from "@/features/phase4PreviewData.ts";
import { SunMoonToggle } from "@/features/shell/SunMoonToggle.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import { isTasksPluginEnabled, navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const MEMORY_PAGE_UI_KIT: MemoryPageUiKit = {
  WarmPage,
  WorkHeader,
  WarmButton,
  WarmTag: ({ children, ...props }) => <WarmTag {...props}>{children}</WarmTag>,
  WarmProgress,
  CastTile,
  InitialsTile,
  Icon,
};

/** Desktop host adapter wiring `@opensecond/ext-memory/desktop` onto the workspace store and design system. */
export function DesktopMemoryPage() {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const ownerName = useWorkspace((s) => s.ownerName);
  const demo = useWarmDemo();
  const { pushToast } = useToast();
  const isPreview = connectionMode === "preview";
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const tasksEnabled = useMemo(() => {
    void kernelVersion;
    return isTasksPluginEnabled();
  }, [kernelVersion]);

  const loadFacts = useCallback(async (): Promise<FactsPage | null> => {
    const client = store.getState().getClient();
    if (!client || isPreview) return null;
    return client.getFacts();
  }, [isPreview, store]);

  const applySettings = useCallback(
    async (patch: SettingsChange): Promise<void> => {
      const client = store.getState().getClient();
      if (!client || isPreview) return;
      await client.applySettings(patch);
    },
    [isPreview, store],
  );

  const exportMemory = useCallback(
    async (page: FactsPage): Promise<void> => {
      const bridge = getDesktopBridge();
      const client = store.getState().getClient();
      if (!client || isPreview) {
        await bridge.files.saveFile({
          name: "opensecond-memory-export.json",
          text: JSON.stringify(page, null, 2),
          mimeType: "application/json",
          mode: "dialog",
        });
      } else {
        const bytes = await client.exportMemory();
        await bridge.files.saveFile({
          name: "opensecond-memory-export.zip",
          dataUrl: bytesToBase64DataUrl(bytes, "application/zip"),
          mimeType: "application/zip",
          mode: "dialog",
        });
      }
    },
    [isPreview, store],
  );

  const openAboutYou = useCallback(() => {
    store.getState().navigate({ kind: "settings", pane: "aboutYou" });
  }, [store]);

  const onSelectWorkTab = useCallback(
    (tab: MemoryWorkTab) => {
      if (tab === "people") store.getState().navigate({ kind: "people" });
      else if (tab === "goals") navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.goals);
      else if (tab === "review") navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.weekly);
    },
    [store],
  );

  const headerTrailing = useMemo(() => <SunMoonToggle />, []);

  const host = useMemo<MemoryPageHost>(
    () => ({
      ownerName: ownerName || undefined,
      isPreview,
      demo,
      previewFacts: PREVIEW_FACTS,
      tasksEnabled,
      loadFacts,
      applySettings,
      exportMemory,
      openAboutYou,
      onSelectWorkTab,
      pushToast,
      headerTrailing,
    }),
    [
      applySettings,
      demo,
      exportMemory,
      headerTrailing,
      isPreview,
      loadFacts,
      onSelectWorkTab,
      openAboutYou,
      ownerName,
      pushToast,
      tasksEnabled,
    ],
  );

  return <MemoryPage host={host} uiKit={MEMORY_PAGE_UI_KIT} />;
}

export default DesktopMemoryPage;
