import { useEffect, useMemo, useState } from "react";
import { Button, LivingEmberMark } from "@/design-system/index.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { LockSnapshot } from "@/shared/ipc.ts";

export interface LockScreenProps {
  snapshot: LockSnapshot;
  onUnlock: () => Promise<void> | void;
}

/** Full-window privacy cover obscuring workspace contents while locked or hidden. */
export function LockScreen({ snapshot, onUnlock }: LockScreenProps) {
  if (!snapshot.covered) return null;

  return (
    <div
      data-testid="app-lock-cover"
      role="dialog"
      aria-modal="true"
      aria-label="OpenSecond is locked"
      className="fixed inset-0 z-[100] flex items-center justify-center bg-[var(--eh-bg)] px-6 text-[var(--eh-text)] select-none"
    >
      <div className="flex max-w-[360px] flex-col items-center gap-4 text-center">
        <LivingEmberMark size={72} state="idle" alt="OpenSecond emblem" />
        <h1 className="text-page-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">OpenSecond is locked</h1>
        {snapshot.locked && snapshot.couldntAsk && (
          <p data-testid="lock-couldnt-ask" className="text-list text-[var(--eh-text-muted)]">
            Touch ID and the password can&apos;t be asked for now.
          </p>
        )}
        {snapshot.locked && (
          <Button
            size="lg"
            variant="primary"
            data-testid="lock-unlock-button"
            loading={snapshot.unlocking}
            onClick={() => {
              Promise.resolve(onUnlock()).catch(() => undefined);
            }}
          >
            Unlock
          </Button>
        )}
      </div>
    </div>
  );
}

/** Subscribes to main-process lock state and binds the Cmd/Ctrl+Shift+L manual lock shortcut. */
export function AppLockOverlay() {
  const bridge = useMemo(() => getDesktopBridge(), []);
  const [snapshot, setSnapshot] = useState<LockSnapshot | null>(null);

  useEffect(() => {
    let active = true;
    bridge.lock
      .getStatus()
      .then((initial) => {
        if (active) setSnapshot(initial);
      })
      .catch(() => undefined);
    const unsub = bridge.lock.onChange((next) => {
      if (active) setSnapshot(next);
    });
    return () => {
      active = false;
      unsub();
    };
  }, [bridge]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform);
      const mod = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
      if (mod && e.shiftKey && !e.altKey && e.key.toLowerCase() === "l") {
        e.preventDefault();
        bridge.lock.lockNow().catch(() => undefined);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [bridge]);

  if (!snapshot || !snapshot.covered) return null;

  return (
    <LockScreen
      snapshot={snapshot}
      onUnlock={() => {
        bridge.lock
          .unlock()
          .then((next) => setSnapshot(next))
          .catch(() => undefined);
      }}
    />
  );
}
