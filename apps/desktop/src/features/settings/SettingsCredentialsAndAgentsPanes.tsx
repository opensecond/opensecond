import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from "react";
import { apiErrorCode } from "@/api/client.ts";
import type { Agent, AgentPrincipalKind, AgentProvider, Approver, Policy, ProviderKind, TrustedRequester } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, Checkbox, Dialog, Input, Select, Switch, Textarea, useToast, Icon } from "@/design-system/index.ts";
import { loadComputePolicies, useCompute } from "@/features/providers/computeStore.ts";
import { ClaudeSubscriptionCard } from "@/features/onboarding/ClaudeSubscriptionCard.tsx";
import { PROVIDER_CATALOG, buildProviderRequest, getProviderMeta } from "@/features/onboarding/providerCatalog.ts";
import {
  PREVIEW_AGENTS,
  PREVIEW_AGENT_POLICIES,
  PREVIEW_APPROVERS,
  PREVIEW_PROVIDER,
  PREVIEW_TRUSTED_REQUESTERS,
} from "@/features/phase4PreviewData.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const PREVIEW_VERIFIED_MODELS = ["claude-opus-4-5", "claude-sonnet-4-5", "gemini-4-neon"];

const CORE_LOCKED_POLICIES = [
  { kind: "shell_destructive", label: "Destructive shell commands", status: "Always ask owner" },
  { kind: "credential_read", label: "Read secrets & keychain tokens", status: "Always ask owner" },
  { kind: "auth_change", label: "Change paired devices or keys", status: "Always ask owner" },
  { kind: "spend_exceed", label: "Exceed agent spend cap", status: "Always ask owner" },
  { kind: "external_transfer", label: "Fund transfers & billing actions", status: "Always ask owner" },
] as const;

const CONFIGURABLE_POLICY_KINDS = [
  { kind: "deploy", label: "Production deploy / push" },
  { kind: "send", label: "Send message / email as owner" },
  { kind: "create", label: "Create public PR / issue" },
  { kind: "schedule", label: "Schedule recurring jobs" },
  { kind: "browse_submit", label: "Submit external web forms" },
  { kind: "file_export", label: "Export archive outside workspace" },
] as const;

const EMPTY_PROVIDER: AgentProvider = { keySet: false, usable: false, inUse: false };
const LazyAgentBrainEditor = lazy(() => import("./AgentBrainEditor.tsx"));

function spaceLabelOf(spaceId: number, spaces: readonly { id: number; name: string }[]): string {
  if (spaceId === 1) return "Personal Space";
  return spaces.find((s) => s.id === spaceId)?.name ?? `Space ${spaceId}`;
}

