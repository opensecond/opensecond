import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from "react";
import type { AuthDevice, Machine, PairingCode, RunnerRow } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, EmptyState, Switch, useToast, Icon } from "@/design-system/index.ts";
import { AccountSignInPanel } from "@/features/account/AccountSignInPanel.tsx";
import { AddHutDialog } from "@/features/huts/AddHutDialog.tsx";
import { PREVIEW_AUTH_DEVICES, PREVIEW_MACHINES, PREVIEW_RUNNERS } from "@/features/phase4PreviewData.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { HutStatusSnapshot } from "@/shared/ipc.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { isSingleLocalDevice, resolveMachineRole } from "./hutRole.ts";
import { QrMatrixSvg } from "./QrMatrixSvg.tsx";

const LazyMoveServerDialog = lazy(() => import("@/features/huts/MoveServerDialog.tsx").then((m) => ({ default: m.MoveServerDialog })));
const LazyCloudProvisionerDialog = lazy(() =>
  import("@/features/huts/CloudProvisionerDialog.tsx").then((m) => ({ default: m.CloudProvisionerDialog })),
);

export interface SettingsDevicesPaneProps {
  onStartHut: () => Promise<HutStatusSnapshot>;
  onStopHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
}

/** Settings pane: Paired Devices, Mobile/Desktop QR Pairing Generator, Server Failover, and Local Hut Sidecar controls + logs. */
export function SettingsDevicesPane({ onStartHut, onStopHut, onMintLocalPairCode }: SettingsDevicesPaneProps) {
  const store = useWorkspaceStoreApi();
  const bridge = useMemo(() => getDesktopBridge(), []);
  const { pushToast } = useToast();

  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const primaryUrl = useWorkspace((s) => s.primaryUrl);
  const fallbackUrl = useWorkspace((s) => s.fallbackUrl);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const failover = useWorkspace((s) => s.failover);
  const hutStatus = useWorkspace((s) => s.hutStatus);

  const devices: readonly AuthDevice[] =
    state?.auth?.devices && state.auth.devices.length > 0 ? state.auth.devices : connectionMode === "preview" ? PREVIEW_AUTH_DEVICES : [];

  const [pairing, setPairing] = useState<PairingCode | null>(null);
  const [mintingPair, setMintingPair] = useState(false);
  const [pairError, setPairError] = useState<string | null>(null);
  const [logs, setLogs] = useState<string>("");
  const [loadingLogs, setLoadingLogs] = useState(false);
  const [hutBusy, setHutBusy] = useState(false);
  const [tryingPrimary, setTryingPrimary] = useState(false);
  const [runners, setRunners] = useState<readonly RunnerRow[]>(() => (connectionMode === "preview" ? PREVIEW_RUNNERS : []));
  const [machines, setMachines] = useState<readonly Machine[]>(() => (connectionMode === "preview" ? PREVIEW_MACHINES.machines : []));
  const [addRunnerOpen, setAddRunnerOpen] = useState(false);
  const [moveServerOpen, setMoveServerOpen] = useState(false);
  const [provisionOpen, setProvisionOpen] = useState(false);

  const loadRoleTelemetry = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setRunners(connectionMode === "preview" ? PREVIEW_RUNNERS : []);
      setMachines(connectionMode === "preview" ? PREVIEW_MACHINES.machines : []);
      return;
    }
    const [runnersRes, machinesRes] = await Promise.allSettled([client.listRunners(), client.listMachines(undefined, { history: false })]);
    if (runnersRes.status === "fulfilled") {
      setRunners(runnersRes.value.runners ?? []);
    }
    if (machinesRes.status === "fulfilled") {
      setMachines(machinesRes.value.machines ?? []);
    }
  }, [connectionMode, store]);

  useEffect(() => {
    loadRoleTelemetry().catch(() => undefined);
  }, [loadRoleTelemetry]);

  const role = useMemo(
    () =>
      resolveMachineRole({
        connectionMode,
        activeUrl,
        primaryUrl,
        hutStatus,
        runners,
        machines,
      }),
    [activeUrl, connectionMode, hutStatus, machines, primaryUrl, runners],
  );

  const singleLocalDevice = useMemo(
    () =>
      isSingleLocalDevice({
        connectionMode,
        activeUrl,
        primaryUrl,
        fallbackUrl,
        hutStatus,
        runners,
        machines,
      }),
    [activeUrl, connectionMode, fallbackUrl, hutStatus, machines, primaryUrl, runners],
  );

  const refreshLogs = useCallback(async () => {
    setLoadingLogs(true);
    try {
      const content = await bridge.hut.readLogs(200);
      setLogs(content);
    } finally {
      setLoadingLogs(false);
    }
  }, [bridge]);

  useEffect(() => {
    refreshLogs().catch(() => undefined);
  }, [refreshLogs]);

  /** A real code or a real error: a made-up code would only fail later on the other device. */
  const handleMintPairCode = async () => {
    setMintingPair(true);
    setPairError(null);
    try {
      const client = store.getState().getClient();
      if (client && connectionMode !== "preview") {
        const res = await client.mintPairingCode();
        setPairing(res);
      } else {
        const localCode = await onMintLocalPairCode();
        setPairing({
          ok: true,
          code: localCode,
          expires: new Date(Date.now() + 10 * 60_000).toISOString(),
          link: `opensecond://connect?code=${encodeURIComponent(localCode)}&server=${encodeURIComponent(activeUrl ?? "http://127.0.0.1:18990")}`,
        });
      }
    } catch (err) {
      setPairing(null);
      setPairError(err instanceof Error && err.message ? err.message : "Could not make a pairing code.");
    } finally {
      setMintingPair(false);
    }
  };

  const handleRevokeDevice = async (deviceId: number) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      pushToast({ title: `Signed out device #${deviceId} (preview)`, tone: "info" });
      return;
    }
    await client.applySettings({ authRevoke: deviceId });
    await store.getState().refreshRoomState();
    pushToast({ title: "Device signed out", tone: "success" });
  };

  const handleSetKeepLit = async (patch: { whenClosed?: boolean; atLogin?: boolean }) => {
    const cur = hutStatus?.keep ?? { whenClosed: false, atLogin: false };
    const nextStatus = await bridge.hut.setKeepLit({
      whenClosed: patch.whenClosed ?? cur.whenClosed,
      atLogin: patch.atLogin ?? cur.atLogin,
    });
    store.getState().setHutStatus(nextStatus);
  };

  const copyText = (value: string, label: string) => {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(value).catch(() => undefined);
    }
    pushToast({ title: `Copied ${label}`, tone: "info" });
  };

  const qrPayload = pairing?.link ?? pairing?.code ?? "";

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-devices">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h2 className="text-chat font-semibold text-[var(--eh-text)]">Devices</h2>
          <p className="text-caption text-[var(--eh-text-muted)]">
            Check this computer&apos;s status, pair companion devices, add extra computers, and manage your local background service.
          </p>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-2">
          {/* Always here, even with only this computer: the way to open another Home without a shortcut. */}
          <Button
            size="sm"
            variant="secondary"
            data-testid="settings-switch-hut"
            onClick={() => store.getState().navigate({ kind: "connect" })}
          >
            Switch Device
          </Button>
          <Button
            size="sm"
            variant="secondary"
            iconLeft={<Icon name="laptop" className="h-3.5 w-3.5" />}
            onClick={() => store.getState().navigate({ kind: "machines" })}
          >
            All devices
          </Button>
        </div>
      </div>

      {/* This Device */}
      <Card data-testid="machine-role-card" elevated>
        <CardBody className="flex flex-col gap-3.5 py-4">
          <div className="flex flex-wrap items-start justify-between gap-2">
            <div className="flex flex-col gap-1">
              <div className="text-micro font-semibold uppercase tracking-wider text-[var(--eh-text-faint)]">This device</div>
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-body font-semibold text-[var(--eh-text)]">{role.headline}</span>
                <Badge data-testid="machine-role-badge" tone={role.tone} dot>
                  {role.badge}
                </Badge>
              </div>
            </div>
            {!singleLocalDevice && (
              <span className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2.5 py-1 font-mono text-caption text-[var(--eh-text-muted)]">
                {role.endpointDisplay}
              </span>
            )}
          </div>

          <p className="text-caption leading-relaxed text-[var(--eh-text-muted)]">{role.description}</p>

          <div
            data-testid="pair-runner-guidance"
            className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3.5 py-3"
          >
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
                <span>Add another computer</span>
                {runners.length > 0 && (
                  <Badge tone="neutral">
                    {runners.length} {runners.length === 1 ? "device" : "devices"} paired
                  </Badge>
                )}
              </div>
              <div className="mt-0.5 text-caption text-[var(--eh-text-muted)]">
                Sign in to your account on it to join this Home, or add one with a code.
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <Button
                size="sm"
                variant="primary"
                data-testid="settings-pair-runner-btn"
                iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
                onClick={() => setAddRunnerOpen(true)}
              >
                Add device
              </Button>
            </div>
          </div>
        </CardBody>
      </Card>

      {/* Server Migration & Cloud Hosting */}
      <Card data-testid="settings-migration-provisioning-card">
        <CardBody className="flex flex-col gap-3 py-3.5">
          <div>
            <div className="text-list font-semibold text-[var(--eh-text)]">Server Migration &amp; Cloud Hosting</div>
            <div className="text-caption text-[var(--eh-text-muted)]">
              Move this workspace to another server with encrypted export/restore and primary promotion, or deploy a self-hosted cloud
              server.
            </div>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3.5 py-3">
            <div className="min-w-0 flex-1">
              <div className="text-list font-medium text-[var(--eh-text)]">Move Server / Primary Promotion</div>
              <div className="text-caption text-[var(--eh-text-muted)]">
                Mint a single-use transfer code, download an encrypted archive, or promote this server with --join-primary.
              </div>
            </div>
            <Button
              size="sm"
              variant="secondary"
              data-testid="settings-move-server-btn"
              iconLeft={<Icon name="arrow-left-right" className="h-3.5 w-3.5" />}
              onClick={() => setMoveServerOpen(true)}
            >
              Move server
            </Button>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3.5 py-3">
            <div className="min-w-0 flex-1">
              <div className="text-list font-medium text-[var(--eh-text)]">Set Up Cloud Server</div>
              <div className="text-caption text-[var(--eh-text-muted)]">
                Provision Hetzner Cloud or DigitalOcean with live progress, or generate a one-line Linux VPS install command.
              </div>
            </div>
            <Button
              size="sm"
              variant="secondary"
              data-testid="settings-provision-cloud-btn"
              iconLeft={<Icon name="cloud" className="h-3.5 w-3.5" />}
              onClick={() => setProvisionOpen(true)}
            >
              Set up cloud server
            </Button>
          </div>
        </CardBody>
      </Card>

      {/* The account's Home and the Devices that joined it */}
      <AccountSignInPanel variant="devices" />

      {/* Pairing Code & QR */}
      <Card>
        <CardBody className="flex flex-col gap-3.5 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="text-list font-semibold text-[var(--eh-text)]">Pair a companion device</div>
              <div className="text-caption text-[var(--eh-text-muted)]">
                One-time code valid for 10 minutes over encrypted session pairing for phones or companion laptops.
              </div>
            </div>
            <Button
              size="sm"
              variant="primary"
              loading={mintingPair}
              iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
              onClick={() => {
                handleMintPairCode().catch(() => undefined);
              }}
            >
              Generate pairing code
            </Button>
          </div>

          {pairError && (
            <div
              role="alert"
              data-testid="pairing-code-error"
              className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-danger)]/40 bg-[var(--eh-danger-soft)] px-3.5 py-2.5 text-caption text-[var(--eh-danger-text)]"
            >
              <span>Couldn&apos;t make a pairing code: {pairError}</span>
              <Button
                size="sm"
                variant="secondary"
                data-testid="pairing-code-retry"
                loading={mintingPair}
                onClick={() => {
                  handleMintPairCode().catch(() => undefined);
                }}
              >
                Retry
              </Button>
            </div>
          )}

          {pairing && (
            <div className="flex flex-wrap items-center gap-4 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3.5">
              <QrMatrixSvg value={qrPayload} sizePx={128} label="Device pairing QR" />
              <div className="flex min-w-0 flex-1 flex-col gap-2">
                <div className="flex flex-wrap items-center gap-2">
                  <span
                    data-testid="pairing-code-value"
                    className="font-mono text-section-title font-semibold tracking-widest text-[var(--eh-text)]"
                  >
                    {pairing.code}
                  </span>
                  <Button
                    size="sm"
                    variant="ghost"
                    iconLeft={<Icon name="copy" className="h-3.5 w-3.5" />}
                    onClick={() => copyText(pairing.code, "pairing code")}
                  >
                    Copy code
                  </Button>
                </div>
                {pairing.link && <div className="truncate font-mono text-caption text-[var(--eh-text-muted)]">{pairing.link}</div>}
                <div className="text-caption text-[var(--eh-text-faint)]">
                  Expires {new Date(pairing.expires).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}
                </div>
              </div>
            </div>
          )}
        </CardBody>
      </Card>

      {/* Paired Devices */}
      <Card>
        <CardBody className="flex flex-col gap-2.5 py-3.5">
          <div className="text-list font-semibold text-[var(--eh-text)]">Signed-in devices ({devices.length})</div>
          {devices.length === 0 ? (
            <EmptyState title="No paired devices yet" description="Generate a pairing code above to link a laptop or phone." />
          ) : (
            <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
              {devices.map((dev) => {
                const isMobile = /phone|ios|android|ipad/i.test(`${dev.name ?? ""} ${dev.model ?? ""}`);
                const seenIso = dev.lastSeen ?? dev.seen ?? dev.created;
                return (
                  <div key={dev.id} className="flex items-center justify-between gap-3 py-2.5 first:pt-1 last:pb-1">
                    <div className="flex min-w-0 items-center gap-2.5">
                      {isMobile ? (
                        <Icon name="smartphone" className="h-4 w-4 shrink-0 text-[var(--eh-text)]" />
                      ) : (
                        <Icon name="laptop" className="h-4 w-4 shrink-0 text-[var(--eh-info)]" />
                      )}
                      <div className="min-w-0">
                        <div className="truncate text-list font-medium text-[var(--eh-text)]">{dev.name ?? `Device #${dev.id}`}</div>
                        <div className="truncate text-caption text-[var(--eh-text-muted)]">
                          {dev.model ?? "Desktop / Web"} {seenIso ? `· Last seen ${new Date(seenIso).toLocaleDateString()}` : ""}
                        </div>
                      </div>
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      iconLeft={<Icon name="log-out" className="h-3.5 w-3.5" />}
                      onClick={() => {
                        handleRevokeDevice(dev.id).catch(() => undefined);
                      }}
                    >
                      Sign out
                    </Button>
                  </div>
                );
              })}
            </div>
          )}
        </CardBody>
      </Card>

      {/* Multi-device Connections & Failover */}
      {!singleLocalDevice && (
        <Card>
          <CardBody className="flex flex-col gap-3 py-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <div className="text-list font-semibold text-[var(--eh-text)]">Device Connections &amp; Failover</div>
                <div className="text-caption text-[var(--eh-text-muted)]">
                  Active endpoint: <span className="font-mono text-[var(--eh-text)]">{activeUrl ?? primaryUrl ?? "Preview sandbox"}</span>
                </div>
              </div>
              {fallbackUrl && (
                <Button
                  size="sm"
                  variant="secondary"
                  loading={tryingPrimary}
                  onClick={() => {
                    setTryingPrimary(true);
                    store
                      .getState()
                      .tryPrimary()
                      .finally(() => setTryingPrimary(false))
                      .catch(() => undefined);
                  }}
                >
                  Try primary
                </Button>
              )}
            </div>
            <div className="grid grid-cols-1 gap-2 text-caption sm:grid-cols-2">
              <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-2.5">
                <div className="text-micro uppercase tracking-wide text-[var(--eh-text-faint)]">Primary</div>
                <div className="truncate font-mono text-[var(--eh-text)]">{primaryUrl ?? "http://127.0.0.1:18990"}</div>
              </div>
              <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-2.5">
                <div className="text-micro uppercase tracking-wide text-[var(--eh-text-faint)]">Fallback</div>
                <div className="truncate font-mono text-[var(--eh-text)]">
                  {fallbackUrl ?? "None configured"} {failover?.role === "fallback" ? "(Active)" : ""}
                </div>
              </div>
            </div>
          </CardBody>
        </Card>
      )}

      {/* Local Background Service & Logs */}
      <Card>
        <CardBody className="flex flex-col gap-3.5 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Icon name="terminal" className="h-4 w-4 text-[var(--eh-text)]" />
              <div>
                <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
                  <span>Local Background Service</span>
                  <Badge tone={hutStatus?.running ? "success" : hutStatus?.available ? "warn" : "neutral"} dot>
                    {hutStatus?.running ? "Running" : hutStatus?.available ? "Stopped" : "External / Unavailable"}
                  </Badge>
                </div>
                <div className="font-mono text-caption text-[var(--eh-text-muted)]">
                  {hutStatus?.logPath ?? "~/.local/state/opensecond/hut.log"}
                </div>
              </div>
            </div>

            <div className="flex items-center gap-2">
              {hutStatus?.running ? (
                <Button
                  size="sm"
                  variant="danger"
                  loading={hutBusy}
                  iconLeft={<Icon name="square" className="h-3 w-3" />}
                  onClick={() => {
                    setHutBusy(true);
                    onStopHut()
                      .then(() => refreshLogs())
                      .finally(() => setHutBusy(false))
                      .catch(() => undefined);
                  }}
                >
                  Stop service
                </Button>
              ) : (
                <Button
                  size="sm"
                  variant="secondary"
                  loading={hutBusy}
                  iconLeft={<Icon name="play" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    setHutBusy(true);
                    onStartHut()
                      .then(() => refreshLogs())
                      .finally(() => setHutBusy(false))
                      .catch(() => undefined);
                  }}
                >
                  Start service
                </Button>
              )}
            </div>
          </div>

          <div className="flex flex-col gap-2.5 border-t border-[var(--eh-border-subtle)] pt-3">
            <Switch
              checked={hutStatus?.keep.whenClosed ?? false}
              onCheckedChange={(checked) => {
                handleSetKeepLit({ whenClosed: checked }).catch(() => undefined);
              }}
              label="Keep service running when window closes"
              description="Leave your local service active in the background after closing the desktop window."
            />
            <Switch
              checked={hutStatus?.keep.atLogin ?? false}
              onCheckedChange={(checked) => {
                handleSetKeepLit({ atLogin: checked }).catch(() => undefined);
              }}
              label="Start automatically at login"
              description="Register OS background agent so tasks and watches stay responsive on startup."
            />
          </div>

          <div className="flex flex-col gap-2 border-t border-[var(--eh-border-subtle)] pt-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-caption font-medium text-[var(--eh-text-muted)]">Recent Service Logs</span>
              <div className="flex items-center gap-1.5">
                <Button
                  size="sm"
                  variant="ghost"
                  iconLeft={<Icon name="copy" className="h-3.5 w-3.5" />}
                  onClick={() => copyText(logs, "service logs")}
                >
                  Copy
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  loading={loadingLogs}
                  iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    refreshLogs().catch(() => undefined);
                  }}
                >
                  Refresh
                </Button>
              </div>
            </div>
            <pre
              data-testid="hut-logs-viewer"
              className="max-h-[180px] overflow-auto rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-3 font-mono text-caption leading-relaxed text-[var(--eh-text)]"
            >
              {logs || "No log output captured yet."}
            </pre>
          </div>
        </CardBody>
      </Card>

      <AddHutDialog
        open={addRunnerOpen}
        onOpenChange={setAddRunnerOpen}
        onJoined={() => {
          loadRoleTelemetry().catch(() => undefined);
        }}
      />
      {moveServerOpen && (
        <Suspense fallback={null}>
          <LazyMoveServerDialog
            open={moveServerOpen}
            onOpenChange={setMoveServerOpen}
            onCompleted={() => {
              loadRoleTelemetry().catch(() => undefined);
              store
                .getState()
                .refreshRoomState()
                .catch(() => undefined);
            }}
          />
        </Suspense>
      )}
      {provisionOpen && (
        <Suspense fallback={null}>
          <LazyCloudProvisionerDialog
            open={provisionOpen}
            onOpenChange={setProvisionOpen}
            onProvisioned={() => {
              loadRoleTelemetry().catch(() => undefined);
              store
                .getState()
                .refreshRoomState()
                .catch(() => undefined);
            }}
          />
        </Suspense>
      )}
    </div>
  );
}
