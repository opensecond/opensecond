import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from "react";
import type { ProviderInstance, TargetBadge, UnavailableModel } from "@/api/types.ts";
import { Button, Popover, Tooltip, cn, useToast, Icon } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { ProviderBadge } from "@/features/providers/ProviderBadge.tsx";
import { loadPicker, usePicker } from "@/features/providers/pickerStore.ts";
import { pickedOf } from "@/features/providers/providerModel.ts";
import { loadProviders, useProviders } from "@/features/providers/providersStore.ts";
import { EngineSetupSheet } from "./EngineSetupSheet.tsx";

const ModelPicker = lazy(() => import("@/features/providers/ModelPicker.tsx"));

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

function errMsg(err: unknown): string {
  return err instanceof Error ? err.message : "Request failed";
}

function clampPct(v: number | null | undefined): number {
  if (typeof v !== "number" || Number.isNaN(v)) return 0;
  return Math.max(0, Math.min(100, Math.round(v)));
}

function usageColorClass(pct: number): string {
  if (pct >= 90) return "bg-[var(--eh-danger)]";
  if (pct >= 75) return "bg-[var(--eh-warn)]";
  return "bg-[var(--eh-accent)]";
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
      <span className="block h-[2.5px] w-5 overflow-hidden rounded-full bg-[var(--eh-track)]">
        <span style={{ width: `${pct5h}%` }} className={cn("block h-full rounded-full", usageColorClass(pct5h))} />
      </span>
      <span className="block h-[2.5px] w-5 overflow-hidden rounded-full bg-[var(--eh-track)]">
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
  const { pushToast } = useToast();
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
  const providersSource = useMemo(() => ({ client, preview }), [client, preview]);
  const picker = usePicker(providersSource, roomId);
  const providers = useProviders(providersSource);
  const picked = pickedOf(picker);
  const [setupFor, setSetupFor] = useState<UnavailableModel | null>(null);
  const closeSetup = useCallback(() => setSetupFor(null), []);

  useEffect(() => {
    if (open) {
      store
        .getState()
        .loadRuntimeDetails(roomId)
        .catch(() => undefined);
    }
    loadPicker(providersSource, roomId, open ? 15_000 : 300_000);
    loadProviders(providersSource, open ? 15_000 : 300_000);
  }, [open, providersSource, roomId, store]);

  const target = state?.roomTarget ?? null;
  const pickedProvider = picked
    ? (providers.page?.instances.find((i) => i.id === picked.instance.id && i.device === picked.instance.device) ??
      providers.page?.instances.find((i) => i.id === picked.instance.id) ??
      null)
    : null;

  const hasOwn = Boolean(target?.own);
  const offlineHut = isOfflineHut(target);
  const unavailableModel = Boolean(picked && !picked.instance.available);
  const limitedAccount = Boolean(
    pickedProvider &&
    supportsUsageMeters(pickedProvider) &&
    (pickedProvider.limitedUntil || (pickedProvider.used5h ?? 0) > 90 || (pickedProvider.used7d ?? 0) > 90),
  );

  const targetPage = runtime.target;

  const isInline = variant === "inline";
  const showTargetInline = Boolean(offlineHut || target?.machine);
  const targetLabel = target?.label?.trim() || "Server";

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
      {picked && <ProviderBadge instance={picked.instance} />}
      <span
        className={cn(
          "max-w-[160px] truncate font-medium",
          isInline ? "text-body" : "text-caption",
          unavailableModel ? "text-[var(--eh-warn)]" : isInline ? "text-[var(--eh-text-secondary)]" : "text-[var(--eh-text)]",
        )}
      >
        {picked ? [picked.model.shortName, picked.reasoning].filter(Boolean).join(" · ") : "Default model"}
      </span>
      {pickedProvider && <MicroUsageBars instance={pickedProvider} />}
      {hasOwn && (
        <span data-testid="runtime-capsule-own" title="Room override active" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-accent)]" />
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
                          : "border-[var(--eh-border)] bg-[var(--eh-surface-raised)] hover:border-[var(--eh-outline)] hover:bg-[var(--eh-hover)]",
                    ),
              )}
              {...aria}
            >
              {triggerContent}
            </button>
          </Tooltip>
        )}
      >
        <div data-testid="runtime-popover" className="flex max-w-[90vw] flex-col gap-3 p-1">
          {open && (
            <Suspense fallback={null}>
              <ModelPicker
                page={picker}
                room={roomId}
                src={providersSource}
                isMac={isMac}
                unavailable={targetPage?.unavailable}
                onSetup={(item) => {
                  setOpen(false);
                  setSetupFor(item);
                }}
              />
            </Suspense>
          )}

          {targetPage && (
            <div className="flex flex-wrap items-center gap-1 border-t border-[var(--eh-border-subtle)] px-1 pt-2.5" aria-label="Runs on">
              <span className="mr-1 text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">Runs on</span>
              {[{ machine: "", label: "Server (auto)", online: true }, ...(targetPage.huts ?? [])].map((hut) => {
                const pinned = hut.machine
                  ? typeof targetPage.target === "object" && targetPage.target.machine === hut.machine
                  : targetPage.target === "auto";
                return (
                  <button
                    key={hut.machine}
                    type="button"
                    aria-pressed={pinned}
                    disabled={!hut.online && !pinned}
                    title={hut.online ? undefined : "Offline"}
                    onClick={() => {
                      store
                        .getState()
                        .setRoomTarget(roomId, { target: hut.machine ? { machine: hut.machine, cwd: "." } : "auto" })
                        .catch(() => undefined);
                    }}
                    className={cn(
                      "flex items-center gap-1.5 rounded-[var(--eh-radius-row)] px-2.5 py-1 text-caption disabled:opacity-50",
                      pinned
                        ? "bg-[var(--eh-selected-bg)] font-medium text-[var(--eh-text)]"
                        : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)]",
                    )}
                  >
                    <Icon name={hut.machine ? "laptop" : "cpu"} className="h-3.5 w-3.5" />
                    {hut.label}
                    {!hut.online && <span className="h-1.5 w-1.5 rounded-full bg-[var(--eh-warn)]" />}
                  </button>
                );
              })}
              {offlineHut && (
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => {
                    store
                      .getState()
                      .setRoomTarget(roomId, { serverOnce: true })
                      .catch((err: unknown) => pushToast({ title: "Fallback request failed", description: errMsg(err), tone: "danger" }));
                  }}
                  className="ml-auto h-6 px-2 text-micro"
                >
                  Answer from server this time
                </Button>
              )}
            </div>
          )}
        </div>
      </Popover>
      {setupFor && <EngineSetupSheet roomId={roomId} item={setupFor} onClose={closeSetup} />}
    </>
  );
}
