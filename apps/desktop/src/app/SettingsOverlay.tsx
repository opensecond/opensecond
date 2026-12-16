import { useEffect, useRef, type ReactNode } from "react";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface SettingsOverlayProps {
  isMac: boolean;
  onClose: () => void;
  children: ReactNode;
}

/** Whether a dialog, sheet or menu other than the overlay itself is open (Escape belongs to it first). */
function anotherLayerOpen(overlay: HTMLElement | null): boolean {
  const layers = document.querySelectorAll<HTMLElement>('[role="dialog"][aria-modal="true"], [role="menu"]');
  return Array.from(layers).some((el) => el !== overlay);
}

/**
 * Settings as a full-window overlay (z-40) on the window frame: the Settings page brings its own 256px rail and a
 * floating content island, so the workspace sidebar never shows twice. Escape closes it once nothing above it is open.
 */
export function SettingsOverlay({ isMac, onClose, children }: SettingsOverlayProps) {
  const store = useWorkspaceStoreApi();
  const overlayRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const st = store.getState();
      if (st.spotlightOpen || st.quickNoteOpen || st.fileViewer || anotherLayerOpen(overlayRef.current)) return;
      e.preventDefault();
      onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose, store]);

  return (
    <div
      ref={overlayRef}
      role="dialog"
      aria-modal="true"
      aria-label="Settings"
      data-testid="settings-overlay"
      data-platform-mac={isMac || undefined}
      className="eh-settings-enter fixed inset-0 z-40 flex flex-col bg-[var(--eh-sidebar-bg)] text-[var(--eh-text)]"
    >
      {children}
    </div>
  );
}
