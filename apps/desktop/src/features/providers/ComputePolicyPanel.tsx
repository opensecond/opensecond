import { useEffect, useMemo, useState } from "react";
import { apiErrorCode } from "@/api/client.ts";
import type {
  ComputePolicyWrite,
  ComputePreviewResponse,
  CostClassDto,
  DriverKindDto,
  PolicyTierDto,
  ProvidersPage,
  SpaceComputeGrantDto,
  WorkerProfileDto,
} from "@/api/types.ts";
import { Badge, Button, Card, Checkbox, Dialog, Icon, Input, SegmentedControl, Select, Switch, useToast } from "@/design-system/index.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { ProviderBadge } from "./ProviderBadge.tsx";
import { removeComputePolicy, saveComputePolicy, saveSpaceCompute } from "./computeActions.ts";
import { loadComputePolicies, loadSpaceCompute, useCompute } from "./computeStore.ts";
import { instanceKey } from "./providerModel.ts";
import type { ProvidersSource } from "./providersStore.ts";

const WORKER_PROFILES: readonly WorkerProfileDto[] = ["coding", "analysis", "research", "ops"];
const DRIVER_OPTIONS: { value: DriverKindDto; label: string }[] = [
  { value: "claude", label: "Claude" },
  { value: "codex", label: "Codex" },
  { value: "acp", label: "ACP" },
  { value: "opencode", label: "OpenCode" },
  { value: "http", label: "HTTP" },
];
const COST_OPTIONS: { value: CostClassDto; label: string }[] = [
  { value: "included_quota", label: "Included quota" },
  { value: "metered_api", label: "Metered API" },
  { value: "local_free", label: "Local / free" },
];

const fmtCooldown = (ms: number) => (ms >= 60_000 ? `${Math.round(ms / 60_000)}m` : `${Math.round(ms / 1000)}s`);
const grantKey = (g: SpaceComputeGrantDto) => `${g.device}/${g.instanceId}`;

export default function ComputePolicyPanel({
  view,
  src,
  providersPage,
}: {
  view: "policies" | "grants";
  src: ProvidersSource;
  providersPage: ProvidersPage | null;
}) {
  return view === "grants" ? (
    <SpaceGrantsSection src={src} providersPage={providersPage} />
  ) : (
    <PoliciesSection src={src} providersPage={providersPage} />
  );
}