/** Settings pane: Model Provider Credentials (API keys, custom endpoints, Test / Save / Forget). */
export function SettingsCredentialsPane() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const hutUrl = useWorkspace((s) => s.hutStatus?.url);
  const isPreview = connectionMode === "preview";
  const endpointUrl = activeUrl ?? hutUrl;

  const [current, setCurrent] = useState<AgentProvider>(() => (isPreview ? PREVIEW_PROVIDER : EMPTY_PROVIDER));
  const [provider, setProvider] = useState<ProviderKind>(() => (isPreview ? (PREVIEW_PROVIDER.provider ?? "claude") : "claude"));
  const [apiKey, setApiKey] = useState("");
  const [baseUrl, setBaseUrl] = useState(() => (isPreview ? (PREVIEW_PROVIDER.baseUrl ?? "") : ""));
  const [model, setModel] = useState(() => (isPreview ? (PREVIEW_PROVIDER.model ?? "") : ""));
  const [fastModel, setFastModel] = useState(() => (isPreview ? (PREVIEW_PROVIDER.fastModel ?? "") : ""));
  const [binaryPath, setBinaryPath] = useState(() => (isPreview ? (PREVIEW_PROVIDER.binaryPath ?? "") : ""));
  const [configDir, setConfigDir] = useState(() => (isPreview ? (PREVIEW_PROVIDER.configDir ?? "") : ""));
  const [testing, setTesting] = useState(false);
  const [saving, setSaving] = useState(false);
  const [discoveredModels, setDiscoveredModels] = useState<string[]>([]);

  const providerMeta = getProviderMeta(provider);

  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") return undefined;
    const ctrl = new AbortController();
    client
      .getAgentProvider(ctrl.signal)
      .then((res) => {
        setCurrent(res);
        setProvider(res.provider ?? "claude");
        setBaseUrl(res.baseUrl ?? "");
        setModel(res.model ?? "");
        setFastModel(res.fastModel ?? "");
        setBinaryPath(res.binaryPath ?? "");
        setConfigDir(res.configDir ?? "");
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [connectionMode, store]);

  const handleTest = async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setDiscoveredModels(PREVIEW_VERIFIED_MODELS);
      pushToast({ title: `Provider verified (${PREVIEW_VERIFIED_MODELS.length} models available)`, tone: "success" });
      return;
    }
    setTesting(true);
    try {
      const res = await client.testAgentProvider(
        buildProviderRequest({
          provider,
          apiKey,
          baseUrl,
          model,
          binaryPath,
          configDir,
        }),
      );
      setDiscoveredModels(res.models.map((m) => m.id));
      if (provider === "claude" && res.claude) {
        const ready = res.claude.state === "ready";
        pushToast({
          title: ready
            ? `Claude Code ready${res.claude.subscription ? ` (${res.claude.subscription})` : ""}`
            : (res.claude.detail ?? "Claude Code requires setup or sign-in"),
          tone: ready ? "success" : "warn",
        });
        return;
      }
      pushToast({
        title: res.checked ? `Connected (${res.models.length} models)` : "Check returned warnings",
        tone: res.checked ? "success" : "warn",
      });
    } catch (err) {
      pushToast({ title: err instanceof Error ? err.message : "Provider test failed", tone: "danger" });
    } finally {
      setTesting(false);
    }
  };

  const handleSave = async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setCurrent({
        provider,
        keySet: providerMeta.takesKey === "no" ? false : Boolean(apiKey.trim() || current.keySet),
        keyHint: apiKey.trim() && providerMeta.takesKey !== "no" ? `…${apiKey.trim().slice(-4)}` : current.keyHint,
        baseUrl: providerMeta.takesBaseUrl !== "no" ? baseUrl.trim() || undefined : undefined,
        model: model.trim() || undefined,
        fastModel: fastModel.trim() || undefined,
        binaryPath: providerMeta.takesCliPaths ? binaryPath.trim() || undefined : undefined,
        configDir: providerMeta.takesCliPaths ? configDir.trim() || undefined : undefined,
        usable: true,
        inUse: true,
      });
      setApiKey("");
      pushToast({ title: "Saved provider configuration", tone: "success" });
      return;
    }
    setSaving(true);
    try {
      const next = await client.saveAgentProvider(
        buildProviderRequest({
          provider,
          apiKey,
          baseUrl,
          model,
          fastModel,
          binaryPath,
          configDir,
        }),
      );
      setCurrent(next);
      setApiKey("");
      pushToast({ title: "Provider configuration saved", tone: "success" });
    } catch (err) {
      pushToast({ title: err instanceof Error ? err.message : "Could not save provider", tone: "danger" });
    } finally {
      setSaving(false);
    }
  };

  const handleForget = async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setCurrent({ keySet: false, usable: false, inUse: false });
      setApiKey("");
      setBinaryPath("");
      setConfigDir("");
      pushToast({ title: "Cleared stored provider settings", tone: "info" });
      return;
    }
    const next = await client.forgetAgentProvider();
    setCurrent(next);
    setApiKey("");
    setBaseUrl("");
    setBinaryPath("");
    setConfigDir("");
    pushToast({ title: "Saved provider configuration removed", tone: "info" });
  };

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-credentials">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-[16px] font-semibold text-[var(--eh-text)]">Model &amp; Credentials</h2>
          <p className="text-[12.5px] text-[var(--eh-text-muted)]">
            Connect your Claude subscription via Claude Code, or configure API keys and custom endpoints.
          </p>
        </div>
        <Badge tone={current.usable ? "success" : "neutral"} dot>
          {current.usable
            ? current.provider === "claude"
              ? "Active (Claude Subscription)"
              : `Active${current.keyHint ? ` (${current.keyHint})` : ""}`
            : "Not configured"}
        </Badge>
      </div>

      <Card>
        <CardBody className="flex flex-col gap-3.5 py-3.5">
          <div className={providerMeta.takesKey !== "no" ? "grid grid-cols-1 gap-3 sm:grid-cols-2" : "flex flex-col gap-3"}>
            <Select
              label="Provider"
              value={provider}
              onChange={(val) => {
                setProvider(val);
                const meta = getProviderMeta(val);
                setBaseUrl(meta.takesBaseUrl !== "no" ? meta.defaultUrl : "");
              }}
              options={PROVIDER_CATALOG.map((p) => ({ value: p.id, label: p.label }))}
            />
            {providerMeta.takesKey !== "no" && (
              <Input
                label={providerMeta.takesKey === "optional" ? "API Key (optional)" : "API Key"}
                type="password"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
                placeholder={current.keySet ? `Stored (${current.keyHint ?? "set"}) — enter to replace` : "Enter API key"}
              />
            )}
          </div>

          {provider === "claude" && (
            <ClaudeSubscriptionCard
              compact
              client={store.getState().getClient()}
              endpointUrl={endpointUrl}
              isPreview={isPreview}
              binaryPath={binaryPath}
              configDir={configDir}
              onBinaryPathChange={setBinaryPath}
              onConfigDirChange={setConfigDir}
              onSwitchToApiKey={() => setProvider("anthropic")}
            />
          )}

          {providerMeta.takesBaseUrl !== "no" && (
            <Input
              label={providerMeta.takesBaseUrl === "required" ? "Base URL" : "Base URL (optional for default cloud endpoints)"}
              monospace
              value={baseUrl}
              onChange={(e) => setBaseUrl(e.target.value)}
              placeholder={providerMeta.defaultUrl || "https://api.example.com/v1"}
            />
          )}

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Input label="Primary model" monospace value={model} onChange={(e) => setModel(e.target.value)} placeholder="Model id" />
            <Input
              label="Fast / utility model"
              monospace
              value={fastModel}
              onChange={(e) => setFastModel(e.target.value)}
              placeholder="Model id"
            />
          </div>

          {discoveredModels.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
              <span>Verified models:</span>
              {discoveredModels.slice(0, 8).map((id) => (
                <button
                  key={id}
                  type="button"
                  onClick={() => setModel(id)}
                  className="rounded border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2 py-0.5 font-mono hover:border-[var(--eh-text)]"
                >
                  {id}
                </button>
              ))}
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--eh-border-subtle)] pt-3">
            <Button
              size="sm"
              variant="ghost"
              disabled={!current.keySet && !current.provider}
              onClick={() => {
                handleForget().catch(() => undefined);
              }}
            >
              Forget saved provider
            </Button>
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                loading={testing}
                iconLeft={<Icon name="check-circle" className="h-3.5 w-3.5" />}
                onClick={() => {
                  handleTest().catch(() => undefined);
                }}
              >
                {provider === "claude" ? "Check CLI status" : "Test connection"}
              </Button>
              <Button
                size="sm"
                variant="primary"
                loading={saving}
                iconLeft={<Icon name="key" className="h-3.5 w-3.5" />}
                onClick={() => {
                  handleSave().catch(() => undefined);
                }}
              >
                {provider === "claude" ? "Save subscription settings" : "Save credentials"}
              </Button>
            </div>
          </div>
        </CardBody>
      </Card>
    </div>
  );
}

