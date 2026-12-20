import { useEffect, useRef, useState } from "react";
import {
  isTerminalMigrationPhase,
  type MigrationPhase,
  type TransferCodeResponse,
  type WorkspaceManifest,
  type WorkspaceMigrationEvent,
  type WorkspaceMigrationJob,
  type WorkspaceRestoreResponse,
} from "@/api/types.ts";
import {
  Badge,
  Button,
  Checkbox,
  Dialog,
  Icon,
  Input,
  ProgressBar,
  SegmentedControl,
  Select,
  Switch,
  cn,
  useToast,
} from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export type MoveServerMode = "migrate" | "export" | "restore";

export interface MoveServerDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  initialMode?: MoveServerMode;
  onCompleted?: () => void;
}

const MODE_OPTIONS = [
  { value: "migrate" as const, label: "Promote (--join-primary)" },
  { value: "export" as const, label: "Export / Transfer code" },
  { value: "restore" as const, label: "Restore archive" },
];

const TTL_OPTIONS = [
  { value: "600", label: "10 minutes" },
  { value: "1800", label: "30 minutes" },
  { value: "3600", label: "60 minutes" },
];

const BASE_PHASES: readonly { phase: MigrationPhase; label: string }[] = [
  { phase: "preparing", label: "Preparing" },
  { phase: "exporting", label: "Exporting" },
  { phase: "transferring", label: "Transferring" },
  { phase: "verifying", label: "Verifying" },
  { phase: "restoring", label: "Restoring" },
];

const PROMOTE_PHASES: readonly { phase: MigrationPhase; label: string }[] = [
  { phase: "promoting", label: "Promoting" },
  { phase: "demoting_source", label: "Demoting source" },
];

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

