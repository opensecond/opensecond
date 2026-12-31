import { useEffect, useMemo, useState } from "react";
import { apiErrorCode } from "@/api/client.ts";
import type { ComputePreviewResponse, ProviderInstance, UnavailableModel } from "@/api/types.ts";
import { Badge, Button, Icon, Select, useToast } from "@/design-system/index.ts";
import { ProviderBadge } from "@/features/providers/ProviderBadge.tsx";
import { saveAgentBrain } from "@/features/providers/computeActions.ts";
import { loadAgentBrain, loadComputePolicies, loadSpaceCompute, useCompute } from "@/features/providers/computeStore.ts";
import { instanceKey } from "@/features/providers/providerModel.ts";
import { loadProviders, useProviders, type ProvidersSource } from "@/features/providers/providersStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface BrainRuntimePopoverProps {
  roomId: number;
  agentId: string;
  agentName: string;
  spaceId: number;
  spaceName: string;
  src: ProvidersSource;
  unavailable?: UnavailableModel[];
  onSetup: (item: UnavailableModel) => void;
  onClose: () => void;
}

/** Lazy runtime popover aligned with persistent Agent Brains, Space Compute Grants, and Compute Policies. */
export default function BrainRuntimePopover({ roomId, agentId, agentName, spaceId, spaceName, src, onClose }: BrainRuntimePopoverProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const targetPage = useWorkspace((s) => s.runtime.target);
  const compute = useCompute(src);
  const providers = useProviders(src);
  const [preview, setPreview] = useState<ComputePreviewResponse | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    loadAgentBrain(src, agentId);
    loadComputePolicies(src);
    loadSpaceCompute(src, spaceId);
    loadProviders(src);
  }, [agentId, spaceId, src]);

  const brain = compute.agentBrains[agentId] ?? null;
  const spaceCompute = compute.spaceCompute[spaceId] ?? null;
  const instances = providers.page?.instances ?? [];
  const grantedSet = useMemo(() => new Set((spaceCompute?.grants ?? []).map((g) => `${g.device}/${g.instanceId}`)), [spaceCompute?.grants]);

  useEffect(() => {
    if (!src.client || src.preview || typeof src.client.previewCompute !== "function") return undefined;
    const ctrl = new AbortController();
    src.client
      .previewCompute({ spaceId, actor: { kind: "team_lead", agentId }, policyId: brain?.policyId ?? null }, ctrl.signal)
      .then((res) => {
        if (!ctrl.signal.aborted && res?.selected) setPreview(res);
      })
      .catch(() => {
        if (!ctrl.signal.aborted) setPreview(null);
      });
    return () => ctrl.abort();
  }, [agentId, brain?.policyId, brain?.primary?.model, spaceId, src]);

  const updatePolicy = async (policyId: string) => {
    setSaving(true);
    setError(null);
    try {
      await saveAgentBrain(src, agentId, {
        primary: brain?.primary ?? null,
        policyId: policyId || null,
        options: brain?.options ?? {},
        mode: brain?.mode ?? null,
      });
      pushToast({ title: `Updated policy for ${agentName}`, tone: "info" });
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not update policy");
    } finally {
      setSaving(false);
    }
  };

  const selectPrimary = async (inst: ProviderInstance) => {
    setSaving(true);
    setError(null);
    try {
      const defaultModel =
        inst.models?.find((m) => m.isDefault)?.id ?? inst.models?.[0]?.id ?? (inst.driver === "codex" ? "gpt-5.4" : "claude-sonnet-4-5");
      const model = brain?.primary?.instanceId === inst.id && brain.primary.device === inst.device ? brain.primary.model : defaultModel;
      const driver =
        inst.driver === "claude" || inst.driver === "acp" || inst.driver === "codex" || inst.driver === "opencode" || inst.driver === "http"
          ? inst.driver
          : "claude";
      await saveAgentBrain(src, agentId, {
        primary: {
          device: inst.device,
          instanceId: inst.id,
          driver,
          continuationFamily: inst.continuationFamily ?? inst.driver,
          model,
          costClass: "included_quota",
          supportsNativeSwarm: inst.driver === "claude",
          supportsGuardedGate: true,
        },
        policyId: brain?.policyId ?? null,
        options: brain?.options ?? {},
        mode: brain?.mode ?? null,
      });
      pushToast({ title: `Pinned ${inst.label} on ${agentName}`, tone: "info" });
    } catch (err) {
      setError(
        apiErrorCode(err) === "space_compute_denied"
          ? `${inst.label} is not granted to ${spaceName}.`
          : err instanceof Error
            ? err.message
            : "Could not update Brain target",
      );
    } finally {
      setSaving(false);
    }
  };

  const huts = targetPage ? [{ machine: "", label: "Server (auto)", online: true }, ...(targetPage.huts ?? [])] : [];
  const activeMachine = typeof targetPage?.target === "object" ? targetPage.target.machine : "";
  const policyOptions = [{ value: "", label: "Space default" }, ...compute.policies.map((p) => ({ value: p.id, label: p.label }))];

  return (
    <div data-testid="brain-runtime-popover" className="flex w-[320px] flex-col gap-3 p-2">
      <div className="flex items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] pb-2">
        <div className="min-w-0">
          <div className="truncate text-list font-semibold text-[var(--eh-text)]">Brain · {agentName}</div>
          <div className="truncate text-micro text-[var(--eh-text-muted)]">{spaceName}</div>
        </div>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            onClose();
            store.getState().navigate({ kind: "settings", pane: "account" });
          }}
        >
          Manage policies
        </Button>
      </div>

      <div data-testid="runtime-brain-policy-select">
        <Select
          label="Fallback compute policy"
          value={brain?.policyId ?? ""}
          disabled={saving}
          onChange={(val) => {
            updatePolicy(val).catch(() => undefined);
          }}
          options={policyOptions}
        />
      </div>

      <div data-testid="runtime-brain-target-list" className="flex flex-col gap-1">
        <span className="text-micro font-medium text-[var(--eh-text-muted)]">Primary target</span>
        {instances.length === 0 && <p className="text-caption text-[var(--eh-text-faint)]">No provider instances available.</p>}
        {instances.map((inst) => {
          const key = instanceKey(inst);
          const selected = brain?.primary?.device === inst.device && brain?.primary?.instanceId === inst.id;
          const denied = Boolean(spaceCompute?.explicitGrants && !grantedSet.has(key));
          return (
            <button
              key={key}
              type="button"
              disabled={saving}
              onClick={() => {
                selectPrimary(inst).catch(() => undefined);
              }}
              className="flex items-center gap-2 rounded-[var(--eh-radius-sm)] border border-[var(--eh-border-subtle)] px-2 py-1.5 text-left text-caption hover:bg-[var(--eh-nav-hover)] disabled:opacity-50"
            >
              <ProviderBadge instance={inst} size="sm" />
              <span className="min-w-0 flex-1 truncate text-[var(--eh-text)]">{inst.label}</span>
              {denied && <Badge tone="warn">No grant</Badge>}
              {selected && <Icon name="check" className="h-3.5 w-3.5 text-[var(--eh-text)]" />}
            </button>
          );
        })}
      </div>

      {preview && (
        <div
          data-testid="runtime-brain-swarm-preview"
          className="flex flex-wrap items-center gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2.5 py-1.5 text-caption"
        >
          <span className="truncate font-medium text-[var(--eh-text)]">
            {preview.selected.driver} · {preview.selected.model}
          </span>
          <Badge tone="neutral">Score {preview.score.toFixed(2)}</Badge>
          {preview.swarm && <Badge tone={preview.swarm.requiresOwnerApproval ? "warn" : "neutral"}>{preview.swarm.mode.mode}</Badge>}
        </div>
      )}

      {error && <p className="text-caption text-[var(--eh-danger)]">{error}</p>}

      {!src.preview && src.client && typeof src.client.resetRoomSession === "function" && (
        <div className="flex items-center justify-end border-t border-[var(--eh-border-subtle)] pt-2">
          <Button
            size="sm"
            variant="ghost"
            data-testid="runtime-brain-start-afresh"
            disabled={saving}
            onClick={() => {
              setSaving(true);
              setError(null);
              src
                .client!.resetRoomSession(roomId)
                .then(() => store.getState().refreshRoomState(roomId))
                .then(() => pushToast({ title: "Next turn will start afresh", tone: "info" }))
                .catch((err: unknown) => setError(err instanceof Error ? err.message : "Could not reset session"))
                .finally(() => setSaving(false));
            }}
          >
            <Icon name="rotate-ccw" className="h-3.5 w-3.5" />
            Start afresh
          </Button>
        </div>
      )}

      {huts.length > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-2">
          <div className="min-w-[160px] flex-1">
            <Select
              label="Runs on"
              value={activeMachine}
              disabled={saving || targetPage?.pinnable === false}
              onChange={(machine) => {
                setSaving(true);
                setError(null);
                store
                  .getState()
                  .setRoomTarget(roomId, { target: machine ? { machine, cwd: "." } : "auto" })
                  .catch((err: unknown) => setError(err instanceof Error ? err.message : "Could not change the device"))
                  .finally(() => setSaving(false));
              }}
              options={huts.map((h) => ({ value: h.machine, label: h.label, disabled: !h.online && h.machine !== activeMachine }))}
            />
            {targetPage?.pinnable === false && (
              <p className="text-caption text-[var(--eh-text-muted)]">{targetPage.why || "This room runs on the server."}</p>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
