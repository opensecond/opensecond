import { useCallback, useMemo } from "react";
import { BrowserPage } from "@opensecond/ext-browser/desktop";
import { createDesktopHostHttp } from "@/plugins/hostHttp.ts";
import { createDesktopHostUi } from "@/plugins/hostUi.ts";
import { desktopRawHostStorage } from "@/plugins/rawHostStorage.ts";
import { useWarmDemo } from "@/state/warmDemo.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** Desktop host adapter wiring `@opensecond/ext-browser/desktop` onto the workspace store and host SDK. */
export function DesktopBrowserPage() {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");
  const demo = useWarmDemo();

  const http = useMemo(() => (isPreview ? undefined : createDesktopHostHttp(() => store.getState().getClient())), [isPreview, store]);
  const ui = useMemo(() => createDesktopHostUi(), []);

  const handleSendReply = useCallback(
    async (text: string, driverName: string | null): Promise<boolean> => {
      const rooms = store.getState().state?.rooms ?? [];
      const targetRoom =
        rooms.find((r) => driverName && r.name.toLowerCase() === driverName.toLowerCase())?.id ?? store.getState().activeRoom;
      return store.getState().sendPrompt(targetRoom, text);
    },
    [store],
  );

  const handleUploadFile = useCallback(
    async (file: File) => {
      const client = store.getState().getClient();
      if (!client) return undefined;
      return client.browserUpload(file, file.name);
    },
    [store],
  );

  const handleFetchFrame = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client) return null;
    return client.fetchBrowserFrame();
  }, [store]);

  return (
    <BrowserPage
      browser={state?.browser ?? null}
      http={http}
      storage={desktopRawHostStorage}
      ui={ui}
      preview={isPreview}
      demo={demo}
      rooms={state?.rooms}
      onSendReply={handleSendReply}
      onUploadFile={handleUploadFile}
      fetchFrame={handleFetchFrame}
    />
  );
}

export default DesktopBrowserPage;