function PoliciesSection({ src, providersPage }: { src: ProvidersSource; providersPage: ProvidersPage | null }) {
  const { pushToast } = useToast();
  const compute = useCompute(src);
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const agents = useWorkspace((s) => s.state?.agents ?? []);
  const [editing, setEditing] = useState<{ id?: string; write: ComputePolicyWrite } | null>(null);
  const [deleting, setDeleting] = useState<{ id: string; label: string } | null>(null);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Dry-run routing & swarm gating preview state.
  const [previewSpace, setPreviewSpace] = useState(String(activeSpaceId || 1));
  const [previewPolicy, setPreviewPolicy] = useState("");
  const [actorKind, setActorKind] = useState<"team_lead" | "task_worker">("team_lead");
  const [actorAgent, setActorAgent] = useState("main");
  const [workerProfile, setWorkerProfile] = useState<WorkerProfileDto>("coding");
  const [workerTaskId, setWorkerTaskId] = useState("1");
  const [preferLowCost, setPreferLowCost] = useState(false);
  const [decomposable, setDecomposable] = useState(true);
  const [ultraRequested, setUltraRequested] = useState(true);
  const [estimatedParts, setEstimatedParts] = useState("3");
  const [estimatedTokens, setEstimatedTokens] = useState("60000");
  const [heterogeneous, setHeterogeneous] = useState(false);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [previewResult, setPreviewResult] = useState<ComputePreviewResponse | null>(null);

  useEffect(() => {
    loadComputePolicies(src);
  }, [src]);

  const byKey = useMemo(() => new Map((providersPage?.instances ?? []).map((i) => [instanceKey(i), i])), [providersPage?.instances]);
  const spaceOptions = useMemo(() => {
    const extra = spaces.filter((s) => s.id !== 1 && s.kind !== "agent").map((s) => ({ value: String(s.id), label: s.name }));
    return [{ value: "1", label: "Personal Space" }, ...extra];
  }, [spaces]);

  const openNew = () => {
    const first = providersPage?.instances[0];
    const driver =
      first?.driver === "claude" ||
      first?.driver === "acp" ||
      first?.driver === "codex" ||
      first?.driver === "opencode" ||
      first?.driver === "http"
        ? first.driver
        : "claude";
    setEditing({
      write: {
        label: "",
        maxCooldownMs: 3_600_000,
        allowCrossProviderHandoff: true,
        tiers: [
          {
            priority: 0,
            target: {
              device: first?.device ?? "server",
              instanceId: first?.id ?? "primary",
              driver,
              continuationFamily: first?.continuationFamily ?? "claude",
              model: first?.driver === "codex" ? "gpt-5.4" : "claude-sonnet-4-5",
              costClass: "included_quota",
              supportsNativeSwarm: first?.driver === "claude",
              supportsGuardedGate: true,
            },
          },
        ],
      },
    });
  };

  const handleDelete = async () => {
    if (!deleting) return;
    setBusy(true);
    setDeleteError(null);
    try {
      await removeComputePolicy(src, deleting.id);
      pushToast({ title: `Deleted ${deleting.label}`, tone: "info" });
      setDeleting(null);
    } catch (err) {
      const msg =
        apiErrorCode(err) === "policy_in_use"
          ? "Policy is referenced by a Space or Agent Brain. Reassign references before deleting."
          : err instanceof Error
            ? err.message
            : "Could not delete policy";
      setDeleteError(msg);
    } finally {
      setBusy(false);
    }
  };

  const runPreview = async () => {
    if (!src.client || src.preview) return;
    setPreviewLoading(true);
    setPreviewError(null);
    try {
      const res = await src.client.previewCompute({
        spaceId: Number(previewSpace) || 1,
        actor:
          actorKind === "team_lead"
            ? { kind: "team_lead", agentId: actorAgent || "main" }
            : { kind: "task_worker", profile: workerProfile, taskId: Math.max(1, Number(workerTaskId) || 1) },
        policyId: previewPolicy || null,
        preferLowCost,
        swarmDemand: {
          decomposable,
          ultraRequested,
          estimatedParts: Math.max(1, Number(estimatedParts) || 1),
          estimatedTokens: Math.max(0, Number(estimatedTokens) || 0),
          requiresHeterogeneousProfiles: heterogeneous,
        },
      });
      setPreviewResult(res);
    } catch (err) {
      setPreviewResult(null);
      setPreviewError(err instanceof Error ? err.message : "Could not simulate routing");
    } finally {
      setPreviewLoading(false);
    }
  };

  const swarm = previewResult?.swarm ?? null;

  return (
    <div data-testid="compute-policies-view" className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-caption text-[var(--eh-text-muted)]">
          Ordered cross-provider fallback tiers with hysteresis scoring and swarm gating.
        </span>
        <div className="flex items-center gap-2">
          <Button size="sm" onClick={openNew}>
            + Create policy
          </Button>
          <Button size="sm" variant="ghost" disabled={compute.policiesLoading} onClick={() => loadComputePolicies(src, 0)}>
            Refresh
          </Button>
        </div>
      </div>

      {compute.policiesError && <p className="text-caption text-[var(--eh-danger)]">{compute.policiesError}</p>}
      {compute.policies.length === 0 && !compute.policiesError && (
        <p className="text-caption text-[var(--eh-text-muted)]">
          {compute.policiesLoaded ? "No compute policies configured yet." : "Loading policies…"}
        </p>
      )}

      {compute.policies.map((policy) => (
        <Card key={policy.id} data-testid={`compute-policy-card-${policy.id}`} className="flex flex-col gap-3 p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-list font-semibold text-[var(--eh-text)]">{policy.label}</span>
              <span className="font-mono text-micro text-[var(--eh-text-faint)]">{policy.id}</span>
              <Badge tone="neutral">{policy.allowCrossProviderHandoff ? "Cross-provider handoff" : "Same-family only"}</Badge>
              <Badge tone="neutral">Max cooldown {fmtCooldown(policy.maxCooldownMs)}</Badge>
            </div>
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                onClick={() =>
                  setEditing({
                    id: policy.id,
                    write: {
                      id: policy.id,
                      label: policy.label,
                      tiers: policy.tiers.map((t) => ({ ...t, target: { ...t.target } })),
                      maxCooldownMs: policy.maxCooldownMs,
                      allowCrossProviderHandoff: policy.allowCrossProviderHandoff,
                    },
                  })
                }
              >
                Edit
              </Button>
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  setDeleteError(null);
                  setDeleting({ id: policy.id, label: policy.label });
                }}
              >
                Delete
              </Button>
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {[...policy.tiers]
              .sort((a, b) => a.priority - b.priority)
              .map((tier, idx) => {
                const inst = byKey.get(`${tier.target.device}/${tier.target.instanceId}`);
                return (
                  <span
                    key={`${tier.priority}-${tier.target.device}-${tier.target.instanceId}-${tier.target.model}`}
                    className="inline-flex items-center gap-1.5 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2.5 py-1 text-caption text-[var(--eh-text)]"
                  >
                    <span className="font-mono text-micro text-[var(--eh-text-faint)]">#{idx}</span>
                    {inst && <ProviderBadge instance={inst} size="sm" />}
                    <span>{tier.target.driver}</span>
                    <span className="font-mono">{tier.target.model}</span>
                    <span className="text-[var(--eh-text-muted)]">({tier.target.device})</span>
                    {tier.target.costClass && <Badge tone="neutral">{tier.target.costClass.replace(/_/g, " ")}</Badge>}
                    {tier.target.supportsNativeSwarm && <Badge tone="neutral">Native swarm</Badge>}
                    {tier.optInOnly && <Badge tone="neutral">Opt-in</Badge>}
                  </span>
                );
              })}
          </div>
        </Card>
      ))}

      {/* Quota Hysteresis & Swarm Gating Preview */}
      <Card data-testid="compute-preview-panel" className="flex flex-col gap-3 p-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
            <Icon name="activity" className="h-4 w-4 text-[var(--eh-text-muted)]" />
            <span>Routing &amp; Swarm Gating Preview</span>
          </div>
          <Button
            size="sm"
            variant="secondary"
            data-testid="compute-preview-run"
            loading={previewLoading}
            disabled={!src.client || src.preview}
            onClick={() => {
              runPreview().catch(() => undefined);
            }}
          >
            Simulate routing
          </Button>
        </div>
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-4">
          <Select label="Space" value={previewSpace} onChange={setPreviewSpace} options={spaceOptions} />
          <Select
            label="Policy"
            value={previewPolicy}
            onChange={setPreviewPolicy}
            options={[{ value: "", label: "Default" }, ...compute.policies.map((p) => ({ value: p.id, label: p.label }))]}
          />
          <SegmentedControl
            size="sm"
            aria-label="Actor kind"
            value={actorKind}
            onChange={setActorKind}
            options={[
              { value: "team_lead", label: "Team Lead" },
              { value: "task_worker", label: "Task Worker" },
            ]}
          />
          {actorKind === "team_lead" ? (
            <Select
              label="Agent"
              value={actorAgent}
              onChange={setActorAgent}
              options={[
                { value: "main", label: "main" },
                ...agents.filter((a) => a.id !== "main").map((a) => ({ value: a.id, label: a.name })),
              ]}
            />
          ) : (
            <div className="flex items-end gap-2">
              <div className="min-w-0 flex-1">
                <Select
                  label="Profile"
                  value={workerProfile}
                  onChange={(v) => setWorkerProfile(v)}
                  options={WORKER_PROFILES.map((p) => ({ value: p, label: p }))}
                />
              </div>
              <div className="w-16">
                <Input label="Task #" inputSize="sm" value={workerTaskId} onChange={(e) => setWorkerTaskId(e.target.value)} />
              </div>
            </div>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-4 text-caption">
          <Checkbox label="Prefer low cost" checked={preferLowCost} onCheckedChange={setPreferLowCost} />
          <Checkbox label="Decomposable" checked={decomposable} onCheckedChange={setDecomposable} />
          <Checkbox label="Ultra requested" checked={ultraRequested} onCheckedChange={setUltraRequested} />
          <Checkbox label="Heterogeneous profiles" checked={heterogeneous} onCheckedChange={setHeterogeneous} />
          <div className="w-20">
            <Input label="Parts" inputSize="sm" value={estimatedParts} onChange={(e) => setEstimatedParts(e.target.value)} />
          </div>
          <div className="w-28">
            <Input label="Est. tokens" inputSize="sm" value={estimatedTokens} onChange={(e) => setEstimatedTokens(e.target.value)} />
          </div>
        </div>
        {previewError && <p className="text-caption text-[var(--eh-danger)]">{previewError}</p>}
        {previewResult && (
          <div className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3 text-caption">
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-semibold text-[var(--eh-text)]">
                {previewResult.selected.driver} · {previewResult.selected.model}
              </span>
              <span className="text-[var(--eh-text-muted)]">
                ({previewResult.selected.device}/{previewResult.selected.instanceId})
              </span>
              <Badge tone="neutral">Score {previewResult.score.toFixed(2)}</Badge>
              <Badge tone={previewResult.requiresCrossEngineHandoff ? "warn" : "neutral"}>
                {previewResult.requiresCrossEngineHandoff ? "Cross-engine handoff" : "Same family"}
              </Badge>
            </div>
            {swarm && (
              <div data-testid="compute-preview-swarm" className="flex flex-wrap items-center gap-2">
                {swarm.mode.mode === "single" && (
                  <>
                    <Badge tone="neutral">Single</Badge>
                    {swarm.mode.downgradeReason && <Badge tone="warn">{swarm.mode.downgradeReason}</Badge>}
                    {swarm.mode.tokenBudget != null && <span>{swarm.mode.tokenBudget} tok</span>}
                  </>
                )}
                {swarm.mode.mode === "native_swarm" && (
                  <>
                    <Badge tone="neutral">NativeSwarm</Badge>
                    <span>{swarm.mode.maxParallel} parallel</span>
                    <span>{swarm.mode.tokenBudget} tok</span>
                    {swarm.mode.allowSubagentModelDowngrade && <Badge tone="neutral">Subagent downgrade</Badge>}
                  </>
                )}
                {swarm.mode.mode === "macro_dag" && (
                  <>
                    <Badge tone="neutral">MacroDag</Badge>
                    <span>{swarm.mode.maxParallelLanes} lanes</span>
                    <span>{swarm.mode.perLaneTokenBudget} tok/lane</span>
                    {swarm.mode.allowCrossProviderLanes && <Badge tone="neutral">Cross-provider lanes</Badge>}
                  </>
                )}
                {swarm.requiresOwnerApproval && <Badge tone="warn">Requires owner approval</Badge>}
                <span className="text-[var(--eh-text-muted)]">{swarm.reason}</span>
              </div>
            )}
          </div>
        )}
      </Card>

      {editing && (
        <PolicyEditorDialog
          existingId={editing.id}
          initial={editing.write}
          src={src}
          providersPage={providersPage}
          onClose={() => setEditing(null)}
        />
      )}

      {deleting && (
        <Dialog
          open
          onOpenChange={(o) => !o && !busy && setDeleting(null)}
          size="sm"
          title={`Delete ${deleting.label}?`}
          description="Spaces or Agent Brains referencing this policy must be reassigned first."
          footer={
            <>
              <Button variant="ghost" disabled={busy} onClick={() => setDeleting(null)}>
                Cancel
              </Button>
              <Button
                variant="danger"
                loading={busy}
                onClick={() => {
                  handleDelete().catch(() => undefined);
                }}
              >
                Delete policy
              </Button>
            </>
          }
        >
          {deleteError && (
            <p data-testid="delete-policy-error" className="text-caption text-[var(--eh-danger)]">
              {deleteError}
            </p>
          )}
        </Dialog>
      )}
    </div>
  );
}