function generateBase64UrlKey(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  let binary = "";
  for (const b of bytes) {
    binary += String.fromCharCode(b);
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function parseJoinCodeInput(raw: string): { sourceUrl?: string; code: string } {
  const trimmed = raw.trim();
  const hashIdx = trimmed.indexOf("#");
  if (hashIdx > 0) {
    const prefix = trimmed.slice(0, hashIdx).trim();
    const fragment = trimmed.slice(hashIdx + 1).trim();
    if (/^https?:\/\//i.test(prefix) && fragment.length > 0) {
      return { sourceUrl: prefix, code: fragment };
    }
  }
  return { code: trimmed };
}

function phaseIndex(phase: MigrationPhase, steps: readonly { phase: MigrationPhase }[]): number {
  if (phase === "completed") return steps.length;
  return steps.findIndex((s) => s.phase === phase);
}

function copyToClipboard(text: string, label: string, pushToast: ReturnType<typeof useToast>["pushToast"]) {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    navigator.clipboard.writeText(text).catch(() => undefined);
  }
  pushToast({ title: `Copied ${label}`, tone: "info" });
}

function ManifestCard({
  manifest,
  machineKeyRestored,
  restartRequired,
}: {
  manifest: WorkspaceManifest;
  machineKeyRestored?: boolean;
  restartRequired?: boolean;
}) {
  return (
    <div
      data-testid="workspace-manifest-summary"
      className="flex flex-col gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3 text-caption"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="font-semibold text-[var(--eh-text)]">Verified manifest</span>
        <Badge tone="success">
          {manifest.entries.length} {manifest.entries.length === 1 ? "file" : "files"} · {formatBytes(manifest.totalBytes)}
        </Badge>
      </div>
      <div className="font-mono text-micro text-[var(--eh-text-muted)]">
        SHA-256: {manifest.sha256.slice(0, 16)}… · v{manifest.formatVersion}
        {manifest.includesMachineKey ? " · includes machine.key" : ""}
      </div>
      {machineKeyRestored && <div className="text-[var(--eh-text-muted)]">Server identity key (`machine.key`) was restored.</div>}
      {restartRequired && (
        <div
          role="alert"
          data-testid="restore-restart-notice"
          className="mt-1 flex items-center gap-1.5 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border)] bg-[var(--eh-bg)] px-2.5 py-1.5 text-[var(--eh-text)]"
        >
          <Icon name="alert-triangle" className="h-3.5 w-3.5 shrink-0" />
          <span>Restart the server process so in-memory pools reload the restored workspace.</span>
        </div>
      )}
    </div>
  );
}

/** Lazy-loaded wizard for sealed workspace export, atomic restore, and primary promotion (`--join-primary`). */
export function MoveServerDialog({ open, onOpenChange, initialMode = "migrate", onCompleted }: MoveServerDialogProps) {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();

  const [mode, setMode] = useState<MoveServerMode>(initialMode);

  // Migrate state (transfer code & account token are write-only and wiped on submit/close/unmount)
  const [sourceUrl, setSourceUrl] = useState("");
  const [codeInput, setCodeInput] = useState("");
  const [promotePrimary, setPromotePrimary] = useState(true);
  const [restoreMachineKey, setRestoreMachineKey] = useState(false);
  const [showRelayOverrides, setShowRelayOverrides] = useState(false);
  const [directoryUrl, setDirectoryUrl] = useState("");
  const [relayDomain, setRelayDomain] = useState("");
  const [accountTokenInput, setAccountTokenInput] = useState("");
  const [confirmMigrate, setConfirmMigrate] = useState(false);
  const [migrating, setMigrating] = useState(false);
  const [migrationError, setMigrationError] = useState<string | null>(null);
  const [migrationJob, setMigrationJob] = useState<WorkspaceMigrationJob | null>(null);
  const [migrationEvents, setMigrationEvents] = useState<WorkspaceMigrationEvent[]>([]);
  const sseAbortRef = useRef<AbortController | null>(null);
  const notifiedCompletedRef = useRef<string | null>(null);

  // Export state
  const [ttlSeconds, setTtlSeconds] = useState("600");
  const [exportIncludeKey, setExportIncludeKey] = useState(false);
  const [exportSourceUrl, setExportSourceUrl] = useState("");
  const [mintingCode, setMintingCode] = useState(false);
  const [exportingBundle, setExportingBundle] = useState(false);
  const [exportError, setExportError] = useState<string | null>(null);
  const [transferCodeResult, setTransferCodeResult] = useState<TransferCodeResponse | null>(null);
  const [exportKeyShown, setExportKeyShown] = useState<string | null>(null);
  const [exportFingerprint, setExportFingerprint] = useState<string | null>(null);

  // Restore state (write-only transfer key wiped on submit/close/unmount)
  const [selectedFile, setSelectedFile] = useState<File | null>(null);
  const [restoreKeyInput, setRestoreKeyInput] = useState("");
  const [restoreWithMachineKey, setRestoreWithMachineKey] = useState(false);
  const [confirmRestore, setConfirmRestore] = useState(false);
  const [restoring, setRestoring] = useState(false);
  const [restoreError, setRestoreError] = useState<string | null>(null);
  const [restoreResult, setRestoreResult] = useState<WorkspaceRestoreResponse | null>(null);

  useEffect(() => {
    if (open) {
      setMode(initialMode);
      return undefined;
    }
    sseAbortRef.current?.abort();
    sseAbortRef.current = null;
    setCodeInput("");
    setAccountTokenInput("");
    setRestoreKeyInput("");
    setTransferCodeResult(null);
    setExportKeyShown(null);
    setExportFingerprint(null);
    setSelectedFile(null);
    setConfirmMigrate(false);
    setConfirmRestore(false);
    setMigrationError(null);
    setExportError(null);
    setRestoreError(null);
    return undefined;
  }, [open, initialMode]);

  useEffect(() => {
    return () => {
      sseAbortRef.current?.abort();
      sseAbortRef.current = null;
    };
  }, []);

  const isPreview = connectionMode === "preview";
  const steps = (migrationJob?.promotePrimary ?? promotePrimary) ? [...BASE_PHASES, ...PROMOTE_PHASES] : BASE_PHASES;

  const handleCodeChange = (raw: string) => {
    const parsed = parseJoinCodeInput(raw);
    if (parsed.sourceUrl) {
      setSourceUrl(parsed.sourceUrl);
      setCodeInput(parsed.code);
      return;
    }
    setCodeInput(raw);
  };

  const handleStartMigration = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setMigrationError("Connect to a live server before starting a workspace migration.");
      return;
    }
    const parsed = parseJoinCodeInput(codeInput);
    const trimmedSource = (parsed.sourceUrl ?? sourceUrl).trim();
    const trimmedCode = parsed.code;
    const trimmedAccountToken = accountTokenInput.trim();
    if (!trimmedSource || !trimmedCode || !confirmMigrate) return;

    sseAbortRef.current?.abort();
    const controller = new AbortController();
    sseAbortRef.current = controller;
    notifiedCompletedRef.current = null;

    setMigrating(true);
    setMigrationError(null);
    setMigrationEvents([]);
    setMigrationJob(null);

    try {
      const job = await client.startWorkspaceMigration({
        code: trimmedCode,
        sourceUrl: trimmedSource,
        promotePrimary,
        restoreMachineKey,
        ...(directoryUrl.trim() ? { directoryUrl: directoryUrl.trim() } : {}),
        ...(relayDomain.trim() ? { relayDomain: relayDomain.trim() } : {}),
        ...(trimmedAccountToken ? { accountToken: trimmedAccountToken } : {}),
      });
      // Immediately clear write-only secrets once handed off to the server.
      setCodeInput("");
      setAccountTokenInput("");
      setMigrationJob(job);

      await client.followWorkspaceMigration(job.id, {
        signal: controller.signal,
        onEvent: (ev) => {
          setMigrationEvents((prev) => [...prev.slice(-24), ev]);
          setMigrationJob((prev) =>
            prev
              ? {
                  ...prev,
                  phase: ev.phase,
                  bytesTransferred: ev.bytesTransferred,
                  totalBytes: ev.totalBytes ?? prev.totalBytes,
                  message: ev.message,
                  updatedAt: ev.timestamp,
                  error: ev.error ?? prev.error,
                }
              : prev,
          );
          if (isTerminalMigrationPhase(ev.phase)) {
            if (ev.phase === "completed" && notifiedCompletedRef.current !== job.id) {
              notifiedCompletedRef.current = job.id;
              onCompleted?.();
            }
            if (ev.phase === "failed" || ev.phase === "rolled_back") {
              setMigrationError(ev.error || ev.message || `Migration ${ev.phase}`);
            }
            client
              .getWorkspaceMigration(job.id)
              .then((snapshot) => setMigrationJob(snapshot))
              .catch(() => undefined);
          }
        },
        onError: (err) => {
          if (!controller.signal.aborted) {
            setMigrationError(err instanceof Error ? err.message : "Lost connection to migration progress stream.");
          }
        },
      });
    } catch (err) {
      setMigrationError(err instanceof Error ? err.message : "Could not start migration.");
    } finally {
      setMigrating(false);
    }
  };

  const handleMintCode = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setExportError("Connect to a live server to mint a transfer code.");
      return;
    }
    setMintingCode(true);
    setExportError(null);
    try {
      const res = await client.createWorkspaceTransferCode({
        ttlSeconds: Number(ttlSeconds) || 600,
        includeMachineKey: exportIncludeKey,
        ...(exportSourceUrl.trim() ? { sourceUrl: exportSourceUrl.trim() } : {}),
      });
      setTransferCodeResult(res);
    } catch (err) {
      setExportError(err instanceof Error ? err.message : "Could not mint transfer code.");
    } finally {
      setMintingCode(false);
    }
  };

  const handleDownloadBackup = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setExportError("Connect to a live server to export an encrypted workspace backup.");
      return;
    }
    setExportingBundle(true);
    setExportError(null);
    try {
      const key = generateBase64UrlKey();
      const { blob, fingerprint } = await client.exportWorkspaceBundle({
        transferKey: key,
        includeMachineKey: exportIncludeKey,
      });
      setExportKeyShown(key);
      setExportFingerprint(fingerprint);
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "opensecond-workspace.oswt";
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
      pushToast({ title: "Encrypted backup downloaded", tone: "success" });
    } catch (err) {
      setExportError(err instanceof Error ? err.message : "Could not export workspace archive.");
    } finally {
      setExportingBundle(false);
    }
  };

  const handleRestore = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setRestoreError("Connect to a live server to restore a workspace archive.");
      return;
    }
    const key = restoreKeyInput.trim();
    if (!selectedFile || !key || !confirmRestore) return;

    // Wipe write-only transfer key immediately before sending.
    setRestoreKeyInput("");
    setRestoring(true);
    setRestoreError(null);
    setRestoreResult(null);

    try {
      const res = await client.restoreWorkspaceBundle(selectedFile, {
        transferKey: key,
        restoreMachineKey: restoreWithMachineKey,
      });
      setRestoreResult(res);
      setSelectedFile(null);
      setConfirmRestore(false);
      pushToast({ title: "Workspace restored", tone: "success" });
      onCompleted?.();
    } catch (err) {
      setRestoreError(err instanceof Error ? err.message : "Could not restore workspace archive.");
    } finally {
      setRestoring(false);
    }
  };

  const currentIdx = migrationJob ? phaseIndex(migrationJob.phase, steps) : -1;
  const activeMigration = Boolean(migrationJob && !isTerminalMigrationPhase(migrationJob.phase));
  const transferPct =
    migrationJob?.totalBytes && migrationJob.totalBytes > 0
      ? Math.min(100, (migrationJob.bytesTransferred / migrationJob.totalBytes) * 100)
      : null;

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      data-testid="move-server-dialog"
      title="Move server & primary promotion"
      description="Transfer an encrypted workspace snapshot, restore from an archive, or promote this server with --join-primary."
    >
      <div className="flex flex-col gap-4">
        <SegmentedControl options={MODE_OPTIONS} value={mode} onChange={setMode} size="sm" fullWidth aria-label="Migration mode" />

        {isPreview && (
          <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2 text-caption text-[var(--eh-text-muted)]">
            <Icon name="info" className="h-3.5 w-3.5 shrink-0" />
            <span>Preview mode is active. Connect to a live server to mint transfer codes, export, restore, or promote.</span>
          </div>
        )}

        {mode === "migrate" && (
          <div className="flex flex-col gap-3.5">
            {!migrationJob && (
              <>
                <Input
                  label="Source server URL"
                  placeholder="https://old-primary.example.com"
                  value={sourceUrl}
                  onChange={(e) => setSourceUrl(e.target.value)}
                  monospace
                  data-testid="migration-source-url"
                />
                <Input
                  label="Single-use transfer code"
                  type="password"
                  autoComplete="off"
                  placeholder="oswt_... or https://source#oswt_..."
                  hint="Write-only — cleared from memory as soon as migration begins. Paste a full URL#code string to autofill both fields."
                  value={codeInput}
                  onChange={(e) => handleCodeChange(e.target.value)}
                  monospace
                  data-testid="migration-transfer-code"
                />
                <div className="flex flex-col gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
                  <Switch
                    checked={promotePrimary}
                    onCheckedChange={setPromotePrimary}
                    label="Promote this server to Primary"
                    description="Sign primary handover with the relay directory and demote the previous primary to a runner."
                  />
                  <Switch
                    checked={restoreMachineKey}
                    onCheckedChange={setRestoreMachineKey}
                    label="Restore machine.key identity"
                    description="Replace this server's machine key if the encrypted bundle includes identity continuity material."
                  />
                </div>

                <div>
                  <button
                    type="button"
                    onClick={() => setShowRelayOverrides((prev) => !prev)}
                    className="inline-flex items-center gap-1.5 text-caption font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]"
                  >
                    <Icon name={showRelayOverrides ? "chevron-down" : "chevron-right"} className="h-3.5 w-3.5" />
                    <span>Relay directory overrides (optional)</span>
                  </button>
                  {showRelayOverrides && (
                    <div className="mt-2.5 flex flex-col gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] p-3">
                      <Input
                        label="Directory URL"
                        placeholder="https://relay.example.com"
                        value={directoryUrl}
                        onChange={(e) => setDirectoryUrl(e.target.value)}
                        monospace
                      />
                      <Input
                        label="Relay domain"
                        placeholder="relay.example.com"
                        value={relayDomain}
                        onChange={(e) => setRelayDomain(e.target.value)}
                        monospace
                      />
                      <Input
                        label="Account token"
                        type="password"
                        autoComplete="off"
                        placeholder="Write-only bearer token for directory promotion"
                        value={accountTokenInput}
                        onChange={(e) => setAccountTokenInput(e.target.value)}
                        monospace
                      />
                    </div>
                  )}
                </div>

                <div
                  data-testid="migration-confirm-checkbox"
                  className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] p-3"
                >
                  <Checkbox
                    checked={confirmMigrate}
                    onCheckedChange={setConfirmMigrate}
                    label="Replace workspace data on this server"
                    description={
                      promotePrimary
                        ? "This atomically swaps in the verified snapshot (rolling back on any failure) and demotes the previous primary to a runner."
                        : "This atomically swaps in the verified snapshot on this server and rolls back automatically if verification fails."
                    }
                  />
                </div>

                <div className="flex items-center justify-end gap-2 pt-1">
                  <Button variant="secondary" size="sm" onClick={() => onOpenChange(false)}>
                    Cancel
                  </Button>
                  <Button
                    variant="primary"
                    size="sm"
                    data-testid="migration-start-btn"
                    loading={migrating}
                    disabled={isPreview || !sourceUrl.trim() || !codeInput.trim() || !confirmMigrate}
                    iconLeft={<Icon name="arrow-left-right" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleStartMigration().catch(() => undefined);
                    }}
                  >
                    Start migration
                  </Button>
                </div>
              </>
            )}

            {migrationError && (
              <div
                role="alert"
                data-testid="migration-error"
                className="rounded-[var(--eh-radius-md)] border border-[var(--eh-danger)]/40 bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
              >
                {migrationError}
              </div>
            )}

            {migrationJob && (
              <div data-testid="migration-progress" className="flex flex-col gap-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="text-list font-semibold text-[var(--eh-text)]">Migration {migrationJob.id}</span>
                    <Badge
                      tone={
                        migrationJob.phase === "completed"
                          ? "success"
                          : migrationJob.phase === "failed" || migrationJob.phase === "rolled_back"
                            ? "danger"
                            : "neutral"
                      }
                      dot
                    >
                      {migrationJob.phase.replace(/_/g, " ")}
                    </Badge>
                  </div>
                  <span className="font-mono text-caption text-[var(--eh-text-muted)]">
                    {formatBytes(migrationJob.bytesTransferred)}
                    {migrationJob.totalBytes ? ` / ${formatBytes(migrationJob.totalBytes)}` : ""}
                  </span>
                </div>

                <ProgressBar
                  value={migrationJob.phase === "completed" ? 100 : (transferPct ?? undefined)}
                  indeterminate={activeMigration && transferPct === null}
                  tone={
                    migrationJob.phase === "completed"
                      ? "success"
                      : migrationJob.phase === "failed" || migrationJob.phase === "rolled_back"
                        ? "danger"
                        : "accent"
                  }
                  label={migrationJob.message}
                  showValue={migrationJob.phase === "completed" || transferPct !== null}
                />

                <div className="grid grid-cols-2 gap-1.5 sm:grid-cols-3">
                  {steps.map((step, idx) => {
                    const done = migrationJob.phase === "completed" || (currentIdx >= 0 && idx < currentIdx);
                    const current = migrationJob.phase === step.phase;
                    return (
                      <div
                        key={step.phase}
                        className={cn(
                          "flex items-center gap-1.5 rounded-[var(--eh-radius-sm)] border px-2.5 py-1.5 text-caption",
                          done
                            ? "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]"
                            : current
                              ? "border-[var(--eh-text)] bg-[var(--eh-bg)] font-medium text-[var(--eh-text)]"
                              : "border-[var(--eh-border-subtle)] text-[var(--eh-text-faint)]",
                        )}
                      >
                        <Icon
                          name={done ? "check-circle" : current ? "loader" : "circle"}
                          className={cn("h-3.5 w-3.5 shrink-0", current && activeMigration && "animate-spin")}
                        />
                        <span className="truncate">{step.label}</span>
                      </div>
                    );
                  })}
                </div>

                {migrationJob.manifest && <ManifestCard manifest={migrationJob.manifest} />}

                {migrationEvents.length > 0 && (
                  <div className="max-h-36 overflow-y-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-2.5 font-mono text-micro text-[var(--eh-text-muted)]">
                    {migrationEvents.map((ev) => (
                      <div key={ev.seq} className="truncate py-0.5">
                        [{ev.phase}] {ev.message}
                      </div>
                    ))}
                  </div>
                )}

                {isTerminalMigrationPhase(migrationJob.phase) && (
                  <div className="flex justify-end gap-2 pt-1">
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => {
                        setMigrationJob(null);
                        setMigrationEvents([]);
                        setMigrationError(null);
                        setConfirmMigrate(false);
                      }}
                    >
                      New migration
                    </Button>
                    <Button variant="primary" size="sm" onClick={() => onOpenChange(false)}>
                      Done
                    </Button>
                  </div>
                )}
              </div>
            )}
          </div>
        )}

        {mode === "export" && (
          <div className="flex flex-col gap-4">
            <div className="flex flex-col gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3.5">
              <div className="text-list font-semibold text-[var(--eh-text)]">Single-use transfer code</div>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <Select label="Expires in" options={TTL_OPTIONS} value={ttlSeconds} onChange={setTtlSeconds} />
                <Input
                  label="Source URL override (optional)"
                  placeholder="https://primary.example.com"
                  value={exportSourceUrl}
                  onChange={(e) => setExportSourceUrl(e.target.value)}
                  monospace
                />
              </div>
              <Switch
                checked={exportIncludeKey}
                onCheckedChange={setExportIncludeKey}
                label="Include machine.key continuity envelope"
                description="Bundle this server's machine key for seamless identity handover."
              />
              <div className="flex flex-wrap justify-end gap-2">
                <Button
                  variant="secondary"
                  size="sm"
                  data-testid="export-download-btn"
                  loading={exportingBundle}
                  disabled={isPreview}
                  iconLeft={<Icon name="download" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    handleDownloadBackup().catch(() => undefined);
                  }}
                >
                  Download encrypted backup
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  data-testid="export-mint-code-btn"
                  loading={mintingCode}
                  disabled={isPreview}
                  iconLeft={<Icon name="key" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    handleMintCode().catch(() => undefined);
                  }}
                >
                  Generate transfer code
                </Button>
              </div>
            </div>

            {exportError && (
              <div
                role="alert"
                className="rounded-[var(--eh-radius-md)] border border-[var(--eh-danger)]/40 bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
              >
                {exportError}
              </div>
            )}

            {transferCodeResult && (
              <div
                data-testid="export-transfer-code-result"
                className="flex flex-col gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] p-3.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-list font-semibold text-[var(--eh-text)]">Transfer ticket minted</span>
                  <Badge tone="neutral">Fingerprint {transferCodeResult.fingerprint}</Badge>
                </div>
                <div className="flex items-center gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-2.5 py-2">
                  <code className="min-w-0 flex-1 overflow-x-auto font-mono text-caption text-[var(--eh-text)]">
                    {transferCodeResult.code}
                  </code>
                  <Button
                    size="sm"
                    variant="ghost"
                    iconLeft={<Icon name="copy" className="h-3.5 w-3.5" />}
                    onClick={() => copyToClipboard(transferCodeResult.code, "transfer code", pushToast)}
                  >
                    Copy
                  </Button>
                </div>
                <div className="text-caption text-[var(--eh-text-muted)]">
                  Command for the target server (cleared when you close this dialog):
                </div>
                <div className="flex items-center gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-2.5 py-2">
                  <code className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap font-mono text-caption text-[var(--eh-text)]">
                    {`opensecond-server --join-primary '${transferCodeResult.sourceUrl}#${transferCodeResult.code}'`}
                  </code>
                  <Button
                    size="sm"
                    variant="ghost"
                    iconLeft={<Icon name="copy" className="h-3.5 w-3.5" />}
                    onClick={() =>
                      copyToClipboard(
                        `opensecond-server --join-primary '${transferCodeResult.sourceUrl}#${transferCodeResult.code}'`,
                        "join command",
                        pushToast,
                      )
                    }
                  >
                    Copy
                  </Button>
                </div>
                <div className="text-micro text-[var(--eh-text-faint)]">
                  Expires {new Date(transferCodeResult.expiresAt).toLocaleString()} · {transferCodeResult.sourceUrl}
                </div>
              </div>
            )}

            {exportKeyShown && (
              <div
                data-testid="export-backup-key-result"
                className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] p-3.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-list font-semibold text-[var(--eh-text)]">One-time backup key</span>
                  {exportFingerprint && <Badge tone="neutral">Fingerprint {exportFingerprint}</Badge>}
                </div>
                <p className="text-caption text-[var(--eh-text-muted)]">
                  Save this key in a password manager to decrypt `opensecond-workspace.oswt`. It is never stored and clears when closed.
                </p>
                <div className="flex items-center gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-2.5 py-2">
                  <code className="min-w-0 flex-1 overflow-x-auto font-mono text-caption text-[var(--eh-text)]">{exportKeyShown}</code>
                  <Button
                    size="sm"
                    variant="ghost"
                    iconLeft={<Icon name="copy" className="h-3.5 w-3.5" />}
                    onClick={() => copyToClipboard(exportKeyShown, "backup key", pushToast)}
                  >
                    Copy
                  </Button>
                </div>
              </div>
            )}
          </div>
        )}

        {mode === "restore" && (
          <div className="flex flex-col gap-3.5">
            <div className="flex flex-col gap-1.5">
              <label htmlFor="restore-oswt-input" className="text-caption font-medium text-[var(--eh-text-muted)]">
                Sealed workspace archive (.oswt)
              </label>
              <input
                id="restore-oswt-input"
                type="file"
                accept=".oswt,.bin,application/octet-stream"
                data-testid="restore-file-input"
                onChange={(e) => setSelectedFile(e.target.files?.[0] ?? null)}
                className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-2 text-caption text-[var(--eh-text)] file:mr-3 file:rounded-[var(--eh-radius-sm)] file:border-0 file:bg-[var(--eh-surface-raised)] file:px-2.5 file:py-1 file:text-caption file:font-medium file:text-[var(--eh-text)]"
              />
              {selectedFile && (
                <div className="text-micro text-[var(--eh-text-muted)]">
                  {selectedFile.name} · {formatBytes(selectedFile.size)}
                </div>
              )}
            </div>

            <Input
              label="Transfer AEAD key"
              type="password"
              autoComplete="off"
              placeholder="Base64url 32-byte key from backup export"
              hint="Write-only — cleared from memory the moment restore starts."
              value={restoreKeyInput}
              onChange={(e) => setRestoreKeyInput(e.target.value)}
              monospace
              data-testid="restore-transfer-key"
            />

            <Switch
              checked={restoreWithMachineKey}
              onCheckedChange={setRestoreWithMachineKey}
              label="Restore machine.key if present in archive"
              description="Keep off unless replacing the source server identity."
            />

            <div data-testid="restore-confirm-checkbox" className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] p-3">
              <Checkbox
                checked={confirmRestore}
                onCheckedChange={setConfirmRestore}
                label="Verify and atomically replace workspace data"
                description="Decrypts and checks SHA-256 and SQLite integrity before swapping. Any failure leaves current data intact."
              />
            </div>

            {restoreError && (
              <div
                role="alert"
                data-testid="restore-error"
                className="rounded-[var(--eh-radius-md)] border border-[var(--eh-danger)]/40 bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
              >
                {restoreError}
              </div>
            )}

            {restoreResult && (
              <ManifestCard
                manifest={restoreResult.manifest}
                machineKeyRestored={restoreResult.machineKeyRestored}
                restartRequired={restoreResult.restartRequired}
              />
            )}

            <div className="flex items-center justify-end gap-2 pt-1">
              <Button variant="secondary" size="sm" onClick={() => onOpenChange(false)}>
                Close
              </Button>
              <Button
                variant="primary"
                size="sm"
                data-testid="restore-submit-btn"
                loading={restoring}
                disabled={isPreview || !selectedFile || !restoreKeyInput.trim() || !confirmRestore}
                iconLeft={<Icon name="upload" className="h-3.5 w-3.5" />}
                onClick={() => {
                  handleRestore().catch(() => undefined);
                }}
              >
                Restore workspace
              </Button>
            </div>
          </div>
        )}
      </div>
    </Dialog>
  );
}
