import { Suspense, lazy, useCallback, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import type { CloudVmSnapshot, MacStatus, MachinesPage, ProvisionRunSnapshot, RunnerRow } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, EmptyState, Icon, cn } from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { PREVIEW_MACHINES, PREVIEW_RUNNERS } from "@/features/phase4PreviewData.ts";
import { isSingleLocalDevice, resolveHomeDeviceId, resolveMachineRole } from "@/features/settings/hutRole.ts";
import { isCloudVmPluginEnabled } from "@/plugins/cloudVm/index.ts";
import { getDesktopKernel, getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AddHutDialog } from "./AddHutDialog.tsx";
import { HutCard } from "./HutCard.tsx";

const LazyMoveServerDialog = lazy(() => import("./MoveServerDialog.tsx").then((m) => ({ default: m.MoveServerDialog })));
const LazyCloudProvisionerDialog = lazy(() => import("./CloudProvisionerDialog.tsx").then((m) => ({ default: m.CloudProvisionerDialog })));
const LazyCloudVmCard = lazy(() => import("@opensecond/ext-cloud-vm/desktop").then((m) => ({ default: m.CloudVmCard })));
const LazyLiveScreenModal = lazy(() => import("@opensecond/ext-cloud-vm/desktop").then((m) => ({ default: m.LiveScreenModal })));

