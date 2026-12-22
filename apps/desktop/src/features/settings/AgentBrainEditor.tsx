import { useEffect, useMemo, useState, type ReactNode } from "react";
import { apiErrorCode } from "@/api/client.ts";
import type { AccessMode, Agent, AgentBrainView, ComputeTargetDto, CostClassDto, ProviderInstance } from "@/api/types.ts";
import { Button, Icon, Input, Select, cn, useToast } from "@/design-system/index.ts";
import { saveAgentBrain } from "@/features/providers/computeActions.ts";
import { loadAgentBrain, loadComputePolicies, loadSpaceCompute, useCompute } from "@/features/providers/computeStore.ts";
import { instanceKey } from "@/features/providers/providerModel.ts";
import { loadProviders, useProviders } from "@/features/providers/providersStore.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { friendlyBrainSummary } from "./agentFriendly.ts";
import { AdvancedAiToggle, CAP_CLS, COL2, COL3, DIV_TOP, GRID2 } from "./TeammateSections.tsx";

export interface AgentBrainEditorProps {
  agent: Agent;
  spaceName: string;
  onSaved?: (brain: AgentBrainView) => void;
  defaultExpanded?: boolean;
  embedded?: boolean;
  advancedExtras?: ReactNode;
}

const MODE_OPTIONS = [
  { value: "", label: "Default" },
  { value: "supervised", label: "Supervised" },
  { value: "auto-edits", label: "Auto-edits" },
  { value: "auto", label: "Auto" },
  { value: "full", label: "Full access" },
];
const EFFORT_OPTIONS = [
  { value: "", label: "Default" },
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
  { value: "xhigh", label: "Extra" },
];
const COST_OPTIONS: { value: CostClassDto; label: string }[] = [
  { value: "included_quota", label: "Included quota" },
  { value: "metered_api", label: "Metered API" },
  { value: "local_free", label: "Local / free" },
];
const CHK_CLS = "flex items-start gap-2 text-caption text-[var(--eh-text)]";
const SUB_CLS = "text-caption font-semibold text-[var(--eh-text-muted)]";

function buildTarget(
  key: string,
  model: string,
  inst: ProviderInstance | null,
  saved: ComputeTargetDto | null | undefined,
  costClass: CostClassDto,
  options?: Record<string, string>,
): ComputeTargetDto | null {
  const clean = model.trim();
  if (!key || !clean) return null;
  const [fbDev, fbInst] = key.split("/");
  const driver = inst?.driver ?? saved?.driver ?? "claude";
  return {
    device: inst?.device ?? fbDev ?? "server",
    instanceId: inst?.id ?? fbInst ?? key,
    driver,
    continuationFamily: inst?.continuationFamily ?? saved?.continuationFamily ?? "claude",
    model: clean,
    ...(options ? { options } : {}),
    costClass,
    supportsNativeSwarm: saved?.supportsNativeSwarm ?? driver === "claude",
    supportsGuardedGate: true,
  };
}

