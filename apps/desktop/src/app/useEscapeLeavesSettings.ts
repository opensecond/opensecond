import { useEffect } from "react";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

/** Whether a dialog, sheet or menu is open (Escape belongs to it first). */
function anotherLayerOpen(): boolean {
  return document.querySelector('[role="dialog"][aria-modal="true"], [role="menu"]') != null;
}

/**
 * Settings opens in the page beside the sidebar (W1.7); Escape still leaves it for the page you came from, once nothing
 * above it is open.
 */
export function useEscapeLeavesSettings(active: boolean): void {
  const store = useWorkspaceStoreApi();
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const st = store.getState();
      if (st.spotlightOpen || st.quickNoteOpen || st.fileViewer || anotherLayerOpen()) return;
      e.preventDefault();
      st.closeSettings();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [active, store]);
}
