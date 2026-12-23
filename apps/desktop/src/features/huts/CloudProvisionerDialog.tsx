import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  isTerminalProvisionStage,
  type ProvisionProgressEvent,
  type ProvisionProvider,
  type ProvisionProviderCatalog,
  type ProvisionProvidersResponse,
  type ProvisionRollbackOutcome,
  type ProvisionRunSnapshot,
  type ProvisionStage,
  type RenderProvisionResponse,
} from "@/api/types.ts";
import {
  Badge,
  Button,
  Dialog,
  Icon,
  Input,
  ProgressBar,
  SegmentedControl,
  Select,
  Switch,
  Textarea,
  cn,
  useToast,
} from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface CloudProvisionerDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  initialRunId?: string | null;
  onProvisioned?: () => void;
}

const PROVIDER_TABS = [
  { value: "hetzner" as const, label: "Hetzner Cloud" },
  { value: "digital_ocean" as const, label: "DigitalOcean" },
  { value: "generic_linux" as const, label: "Linux VPS" },
];

const STAGES: readonly { stage: ProvisionStage; label: string }[] = [
  { stage: "validating", label: "Validating" },
  { stage: "creating_server", label: "Creating server" },
  { stage: "waiting_for_ip", label: "Waiting for IP" },
  { stage: "bootstrapping", label: "Bootstrapping" },
  { stage: "waiting_for_health", label: "Waiting for health" },
  { stage: "ready", label: "Ready" },
];

const PREVIEW_CATALOG: ProvisionProvidersResponse = {
  openTcpPorts: [22, 80, 443],
  maxUserDataBytes: 32768,
  supportedSshKeyTypes: ["ssh-ed25519", "ssh-rsa", "ecdsa-sha2-nistp256"],
  providers: [
    {
      provider: "hetzner",
      displayName: "Hetzner Cloud",
      hasApi: true,
      tokenEnvVar: "HCLOUD_TOKEN",
      regions: [
        { id: "ash", name: "Ashburn, VA", available: true },
        { id: "fsn1", name: "Falkenstein, DE", available: true },
        { id: "nbg1", name: "Nuremberg, DE", available: true },
      ],
      sizes: [
        {
          id: "cpx21",
          name: "CPX21 (3 vCPU / 4 GiB AMD)",
          vcpus: 3,
          memoryMb: 4096,
          diskGb: 80,
          architecture: "x86_64",
          regions: ["ash", "fsn1", "nbg1"],
          available: true,
        },
        {
          id: "cax11",
          name: "CAX11 (2 vCPU / 4 GiB Arm64)",
          vcpus: 2,
          memoryMb: 4096,
          diskGb: 40,
          architecture: "arm64",
          regions: ["fsn1", "nbg1"],
          available: true,
        },
      ],
    },
    {
      provider: "digital_ocean",
      displayName: "DigitalOcean",
      hasApi: true,
      tokenEnvVar: "DO_API_TOKEN",
      regions: [
        { id: "nyc3", name: "New York 3", available: true },
        { id: "ams3", name: "Amsterdam 3", available: true },
      ],
      sizes: [
        {
          id: "s-2vcpu-4gb",
          name: "Basic 2 vCPU / 4 GiB (s-2vcpu-4gb)",
          vcpus: 2,
          memoryMb: 4096,
          diskGb: 80,
          architecture: "x86_64",
          regions: ["nyc3", "ams3"],
          available: true,
        },
      ],
    },
    {
      provider: "generic_linux",
      displayName: "Generic Linux",
      hasApi: false,
      regions: [],
      sizes: [],
    },
  ],
};

function formatRollback(rollback: ProvisionRollbackOutcome): string {
  switch (rollback.outcome) {
    case "not_needed":
      return "No server was created.";
    case "destroyed":
      return `Rolled back and destroyed server ${rollback.serverId}.`;
    case "kept_by_request":
      return `Server ${rollback.serverId} kept running (auto-delete disabled).`;
    case "destroy_failed":
      return `Rollback could not destroy server ${rollback.serverId}: ${rollback.error}`;
    case "create_outcome_unknown":
      return `Server creation outcome unknown; inspect tag opensecond-provisioner for ${rollback.name}.`;
  }
}

