import { useEffect, useState } from "react";
import { Badge, Button, Dialog, Icon, cn, useToast } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface MoveDeviceDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  roomId: number;
  currentDevice?: string | null;
  isCloud?: boolean;
}

/** Lazy dialog triggered from the header device pill to move a thread session between Cloud and paired runners. */
export function MoveDeviceDialog({ open, onOpenChange, roomId, currentDevice, isCloud }: MoveDeviceDialogProps) {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const machines = useWorkspace((s) => s.state?.machines);
  const { pushToast } = useToast();

  const [movingTo, setMovingTo] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setMovingTo(null);
    setError(null);
  }, [open]);

  const cloudActive = Boolean(isCloud) || !currentDevice || currentDevice === "server";
  const options = [
    { id: "server", label: "Cloud", detail: "Always on", cloud: true, online: true, active: cloudActive },
    ...Object.entries(machines ?? {})
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([name, errMsg]) => ({
        id: name,
        label: name,
        detail: errMsg ?? "Online",
        cloud: false,
        online: errMsg === null,
        active: !cloudActive && currentDevice === name,
      })),
  ];

  const move = async (opt: (typeof options)[number]) => {
    if (movingTo) return;
    if (!client?.transport) {
      setError("Connect to a server to move this session.");
      return;
    }
    setMovingTo(opt.id);
    setError(null);
    try {
      await client.transport.post(`threads/${encodeURIComponent(String(roomId))}/move-device`, { device: opt.id });
      store.setState((prev) =>
        prev.state?.rooms
          ? {
              state: {
                ...prev.state,
                rooms: prev.state.rooms.map((r) =>
                  r.id === roomId ? { ...r, deviceIsCloud: opt.cloud, deviceName: opt.label, deviceOnline: opt.online } : r,
                ),
              },
            }
          : prev,
      );
      store
        .getState()
        .refreshRoomState(roomId)
        .catch(() => undefined);
      pushToast({ title: `Moved session to ${opt.label}`, tone: "success" });
      onOpenChange(false);
    } catch (err) {
      const message = err instanceof Error ? err.message : "Could not move session.";
      setError(message);
      pushToast({ title: "Could not move session", description: message, tone: "danger" });
    } finally {
      setMovingTo(null);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !movingTo && onOpenChange(next)}
      title="Move this session to…"
      description="Pick where the next turn runs. Conversation history stays in this thread."
      footer={
        <Button variant="ghost" disabled={movingTo !== null} onClick={() => onOpenChange(false)}>
          Cancel
        </Button>
      }
    >
      <div data-testid="move-device-dialog" className="flex flex-col gap-2">
        {options.map((opt) => (
          <button
            key={opt.id}
            type="button"
            data-testid={`move-device-option-${opt.id}`}
            disabled={movingTo !== null}
            onClick={() => {
              move(opt).catch(() => undefined);
            }}
            className={cn(
              "flex items-center gap-3 rounded-[var(--eh-radius-md)] border px-3 py-2.5 text-left transition-colors",
              opt.active
                ? "border-[var(--eh-border-heavy)] bg-[var(--eh-surface-raised)]"
                : "border-[var(--eh-border)] hover:bg-[var(--eh-surface-raised)]",
            )}
          >
            <Icon name={opt.cloud ? "cloud" : "laptop"} className="h-4 w-4 shrink-0 text-[var(--eh-text)]" />
            <span className="min-w-0 flex-1">
              <span className="flex items-center gap-1.5 text-list font-medium text-[var(--eh-text)]">
                {!opt.cloud && (
                  <span
                    aria-hidden="true"
                    className={cn("h-1.5 w-1.5 rounded-full", opt.online ? "bg-[var(--eh-success)]" : "bg-[var(--eh-warn)]")}
                  />
                )}
                <span className="truncate">{opt.label}</span>
              </span>
              <span className="block truncate text-caption text-[var(--eh-text-faint)]">{opt.detail}</span>
            </span>
            {movingTo === opt.id ? (
              <Icon name="loader" className="h-4 w-4 animate-spin text-[var(--eh-text-muted)]" />
            ) : opt.active ? (
              <Badge tone="neutral">Current</Badge>
            ) : null}
          </button>
        ))}
        {error && (
          <div
            data-testid="move-device-error"
            className="rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
          >
            {error}
          </div>
        )}
      </div>
    </Dialog>
  );
}
