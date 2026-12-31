import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from "react";
import type { ProviderInstance, TargetBadge, UnavailableModel } from "@/api/types.ts";
import { Popover, Tooltip, cn, Icon } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { ProviderBadge } from "@/features/providers/ProviderBadge.tsx";
import { loadAgentBrain, loadComputePolicies, loadSpaceCompute, useCompute } from "@/features/providers/computeStore.ts";
import { loadPicker, usePicker } from "@/features/providers/pickerStore.ts";
import { pickedOf } from "@/features/providers/providerModel.ts";
import { loadProviders, useProviders } from "@/features/providers/providersStore.ts";
import { roomRoster, rosterName, spaceAgents } from "@/features/shell/channels.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
const ModelPicker = lazy(() => import("@/features/providers/ModelPicker.tsx"));
const BrainRuntimePopover = lazy(() => import("./BrainRuntimePopover.tsx"));
const EngineSetupSheet = lazy(() => import("./EngineSetupSheet.tsx"));

export function supportsUsageMeters(instance: Pick<ProviderInstance, "driver"> | null | undefined): boolean {
  if (!instance) return false;
  return instance.driver === "claude" || instance.driver === "codex";
}

export function hasDisplayableUsage(instance: Pick<ProviderInstance, "driver" | "used5h" | "used7d"> | null | undefined): boolean {
  if (!instance || !supportsUsageMeters(instance)) return false;
  const pct5h = typeof instance.used5h === "number" && Number.isFinite(instance.used5h) ? clampPct(instance.used5h) : 0;
  const pct7d = typeof instance.used7d === "number" && Number.isFinite(instance.used7d) ? clampPct(instance.used7d) : 0;
  return pct5h > 0 || pct7d > 0;
}

export function isOfflineHut(target: TargetBadge | null | undefined): boolean {
  return Boolean(target?.machine && !target.online);
}

function clampPct(v: number | null | undefined): number {
  if (typeof v !== "number" || Number.isNaN(v)) return 0;
  return Math.max(0, Math.min(100, Math.round(v)));
}

function usageColorClass(pct: number): string {
  if (pct >= 90) return "bg-[var(--eh-danger)]";
  if (pct >= 75) return "bg-[var(--eh-warn)]";
  return "bg-[var(--eh-text)]";
}

function MicroUsageBars({ instance }: { instance: Pick<ProviderInstance, "driver" | "used5h" | "used7d"> }) {
  if (!hasDisplayableUsage(instance)) return null;
  const pct5h = clampPct(instance.used5h);
  const pct7d = clampPct(instance.used7d);
  return (
    <span
      data-testid="runtime-micro-meters"
      className="flex flex-col gap-[2px] pl-0.5"
      aria-label={`5h quota ${pct5h} percent, 7d quota ${pct7d} percent`}
    >
      <span className="block h-[2.5px] w-5 overflow-hidden rounded-full bg-[var(--eh-control-fill)]">
        <span style={{ width: `${pct5h}%` }} className={cn("block h-full rounded-full", usageColorClass(pct5h))} />
      </span>
      <span className="block h-[2.5px] w-5 overflow-hidden rounded-full bg-[var(--eh-control-fill)]">
        <span style={{ width: `${pct7d}%` }} className={cn("block h-full rounded-full", usageColorClass(pct7d))} />
      </span>
    </span>
  );
}

export interface RuntimeCapsuleProps {
  roomId: number;
  isMac: boolean;
  variant?: "capsule" | "inline";
  popoverSide?: "top" | "bottom";
  /** Its own popover, opened only by this chip (the room header's); left out, the composer's, which `Cmd/Ctrl+.` opens. */
  ownPopover?: boolean;
}

