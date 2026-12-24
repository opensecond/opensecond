import { useEffect, useState } from "react";
import type { RunnerCode, RunnerRow } from "@/api/types.ts";
import { Badge, Button, Dialog, Surface, useToast, Icon } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

type AddHutStage =
  | { kind: "making" }
  | { kind: "waiting"; code: RunnerCode }
  | { kind: "paired"; name: string }
  | { kind: "joined"; name: string }
  | { kind: "notStarted"; name: string }
  | { kind: "expired" }
  | { kind: "failed"; error: string };

export interface AddHutDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onJoined?: () => void;
}

function CopyableSnippet({ label, value }: { label: string; value: string }) {
  const [copied, setCopied] = useState(false);

  const copy = () => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(value).catch(() => undefined);
    }
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  return (
    <div className="flex flex-col gap-1">
      <div className="text-caption text-[var(--eh-text-muted)]">{label}</div>
      <Surface elevation="raised" padding="sm" className="flex items-center justify-between gap-2">
        <code className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap font-mono text-caption text-[var(--eh-text)]">{value}</code>
        <Button
          size="sm"
          variant="ghost"
          iconLeft={
            copied ? <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-success)]" /> : <Icon name="copy" className="h-3.5 w-3.5" />
          }
          onClick={copy}
        >
          {copied ? "Copied" : "Copy"}
        </Button>
      </Surface>
    </div>
  );
}

/** Pair another computer modal sheet (`POST /api/runners/codes` + `/api/runners` poll). */
export function AddHutDialog({ open, onOpenChange, onJoined }: AddHutDialogProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const [stage, setStage] = useState<AddHutStage>({ kind: "making" });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (!open) return undefined;
    let cancelled = false;
    setStage({ kind: "making" });

    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setStage({
        kind: "waiting",
        code: {
          code: "PAIR-9241",
          expiresAt: new Date(Date.now() + 10 * 60_000).toISOString(),
          server: "http://127.0.0.1:18990",
          reachable: true,
          install: {
            command: "opensecond-runner pair --server http://127.0.0.1:18990 --code PAIR-9241",
            shell: "curl -fsSL https://opensecond.ai/install.sh | sh && opensecond-runner pair --code PAIR-9241",
            powershell: "irm https://opensecond.ai/install.ps1 | iex; opensecond-runner pair --code PAIR-9241",
          },
        },
      });
      return undefined;
    }

    const run = async () => {
      try {
        const initialRunners = await client.listRunners();
        const known = new Set(initialRunners.runners.map((r) => r.name));
        const code = await client.createRunnerCode(null);
        if (cancelled) return;
        setStage({ kind: "waiting", code });

        let pairedName: string | null = null;
        let deadline = Date.now() + 10 * 60_000;
        while (!cancelled && Date.now() < deadline) {
          await new Promise((r) => setTimeout(r, 3_000));
          if (cancelled) return;
          const res = await client.listRunners();
          const match: RunnerRow | undefined = pairedName
            ? res.runners.find((r) => r.name === pairedName)
            : res.runners.find((r) => !known.has(r.name));
          if (match) {
            if (match.connected || match.lastSeen) {
              setStage({ kind: "joined", name: match.name });
              onJoined?.();
              return;
            }
            if (!pairedName) {
              pairedName = match.name;
              deadline = Date.now() + 10 * 60_000;
              setStage({ kind: "paired", name: match.name });
            }
          }
        }
        if (!cancelled) {
          setStage(pairedName ? { kind: "notStarted", name: pairedName } : { kind: "expired" });
        }
      } catch (err) {
        if (!cancelled) {
          setStage({ kind: "failed", error: err instanceof Error ? err.message : "Could not generate pairing code" });
        }
      }
    };

    run().catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [open, attempt, connectionMode, store, onJoined]);

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="md"
      title="Add a device"
      description="Pair another Mac, Linux workstation, or server so your assistant can run coding sessions there."
      footer={
        <>
          {stage.kind === "waiting" && connectionMode === "preview" && (
            <Button
              size="sm"
              variant="secondary"
              onClick={() => {
                setStage({ kind: "joined", name: "preview-device" });
                pushToast({ title: "Simulated device joined", tone: "success" });
              }}
            >
              Simulate Join
            </Button>
          )}
          <Button size="sm" variant={stage.kind === "joined" ? "primary" : "ghost"} onClick={() => onOpenChange(false)}>
            {stage.kind === "joined"
              ? "Done"
              : stage.kind === "waiting" || stage.kind === "making" || stage.kind === "paired"
                ? "Cancel"
                : "Close"}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3.5">
        {stage.kind === "making" && (
          <div className="flex items-center gap-2 text-list text-[var(--eh-text-muted)]">
            <Icon name="refresh" className="h-4 w-4 animate-spin" />
            <span>Making a one-time pairing code…</span>
          </div>
        )}

        {stage.kind === "waiting" && (
          <>
            {!stage.code.reachable && (
              <div className="flex items-start gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-warn-soft)] px-3 py-2 text-caption text-[var(--eh-warn-text)]">
                <Icon name="triangle-alert" className="mt-0.5 h-4 w-4 shrink-0" />
                <span>
                  Only this computer can reach your Home device right now. Connect both devices to the same network or tailnet first.
                </span>
              </div>
            )}

            <CopyableSnippet label="On the computer you're adding, run:" value={stage.code.install.command} />
            <CopyableSnippet label="No OpenSecond there yet? Install and pair:" value={stage.code.install.shell} />
            <CopyableSnippet label="On Windows, in PowerShell:" value={stage.code.install.powershell} />

            <div className="flex items-center justify-between gap-2 pt-1 text-caption text-[var(--eh-text-muted)]">
              <span>
                Code <strong className="font-mono text-[var(--eh-text)]">{stage.code.code}</strong> works once for 10 minutes.
              </span>
              <Badge tone="info" dot>
                Waiting for device…
              </Badge>
            </div>
          </>
        )}

        {stage.kind === "paired" && (
          <div className="flex items-center gap-2 text-list text-[var(--eh-text)]">
            <Icon name="refresh" className="h-4 w-4 animate-spin text-[var(--eh-info)]" />
            <span>{stage.name} paired. Waiting for device service to connect…</span>
          </div>
        )}

        {stage.kind === "joined" && (
          <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-success-soft)] px-3 py-2.5 text-list text-[var(--eh-success-text)]">
            <Icon name="check-circle" className="h-4 w-4 shrink-0" />
            <span>{stage.name} joined and is online as one of your devices.</span>
          </div>
        )}

        {(stage.kind === "expired" || stage.kind === "notStarted" || stage.kind === "failed") && (
          <div className="flex flex-col gap-3">
            <div className="rounded-[var(--eh-radius-md)] bg-[var(--eh-warn-soft)] px-3 py-2 text-caption text-[var(--eh-warn-text)]">
              {stage.kind === "expired"
                ? "The pairing code expired before a device joined."
                : stage.kind === "notStarted"
                  ? `${stage.name} paired, but hasn't started yet. Check the device service status on that computer.`
                  : stage.error}
            </div>
            <div>
              <Button size="sm" variant="primary" onClick={() => setAttempt((a) => a + 1)}>
                Make a new code
              </Button>
            </div>
          </div>
        )}
      </div>
    </Dialog>
  );
}