/** Settings pane: Multi-agent configuration, 5 core locked + 6 configurable approval policies, Trusted Requesters, and External Approvers. */
export function SettingsAgentsPane({ initialAgentId }: { initialAgentId?: string }) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const spaces = useWorkspace((s) => s.spaces);
  const spacesLoaded = useWorkspace((s) => s.spacesLoaded);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  const client = useWorkspace((s) => s.getClient());
  const isPreview = connectionMode === "preview";
  const src = useMemo(() => ({ client, preview: isPreview }), [client, isPreview]);
  const compute = useCompute(src);

  const [agents, setAgents] = useState<Agent[]>(() => (isPreview ? [...PREVIEW_AGENTS] : []));
  const [selectedId, setSelectedId] = useState<string>(initialAgentId ?? (isPreview ? (PREVIEW_AGENTS[0]?.id ?? "main") : ""));
  const [policiesByAgent, setPoliciesByAgent] = useState<Record<string, Policy[]>>(() => (isPreview ? { ...PREVIEW_AGENT_POLICIES } : {}));
  const [approvers, setApprovers] = useState<Approver[]>(() => (isPreview ? [...PREVIEW_APPROVERS] : []));
  const [requesters, setRequesters] = useState<TrustedRequester[]>(() => (isPreview ? [...PREVIEW_TRUSTED_REQUESTERS] : []));

  const [spaceFilter, setSpaceFilter] = useState("");
  const [includeGuests, setIncludeGuests] = useState(false);

  const [newAgentOpen, setNewAgentOpen] = useState(false);
  const [newName, setNewName] = useState("");
  const [newPersona, setNewPersona] = useState("");
  const [newHomeSpace, setNewHomeSpace] = useState(String(activeSpaceId || 1));
  const [newPrincipalKind, setNewPrincipalKind] = useState<AgentPrincipalKind>("internal_specialist");
  const [newPolicyId, setNewPolicyId] = useState("");
  const [createError, setCreateError] = useState<string | null>(null);
  const [newApproverName, setNewApproverName] = useState("");
  const [newApproverWebhook, setNewApproverWebhook] = useState("");
  const [newReqLabel, setNewReqLabel] = useState("");

  const nonAgentSpaces = useMemo(() => spaces.filter((s) => s.id !== 1 && s.kind !== "agent"), [spaces]);

  useEffect(() => {
    if (!isPreview && client && !spacesLoaded) {
      store
        .getState()
        .refreshSpaces()
        .catch(() => undefined);
    }
    loadComputePolicies(src);
  }, [client, isPreview, spacesLoaded, src, store]);

  const loadAll = useCallback(async () => {
    const activeClient = store.getState().getClient();
    if (!activeClient || connectionMode === "preview") return;
    const query = spaceFilter ? { space: Number(spaceFilter), includeGuests, includeDisabled: true } : undefined;
    const [aList, appList, trRes] = await Promise.all([
      activeClient.listAgents(query),
      activeClient.listApprovers(),
      activeClient.getTrustedRequesters(),
    ]);
    setAgents(aList);
    setApprovers(appList);
    setRequesters(trRes.requesters);
    if (aList[0]) {
      setSelectedId((cur) => (aList.some((a) => a.id === cur) ? cur : aList[0]!.id));
    } else {
      setSelectedId("");
    }
  }, [connectionMode, includeGuests, spaceFilter, store]);

  useEffect(() => {
    loadAll().catch(() => undefined);
  }, [loadAll]);

  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview" || !selectedId) return undefined;
    const ctrl = new AbortController();
    client
      .getAgent(selectedId, ctrl.signal)
      .then((res) => {
        setPoliciesByAgent((prev) => ({ ...prev, [selectedId]: res.policies }));
      })
      .catch(() => undefined);
    return () => ctrl.abort();
  }, [connectionMode, selectedId, store]);

  const selected = agents.find((a) => a.id === selectedId) ?? agents[0] ?? null;
  const currentPolicies = selected ? (policiesByAgent[selected.id] ?? []) : [];

  const toggleEnabled = async (agent: Agent, enabled: boolean) => {
    const client = store.getState().getClient();
    const prevAgents = agents;
    setAgents((prev) => prev.map((a) => (a.id === agent.id ? { ...a, enabled } : a)));
    if (!client || isPreview) return;
    try {
      const res = await client.updateAgent(agent.id, { enabled });
      setAgents((prev) => prev.map((a) => (a.id === agent.id ? res.agent : a)));
    } catch (err) {
      setAgents(prevAgents);
      pushToast({ title: "Could not update agent", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    }
  };

  const handleDeleteAgent = async (agent: Agent) => {
    const prevAgents = agents;
    const remaining = agents.filter((a) => a.id !== agent.id);
    setAgents(remaining);
    if (selectedId === agent.id) setSelectedId(remaining[0]?.id ?? "");
    const client = store.getState().getClient();
    if (!client || isPreview) {
      pushToast({ title: `Deleted ${agent.name}`, tone: "info" });
      return;
    }
    try {
      const next = await client.deleteAgent(agent.id);
      setAgents(next.agents);
      if (!next.agents.some((a) => a.id === selectedId)) {
        setSelectedId(next.agents[0]?.id ?? "");
      }
      pushToast({ title: `Deleted ${agent.name}`, tone: "info" });
    } catch (err) {
      setAgents(prevAgents);
      setSelectedId(agent.id);
      pushToast({ title: "Could not delete agent", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    }
  };

  const setPolicyApprover = async (kind: string, approver: string) => {
    if (!selected) return;
    const prevMap = policiesByAgent;
    const nextPolicies: Policy[] = [...currentPolicies.filter((p) => p.kind !== kind), { kind, approver, approvers: [approver] }];
    setPoliciesByAgent((prev) => ({ ...prev, [selected.id]: nextPolicies }));
    const client = store.getState().getClient();
    if (!client || isPreview) return;
    try {
      const res = await client.replaceAgentPolicies(selected.id, { policies: nextPolicies });
      setPoliciesByAgent((prev) => ({ ...prev, [selected.id]: res.policies }));
    } catch (err) {
      setPoliciesByAgent(prevMap);
      pushToast({ title: "Could not save policy", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    }
  };

  const handlePrincipalKindChange = async (agent: Agent, principalKind: AgentPrincipalKind) => {
    const homeSpace = agent.homeSpace ?? 1;
    if (homeSpace === 1 && principalKind === "external_principal") {
      pushToast({
        title: "Blocked in Personal Space",
        description: "External-principal agents cannot belong to the Personal Space.",
        tone: "danger",
      });
      return;
    }
    const activeClient = store.getState().getClient();
    const prevAgents = agents;
    setAgents((prev) => prev.map((a) => (a.id === agent.id ? { ...a, principalKind } : a)));
    if (!activeClient || isPreview) return;
    try {
      const res = await activeClient.updateAgent(agent.id, { principalKind });
      setAgents((prev) => prev.map((a) => (a.id === agent.id ? res.agent : a)));
    } catch (err) {
      setAgents(prevAgents);
      const code = apiErrorCode(err);
      pushToast({
        title: "Could not change principal kind",
        description:
          code === "external_principal_personal_space_forbidden"
            ? "External-principal agents cannot belong to the Personal Space."
            : err instanceof Error
              ? err.message
              : "Error",
        tone: "danger",
      });
    }
  };

  const blockedExternalPersonal = Number(newHomeSpace) === 1 && newPrincipalKind === "external_principal";

  const handleCreateAgent = async () => {
    const name = newName.trim();
    if (!name || blockedExternalPersonal) return;
    setCreateError(null);
    const id = name.toLowerCase().replace(/[^a-z0-9]+/g, "-");
    const homeSpace = Number(newHomeSpace) || 1;
    const activeClient = store.getState().getClient();
    if (!activeClient || connectionMode === "preview") {
      const created: Agent = {
        id,
        name,
        principal: `agent:${id}`,
        room: 1,
        homeSpace,
        principalKind: newPrincipalKind,
        enabled: true,
        pendingApprovals: 0,
        persona: newPersona.trim() || null,
      };
      setAgents((prev) => [...prev, created]);
      setSelectedId(id);
      setNewAgentOpen(false);
      setNewName("");
      setNewPersona("");
      setNewPolicyId("");
      return;
    }
    try {
      const res = await activeClient.createAgent({
        id,
        name,
        principal: `agent:${id}`,
        homeSpace,
        principalKind: newPrincipalKind,
        ...(newPolicyId ? { brain: { policyId: newPolicyId } } : {}),
        persona: newPersona.trim() || null,
        enabled: true,
      });
      setAgents((prev) => [...prev, res.agent]);
      setSelectedId(res.agent.id);
      setNewAgentOpen(false);
      setNewName("");
      setNewPersona("");
      setNewPolicyId("");
    } catch (err) {
      const code = apiErrorCode(err);
      const message =
        code === "external_principal_personal_space_forbidden"
          ? "External-principal agents cannot belong to the Personal Space. Select a Shared or External Space."
          : code === "space_compute_denied"
            ? "The selected compute policy is not granted to that Space."
            : err instanceof Error
              ? err.message
              : "Could not create agent";
      setCreateError(message);
    }
  };

  const handleAddApprover = async () => {
    const name = newApproverName.trim();
    if (!name) return;
    const id = name.toLowerCase().replace(/[^a-z0-9]+/g, "-");
    const payload: Approver = {
      id,
      name,
      webhookUrl: newApproverWebhook.trim() || null,
      link: true,
    };
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setApprovers((prev) => [...prev, payload]);
      setNewApproverName("");
      setNewApproverWebhook("");
      return;
    }
    const created = await client.createApprover(payload);
    setApprovers((prev) => [...prev, created]);
    setNewApproverName("");
    setNewApproverWebhook("");
  };

  const handleRemoveApprover = async (id: string) => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setApprovers((prev) => prev.filter((a) => a.id !== id));
      return;
    }
    const next = await client.deleteApprover(id);
    setApprovers(next);
  };

  const handleAddRequester = async () => {
    const label = newReqLabel.trim();
    if (!label) return;
    const next: TrustedRequester[] = [...requesters, { requester: label, agent: selected?.id ?? null, channel_kind: "app" }];
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setRequesters(next);
      setNewReqLabel("");
      return;
    }
    const res = await client.replaceTrustedRequesters({ requesters: next });
    setRequesters(res.requesters);
    setNewReqLabel("");
  };

  const approverOptions = [
    { value: "owner", label: "Owner approval" },
    { value: "none", label: "Auto-allow" },
    ...approvers.map((a) => ({ value: a.id, label: `External: ${a.name}` })),
  ];

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-agents">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-chat font-semibold text-[var(--eh-text)]">Agents &amp; Approval Policies</h2>
          <p className="text-caption text-[var(--eh-text-muted)]">
            Configure autonomous agents, immutable core safety gates, custom policies, and trusted approvers.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Button
            size="sm"
            variant="secondary"
            data-testid="settings-agents-approval-history"
            iconLeft={<Icon name="shield-check" className="h-3.5 w-3.5" />}
            onClick={() => store.getState().navigate({ kind: "approvals" })}
          >
            Approval history
          </Button>
          <Button
            size="sm"
            variant="primary"
            iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
            onClick={() => {
              setCreateError(null);
              setNewHomeSpace(spaceFilter || "1");
              setNewPrincipalKind("internal_specialist");
              setNewPolicyId("");
              setNewAgentOpen(true);
            }}
          >
            New agent
          </Button>
        </div>
      </div>

      {/* Space filter & guest toggle */}
      <div className="flex flex-wrap items-center gap-3">
        <div data-testid="agents-space-filter" className="w-[220px]">
          <Select
            label="Space scope"
            value={spaceFilter}
            onChange={(val) => {
              setSpaceFilter(val);
              if (!val) setIncludeGuests(false);
            }}
            options={[
              { value: "", label: "All Spaces" },
              { value: "1", label: "Personal Space" },
              ...nonAgentSpaces.map((s) => ({ value: String(s.id), label: s.name })),
            ]}
          />
        </div>
        {spaceFilter && (
          <div data-testid="agents-include-guests" className="pt-4">
            <Checkbox label="Include thread guests" checked={includeGuests} onCheckedChange={setIncludeGuests} />
          </div>
        )}
      </div>

      {/* Agent selector pills */}
      <div className="flex flex-wrap gap-2">
        {agents.map((ag) => (
          <Button
            key={ag.id}
            size="sm"
            variant={selected?.id === ag.id ? "primary" : "secondary"}
            iconLeft={<Icon name="bot" className="h-3.5 w-3.5" />}
            onClick={() => setSelectedId(ag.id)}
          >
            <span>{ag.name}</span>
            {ag.relation === "guest" && <Badge tone="neutral">Guest</Badge>}
            {ag.principalKind === "external_principal" && <Badge tone="warn">External</Badge>}
          </Button>
        ))}
        {agents.length === 0 && <p className="text-caption text-[var(--eh-text-muted)]">No agents found in this Space scope.</p>}
      </div>

      {selected && (
        <Card>
          <CardBody className="flex flex-col gap-3.5 py-3.5">
            <div className="flex items-center justify-between gap-3">
              <div>
                <div className="flex flex-wrap items-center gap-2 text-body font-semibold text-[var(--eh-text)]">
                  <span>{selected.name}</span>
                  <Badge tone="neutral">{selected.principal}</Badge>
                  <Badge tone="neutral">{spaceLabelOf(selected.homeSpace ?? 1, spaces)}</Badge>
                  <Badge tone={selected.principalKind === "external_principal" ? "warn" : "neutral"}>
                    {selected.principalKind === "external_principal" ? "External principal" : "Internal specialist"}
                  </Badge>
                  {selected.relation === "guest" && <Badge tone="neutral">Guest</Badge>}
                </div>
                {selected.persona && <div className="text-caption text-[var(--eh-text-muted)]">{selected.persona}</div>}
              </div>
              <div className="flex items-center gap-2">
                {selected.id !== "main" && (
                  <div className="w-[175px]">
                    <Select
                      value={selected.principalKind ?? "internal_specialist"}
                      onChange={(val) => {
                        handlePrincipalKindChange(selected, val).catch(() => undefined);
                      }}
                      options={[
                        { value: "internal_specialist", label: "Internal specialist" },
                        {
                          value: "external_principal",
                          label: "External principal",
                          disabled: (selected.homeSpace ?? 1) === 1,
                        },
                      ]}
                    />
                  </div>
                )}
                {agents.length > 1 && selected.id !== "main" && (
                  <Button
                    size="sm"
                    variant="ghost"
                    iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                    onClick={() => {
                      handleDeleteAgent(selected).catch(() => undefined);
                    }}
                  >
                    Delete
                  </Button>
                )}
                <Switch
                  checked={selected.enabled}
                  onCheckedChange={(checked) => {
                    toggleEnabled(selected, checked).catch(() => undefined);
                  }}
                  aria-label={`Enable ${selected.name}`}
                />
              </div>
            </div>

            <Suspense fallback={null}>
              <LazyAgentBrainEditor
                agent={selected}
                spaceName={spaceLabelOf(selected.homeSpace ?? 1, spaces)}
                onSaved={(brain) => {
                  setAgents((prev) => prev.map((a) => (a.id === selected.id ? { ...a, brain } : a)));
                }}
              />
            </Suspense>

            {/* 5 Core locked gates */}
            <div className="border-t border-[var(--eh-border-subtle)] pt-3">
              <div className="mb-2 flex items-center gap-1.5 text-caption font-semibold text-[var(--eh-text)]">
                <Icon name="shield-check" className="h-3.5 w-3.5 text-[var(--eh-success)]" />
                <span>Core Safety Gates (locked)</span>
              </div>
              <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-2">
                {CORE_LOCKED_POLICIES.map((core) => (
                  <div
                    key={core.kind}
                    className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2.5 py-1.5 text-caption"
                  >
                    <span className="truncate text-[var(--eh-text)]">{core.label}</span>
                    <Badge tone="success">{core.status}</Badge>
                  </div>
                ))}
              </div>
            </div>

            {/* 6 Configurable policies */}
            <div className="border-t border-[var(--eh-border-subtle)] pt-3">
              <div className="mb-2 text-caption font-semibold text-[var(--eh-text)]">Configurable Action Policies</div>
              <div className="flex flex-col gap-2">
                {CONFIGURABLE_POLICY_KINDS.map((pKind) => {
                  const found = currentPolicies.find((p) => p.kind === pKind.kind);
                  return (
                    <div key={pKind.kind} className="flex items-center justify-between gap-3">
                      <span className="text-caption text-[var(--eh-text)]">{pKind.label}</span>
                      <div className="w-[180px] shrink-0">
                        <Select
                          value={found?.approver ?? "owner"}
                          onChange={(val) => {
                            setPolicyApprover(pKind.kind, val).catch(() => undefined);
                          }}
                          options={approverOptions}
                        />
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          </CardBody>
        </Card>
      )}

      {/* External Approvers & Trusted Requesters */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <Card>
          <CardBody className="flex flex-col gap-3 py-3.5">
            <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
              <Icon name="users" className="h-4 w-4 text-[var(--eh-info)]" />
              <span>External Approvers</span>
            </div>
            {approvers.map((app) => (
              <div
                key={app.id}
                className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-2.5 py-1.5"
              >
                <div className="min-w-0">
                  <div className="truncate text-caption font-medium text-[var(--eh-text)]">{app.name}</div>
                  <div className="truncate text-micro text-[var(--eh-text-muted)]">
                    {app.webhookUrl ?? (app.slackUser ? `Slack ${app.slackUser}` : "Signed link")}
                  </div>
                </div>
                <Button
                  size="sm"
                  variant="ghost"
                  iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    handleRemoveApprover(app.id).catch(() => undefined);
                  }}
                >
                  Remove
                </Button>
              </div>
            ))}
            <div className="flex flex-col gap-2 pt-1">
              <Input placeholder="Approver name" value={newApproverName} onChange={(e) => setNewApproverName(e.target.value)} />
              <div className="flex items-center gap-2">
                <Input
                  placeholder="Webhook URL (optional)"
                  value={newApproverWebhook}
                  onChange={(e) => setNewApproverWebhook(e.target.value)}
                />
                <Button
                  size="sm"
                  variant="secondary"
                  disabled={!newApproverName.trim()}
                  onClick={() => {
                    handleAddApprover().catch(() => undefined);
                  }}
                >
                  Add
                </Button>
              </div>
            </div>
          </CardBody>
        </Card>

        <Card>
          <CardBody className="flex flex-col gap-3 py-3.5">
            <div className="text-list font-semibold text-[var(--eh-text)]">Verified Trusted Requesters</div>
            {requesters.map((req, idx) => (
              <div
                key={`${req.requester}-${idx}`}
                className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-2.5 py-1.5"
              >
                <div className="min-w-0">
                  <div className="truncate text-caption font-medium text-[var(--eh-text)]">{req.requester}</div>
                  <div className="text-micro text-[var(--eh-text-muted)]">Agent: {req.agent ?? "Any"}</div>
                </div>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    const next = requesters.filter((_, i) => i !== idx);
                    setRequesters(next);
                    const client = store.getState().getClient();
                    if (client && connectionMode !== "preview") {
                      client.replaceTrustedRequesters({ requesters: next }).catch(() => undefined);
                    }
                    pushToast({ title: "Updated trusted requesters", tone: "info" });
                  }}
                >
                  Remove
                </Button>
              </div>
            ))}
            <div className="flex items-center gap-2 pt-1">
              <Input placeholder="Trusted source / service name" value={newReqLabel} onChange={(e) => setNewReqLabel(e.target.value)} />
              <Button
                size="sm"
                variant="secondary"
                disabled={!newReqLabel.trim()}
                onClick={() => {
                  handleAddRequester().catch(() => undefined);
                }}
              >
                Add
              </Button>
            </div>
          </CardBody>
        </Card>
      </div>

      <Dialog
        open={newAgentOpen}
        onOpenChange={setNewAgentOpen}
        title="Create Agent"
        description="Add a dedicated agent identity with scoped approval policies."
        footer={
          <>
            <Button variant="ghost" onClick={() => setNewAgentOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              disabled={!newName.trim() || blockedExternalPersonal}
              onClick={() => {
                handleCreateAgent().catch(() => undefined);
              }}
            >
              Create
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <Input label="Name" value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="e.g. Triage Bot" />
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div data-testid="new-agent-space">
              <Select
                label="Home Space"
                value={newHomeSpace}
                onChange={(val) => {
                  setNewHomeSpace(val);
                  setCreateError(null);
                }}
                options={[{ value: "1", label: "Personal Space" }, ...nonAgentSpaces.map((s) => ({ value: String(s.id), label: s.name }))]}
              />
            </div>
            <div data-testid="new-agent-principal-kind">
              <Select
                label="Principal kind"
                value={newPrincipalKind}
                onChange={(val) => {
                  setNewPrincipalKind(val);
                  setCreateError(null);
                }}
                options={[
                  { value: "internal_specialist", label: "Internal specialist" },
                  { value: "external_principal", label: "External principal" },
                ]}
              />
            </div>
          </div>
          {blockedExternalPersonal && (
            <p
              data-testid="external-personal-space-block"
              className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-warn-soft)] px-2.5 py-1.5 text-caption text-[var(--eh-warn)]"
            >
              External-principal agents cannot belong to the Personal Space. Select a Shared or External Space.
            </p>
          )}
          {compute.policies.length > 0 && (
            <div data-testid="new-agent-policy">
              <Select
                label="Initial compute policy (optional)"
                value={newPolicyId}
                onChange={setNewPolicyId}
                options={[{ value: "", label: "Space default" }, ...compute.policies.map((p) => ({ value: p.id, label: p.label }))]}
              />
            </div>
          )}
          <Textarea
            label="Persona (optional)"
            value={newPersona}
            onChange={(e) => setNewPersona(e.target.value)}
            placeholder="Role & constraints"
          />
          {createError && (
            <p data-testid="create-agent-error" className="text-caption text-[var(--eh-danger)]">
              {createError}
            </p>
          )}
        </div>
      </Dialog>
    </div>
  );
}
