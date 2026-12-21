import type { Compatibility } from "@/api/compat.ts";
import { Button, Icon } from "@/design-system/index.ts";

/**
 * A strip over the page, only when this app and the server no longer work together: which of the two to update. Nothing
 * is blocked, and being merely older or newer says nothing.
 */
export function CompatibilityBanner({ compatibility, onOpenUpdatesPane }: { compatibility: Compatibility; onOpenUpdatesPane: () => void }) {
  if (compatibility === "ok") return null;
  const thisApp = compatibility === "client_too_old";
  return (
    <div
      role="status"
      data-testid="compatibility-banner"
      className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--eh-text)]/25 bg-[var(--eh-selected-bg)]/50 px-4 py-1.5 text-caption text-[var(--eh-text)]"
    >
      <div className="flex min-w-0 items-center gap-2">
        <Icon name="refresh" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
        <span className="font-medium">
          Update required:{" "}
          {thisApp
            ? "your server needs a newer version of this app."
            : "this app needs a newer OpenSecond on the computer your server runs on."}
        </span>
      </div>
      {thisApp && (
        <Button size="sm" variant="secondary" onClick={onOpenUpdatesPane}>
          Check for updates
        </Button>
      )}
    </div>
  );
}
