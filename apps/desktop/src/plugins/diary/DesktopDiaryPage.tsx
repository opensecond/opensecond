import { useCallback, useMemo, useRef } from "react";
import { DiaryPage } from "@opensecond/ext-diary/desktop";
import { createDesktopHostHttp } from "@/plugins/hostHttp.ts";
import { createDesktopHostUi } from "@/plugins/hostUi.ts";
import { desktopRawHostStorage } from "@/plugins/rawHostStorage.ts";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** Desktop host adapter wiring `@opensecond/ext-diary/desktop` onto the workspace store and host SDK. */
export function DesktopDiaryPage() {
  const store = useWorkspaceStoreApi();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const demo = useWarmDemo();
  const sidebarWasOpenRef = useRef<boolean | null>(null);

  const http = useMemo(() => (isPreview ? undefined : createDesktopHostHttp(() => store.getState().getClient())), [isPreview, store]);
  const ui = useMemo(() => createDesktopHostUi(), []);

  const handleAskAboutNote = useCallback(
    (prompt: string) => {
      const room = store.getState().activeRoom;
      store.getState().setDraft(room, prompt);
      store.getState().selectRoom(room);
    },
    [store],
  );

  const handleDemoModeChange = useCallback(
    (active: boolean) => {
      if (active) {
        if (sidebarWasOpenRef.current === null) {
          sidebarWasOpenRef.current = store.getState().sidebarOpen;
        }
        store.getState().setSidebarOpen(false);
        return;
      }
      if (sidebarWasOpenRef.current) {
        store.getState().setSidebarOpen(true);
      }
      sidebarWasOpenRef.current = null;
    },
    [store],
  );

  return (
    <DiaryPage
      http={http}
      storage={desktopRawHostStorage}
      ui={ui}
      preview={isPreview}
      demo={demo}
      assistantName="OpenSecond"
      onAskAboutNote={handleAskAboutNote}
      onDemoModeChange={handleDemoModeChange}
    />
  );
}

export default DesktopDiaryPage;
