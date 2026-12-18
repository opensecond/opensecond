import { useEffect, useState } from "react";
import { Button, Icon } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { UpdaterStatus } from "@/shared/ipc.ts";

/** Subtle workspace top strip alerting the user when a verified app update is ready to download or install. */
export function UpdateBanner({ onOpenUpdatesPane }: { onOpenUpdatesPane: () => void }) {
  const [status, setStatus] = useState<UpdaterStatus | null>(null);
  const [dismissedVersion, setDismissedVersion] = useState<string | null>(null);

  useEffect(() => {
    const bridge = getDesktopBridge();
    let mounted = true;
    bridge.updater
      .getStatus()
      .then((snap) => {
        if (mounted) setStatus(snap);
      })
      .catch(() => undefined);
    const unsub = bridge.updater.onStatus((next) => {
      if (mounted) setStatus(next);
    });
    return () => {
      mounted = false;
      unsub();
    };
  }, []);

  if (!status || !status.supported || !status.availableVersion || status.availableVersion === dismissedVersion) {
    return null;
  }

  const pct = typeof status.downloadProgress === "number" ? Math.max(0, Math.min(100, Math.round(status.downloadProgress * 100))) : null;

  return (
    <div
      data-testid="update-banner"
      className="flex shrink-0 items-center justify-between gap-3 border-b border-[var(--eh-text)]/25 bg-[var(--eh-selected-bg)]/50 px-4 py-1.5 text-caption text-[var(--eh-text)]"
    >
      <div className="flex min-w-0 items-center gap-2">
        <Icon name="sparkles" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text)]" aria-hidden="true" />
        <span className="truncate font-medium">
          OpenSecond {status.availableVersion}
          {status.staged
            ? " is verified and ready to install."
            : status.downloading
              ? ` downloading${pct !== null ? ` (${pct}%)` : "…"}`
              : " is available."}
        </span>
        <button
          type="button"
          onClick={onOpenUpdatesPane}
          className="text-caption font-medium text-[var(--eh-text)] underline underline-offset-2 hover:opacity-80"
        >
          Release notes
        </button>
      </div>

      <div className="flex shrink-0 items-center gap-1.5">
        {status.staged ? (
          <Button
            size="sm"
            variant="primary"
            iconLeft={<Icon name="refresh" className="h-3 w-3" aria-hidden="true" />}
            onClick={() => {
              getDesktopBridge()
                .updater.install()
                .catch(() => undefined);
            }}
          >
            Install &amp; restart
          </Button>
        ) : (
          <Button
            size="sm"
            variant="secondary"
            loading={Boolean(status.downloading)}
            iconLeft={<Icon name="arrow-down-to-line" className="h-3 w-3" aria-hidden="true" />}
            onClick={() => {
              getDesktopBridge()
                .updater.download()
                .catch(() => undefined);
            }}
          >
            {status.downloading ? "Downloading…" : "Download update"}
          </Button>
        )}
        <button
          type="button"
          aria-label="Dismiss update notification"
          onClick={() => setDismissedVersion(status.availableVersion)}
          className="rounded-[var(--eh-radius-sm)] p-1 text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]"
        >
          <Icon name="x" className="h-3.5 w-3.5" aria-hidden="true" />
        </button>
      </div>
    </div>
  );
}
