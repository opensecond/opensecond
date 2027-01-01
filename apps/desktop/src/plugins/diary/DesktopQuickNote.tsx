import { useCallback, useMemo } from "react";
import { QuickNoteModal, QuickNoteView } from "@opensecond/ext-diary/desktop";
import { DIARY_PAGE_ROUTE_ID } from "@opensecond/ext-diary/manifest";
import { createDesktopHostHttp } from "@/plugins/hostHttp.ts";
import { createDesktopHostUi } from "@/plugins/hostUi.ts";
import { desktopRawHostStorage } from "@/plugins/rawHostStorage.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** Desktop host adapter wiring `@opensecond/ext-diary/desktop`'s global `QuickNoteModal` onto the workspace store. */
export function DesktopQuickNoteModal() {
  const store = useWorkspaceStoreApi();
  const open = useWorkspace((s) => s.quickNoteOpen);
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");

  const http = useMemo(() => (isPreview ? undefined : createDesktopHostHttp(() => store.getState().getClient())), [isPreview, store]);
  const ui = useMemo(() => createDesktopHostUi(), []);

  const handleClose = useCallback(() => {
    store.getState().setQuickNoteOpen(false);
  }, [store]);

  const handleOpenNotes = useCallback(() => {
    store.getState().navigate({ kind: "extension", routeId: DIARY_PAGE_ROUTE_ID });
  }, [store]);

  return (
    <QuickNoteModal
      open={open}
      onClose={handleClose}
      onOpenNotes={handleOpenNotes}
      http={http}
      storage={desktopRawHostStorage}
      ui={ui}
      preview={isPreview}
    />
  );
}

/** Desktop host adapter wiring `@opensecond/ext-diary/desktop`'s dedicated `QuickNoteView` route. */
export function DesktopQuickNoteView() {
  const store = useWorkspaceStoreApi();
  const isPreview = useWorkspace((s) => s.connectionMode === "preview");

  const http = useMemo(() => (isPreview ? undefined : createDesktopHostHttp(() => store.getState().getClient())), [isPreview, store]);
  const ui = useMemo(() => createDesktopHostUi(), []);

  const handleOpenNotes = useCallback(() => {
    store.getState().navigate({ kind: "extension", routeId: DIARY_PAGE_ROUTE_ID });
  }, [store]);

  return <QuickNoteView onOpenNotes={handleOpenNotes} http={http} storage={desktopRawHostStorage} ui={ui} preview={isPreview} />;
}
