import { useEffect, useRef } from "react";
import type { CloudVmSnapshot, ScreenControlState } from "@/api/types.ts";
import { Badge, Button, Dialog, Icon } from "@/design-system/index.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useLiveScreenSession } from "./useLiveScreenSession.ts";

export interface LiveScreenModalProps {
  open: boolean;
  vm: CloudVmSnapshot | null;
  onOpenChange: (open: boolean) => void;
}

function controlMeta(state: ScreenControlState): { label: string; tone: "success" | "warn" | "neutral" } {
  switch (state) {
    case "owner_in_control":
      return { label: "Owner in control", tone: "success" };
    case "agent_in_control":
      return { label: "Observing · agent active", tone: "warn" };
    case "observing":
      return { label: "Observing", tone: "neutral" };
  }
}

export function LiveScreenModal({ open, vm, onOpenChange }: LiveScreenModalProps) {
  const store = useWorkspaceStoreApi();
  const client = store.getState().getClient();
  const videoRef = useRef<HTMLVideoElement | null>(null);

  const screen = useLiveScreenSession(client, vm?.id ?? null, open && vm !== null);
  const control = controlMeta(screen.controlState);
  const ownerInControl = screen.controlState === "owner_in_control";

  useEffect(() => {
    if (videoRef.current && screen.remoteStream) {
      videoRef.current.srcObject = screen.remoteStream;
    }
  }, [screen.remoteStream]);

  const handleDisconnect = async () => {
    await screen.disconnect();
    onOpenChange(false);
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) {
          handleDisconnect().catch(() => undefined);
        } else {
          onOpenChange(true);
        }
      }}
      title={vm ? `Live Screen · ${vm.hostname}` : "Live Screen"}
      description="Encrypted Selkies WebRTC stream bound to loopback or Unix socket with single-use viewer token authentication."
      size="lg"
    >
      <div data-testid="live-screen-modal" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <Badge data-testid="live-screen-control-badge" tone={control.tone} dot>
              {control.label}
            </Badge>
            <Badge tone="neutral">Zero open ports</Badge>
            {screen.tokenRedeemed && <Badge tone="success">Single-use token redeemed</Badge>}
            {screen.answerReceived && <Badge tone="neutral">WebRTC signaled</Badge>}
          </div>
          <span className="font-mono text-caption text-[var(--eh-text-muted)]">
            {screen.session?.displayBind ?? vm?.displayBind ?? "127.0.0.1:8080"}
          </span>
        </div>

        <div className="relative flex min-h-[280px] items-center justify-center overflow-hidden rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)]">
          <video ref={videoRef} autoPlay playsInline muted className="h-full w-full object-contain" />
          {!screen.remoteStream && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 px-6 text-center">
              <Icon name="monitor" className="h-7 w-7 text-[var(--eh-text-muted)]" />
              <p className="text-list font-medium text-[var(--eh-text)]">
                {screen.status === "connecting"
                  ? "Establishing Selkies signaling handshake…"
                  : screen.status === "connected"
                    ? "Connected via Selkies WebRTC"
                    : screen.status === "error"
                      ? "Live Screen unavailable"
                      : "Disconnected"}
              </p>
              <p className="text-caption text-[var(--eh-text-muted)]">
                {screen.error ??
                  (screen.status === "connected"
                    ? "Take over anytime to preempt agent input immediately."
                    : "Waiting for display sidecar stream.")}
              </p>
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
          <div className="flex items-center gap-2">
            {!ownerInControl ? (
              <Button
                size="sm"
                variant="primary"
                data-testid="live-screen-takeover-btn"
                disabled={screen.busy || screen.status !== "connected"}
                iconLeft={<Icon name="hand" className="h-3.5 w-3.5" />}
                onClick={() => {
                  screen.takeOver().catch(() => undefined);
                }}
              >
                Take over
              </Button>
            ) : (
              <Button
                size="sm"
                variant="secondary"
                data-testid="live-screen-handback-btn"
                disabled={screen.busy || screen.status !== "connected"}
                iconLeft={<Icon name="undo" className="h-3.5 w-3.5" />}
                onClick={() => {
                  screen.handBack().catch(() => undefined);
                }}
              >
                Hand back
              </Button>
            )}
          </div>
          <Button
            size="sm"
            variant="danger"
            data-testid="live-screen-disconnect-btn"
            iconLeft={<Icon name="x" className="h-3.5 w-3.5" />}
            onClick={() => {
              handleDisconnect().catch(() => undefined);
            }}
          >
            Disconnect
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