/** Lazy AI & Speed (Advanced) model editor bound to `/api/agents/{id}/brain`, collapsed by default. */
export default function AgentBrainEditor({
  agent,
  spaceName,
  onSaved,
  defaultExpanded = false,
  embedded = false,
  advancedExtras,
}: AgentBrainEditorProps) {
  const { pushToast } = useToast();
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const src = useMemo(() => ({ client, preview }), [client, preview]);
  const compute = useCompute(src);
  const providers = useProviders(src);
  const spaceId = agent.homeSpace ?? 1;

  useEffect(() => {
    loadAgentBrain(src, agent.id, 0);
    loadComputePolicies(src);
    loadSpaceCompute(src, spaceId);
    loadProviders(src);
  }, [agent.id, spaceId, src]);

  const savedBrain = compute.agentBrains[agent.id] ?? agent.brain ?? null;
  const spaceCompute = compute.spaceCompute[spaceId] ?? null;
  const instances = providers.page?.instances ?? [];
  const summary = friendlyBrainSummary(savedBrain, compute.policies);

  const [open, setOpen] = useState(defaultExpanded);
  const [primaryKey, setPrimaryKey] = useState("");
  const [model, setModel] = useState("");
  const [costClass, setCostClass] = useState<CostClassDto>("included_quota");
  const [workKey, setWorkKey] = useState("");
  const [workModel, setWorkModel] = useState("");
  const [workEffort, setWorkEffort] = useState("");
  const [lowEffortEvents, setLowEffortEvents] = useState(false);
  const [strictProvider, setStrictProvider] = useState(false);
  const [policyId, setPolicyId] = useState("");
  const [mode, setMode] = useState<AccessMode | "">("");
  const [effort, setEffort] = useState("");
  const [thinking, setThinking] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setError(null);
    const p = savedBrain?.primary;
    setPrimaryKey(p ? `${p.device}/${p.instanceId}` : "");
    setModel(p?.model ?? "");
    setCostClass(p?.costClass ?? "included_quota");
    const w = savedBrain?.work;
    setWorkKey(w ? `${w.device}/${w.instanceId}` : "");
    setWorkModel(w?.model ?? "");
    setWorkEffort(savedBrain?.workOptions?.effort ?? "");
    setLowEffortEvents(Boolean(savedBrain?.lowEffortEvents));
    setStrictProvider(Boolean(savedBrain?.strictProvider));
    setPolicyId(savedBrain?.policyId ?? "");
    setMode(savedBrain?.mode ?? "");
    setEffort(savedBrain?.options?.effort ?? "");
    setThinking(savedBrain?.options?.thinking ?? "");
  }, [agent.id, savedBrain]);

  const selPrimary = instances.find((i) => instanceKey(i) === primaryKey) ?? null;
  const selWork = instances.find((i) => instanceKey(i) === workKey) ?? null;
  const hasGrant = (k: string) => (spaceCompute?.grants ?? []).some((g) => `${g.device}/${g.instanceId}` === k);
  const ungranted = Boolean(spaceCompute?.explicitGrants && ((primaryKey && !hasGrant(primaryKey)) || (workKey && !hasGrant(workKey))));

  const handleSave = async () => {
    setSaving(true);
    setError(null);
    try {
      const options: Record<string, string> = {};
      if (effort) options.effort = effort;
      if (thinking.trim()) options.thinking = thinking.trim();
      const workOptions: Record<string, string> = workEffort ? { effort: workEffort } : {};
      const saved = await saveAgentBrain(src, agent.id, {
        primary: buildTarget(primaryKey, model, selPrimary, savedBrain?.primary, costClass),
        policyId: policyId || null,
        options,
        work: buildTarget(workKey, workModel, selWork, savedBrain?.work, costClass, workOptions),
        workOptions,
        lowEffortEvents,
        strictProvider,
        mode: mode || null,
      });
      pushToast({ title: `Saved AI settings for ${agent.name}`, tone: "success" });
      onSaved?.(saved);
    } catch (err) {
      const msg =
        apiErrorCode(err) === "space_compute_denied"
          ? `This compute target is not granted to ${spaceName}. Grant it in Settings -> Providers -> Space Grants first.`
          : err instanceof Error
            ? err.message
            : "Could not save AI settings";
      setError(msg);
      pushToast({ title: "Could not save AI settings", description: msg, tone: "danger" });
    } finally {
      setSaving(false);
    }
  };

  const instOpts = (empty: string, key: string, sel: ProviderInstance | null) => [
    { value: "", label: empty },
    ...instances.map((i) => ({ value: instanceKey(i), label: `${i.label} (${i.device})` })),
    ...(key && !sel ? [{ value: key, label: key }] : []),
  ];
  const policyOptions = [{ value: "", label: "Space default" }, ...compute.policies.map((p) => ({ value: p.id, label: p.label }))];

  const body = (
    <div className={cn(COL3, !embedded && DIV_TOP)}>
      <div className={COL2}>
        <span className={SUB_CLS}>Chat &amp; Orchestration</span>
        <div className={GRID2}>
          <Select
            label="Primary target"
            value={primaryKey}
            onChange={setPrimaryKey}
            options={instOpts("Automatic (use policy)", primaryKey, selPrimary)}
          />
          <div data-testid="agent-brain-policy-select">
            <Select label="Fallback policy" value={policyId} onChange={setPolicyId} options={policyOptions} />
          </div>
        </div>
        {primaryKey && (
          <div className={GRID2}>
            <Input
              data-testid="agent-brain-model-input"
              label="Primary model"
              inputSize="sm"
              monospace
              value={model}
              onChange={(e) => setModel(e.target.value)}
              placeholder="e.g. gemini-helium"
            />
            <Select label="Cost class" value={costClass} onChange={(v) => setCostClass(v)} options={COST_OPTIONS} />
          </div>
        )}
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
          <Select label="Access mode" value={mode} onChange={(v) => setMode(v)} options={MODE_OPTIONS} />
          <Select label="Thinking / Effort" value={effort} onChange={setEffort} options={EFFORT_OPTIONS} />
          <Input
            label="Thinking option"
            inputSize="sm"
            value={thinking}
            onChange={(e) => setThinking(e.target.value)}
            placeholder="Optional"
          />
        </div>
        <label className={CHK_CLS}>
          <input
            type="checkbox"
            data-testid="agent-brain-low-effort-events"
            className="mt-0.5"
            checked={lowEffortEvents}
            onChange={(e) => setLowEffortEvents(e.target.checked)}
          />
          <span>
            <span className="font-medium">Fast background checks</span>
            <span className="block text-[var(--eh-text-muted)]">Use Low thinking on quiet watch &amp; event checks</span>
          </span>
        </label>
      </div>

      <div className={cn(COL2, DIV_TOP)}>
        <span className={SUB_CLS}>Threads &amp; Deep Work</span>
        <div className={GRID2}>
          <Select
            label="Work target"
            value={workKey}
            onChange={setWorkKey}
            options={instOpts("Space worker policy (default)", workKey, selWork)}
          />
          {workKey && <Select label="Work thinking / effort" value={workEffort} onChange={setWorkEffort} options={EFFORT_OPTIONS} />}
        </div>
        {workKey && (
          <Input
            data-testid="agent-brain-work-model-input"
            label="Work model"
            inputSize="sm"
            monospace
            value={workModel}
            onChange={(e) => setWorkModel(e.target.value)}
            placeholder="e.g. gemini-neon"
          />
        )}
        <label className={CHK_CLS}>
          <input
            type="checkbox"
            data-testid="agent-brain-strict-provider"
            className="mt-0.5"
            checked={strictProvider}
            onChange={(e) => setStrictProvider(e.target.checked)}
          />
          <span>
            <span className="font-medium">Stay on selected provider</span>
            <span className="block text-[var(--eh-text-muted)]">Never fall back to another AI provider</span>
          </span>
        </label>
      </div>

      {ungranted && (
        <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-warn-soft)] px-2.5 py-1.5 text-caption text-[var(--eh-warn)]">
          <Icon name="alert-triangle" className="h-3.5 w-3.5 shrink-0" />
          <span>Not granted to {spaceName} — save will require a Space compute grant.</span>
        </div>
      )}
      {error && (
        <p data-testid="agent-brain-error" className="text-caption text-[var(--eh-danger)]">
          {error}
        </p>
      )}
      <div className="flex justify-end">
        <Button
          size="sm"
          variant="secondary"
          data-testid="agent-brain-save"
          loading={saving}
          disabled={Boolean((primaryKey && !model.trim()) || (workKey && !workModel.trim()))}
          onClick={() => {
            handleSave().catch(() => undefined);
          }}
        >
          Save AI settings
        </Button>
      </div>

      {advancedExtras}
      {!embedded && !advancedExtras && (
        <div
          data-testid="agent-brain-agent-id"
          className={cn("flex items-center justify-between border-t border-[var(--eh-border-subtle)] pt-2.5", CAP_CLS)}
        >
          <span>Agent ID</span>
          <code className="text-micro text-[var(--eh-text)]">{agent.id}</code>
        </div>
      )}
    </div>
  );

  if (embedded) {
    return (
      <div data-testid="agent-brain-editor" className={COL3}>
        {body}
      </div>
    );
  }
  return (
    <div
      data-testid="agent-brain-editor"
      className={cn(COL3, "rounded-[var(--eh-radius-card)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-3")}
    >
      <AdvancedAiToggle open={open} summary={summary} testId="agent-advanced-ai-toggle" onToggle={() => setOpen((cur) => !cur)} />
      {open && body}
    </div>
  );
}