function PolicyEditorDialog({
  existingId,
  initial,
  src,
  providersPage,
  onClose,
}: {
  existingId?: string;
  initial: ComputePolicyWrite;
  src: ProvidersSource;
  providersPage: ProvidersPage | null;
  onClose: () => void;
}) {
  const { pushToast } = useToast();
  const [label, setLabel] = useState(initial.label);
  const [cooldownSecs, setCooldownSecs] = useState(String(Math.round((initial.maxCooldownMs ?? 3_600_000) / 1000)));
  const [allowHandoff, setAllowHandoff] = useState(initial.allowCrossProviderHandoff);
  const [tiers, setTiers] = useState<PolicyTierDto[]>(initial.tiers);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const instances = providersPage?.instances ?? [];

  const updateTier = (idx: number, patch: Partial<PolicyTierDto>) =>
    setTiers((cur) => cur.map((t, i) => (i === idx ? { ...t, ...patch } : t)));
  const updateTarget = (idx: number, patch: Partial<PolicyTierDto["target"]>) =>
    setTiers((cur) => cur.map((t, i) => (i === idx ? { ...t, target: { ...t.target, ...patch } } : t)));
  const moveTier = (idx: number, delta: number) =>
    setTiers((cur) => {
      const next = [...cur];
      const targetIdx = idx + delta;
      if (targetIdx < 0 || targetIdx >= next.length) return cur;
      const [item] = next.splice(idx, 1);
      if (item) next.splice(targetIdx, 0, item);
      return next.map((t, i) => ({ ...t, priority: i }));
    });

  const addTier = () => {
    const inst = instances[0];
    const driver =
      inst?.driver === "claude" ||
      inst?.driver === "acp" ||
      inst?.driver === "codex" ||
      inst?.driver === "opencode" ||
      inst?.driver === "http"
        ? inst.driver
        : "codex";
    setTiers((cur) => [
      ...cur,
      {
        priority: cur.length,
        target: {
          device: inst?.device ?? "server",
          instanceId: inst?.id ?? `tier-${cur.length + 1}`,
          driver,
          continuationFamily: inst?.continuationFamily ?? "codex:gpt",
          model: inst?.driver === "claude" ? "claude-sonnet-4-5" : "gpt-5.4",
          costClass: "included_quota",
          supportsNativeSwarm: inst?.driver === "claude",
          supportsGuardedGate: true,
        },
      },
    ]);
  };

  const handleSave = async () => {
    if (!label.trim() || tiers.length === 0) return;
    setSaving(true);
    setError(null);
    try {
      await saveComputePolicy(
        src,
        {
          ...(existingId ? { id: existingId } : {}),
          label: label.trim(),
          maxCooldownMs: Math.max(1000, (Number(cooldownSecs) || 3600) * 1000),
          allowCrossProviderHandoff: allowHandoff,
          tiers: tiers.map((t, i) => ({ ...t, priority: i })),
        },
        existingId,
      );
      pushToast({ title: existingId ? "Updated compute policy" : "Created compute policy", tone: "success" });
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not save policy");
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && !saving && onClose()}
      title={existingId ? "Edit Compute Policy" : "Create Compute Policy"}
      description="Define priority tiers spanning one or more provider drivers."
      data-testid="compute-policy-dialog"
      footer={
        <>
          <Button variant="ghost" disabled={saving} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={saving}
            disabled={!label.trim() || tiers.length === 0 || tiers.some((t) => !t.target.model.trim())}
            onClick={() => {
              handleSave().catch(() => undefined);
            }}
          >
            Save policy
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          <Input label="Label" value={label} onChange={(e) => setLabel(e.target.value)} placeholder="e.g. Coding fallback" />
          <Input label="Max cooldown (seconds)" value={cooldownSecs} onChange={(e) => setCooldownSecs(e.target.value)} placeholder="3600" />
        </div>
        <Switch checked={allowHandoff} onCheckedChange={setAllowHandoff} label="Allow cross-provider handoff" />
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between">
            <span className="text-caption font-medium text-[var(--eh-text-muted)]">Priority tiers</span>
            <Button size="sm" variant="secondary" onClick={addTier}>
              + Add tier
            </Button>
          </div>
          {tiers.map((tier, idx) => (
            <div
              key={`${idx}-${tier.target.device}-${tier.target.instanceId}`}
              className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] p-2.5"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="font-mono text-caption text-[var(--eh-text-muted)]">Tier #{idx}</span>
                <div className="flex items-center gap-1">
                  <Button size="sm" variant="ghost" disabled={idx === 0} onClick={() => moveTier(idx, -1)}>
                    ↑
                  </Button>
                  <Button size="sm" variant="ghost" disabled={idx === tiers.length - 1} onClick={() => moveTier(idx, 1)}>
                    ↓
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={tiers.length <= 1}
                    onClick={() => setTiers((cur) => cur.filter((_, i) => i !== idx))}
                  >
                    Remove
                  </Button>
                </div>
              </div>
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <Input
                  label="Device"
                  inputSize="sm"
                  value={tier.target.device}
                  onChange={(e) => updateTarget(idx, { device: e.target.value })}
                />
                <Input
                  label="Instance ID"
                  inputSize="sm"
                  value={tier.target.instanceId}
                  onChange={(e) => updateTarget(idx, { instanceId: e.target.value })}
                />
                <Select
                  label="Driver"
                  value={tier.target.driver}
                  onChange={(v) => updateTarget(idx, { driver: v, continuationFamily: v })}
                  options={DRIVER_OPTIONS}
                />
                <Input
                  label="Model"
                  inputSize="sm"
                  monospace
                  value={tier.target.model}
                  onChange={(e) => updateTarget(idx, { model: e.target.value })}
                />
                <Input
                  label="Continuation family"
                  inputSize="sm"
                  monospace
                  value={tier.target.continuationFamily}
                  onChange={(e) => updateTarget(idx, { continuationFamily: e.target.value })}
                />
                <Select
                  label="Cost class"
                  value={tier.target.costClass ?? "included_quota"}
                  onChange={(v) => updateTarget(idx, { costClass: v })}
                  options={COST_OPTIONS}
                />
              </div>
              <div className="flex flex-wrap gap-4">
                <Checkbox
                  label="Supports native swarm"
                  checked={Boolean(tier.target.supportsNativeSwarm)}
                  onCheckedChange={(v) => updateTarget(idx, { supportsNativeSwarm: v })}
                />
                <Checkbox
                  label="Opt-in only"
                  checked={Boolean(tier.optInOnly)}
                  onCheckedChange={(v) => updateTier(idx, { optInOnly: v })}
                />
              </div>
            </div>
          ))}
        </div>
        {error && <p className="text-caption text-[var(--eh-danger)]">{error}</p>}
      </div>
    </Dialog>
  );
}