/** Room runtime selector (`Target · Model · micro-bars ⌄`, `Cmd/Ctrl+.`) rendered inline inside the composer or as a header capsule. */
export function RuntimeCapsule({ roomId, isMac, variant = "capsule", popoverSide = "bottom", ownPopover = false }: RuntimeCapsuleProps) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const runtime = useWorkspace((s) => s.runtime);
  const sharedOpen = useWorkspace((s) => s.runtimePopoverOpen);
  const [localOpen, setLocalOpen] = useState(false);
  const open = ownPopover ? localOpen : sharedOpen;
  const setOpen = useCallback(
    (next: boolean) => (ownPopover ? setLocalOpen(next) : store.getState().setRuntimePopoverOpen(next)),
    [ownPopover, store],
  );
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const providersSource = useMemo(() => ({ client, preview }), [client, preview]);
  const hasComputeBrainApi =
    !preview && Boolean(client && typeof client.getAgentBrain === "function" && typeof client.putAgentBrain === "function");
  const room = state?.rooms?.find((r) => r.id === roomId);
  const mainRoom = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
  const agents = useMemo(() => spaceAgents(state, mainRoom), [state, mainRoom]);
  const roster = roomRoster(room);
  const primaryEntry = roster[0];
  const agentId = primaryEntry?.agent ?? "main";
  const agentName = primaryEntry ? rosterName(primaryEntry, agents) : "Assistant";
  const spaceId = room?.space ?? activeSpaceId ?? 1;
  const spaceName = spaceId === 1 ? "Personal Space" : (spaces.find((s) => s.id === spaceId)?.name ?? `Space ${spaceId}`);

  const picker = usePicker(providersSource, roomId);
  const providers = useProviders(providersSource);
  const compute = useCompute(providersSource);
  const picked = pickedOf(picker);
  const [setupFor, setSetupFor] = useState<UnavailableModel | null>(null);
  const [popoverView, setPopoverView] = useState<"models" | "brain">("brain");
  const closeSetup = useCallback(() => setSetupFor(null), []);

  useEffect(() => {
    if (open) {
      store
        .getState()
        .loadRuntimeDetails(roomId)
        .catch(() => undefined);
    }
    if (hasComputeBrainApi) {
      loadAgentBrain(providersSource, agentId, open ? 15_000 : 300_000);
      loadComputePolicies(providersSource, open ? 15_000 : 300_000);
      loadSpaceCompute(providersSource, spaceId, open ? 15_000 : 300_000);
    }
    if (!hasComputeBrainApi || open) {
      loadPicker(providersSource, roomId, open ? 15_000 : 300_000, agentId);
    }
    loadProviders(providersSource, open ? 15_000 : 300_000);
  }, [agentId, hasComputeBrainApi, open, providersSource, roomId, spaceId, store]);

  const showModeToggle = Boolean(hasComputeBrainApi && picker);
  const showBrain = hasComputeBrainApi && (!showModeToggle || popoverView === "brain");

  const brain = hasComputeBrainApi ? (compute.agentBrains[agentId] ?? null) : null;
  const activePolicy = hasComputeBrainApi
    ? (compute.policies.find((p) => p.id === (brain?.policyId ?? compute.spaceCompute[spaceId]?.defaultChatPolicyId)) ?? null)
    : null;
  const brainTarget = brain?.primary ?? activePolicy?.tiers[0]?.target ?? null;

  const target = state?.roomTarget ?? null;
  const pickedProvider = hasComputeBrainApi
    ? brainTarget
      ? (providers.page?.instances.find((i) => i.id === brainTarget.instanceId && i.device === brainTarget.device) ??
        providers.page?.instances.find((i) => i.id === brainTarget.instanceId) ??
        null)
      : null
    : picked
      ? (providers.page?.instances.find((i) => i.id === picked.instance.id && i.device === picked.instance.device) ??
        providers.page?.instances.find((i) => i.id === picked.instance.id) ??
        null)
      : null;

  const hasOwn = Boolean(target?.own);
  const offlineHut = isOfflineHut(target);
  const unavailableModel = Boolean(!hasComputeBrainApi && picked && !picked.instance.available);
  const limitedAccount = Boolean(
    pickedProvider &&
    supportsUsageMeters(pickedProvider) &&
    (pickedProvider.limitedUntil || (pickedProvider.used5h ?? 0) > 90 || (pickedProvider.used7d ?? 0) > 90),
  );

  const targetPage = runtime.target;

  const isInline = variant === "inline";
  const showTargetInline = Boolean(offlineHut || target?.machine);
  const targetLabel = target?.label?.trim() || "Server";
  const badgeInstance = hasComputeBrainApi ? pickedProvider : picked?.instance;
  const modelLabel = hasComputeBrainApi
    ? brainTarget
      ? [brainTarget.model, brain?.options?.effort].filter(Boolean).join(" · ")
      : "Default model"
    : picked
      ? [picked.model.shortName, picked.reasoning].filter(Boolean).join(" · ")
      : "Default model";

  const triggerContent = (
    <span className="flex items-center gap-1.5">
      {showTargetInline &&
        (offlineHut ? (
          <Icon name="wifi-off" className="h-3 w-3 text-[var(--eh-warn)]" aria-hidden="true" />
        ) : target?.machine ? (
          <Icon name="laptop" className="h-3 w-3 text-[var(--eh-text-muted)]" aria-hidden="true" />
        ) : (
          <Icon name="server" className="h-3 w-3 text-[var(--eh-text-muted)]" aria-hidden="true" />
        ))}
      {(!isInline || showTargetInline) && (
        <>
          <span className="max-w-[110px] truncate text-caption text-[var(--eh-text-muted)]">{targetLabel}</span>
          <span className="text-[var(--eh-text-faint)]">·</span>
        </>
      )}
      {badgeInstance && <ProviderBadge instance={badgeInstance} />}
      <span
        className={cn(
          "max-w-[160px] truncate font-medium",
          isInline ? "text-body" : "text-caption",
          unavailableModel ? "text-[var(--eh-warn)]" : isInline ? "text-[var(--eh-text-muted)]" : "text-[var(--eh-text)]",
        )}
      >
        {modelLabel}
      </span>
      {activePolicy && (
        <span
          data-testid="runtime-capsule-policy"
          className="hidden rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] px-1.5 text-micro text-[var(--eh-text-muted)] sm:inline"
        >
          {activePolicy.label}
        </span>
      )}
      {pickedProvider && <MicroUsageBars instance={pickedProvider} />}
      {hasOwn && (
        <span data-testid="runtime-capsule-own" title="Channel override active" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]" />
      )}
      {(offlineHut || unavailableModel || limitedAccount) && (
        <Icon name="alert-triangle" className="h-3 w-3 text-[var(--eh-warn)]" aria-hidden="true" />
      )}
      <Icon name="chevron-down" className="h-3 w-3 text-[var(--eh-text-faint)]" aria-hidden="true" />
    </span>
  );

  return (
    <>
      <Popover
        open={open}
        onOpenChange={setOpen}
        side={popoverSide}
        align="end"
        trigger={({ toggle, ...aria }) => (
          <Tooltip content={`Model & runtime (${isMac ? "⌘." : "Ctrl+."})`}>
            <button
              type="button"
              data-testid={ownPopover ? "room-header-model-chip" : "room-runtime-capsule"}
              onClick={toggle}
              className={cn(
                "inline-flex items-center transition-colors duration-150",
                isInline
                  ? cn(
                      "h-[32px] rounded-[var(--eh-radius-md)] px-[10px]",
                      limitedAccount
                        ? "bg-[var(--eh-danger-soft)]"
                        : offlineHut || unavailableModel
                          ? "bg-[var(--eh-warn-soft)]"
                          : "hover:bg-[var(--eh-control-fill)]",
                    )
                  : cn(
                      "h-7 rounded-[var(--eh-radius-sm)] border px-2.5",
                      limitedAccount
                        ? "border-[var(--eh-danger)] bg-[var(--eh-danger-soft)]"
                        : offlineHut || unavailableModel
                          ? "border-[var(--eh-warn)] bg-[var(--eh-warn-soft)]"
                          : "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] hover:border-[var(--eh-border-heavy)] hover:bg-[var(--eh-hover)]",
                    ),
              )}
              {...aria}
            >
              {triggerContent}
            </button>
          </Tooltip>
        )}
      >
        <div data-testid="runtime-popover" className="flex max-w-[90vw] flex-col gap-2 p-1">
          {open && showModeToggle && (
            <div data-testid="runtime-popover-mode-toggle" className="flex gap-1 border-b border-[var(--eh-border-subtle)] pb-1">
              {(
                [
                  ["models", "Models"],
                  ["brain", "Compute policies"],
                ] as const
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  aria-pressed={popoverView === id}
                  onClick={() => setPopoverView(id)}
                  className={cn(
                    "rounded px-2 py-0.5 text-micro",
                    popoverView === id ? "bg-[var(--eh-selected-bg)] text-[var(--eh-text)]" : "text-[var(--eh-text-muted)]",
                  )}
                >
                  {label}
                </button>
              ))}
            </div>
          )}
          {open && (
            <Suspense fallback={null}>
              {showBrain ? (
                <BrainRuntimePopover
                  roomId={roomId}
                  agentId={agentId}
                  agentName={agentName}
                  spaceId={spaceId}
                  spaceName={spaceName}
                  src={providersSource}
                  unavailable={targetPage?.unavailable}
                  onSetup={(item) => {
                    setOpen(false);
                    setSetupFor(item);
                  }}
                  onClose={() => setOpen(false)}
                />
              ) : (
                <ModelPicker
                  page={picker}
                  room={roomId}
                  agentId={agentId}
                  src={providersSource}
                  isMac={isMac}
                  unavailable={targetPage?.unavailable}
                  onSetup={(item) => {
                    setOpen(false);
                    setSetupFor(item);
                  }}
                />
              )}
            </Suspense>
          )}
        </div>
      </Popover>
      {setupFor && (
        <Suspense fallback={null}>
          <EngineSetupSheet roomId={roomId} item={setupFor} onClose={closeSetup} />
        </Suspense>
      )}
    </>
  );
}
