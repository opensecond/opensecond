import { useEffect, useMemo, useState } from "react";
import { apiErrorCode } from "@/api/client.ts";
import type { AccessMode, Agent, AgentBrainView, CostClassDto } from "@/api/types.ts";
import { Badge, Button, Icon, Input, Select, useToast } from "@/design-system/index.ts";
import { saveAgentBrain } from "@/features/providers/computeActions.ts";
import { loadAgentBrain, loadComputePolicies, loadSpaceCompute, useCompute } from "@/features/providers/computeStore.ts";
import { instanceKey } from "@/features/providers/providerModel.ts";
import { loadProviders, useProviders } from "@/features/providers/providersStore.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

export interface AgentBrainEditorProps {
  agent: Agent;
  spaceName: string;
  onSaved?: (brain: AgentBrainView) => void;
}

const MODE_OPTIONS: { value: string; label: string }[] = [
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

/** Lazy persistent Brain compute editor bound to `/api/agents/{id}/brain`. */
export default function AgentBrainEditor({ agent, spaceName, onSaved }: AgentBrainEditorProps) {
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

  const [primaryKey, setPrimaryKey] = useState("");
  const [model, setModel] = useState("");
  const [costClass, setCostClass] = useState<CostClassDto>("included_quota");
  const [workKey, setWorkKey] = useState("");
  const [workModel, setWorkModel] = useState("");
  const [workEffort, setWorkEffort] = useState("");
  const [lowEffortEvents, setLowEffortEvents] = useState(false);
  const [strictProvider, setStrictProvider] = useState(false);
  const [policyId, setPolicyId] = useState("");
  const [mode, setMode] = useState<AccessMode>("");
  const [effort, setEffort] = useState("");
  const [thinking, setThinking] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setError(null);
    if (savedBrain?.primary) {
      setPrimaryKey(`${savedBrain.primary.device}/${savedBrain.primary.instanceId}`);
      setModel(savedBrain.primary.model);
      setCostClass(savedBrain.primary.costClass ?? "included_quota");
    } else {
      setPrimaryKey("");
      setModel("");
      setCostClass("included_quota");
    }
    if (savedBrain?.work) {
      setWorkKey(`${savedBrain.work.device}/${savedBrain.work.instanceId}`);
      setWorkModel(savedBrain.work.model);
    } else {
      setWorkKey("");
      setWorkModel("");
    }
    setWorkEffort(savedBrain?.workOptions?.effort ?? "");
    setLowEffortEvents(Boolean(savedBrain?.lowEffortEvents));
    setStrictProvider(Boolean(savedBrain?.strictProvider));
    setPolicyId(savedBrain?.policyId ?? "");
    setMode(savedBrain?.mode ?? "");
    setEffort(savedBrain?.options?.effort ?? "");
    setThinking(savedBrain?.options?.thinking ?? "");
  }, [agent.id, savedBrain]);

  const selectedInstance = instances.find((i) => instanceKey(i) === primaryKey) ?? null;
  const selectedWorkInstance = instances.find((i) => instanceKey(i) === workKey) ?? null;
  const ungranted = Boolean(
    (primaryKey &&
      spaceCompute?.explicitGrants &&
      !(spaceCompute.grants ?? []).some((g) => `${g.device}/${g.instanceId}` === primaryKey)) ||
    (workKey && spaceCompute?.explicitGrants && !(spaceCompute.grants ?? []).some((g) => `${g.device}/${g.instanceId}` === workKey)),
  );

  const handleSave = async () => {
    setSaving(true);
    setError(null);
    try {
      const options: Record<string, string> = {};
      if (effort) options.effort = effort;
      if (thinking.trim()) options.thinking = thinking.trim();
      const [fallbackDevice, fallbackInstance] = primaryKey ? primaryKey.split("/") : ["", ""];
      const primary =
        primaryKey && model.trim()
          ? {
              device: selectedInstance?.device ?? fallbackDevice ?? "server",
              instanceId: selectedInstance?.id ?? fallbackInstance ?? primaryKey,
              driver: selectedInstance?.driver ?? savedBrain?.primary?.driver ?? "claude",
              continuationFamily: selectedInstance?.continuationFamily ?? savedBrain?.primary?.continuationFamily ?? "claude",
              model: model.trim(),
              costClass,
              supportsNativeSwarm: savedBrain?.primary?.supportsNativeSwarm ?? selectedInstance?.driver === "claude",
              supportsGuardedGate: true,
            }
          : null;
      const workOptions: Record<string, string> = {};
      if (workEffort) workOptions.effort = workEffort;
      const [fallbackWorkDevice, fallbackWorkInstance] = workKey ? workKey.split("/") : ["", ""];
      const toDriverKind = (raw: string | undefined): "claude" | "acp" | "codex" | "opencode" | "http" =>
        raw === "claude" || raw === "acp" || raw === "codex" || raw === "opencode" || raw === "http" ? raw : "claude";
      const safePrimary = primary ? { ...primary, driver: toDriverKind(primary.driver) } : null;
      const workDriver = toDriverKind(selectedWorkInstance?.driver ?? savedBrain?.work?.driver);
      const work =
        workKey && workModel.trim()
          ? {
              device: selectedWorkInstance?.device ?? fallbackWorkDevice ?? "server",
              instanceId: selectedWorkInstance?.id ?? fallbackWorkInstance ?? workKey,
              driver: workDriver,
              continuationFamily: selectedWorkInstance?.continuationFamily ?? savedBrain?.work?.continuationFamily ?? "claude",
              model: workModel.trim(),
              options: workOptions,
              costClass,
              supportsNativeSwarm: savedBrain?.work?.supportsNativeSwarm ?? selectedWorkInstance?.driver === "claude",
              supportsGuardedGate: true,
            }
          : null;
      const saved = await saveAgentBrain(src, agent.id, {
        primary: safePrimary,
        policyId: policyId || null,
        options,
        work,
        workOptions,
        lowEffortEvents,
        strictProvider,
        mode: mode ? mode : null,
      });
      pushToast({ title: `Saved Brain for ${agent.name}`, tone: "success" });
      onSaved?.(saved);
    } catch (err) {
      const code = apiErrorCode(err);
      const message =
        code === "space_compute_denied"
          ? `This compute target is not granted to ${spaceName}. Grant it in Settings -> Providers -> Space Grants first.`
          : err instanceof Error
            ? err.message
            : "Could not save Agent Brain";
      setError(message);
      pushToast({ title: "Could not save Brain", description: message, tone: "danger" });
    } finally {
      setSaving(false);
    }
  };

  const instanceOptions = [
    { value: "", label: "None (use policy)" },
    ...instances.map((i) => ({ value: instanceKey(i), label: `${i.label} (${i.device})` })),
    ...(primaryKey && !selectedInstance ? [{ value: primaryKey, label: primaryKey }] : []),
  ];
  const workInstanceOptions = [
    { value: "", label: "Space worker policy (default)" },
    ...instances.map((i) => ({ value: instanceKey(i), label: `${i.label} (${i.device})` })),
    ...(workKey && !selectedWorkInstance ? [{ value: workKey, label: workKey }] : []),
  ];
  const policyOptions = [{ value: "", label: "Space default" }, ...compute.policies.map((p) => ({ value: p.id, label: p.label }))];

  return (
    <div data-testid="agent-brain-editor" className="flex flex-col gap-3 border-t border-[var(--eh-border-subtle)] pt-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-caption font-semibold text-[var(--eh-text)]">
          <Icon name="cpu" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
          <span>Persistent Brain</span>
        </div>
        {savedBrain?.policyId && <Badge tone="neutral">Policy: {savedBrain.policyId}</Badge>}
      </div>

      <div className="flex flex-col gap-2">
        <span className="text-caption font-semibold text-[var(--eh-text-muted)]">Chat &amp; Orchestration</span>
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          <Select label="Primary target" value={primaryKey} onChange={setPrimaryKey} options={instanceOptions} />
          <div data-testid="agent-brain-policy-select">
            <Select label="Fallback policy" value={policyId} onChange={setPolicyId} options={policyOptions} />
          </div>
        </div>

        {primaryKey && (
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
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

        <label className="flex items-start gap-2 text-caption text-[var(--eh-text)]">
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

      <div className="flex flex-col gap-2 border-t border-[var(--eh-border-subtle)] pt-3">
        <span className="text-caption font-semibold text-[var(--eh-text-muted)]">Threads &amp; Deep Work</span>
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          <Select label="Work target" value={workKey} onChange={setWorkKey} options={workInstanceOptions} />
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
        <label className="flex items-start gap-2 text-caption text-[var(--eh-text)]">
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

      <div className="flex items-center justify-end gap-2">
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
          Save Brain
        </Button>
      </div>
    </div>
  );
}