/** Compute plane (Machines): this computer's role, paired hosts, hardware telemetry, and runner pairing. */
/** `embedded`: inside Settings › Devices & servers, which draws its own page and title. */
export function HutsPage({ embedded = false }: { embedded?: boolean } = {}) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const primaryUrl = useWorkspace((s) => s.primaryUrl);
  const fallbackUrl = useWorkspace((s) => s.fallbackUrl);
  const hutStatus = useWorkspace((s) => s.hutStatus);
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const cloudVmEnabled = useMemo(() => {
    void kernelVersion;
    return getDesktopKernel() === null || isCloudVmPluginEnabled();
  }, [kernelVersion]);

  const [page, setPage] = useState<MachinesPage | null>(() => (connectionMode === "preview" ? PREVIEW_MACHINES : null));
  const [runners, setRunners] = useState<readonly RunnerRow[]>(() => (connectionMode === "preview" ? PREVIEW_RUNNERS : []));
  const [macStatus, setMacStatus] = useState<MacStatus | null>(() =>
    connectionMode === "preview" ? { online: true, locked: false, idle: 12 } : null,
  );
  const [provisionRuns, setProvisionRuns] = useState<readonly ProvisionRunSnapshot[]>([]);
  const [cloudVms, setCloudVms] = useState<readonly CloudVmSnapshot[]>([]);
  const [cloudVmBusyId, setCloudVmBusyId] = useState<string | null>(null);
  const [liveScreenVm, setLiveScreenVm] = useState<CloudVmSnapshot | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [addOpen, setAddOpen] = useState(false);
  const [moveOpen, setMoveOpen] = useState(false);
  const [provisionOpen, setProvisionOpen] = useState(false);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);

  const loadMachines = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setPage(connectionMode === "preview" ? PREVIEW_MACHINES : null);
      setRunners(connectionMode === "preview" ? PREVIEW_RUNNERS : []);
      setMacStatus(connectionMode === "preview" ? { online: true, locked: false, idle: 12 } : null);
      setProvisionRuns([]);
      setCloudVms([]);
      setProblem(null);
      return;
    }
    const [machinesRes, runnersRes, macRes, runsRes, cloudVmsRes] = await Promise.allSettled([
      client.listMachines(undefined, { history: true }),
      client.listRunners(),
      client.getMacStatus(),
      client.listProvisionRuns(),
      cloudVmEnabled ? client.listCloudVms() : Promise.resolve({ vms: [] }),
    ]);
    if (machinesRes.status === "fulfilled") {
      setPage(machinesRes.value);
      setProblem(null);
    } else {
      const err: unknown = machinesRes.reason;
      setProblem(err instanceof Error ? err.message : "Couldn't read devices");
    }
    if (runnersRes.status === "fulfilled") {
      setRunners(Array.isArray(runnersRes.value?.runners) ? runnersRes.value.runners : []);
    }
    if (macRes.status === "fulfilled" && typeof macRes.value?.online === "boolean") {
      setMacStatus(macRes.value);
    }
    if (runsRes.status === "fulfilled" && Array.isArray(runsRes.value?.runs)) {
      setProvisionRuns(runsRes.value.runs);
    }
    if (!cloudVmEnabled) {
      setCloudVms([]);
      setLiveScreenVm(null);
    } else if (cloudVmsRes.status === "fulfilled" && Array.isArray(cloudVmsRes.value?.vms)) {
      setCloudVms(cloudVmsRes.value.vms);
    }
  }, [cloudVmEnabled, connectionMode, store]);

  const handleWakeCloudVm = useCallback(
    async (id: string) => {
      const client = store.getState().getClient();
      if (!client) return;
      setCloudVmBusyId(id);
      try {
        const res = await client.wakeCloudVm(id, { reason: "knock_to_wake", completeImmediately: true });
        setCloudVms((prev) => prev.map((vm) => (vm.id === id ? res.vm : vm)));
      } finally {
        setCloudVmBusyId(null);
      }
    },
    [store],
  );

  const handleSleepCloudVm = useCallback(
    async (id: string, mode: "display" | "hibernate") => {
      const client = store.getState().getClient();
      if (!client) return;
      setCloudVmBusyId(id);
      try {
        const res = await client.sleepCloudVm(id, { mode, completeImmediately: true });
        setCloudVms((prev) => prev.map((vm) => (vm.id === id ? res.vm : vm)));
      } finally {
        setCloudVmBusyId(null);
      }
    },
    [store],
  );

  useEffect(() => {
    loadMachines().catch(() => undefined);
    if (connectionMode === "preview") return undefined;
    const id = setInterval(() => {
      loadMachines().catch(() => undefined);
    }, 10_000);
    return () => clearInterval(id);
  }, [loadMachines, connectionMode]);

  const accounts = useMemo(() => (Array.isArray(state?.accounts) ? state.accounts : []), [state?.accounts]);
  const chromeProfiles = useMemo(() => (Array.isArray(state?.chrome) ? state.chrome : []), [state?.chrome]);
  const machines = useMemo(() => (Array.isArray(page?.machines) ? page.machines : []), [page?.machines]);
  const asleepCount = machines.filter((m) => m.state === "offline").length;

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

  const singleLocal = useMemo(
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

  const homeDeviceId = useMemo(
    () => resolveHomeDeviceId(machines, runners, activeUrl ?? primaryUrl ?? hutStatus?.url),
    [activeUrl, hutStatus?.url, machines, primaryUrl, runners],
  );

  return (
    <div
      data-testid="huts-page"
      className={embedded ? "flex flex-col" : "flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5"}
    >
      <div className={embedded ? "flex w-full flex-col gap-5" : "mx-auto flex w-full max-w-[920px] flex-col gap-5"}>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            {!embedded && <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Devices</h1>}
            <p className="text-caption text-[var(--eh-text-muted)]">
              {machines.length === 1 ? "1 device" : `${machines.length} devices`}
              {asleepCount > 0 ? ` · ${asleepCount} asleep` : ""}
              {connectionMode !== "preview" ? " · live telemetry every 10s" : " · preview telemetry"}
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="secondary"
              iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
              onClick={() => {
                loadMachines().catch(() => undefined);
              }}
            >
              Refresh
            </Button>
            <Button
              size="sm"
              variant="secondary"
              data-testid="huts-provision-cloud-btn"
              iconLeft={<Icon name="cloud" className="h-3.5 w-3.5" />}
              onClick={() => {
                setSelectedRunId(null);
                setProvisionOpen(true);
              }}
            >
              Set up cloud server
            </Button>
            <Button
              size="sm"
              variant="secondary"
              data-testid="huts-move-server-btn"
              iconLeft={<Icon name="arrow-left-right" className="h-3.5 w-3.5" />}
              onClick={() => setMoveOpen(true)}
            >
              Move server
            </Button>
            <Button size="sm" variant="primary" iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />} onClick={() => setAddOpen(true)}>
              Add device
            </Button>
          </div>
        </div>

        {/* This Device Role compact banner */}
        <Card data-testid="machines-role-banner" className="border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
          <CardBody className="flex flex-wrap items-center justify-between gap-3 py-3">
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">This device</span>
                <Badge data-testid="machines-role-badge" tone={role.tone} dot>
                  {role.badge}
                </Badge>
                {!singleLocal && (
                  <span className="rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-2 py-0.5 font-mono text-micro text-[var(--eh-text-muted)]">
                    {role.endpointDisplay}
                  </span>
                )}
              </div>
              <p className="mt-1 text-caption text-[var(--eh-text-muted)]">{role.description}</p>
            </div>
            <Button
              size="sm"
              variant="secondary"
              data-testid="machines-devices-link"
              iconLeft={<Icon name="laptop" className="h-3.5 w-3.5" />}
              onClick={() => store.getState().navigate({ kind: "settings", pane: "devices" })}
            >
              Device settings
            </Button>
          </CardBody>
        </Card>

        {!page && !problem ? (
          <div className="flex items-center gap-2 text-list text-[var(--eh-text-muted)]">
            <Icon name="refresh" className="h-4 w-4 animate-spin" />
            <span>Looking at your devices…</span>
          </div>
        ) : machines.length === 0 ? (
          <EmptyState
            icon={<Icon name="laptop" className="h-5 w-5 text-[var(--eh-text)]" />}
            title="No devices connected yet"
            description={problem ?? "Add your workstation or a remote Linux/macOS computer to run sessions anywhere."}
            action={
              <Button size="sm" variant="primary" onClick={() => setAddOpen(true)}>
                Add device
              </Button>
            }
          />
        ) : (
          <div className="flex flex-col gap-4">
            {machines.map((machine, idx) => {
              const onMachine = accounts.filter((a) => (a.machine ?? "runner") === machine.id);
              return (
                <HutCard
                  key={machine.id}
                  machine={machine}
                  accounts={onMachine}
                  isHome={machine.id === homeDeviceId}
                  defaultDetailsOpen={idx === 0}
                  onOpenSession={(sessionId) => openThreadInPane(store, { kind: "session", sessionId })}
                />
              );
            })}
          </div>
        )}

        {problem && page && (
          <div className="rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]">
            {problem}
          </div>
        )}

        {(chromeProfiles.length > 0 || macStatus !== null || runners.length > 0) && (
          <Card data-testid="huts-companion-health" className="border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
            <CardBody className="flex flex-col gap-3 py-3.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">
                  Browsers, Hands &amp; Runners
                </span>
                <span className="text-caption text-[var(--eh-text-muted)]">
                  {chromeProfiles.filter((c) => c.connected).length}/{chromeProfiles.length} Chrome online ·{" "}
                  {runners.filter((r) => r.connected).length}/{runners.length} runners online
                </span>
              </div>

              <div className="flex flex-wrap gap-2">
                {macStatus !== null && (
                  <button
                    type="button"
                    data-testid="huts-hands-status"
                    onClick={() => store.getState().navigate({ kind: "settings", pane: "devices" })}
                    className="inline-flex items-center gap-2 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-1.5 text-caption text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-hover)]"
                  >
                    <span
                      className={cn("h-2 w-2 rounded-full", macStatus.online ? "bg-[var(--eh-success)]" : "bg-[var(--eh-border-heavy)]")}
                    />
                    <span className="font-medium">OpenSecond Hands</span>
                    <span className="text-[var(--eh-text-muted)]">
                      {!macStatus.online
                        ? "Offline"
                        : macStatus.locked
                          ? "Locked"
                          : typeof macStatus.idle === "number"
                            ? `Idle ${macStatus.idle}s`
                            : "Online"}
                    </span>
                  </button>
                )}

                {chromeProfiles.map((profile) => (
                  <button
                    key={profile.id}
                    type="button"
                    data-testid={`huts-chrome-profile-${profile.id}`}
                    onClick={() => store.getState().navigate({ kind: "settings", pane: "chrome" })}
                    className="inline-flex items-center gap-2 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-1.5 text-caption text-[var(--eh-text)] transition-colors hover:bg-[var(--eh-hover)]"
                  >
                    <span
                      className={cn("h-2 w-2 rounded-full", profile.connected ? "bg-[var(--eh-success)]" : "bg-[var(--eh-border-heavy)]")}
                    />
                    <span className="font-medium">Chrome · {profile.label || profile.name}</span>
                    {profile.machine && <span className="text-[var(--eh-text-muted)]">{profile.machine}</span>}
                  </button>
                ))}

                {runners.map((runner) => (
                  <div
                    key={runner.name}
                    data-testid={`huts-runner-health-${runner.name}`}
                    className="inline-flex items-center gap-2 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3 py-1.5 text-caption text-[var(--eh-text)]"
                  >
                    <span
                      className={cn("h-2 w-2 rounded-full", runner.connected ? "bg-[var(--eh-success)]" : "bg-[var(--eh-border-heavy)]")}
                    />
                    <span className="font-medium">{runner.place || runner.name}</span>
                    <span className="text-[var(--eh-text-muted)]">
                      {[runner.platform, runner.version, runner.engines?.length ? `${runner.engines.length} engines` : null]
                        .filter(Boolean)
                        .join(" · ") || (runner.connected ? "Connected" : "Offline")}
                    </span>
                  </div>
                ))}
              </div>
            </CardBody>
          </Card>
        )}

        {cloudVmEnabled && cloudVms.length > 0 && (
          <section data-testid="huts-cloud-vms" className="flex flex-col gap-2.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Cloud VMs</span>
              <span className="text-caption text-[var(--eh-text-muted)]">{cloudVms.length} managed</span>
            </div>
            <div className="flex flex-col gap-2.5">
              <Suspense fallback={null}>
                {cloudVms.map((vm) => (
                  <LazyCloudVmCard
                    key={vm.id}
                    vm={vm}
                    busy={cloudVmBusyId === vm.id}
                    onWake={(id) => {
                      handleWakeCloudVm(id).catch(() => undefined);
                    }}
                    onSleep={(id, mode) => {
                      handleSleepCloudVm(id, mode).catch(() => undefined);
                    }}
                    onOpenScreen={(selected) => setLiveScreenVm(selected)}
                  />
                ))}
              </Suspense>
            </div>
          </section>
        )}

        {provisionRuns.length > 0 && (
          <Card data-testid="huts-provision-runs" className="border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)]">
            <CardBody className="flex flex-col gap-2.5 py-3.5">
              <div className="flex items-center justify-between gap-2">
                <span className="text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Cloud servers</span>
                <span className="text-caption text-[var(--eh-text-muted)]">{provisionRuns.length} tracked</span>
              </div>
              <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)]">
                {provisionRuns.map((run) => (
                  <div key={run.id} className="flex flex-wrap items-center justify-between gap-2 py-2 first:pt-0 last:pb-0">
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-mono text-list font-medium text-[var(--eh-text)]">{run.spec.hostname}</span>
                        <Badge tone={run.stage === "ready" ? "success" : run.stage === "failed" ? "danger" : "neutral"} dot>
                          {run.destroyed ? "destroyed" : run.stage.replace(/_/g, " ")}
                        </Badge>
                      </div>
                      <div className="text-caption text-[var(--eh-text-muted)]">
                        {run.spec.provider.replace(/_/g, " ")} · {run.spec.region} · {run.spec.size}
                        {run.ipv4 ? ` · ${run.ipv4}` : ""}
                      </div>
                    </div>
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => {
                        setSelectedRunId(run.id);
                        setProvisionOpen(true);
                      }}
                    >
                      Manage
                    </Button>
                  </div>
                ))}
              </div>
            </CardBody>
          </Card>
        )}

        <button
          type="button"
          onClick={() => store.getState().navigate({ kind: "jobs" })}
          className="flex items-center justify-between rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-4 py-3 text-left transition-colors hover:bg-[var(--eh-hover)]"
        >
          <span className="flex items-center gap-2 text-list font-medium text-[var(--eh-text)]">
            <Icon name="activity" className="h-4 w-4 text-[var(--eh-text)]" />
            <span>Live sessions, workers &amp; schedules</span>
          </span>
          <span className="text-caption text-[var(--eh-text-muted)]">Open Activity →</span>
        </button>
      </div>

      <AddHutDialog
        open={addOpen}
        onOpenChange={setAddOpen}
        onJoined={() => {
          loadMachines().catch(() => undefined);
        }}
      />
      {moveOpen && (
        <Suspense fallback={null}>
          <LazyMoveServerDialog
            open={moveOpen}
            onOpenChange={setMoveOpen}
            onCompleted={() => {
              loadMachines().catch(() => undefined);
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
            initialRunId={selectedRunId}
            onOpenChange={(next) => {
              setProvisionOpen(next);
              if (!next) setSelectedRunId(null);
            }}
            onProvisioned={() => {
              loadMachines().catch(() => undefined);
            }}
          />
        </Suspense>
      )}
      {cloudVmEnabled && liveScreenVm && (
        <Suspense fallback={null}>
          {(() => {
            const client = store.getState().getClient();
            return (
              <LazyLiveScreenModal
                open={liveScreenVm !== null}
                vm={liveScreenVm}
                createScreenSession={client ? (req) => client.createScreenSession(req) : undefined}
                sendScreenSignal={client ? (id, req) => client.sendScreenSignal(id, req) : undefined}
                takeoverScreenSession={client ? (id, req) => client.takeoverScreenSession(id, req) : undefined}
                handbackScreenSession={client ? (id, req) => client.handbackScreenSession(id, req) : undefined}
                closeScreenSession={client ? (id) => client.closeScreenSession(id) : undefined}
                onOpenChange={(next) => {
                  if (!next) {
                    setLiveScreenVm(null);
                    loadMachines().catch(() => undefined);
                  }
                }}
              />
            );
          })()}
        </Suspense>
      )}
    </div>
  );
}
