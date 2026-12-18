import { useCallback, useEffect, useMemo, useState } from "react";
import type { MachinesPage, RunnerRow } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, EmptyState, Icon } from "@/design-system/index.ts";
import { PREVIEW_MACHINES, PREVIEW_RUNNERS } from "@/features/phase4PreviewData.ts";
import { isSingleLocalDevice, resolveHomeDeviceId, resolveMachineRole } from "@/features/settings/hutRole.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AddHutDialog } from "./AddHutDialog.tsx";
import { HutCard } from "./HutCard.tsx";

/** Compute plane (Machines): this computer's role, paired hosts, hardware telemetry, and runner pairing. */
export function HutsPage() {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const primaryUrl = useWorkspace((s) => s.primaryUrl);
  const fallbackUrl = useWorkspace((s) => s.fallbackUrl);
  const hutStatus = useWorkspace((s) => s.hutStatus);

  const [page, setPage] = useState<MachinesPage | null>(() => (connectionMode === "preview" ? PREVIEW_MACHINES : null));
  const [runners, setRunners] = useState<readonly RunnerRow[]>(() => (connectionMode === "preview" ? PREVIEW_RUNNERS : []));
  const [problem, setProblem] = useState<string | null>(null);
  const [addOpen, setAddOpen] = useState(false);

  const loadMachines = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setPage(connectionMode === "preview" ? PREVIEW_MACHINES : null);
      setRunners(connectionMode === "preview" ? PREVIEW_RUNNERS : []);
      setProblem(null);
      return;
    }
    const [machinesRes, runnersRes] = await Promise.allSettled([client.listMachines(undefined, { history: true }), client.listRunners()]);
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
  }, [connectionMode, store]);

  useEffect(() => {
    loadMachines().catch(() => undefined);
    if (connectionMode === "preview") return undefined;
    const id = setInterval(() => {
      loadMachines().catch(() => undefined);
    }, 10_000);
    return () => clearInterval(id);
  }, [loadMachines, connectionMode]);

  const accounts = useMemo(() => (Array.isArray(state?.accounts) ? state.accounts : []), [state?.accounts]);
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
    <div data-testid="huts-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      <div className="mx-auto flex w-full max-w-[920px] flex-col gap-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Devices</h1>
            <p className="text-caption text-[var(--eh-text-muted)]">
              {machines.length === 1 ? "1 device" : `${machines.length} devices`}
              {asleepCount > 0 ? ` · ${asleepCount} asleep` : ""}
              {connectionMode !== "preview" ? " · live telemetry every 10s" : " · preview telemetry"}
            </p>
          </div>
          <div className="flex items-center gap-2">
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
                  onOpenSession={(sessionId) => store.getState().navigate({ kind: "session", sessionId })}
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
    </div>
  );
}