function formatEventLine(ev: ProvisionProgressEvent): string {
  switch (ev.event.kind) {
    case "entered":
      return `Entered ${ev.stage.replace(/_/g, " ")}`;
    case "waiting":
      return `Poll #${ev.event.attempt}: ${ev.event.observed}`;
    case "retrying_destroy":
      return `Retry destroy #${ev.event.attempt}: ${ev.event.error}`;
    case "failed":
      return `Failed in ${ev.event.failedStage.replace(/_/g, " ")}: ${ev.event.error} · ${formatRollback(ev.event.rollback)}`;
    case "destroyed":
      return `Server ${ev.event.serverId} destroyed`;
  }
}

function stageProgress(stage: ProvisionStage): number {
  const idx = STAGES.findIndex((s) => s.stage === stage);
  if (stage === "ready") return 100;
  if (idx < 0) return 0;
  return Math.round(((idx + 0.5) / STAGES.length) * 100);
}

function copyText(text: string, label: string, pushToast: ReturnType<typeof useToast>["pushToast"]) {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    navigator.clipboard.writeText(text).catch(() => undefined);
  }
  pushToast({ title: `Copied ${label}`, tone: "info" });
}

/** Lazy-loaded guided self-hosted cloud server provisioner (Hetzner, DigitalOcean, Linux VPS) with live SSE progress. */
export function CloudProvisionerDialog({ open, onOpenChange, initialRunId = null, onProvisioned }: CloudProvisionerDialogProps) {
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const { pushToast } = useToast();
  const isPreview = connectionMode === "preview";

  const [catalog, setCatalog] = useState<ProvisionProvidersResponse | null>(isPreview ? PREVIEW_CATALOG : null);
  const [runs, setRuns] = useState<ProvisionRunSnapshot[]>([]);
  const [view, setView] = useState<"new" | "runs" | "detail">("new");
  const [provider, setProvider] = useState<ProvisionProvider>("hetzner");

  // Ephemeral write-only secrets — wiped on submit, provider switch, close, and unmount.
  const [apiToken, setApiToken] = useState("");
  const [sshKeysText, setSshKeysText] = useState("");
  const [joinPrimaryCode, setJoinPrimaryCode] = useState("");
  const [destroyToken, setDestroyToken] = useState("");

  // Non-secret form options
  const [region, setRegion] = useState("");
  const [size, setSize] = useState("");
  const [hostname, setHostname] = useState("opensecond-1");
  const [opensecondVersion, setOpensecondVersion] = useState("");
  const [joinPrimary, setJoinPrimary] = useState(false);
  const [includeMachineKey, setIncludeMachineKey] = useState(false);
  const [enableEncryptedDataVolume, setEnableEncryptedDataVolume] = useState(true);
  const [enableBackups, setEnableBackups] = useState(false);
  const [autoDeleteOnFailure, setAutoDeleteOnFailure] = useState(true);

  const [rendered, setRendered] = useState<RenderProvisionResponse | null>(null);
  const [activeRun, setActiveRun] = useState<ProvisionRunSnapshot | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const sseAbortRef = useRef<AbortController | null>(null);
  const notifiedReadyRef = useRef<Set<string>>(new Set());

  const wipeSecrets = useCallback(() => {
    setApiToken("");
    setSshKeysText("");
    setJoinPrimaryCode("");
    setDestroyToken("");
  }, []);

  const followRunEvents = useCallback(
    (runId: string) => {
      const client = store.getState().getClient();
      if (!client || isPreview) return;
      sseAbortRef.current?.abort();
      const ctrl = new AbortController();
      sseAbortRef.current = ctrl;
      client
        .followProvisionRun(runId, {
          signal: ctrl.signal,
          onEvent: (ev) => {
            setActiveRun((prev) => {
              if (!prev || prev.id !== ev.runId) return prev;
              const prevEvents = prev.events ?? [];
              const exists = prevEvents.some((item) => item.sequence === ev.sequence);
              const events = exists ? prevEvents : [...prevEvents, ev];
              return {
                ...prev,
                stage: ev.stage,
                serverId: ev.serverId ?? prev.serverId,
                ipv4: ev.ipv4 ?? prev.ipv4,
                updatedAt: ev.timestamp,
                destroyed: prev.destroyed || ev.event.kind === "destroyed",
                error: ev.event.kind === "failed" ? ev.event.error : prev.error,
                rollback: ev.event.kind === "failed" ? ev.event.rollback : prev.rollback,
                events,
              };
            });
            if (ev.stage === "ready" && !notifiedReadyRef.current.has(ev.runId)) {
              notifiedReadyRef.current.add(ev.runId);
              onProvisioned?.();
            }
          },
          onError: (err) => {
            if (!ctrl.signal.aborted) {
              setError(err instanceof Error ? err.message : "Lost connection to provisioning progress stream.");
            }
          },
        })
        .catch(() => undefined);
    },
    [isPreview, onProvisioned, store],
  );

  useEffect(() => {
    if (!open) {
      sseAbortRef.current?.abort();
      sseAbortRef.current = null;
      wipeSecrets();
      setError(null);
      setRendered(null);
      return undefined;
    }

    const client = store.getState().getClient();
    if (!client || isPreview) {
      setCatalog(PREVIEW_CATALOG);
      setRuns([]);
      setView("new");
      return undefined;
    }

    let cancelled = false;
    setError(null);
    Promise.allSettled([client.getProvisionProviders(), client.listProvisionRuns()])
      .then(([provRes, runsRes]) => {
        if (cancelled) return;
        if (provRes.status === "fulfilled" && Array.isArray(provRes.value?.providers)) {
          setCatalog(provRes.value);
        } else if (provRes.status === "rejected") {
          setError(provRes.reason instanceof Error ? provRes.reason.message : "Could not load cloud provider catalog.");
        }
        if (runsRes.status === "fulfilled" && Array.isArray(runsRes.value?.runs)) {
          setRuns(runsRes.value.runs);
          if (initialRunId) {
            const match = runsRes.value.runs.find((r) => r.id === initialRunId);
            if (match) {
              setActiveRun(match);
              setView("detail");
              if (!isTerminalProvisionStage(match.stage)) {
                followRunEvents(match.id);
              }
              return;
            }
          }
        }
        if (initialRunId) {
          client
            .getProvisionRun(initialRunId)
            .then((snap) => {
              if (cancelled) return;
              setActiveRun(snap);
              setView("detail");
              if (!isTerminalProvisionStage(snap.stage)) {
                followRunEvents(snap.id);
              }
            })
            .catch(() => undefined);
        } else {
          setView("new");
        }
      })
      .catch(() => undefined);

    return () => {
      cancelled = true;
    };
  }, [open, initialRunId, isPreview, store, wipeSecrets, followRunEvents]);

  useEffect(() => {
    return () => {
      sseAbortRef.current?.abort();
      sseAbortRef.current = null;
    };
  }, []);

  const currentCatalog: ProvisionProviderCatalog | undefined = useMemo(
    () => catalog?.providers.find((p) => p.provider === provider),
    [catalog, provider],
  );

  const regionOptions = useMemo(
    () => (currentCatalog?.regions ?? []).filter((r) => r.available).map((r) => ({ value: r.id, label: `${r.name} (${r.id})` })),
    [currentCatalog],
  );

  const availableSizes = useMemo(
    () => (currentCatalog?.sizes ?? []).filter((s) => s.available && (!region || s.regions.includes(region))),
    [currentCatalog, region],
  );

  const sizeOptions = useMemo(
    () =>
      availableSizes.map((s) => ({
        value: s.id,
        label: `${s.name} · ${s.diskGb} GB · ${s.architecture}`,
      })),
    [availableSizes],
  );

  useEffect(() => {
    if (!currentCatalog?.hasApi) return;
    if (!regionOptions.some((r) => r.value === region)) {
      setRegion(regionOptions[0]?.value ?? "");
    }
  }, [currentCatalog, region, regionOptions]);

  useEffect(() => {
    if (!currentCatalog?.hasApi) return;
    if (!availableSizes.some((s) => s.id === size)) {
      setSize(availableSizes[0]?.id ?? "");
    }
  }, [availableSizes, currentCatalog, size]);

  const handleProviderChange = (next: ProvisionProvider) => {
    setProvider(next);
    wipeSecrets();
    setRendered(null);
    setError(null);
  };

  const parsedSshKeys = useMemo(
    () =>
      sshKeysText
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => line.length > 0),
    [sshKeysText],
  );

  const handleRender = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setError("Connect to a live server to render cloud-init or install commands.");
      return;
    }
    setBusy(true);
    setError(null);
    setRendered(null);
    try {
      const res = await client.renderProvisionTemplate({
        provider,
        ...(currentCatalog?.hasApi ? { region, size, hostname: hostname.trim() } : hostname.trim() ? { hostname: hostname.trim() } : {}),
        ...(parsedSshKeys.length > 0 ? { sshPublicKeys: parsedSshKeys } : {}),
        joinPrimary,
        ...(joinPrimaryCode.trim() && !joinPrimary ? { joinPrimaryCode: joinPrimaryCode.trim() } : {}),
        ...(joinPrimary ? { includeMachineKey } : {}),
        enableEncryptedDataVolume,
        enableBackups,
        ...(opensecondVersion.trim() ? { opensecondVersion: opensecondVersion.trim() } : {}),
      });
      setJoinPrimaryCode("");
      setRendered(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not render provisioning template.");
    } finally {
      setBusy(false);
    }
  };

  const handleStartRun = async () => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      setError("Connect to a live server to launch cloud provisioning.");
      return;
    }
    const token = apiToken.trim();
    const joinCode = joinPrimaryCode.trim();
    const keys = [...parsedSshKeys];
    if (!token || !region || !size || !hostname.trim() || keys.length === 0) return;

    // Clear write-only credentials immediately before awaiting network calls.
    setApiToken("");
    setSshKeysText("");
    setJoinPrimaryCode("");
    setBusy(true);
    setError(null);

    try {
      const snapshot = await client.startProvisionRun({
        provider,
        apiToken: token,
        region,
        size,
        hostname: hostname.trim(),
        sshPublicKeys: keys,
        joinPrimary,
        ...(joinCode && !joinPrimary ? { joinPrimaryCode: joinCode } : {}),
        ...(joinPrimary ? { includeMachineKey } : {}),
        enableEncryptedDataVolume,
        enableBackups,
        ...(opensecondVersion.trim() ? { opensecondVersion: opensecondVersion.trim() } : {}),
        autoDeleteOnFailure,
      });
      setActiveRun(snapshot);
      setRuns((prev) => [snapshot, ...prev.filter((r) => r.id !== snapshot.id)]);
      setView("detail");
      followRunEvents(snapshot.id);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not start provisioning run.");
    } finally {
      setBusy(false);
    }
  };

  const handleCancelOrDestroy = async (requireToken: boolean) => {
    const client = store.getState().getClient();
    if (!client || !activeRun) return;
    const token = destroyToken.trim();
    if (requireToken && !token) return;
    setDestroyToken("");
    setBusy(true);
    setError(null);
    try {
      const res = await client.destroyProvisionRun(activeRun.id, token ? { apiToken: token } : {});
      setActiveRun(res.run);
      setRuns((prev) => prev.map((r) => (r.id === res.run.id ? res.run : r)));
      pushToast({ title: res.canceled ? "Run cancelled & rolling back" : "Server destroyed", tone: "info" });
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not destroy server.");
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteRecord = async () => {
    const client = store.getState().getClient();
    if (!client || !activeRun) return;
    setBusy(true);
    setError(null);
    try {
      await client.deleteProvisionRun(activeRun.id);
      setRuns((prev) => prev.filter((r) => r.id !== activeRun.id));
      setActiveRun(null);
      setView("new");
      onProvisioned?.();
      pushToast({ title: "Provisioning record removed", tone: "info" });
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not remove provisioning record.");
    } finally {
      setBusy(false);
    }
  };

  const activeProviderDisplay = (p: ProvisionProvider) =>
    catalog?.providers.find((c) => c.provider === p)?.displayName ?? p.replace(/_/g, " ");

  const canDestroyWithToken = Boolean(
    activeRun &&
    !activeRun.destroyed &&
    activeRun.serverId &&
    (activeRun.stage === "ready" || activeRun.rollback?.outcome === "kept_by_request"),
  );
  const canDeleteRecord = Boolean(activeRun && isTerminalProvisionStage(activeRun.stage) && (activeRun.destroyed || !activeRun.serverId));

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      data-testid="cloud-provisioner-dialog"
      title="Set up a cloud server"
      description="Provision a hardened Hetzner Cloud or DigitalOcean server, or generate a one-line Linux VPS install command."
    >
      <div className="flex flex-col gap-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="inline-flex items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
            <Icon name="lock" className="h-3.5 w-3.5 shrink-0" />
            <span>Credentials are write-only — used for this request and never stored locally.</span>
          </div>
          {runs.length > 0 && (
            <SegmentedControl
              size="sm"
              aria-label="Provisioner view"
              value={view === "detail" ? "runs" : view}
              onChange={(next) => {
                setView(next);
                setError(null);
              }}
              options={[
                { value: "new", label: "New server" },
                { value: "runs", label: `Runs (${runs.length})` },
              ]}
            />
          )}
        </div>

        {isPreview && (
          <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2 text-caption text-[var(--eh-text-muted)]">
            <Icon name="info" className="h-3.5 w-3.5 shrink-0" />
            <span>Preview mode shows the provider catalog only. Connect to a live server to render templates or provision hosts.</span>
          </div>
        )}

        {error && (
          <div
            role="alert"
            data-testid="provision-error"
            className="rounded-[var(--eh-radius-md)] border border-[var(--eh-danger)]/40 bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
          >
            {error}
          </div>
        )}

        {view === "new" && (
          <div className="flex flex-col gap-3.5">
            <SegmentedControl
              options={PROVIDER_TABS}
              value={provider}
              onChange={handleProviderChange}
              size="sm"
              fullWidth
              aria-label="Cloud provider"
            />

            {currentCatalog?.hasApi ? (
              <>
                <Input
                  label={`API token${currentCatalog.tokenEnvVar ? ` (${currentCatalog.tokenEnvVar})` : ""}`}
                  type="password"
                  autoComplete="off"
                  placeholder="Write-only provider API token"
                  value={apiToken}
                  onChange={(e) => setApiToken(e.target.value)}
                  monospace
                  data-testid="provision-api-token"
                />

                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div data-testid="provision-region-select">
                    <Select label="Region" options={regionOptions} value={region} onChange={setRegion} />
                  </div>
                  <div data-testid="provision-size-select">
                    <Select label="Server size" options={sizeOptions} value={size} onChange={setSize} />
                  </div>
                </div>

                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <Input
                    label="Hostname"
                    value={hostname}
                    onChange={(e) => setHostname(e.target.value)}
                    placeholder="opensecond-1"
                    monospace
                    data-testid="provision-hostname-input"
                  />
                  <Input
                    label="Version (optional)"
                    value={opensecondVersion}
                    onChange={(e) => setOpensecondVersion(e.target.value)}
                    placeholder="latest"
                    monospace
                  />
                </div>

                <Textarea
                  label="SSH public keys"
                  rows={2}
                  placeholder="ssh-ed25519 AAAA... user@host"
                  hint={`One per line. Supported: ${(catalog?.supportedSshKeyTypes ?? ["ssh-ed25519"]).join(", ")}.`}
                  value={sshKeysText}
                  onChange={(e) => setSshKeysText(e.target.value)}
                  data-testid="provision-ssh-keys"
                />

                <div className="flex flex-col gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
                  <Switch
                    checked={joinPrimary}
                    onCheckedChange={setJoinPrimary}
                    label="Join & promote as Primary (--join-primary)"
                    description="Mint a single-use transfer code so the new server pulls and promotes this workspace."
                  />
                  {joinPrimary && (
                    <Switch
                      checked={includeMachineKey}
                      onCheckedChange={setIncludeMachineKey}
                      label="Include machine.key identity envelope"
                    />
                  )}
                  <Switch
                    checked={enableEncryptedDataVolume}
                    onCheckedChange={setEnableEncryptedDataVolume}
                    label="LUKS2 encrypted data volume"
                  />
                  <Switch checked={enableBackups} onCheckedChange={setEnableBackups} label="Enable automatic provider backups" />
                  <Switch
                    checked={autoDeleteOnFailure}
                    onCheckedChange={setAutoDeleteOnFailure}
                    label="Auto-delete server on failure"
                    description="Cleanly roll back and destroy the cloud server if bootstrapping or health checks fail."
                  />
                </div>

                <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
                  <Button
                    variant="secondary"
                    size="sm"
                    data-testid="provision-preview-btn"
                    loading={busy}
                    disabled={isPreview || !region || !size || !hostname.trim()}
                    onClick={() => {
                      handleRender().catch(() => undefined);
                    }}
                  >
                    Preview cloud-init
                  </Button>
                  <Button
                    variant="primary"
                    size="sm"
                    data-testid="provision-start-btn"
                    loading={busy}
                    disabled={isPreview || !apiToken.trim() || !region || !size || !hostname.trim() || parsedSshKeys.length === 0}
                    iconLeft={<Icon name="cloud" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleStartRun().catch(() => undefined);
                    }}
                  >
                    Provision server
                  </Button>
                </div>
              </>
            ) : (
              <>
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <Input
                    label="Hostname (optional)"
                    value={hostname}
                    onChange={(e) => setHostname(e.target.value)}
                    placeholder="vps.example.com"
                    monospace
                    data-testid="provision-linux-hostname"
                  />
                  <Input
                    label="Version (optional)"
                    value={opensecondVersion}
                    onChange={(e) => setOpensecondVersion(e.target.value)}
                    placeholder="latest"
                    monospace
                  />
                </div>
                <Textarea
                  label="SSH public keys (optional)"
                  rows={2}
                  placeholder="ssh-ed25519 AAAA... user@host"
                  value={sshKeysText}
                  onChange={(e) => setSshKeysText(e.target.value)}
                />
                <div className="flex flex-col gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3">
                  <Switch
                    checked={joinPrimary}
                    onCheckedChange={setJoinPrimary}
                    label="Join & promote as Primary (--join-primary)"
                    description="Embed a single-use transfer code in the one-line installer command."
                  />
                  {joinPrimary && (
                    <Switch
                      checked={includeMachineKey}
                      onCheckedChange={setIncludeMachineKey}
                      label="Include machine.key identity envelope"
                    />
                  )}
                </div>
                <div className="flex justify-end gap-2 pt-1">
                  <Button
                    variant="primary"
                    size="sm"
                    data-testid="provision-linux-render-btn"
                    loading={busy}
                    disabled={isPreview}
                    iconLeft={<Icon name="terminal" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleRender().catch(() => undefined);
                    }}
                  >
                    Generate install command
                  </Button>
                </div>
              </>
            )}

            {rendered && (
              <div
                data-testid="provision-rendered-output"
                className="flex flex-col gap-2.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-bg)] p-3.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-list font-semibold text-[var(--eh-text)]">Rendered setup</span>
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Badge tone="neutral">Ports {rendered.openTcpPorts.join(", ")}</Badge>
                    {rendered.cloudInitBytes !== undefined && rendered.cloudInitBytes !== null && (
                      <Badge tone="neutral">
                        {rendered.cloudInitBytes} / {catalog?.maxUserDataBytes ?? 32768} B
                      </Badge>
                    )}
                  </div>
                </div>

                {rendered.joinTransfer && (
                  <div className="text-caption text-[var(--eh-text-muted)]">
                    Join transfer minted · fingerprint{" "}
                    <span className="font-mono text-[var(--eh-text)]">{rendered.joinTransfer.fingerprint}</span> · expires{" "}
                    {new Date(rendered.joinTransfer.expiresAt).toLocaleString()}
                  </div>
                )}

                {rendered.installCommand && (
                  <div
                    data-testid="provision-install-command"
                    className="flex items-center gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-2.5 py-2"
                  >
                    <code className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap font-mono text-caption text-[var(--eh-text)]">
                      {rendered.installCommand}
                    </code>
                    <Button
                      size="sm"
                      variant="ghost"
                      iconLeft={<Icon name="copy" className="h-3.5 w-3.5" />}
                      onClick={() => copyText(rendered.installCommand ?? "", "install command", pushToast)}
                    >
                      Copy
                    </Button>
                  </div>
                )}

                {rendered.cloudInit && (
                  <div className="flex flex-col gap-1.5">
                    <div className="flex items-center justify-between">
                      <span className="text-caption font-medium text-[var(--eh-text-muted)]">cloud-init user data</span>
                      <Button
                        size="sm"
                        variant="ghost"
                        iconLeft={<Icon name="copy" className="h-3.5 w-3.5" />}
                        onClick={() => copyText(rendered.cloudInit ?? "", "cloud-init YAML", pushToast)}
                      >
                        Copy YAML
                      </Button>
                    </div>
                    <pre className="max-h-40 overflow-auto rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-2.5 font-mono text-micro text-[var(--eh-text)]">
                      {rendered.cloudInit}
                    </pre>
                  </div>
                )}
              </div>
            )}
          </div>
        )}

        {view === "runs" && (
          <div className="flex flex-col gap-2">
            {runs.map((run) => (
              <button
                key={run.id}
                type="button"
                onClick={() => {
                  setActiveRun(run);
                  setView("detail");
                  if (!isTerminalProvisionStage(run.stage)) {
                    followRunEvents(run.id);
                  }
                }}
                className="flex w-full items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2.5 text-left transition-colors hover:bg-[var(--eh-hover)]"
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-2">
                    <span className="truncate font-mono text-list font-medium text-[var(--eh-text)]">{run.spec.hostname}</span>
                    <Badge tone={run.stage === "ready" ? "success" : run.stage === "failed" ? "danger" : "neutral"} dot>
                      {run.destroyed ? "destroyed" : run.stage.replace(/_/g, " ")}
                    </Badge>
                  </div>
                  <div className="text-caption text-[var(--eh-text-muted)]">
                    {activeProviderDisplay(run.spec.provider)} · {run.spec.region} · {run.spec.size}
                    {run.ipv4 ? ` · ${run.ipv4}` : ""}
                  </div>
                </div>
                <Icon name="chevron-right" className="h-4 w-4 shrink-0 text-[var(--eh-text-faint)]" />
              </button>
            ))}
          </div>
        )}

        {view === "detail" && activeRun && (
          <div data-testid="provision-progress" className="flex flex-col gap-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-mono text-list font-semibold text-[var(--eh-text)]">{activeRun.spec.hostname}</span>
                <Badge tone={activeRun.stage === "ready" ? "success" : activeRun.stage === "failed" ? "danger" : "neutral"} dot>
                  {activeRun.destroyed ? "destroyed" : activeRun.stage.replace(/_/g, " ")}
                </Badge>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <Badge tone="neutral">{activeProviderDisplay(activeRun.spec.provider)}</Badge>
                <Badge tone="neutral">{activeRun.spec.region}</Badge>
                <Badge tone="neutral">{activeRun.spec.size}</Badge>
              </div>
            </div>

            <ProgressBar
              value={activeRun.stage === "failed" ? 100 : stageProgress(activeRun.stage)}
              indeterminate={!isTerminalProvisionStage(activeRun.stage)}
              tone={activeRun.stage === "ready" ? "success" : activeRun.stage === "failed" ? "danger" : "accent"}
              label={`Run ${activeRun.id}`}
            />

            <div className="grid grid-cols-2 gap-1.5 sm:grid-cols-3">
              {STAGES.map((item, idx) => {
                const curIdx = STAGES.findIndex((s) => s.stage === activeRun.stage);
                const done = activeRun.stage === "ready" || (curIdx >= 0 && idx < curIdx);
                const current = activeRun.stage === item.stage && activeRun.stage !== "ready";
                return (
                  <div
                    key={item.stage}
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
                      className={cn("h-3.5 w-3.5 shrink-0", current && "animate-spin")}
                    />
                    <span className="truncate">{item.label}</span>
                  </div>
                );
              })}
            </div>

            {(activeRun.serverId || activeRun.ipv4 || activeRun.joinTransfer) && (
              <div className="flex flex-wrap items-center gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2 text-caption">
                {activeRun.serverId && (
                  <span>
                    Server ID: <code className="font-mono text-[var(--eh-text)]">{activeRun.serverId}</code>
                  </span>
                )}
                {activeRun.ipv4 && (
                  <span className="inline-flex items-center gap-1">
                    IPv4: <code className="font-mono text-[var(--eh-text)]">{activeRun.ipv4}</code>
                    <Button
                      size="sm"
                      variant="ghost"
                      iconLeft={<Icon name="copy" className="h-3 w-3" />}
                      onClick={() => copyText(activeRun.ipv4 ?? "", "IPv4 address", pushToast)}
                    >
                      Copy
                    </Button>
                  </span>
                )}
                {activeRun.joinTransfer && (
                  <span>
                    Join fingerprint: <code className="font-mono text-[var(--eh-text)]">{activeRun.joinTransfer.fingerprint}</code>
                  </span>
                )}
              </div>
            )}

            {activeRun.error && (
              <div
                role="alert"
                data-testid="provision-run-error"
                className="rounded-[var(--eh-radius-md)] border border-[var(--eh-danger)]/40 bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]"
              >
                {activeRun.error}
              </div>
            )}

            {activeRun.rollback && (
              <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3 py-2 text-caption text-[var(--eh-text)]">
                {formatRollback(activeRun.rollback)}
              </div>
            )}

            {(activeRun.events ?? []).length > 0 && (
              <div
                data-testid="provision-event-feed"
                className="max-h-36 overflow-y-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-2.5 font-mono text-micro text-[var(--eh-text-muted)]"
              >
                {(activeRun.events ?? []).map((ev) => (
                  <div key={ev.sequence} className="py-0.5">
                    [{ev.stage}] {formatEventLine(ev)}
                  </div>
                ))}
              </div>
            )}

            <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
              <div className="flex flex-wrap items-center gap-2">
                {!isTerminalProvisionStage(activeRun.stage) && (
                  <Button
                    variant="danger"
                    size="sm"
                    data-testid="provision-cancel-btn"
                    loading={busy}
                    onClick={() => {
                      handleCancelOrDestroy(false).catch(() => undefined);
                    }}
                  >
                    Cancel &amp; rollback
                  </Button>
                )}

                {canDestroyWithToken && (
                  <div className="flex flex-wrap items-center gap-2">
                    <Input
                      type="password"
                      autoComplete="off"
                      inputSize="sm"
                      placeholder="API token to destroy"
                      aria-label="Provider API token to destroy server"
                      value={destroyToken}
                      onChange={(e) => setDestroyToken(e.target.value)}
                      className="w-48"
                      monospace
                    />
                    <Button
                      variant="danger"
                      size="sm"
                      data-testid="provision-destroy-btn"
                      loading={busy}
                      disabled={!destroyToken.trim()}
                      iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                      onClick={() => {
                        handleCancelOrDestroy(true).catch(() => undefined);
                      }}
                    >
                      Destroy server
                    </Button>
                  </div>
                )}

                {canDeleteRecord && (
                  <Button
                    variant="secondary"
                    size="sm"
                    data-testid="provision-delete-btn"
                    loading={busy}
                    iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleDeleteRecord().catch(() => undefined);
                    }}
                  >
                    Remove record
                  </Button>
                )}
              </div>

              <Button variant="primary" size="sm" onClick={() => onOpenChange(false)}>
                Close
              </Button>
            </div>
          </div>
        )}
      </div>
    </Dialog>
  );
}