function SpaceGrantsSection({ src, providersPage }: { src: ProvidersSource; providersPage: ProvidersPage | null }) {
  const { pushToast } = useToast();
  const spaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const compute = useCompute(src);
  const [spaceId, setSpaceId] = useState(String(activeSpaceId || 1));
  const numericSpaceId = Number(spaceId) || 1;

  useEffect(() => {
    loadComputePolicies(src);
    loadSpaceCompute(src, numericSpaceId, 0);
  }, [numericSpaceId, src]);

  const current = compute.spaceCompute[numericSpaceId];
  const [grants, setGrants] = useState<SpaceComputeGrantDto[]>([]);
  const [defaultChatPolicyId, setDefaultChatPolicyId] = useState("");
  const [workerPolicies, setWorkerPolicies] = useState<Partial<Record<WorkerProfileDto, string>>>({});
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setGrants(current?.grants ?? []);
    setDefaultChatPolicyId(current?.defaultChatPolicyId ?? "");
    setWorkerPolicies(current?.workerPolicies ?? {});
    setError(null);
  }, [current, numericSpaceId]);

  const instances = providersPage?.instances ?? [];
  const knownKeys = new Set(instances.map(instanceKey));
  const extraGrants = grants.filter((g) => !knownKeys.has(grantKey(g)));
  const grantedSet = new Set(grants.map(grantKey));
  const toggleGrant = (grant: SpaceComputeGrantDto, enabled: boolean) => {
    const key = grantKey(grant);
    setGrants((cur) => (enabled ? (cur.some((g) => grantKey(g) === key) ? cur : [...cur, grant]) : cur.filter((g) => grantKey(g) !== key)));
  };

  const spaceOptions = [
    { value: "1", label: "Personal Space" },
    ...spaces.filter((s) => s.id !== 1 && s.kind !== "agent").map((s) => ({ value: String(s.id), label: s.name })),
  ];
  const policyOptions = [{ value: "", label: "None" }, ...compute.policies.map((p) => ({ value: p.id, label: p.label }))];

  const handleSave = async () => {
    setSaving(true);
    setError(null);
    try {
      const cleanedWorkers: Partial<Record<WorkerProfileDto, string>> = {};
      for (const profile of WORKER_PROFILES) {
        const val = workerPolicies[profile];
        if (val) cleanedWorkers[profile] = val;
      }
      await saveSpaceCompute(src, numericSpaceId, {
        grants,
        defaultChatPolicyId: defaultChatPolicyId || null,
        workerPolicies: cleanedWorkers,
      });
      pushToast({ title: "Saved Space compute grants", tone: "success" });
    } catch (err) {
      const msg =
        apiErrorCode(err) === "space_compute_denied"
          ? "One or more selected targets are denied to this Space."
          : err instanceof Error
            ? err.message
            : "Could not save Space compute settings";
      setError(msg);
    } finally {
      setSaving(false);
    }
  };

  return (
    <div data-testid="space-compute-grants-view" className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="w-[220px]">
          <Select label="Space" value={spaceId} onChange={setSpaceId} options={spaceOptions} />
        </div>
        <div className="flex items-center gap-2">
          <Badge tone="neutral">{current?.explicitGrants ? "Explicit grants enforced" : "Default grants"}</Badge>
          <Button
            size="sm"
            variant="primary"
            loading={saving}
            onClick={() => {
              handleSave().catch(() => undefined);
            }}
          >
            Save Space compute
          </Button>
        </div>
      </div>

      <Card className="flex flex-col gap-2.5 p-3.5">
        <div className="text-caption font-semibold text-[var(--eh-text)]">Permitted Provider Instances</div>
        {instances.length === 0 && extraGrants.length === 0 && (
          <p className="text-caption text-[var(--eh-text-muted)]">No provider instances discovered.</p>
        )}
        {instances.map((inst) => {
          const g = { device: inst.device, instanceId: inst.id };
          const key = grantKey(g);
          return (
            <div
              key={key}
              data-testid={`space-grant-${key}`}
              className="flex items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3 py-2"
            >
              <div className="flex min-w-0 items-center gap-2">
                <ProviderBadge instance={inst} size="sm" />
                <div className="min-w-0">
                  <div className="truncate text-caption font-medium text-[var(--eh-text)]">{inst.label}</div>
                  <div className="truncate font-mono text-micro text-[var(--eh-text-muted)]">
                    {inst.device} / {inst.id}
                  </div>
                </div>
              </div>
              <Switch
                checked={grantedSet.has(key)}
                aria-label={`Grant ${inst.label} to Space`}
                onCheckedChange={(on) => toggleGrant(g, on)}
              />
            </div>
          );
        })}
        {extraGrants.map((g) => {
          const key = grantKey(g);
          return (
            <div
              key={key}
              data-testid={`space-grant-${key}`}
              className="flex items-center justify-between gap-3 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3 py-2"
            >
              <span className="font-mono text-caption text-[var(--eh-text)]">{key}</span>
              <Switch checked aria-label={`Grant ${key} to Space`} onCheckedChange={(on) => toggleGrant(g, on)} />
            </div>
          );
        })}
      </Card>

      <Card className="flex flex-col gap-3 p-3.5">
        <div className="text-caption font-semibold text-[var(--eh-text)]">Default Compute Policies</div>
        <div data-testid="space-default-chat-policy">
          <Select
            label="Default Team Lead chat policy"
            value={defaultChatPolicyId}
            onChange={setDefaultChatPolicyId}
            options={policyOptions}
          />
        </div>
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          {WORKER_PROFILES.map((profile) => (
            <div key={profile} data-testid={`space-worker-policy-${profile}`}>
              <Select
                label={`Worker profile: ${profile}`}
                value={workerPolicies[profile] ?? ""}
                onChange={(val) => setWorkerPolicies((cur) => ({ ...cur, [profile]: val }))}
                options={policyOptions}
              />
            </div>
          ))}
        </div>
      </Card>

      {error && <p className="text-caption text-[var(--eh-danger)]">{error}</p>}
    </div>
  );
}
