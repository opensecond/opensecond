import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from "react";
import { apiErrorCode } from "@/api/client.ts";
import type { Agent, AgentPrincipalKind, AgentProvider, Approver, Policy, ProviderKind, TrustedRequester } from "@/api/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  Checkbox,
  Dialog,
  Input,
  Select,
  TeammateAvatar,
  Textarea,
  useToast,
  Icon,
} from "@/design-system/index.ts";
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
import { buildOrgTree } from "@/features/shell/agentSupervision.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { findOrgNode, friendlyProfileSubtitle, friendlyStatus } from "./agentFriendly.ts";
import { TeammateRoster, rosterRoleFor } from "./TeammateRoster.tsx";
import {
  AdvancedRoutingFields,
  COL2,
  COL3,
  DIV_TOP,
  TeamLimitsSection,
  TeammateProfileHeader,
  WhatTheyDoSection,
} from "./TeammateSections.tsx";

const PREVIEW_VERIFIED_MODELS = ["claude-opus-4-5", "claude-sonnet-4-5", "gemini-4-neon"];

const CORE_LOCKED_POLICIES = [
  { kind: "shell_destructive", label: "Destructive commands", status: "Always you" },
  { kind: "credential_read", label: "Read passwords & saved keys", status: "Always you" },
  { kind: "auth_change", label: "Change paired devices or keys", status: "Always you" },
  { kind: "spend_exceed", label: "Exceed monthly limit", status: "Always you" },
  { kind: "external_transfer", label: "Payments & billing actions", status: "Always you" },
] as const;

const CONFIGURABLE_POLICY_KINDS = [
  { kind: "deploy", label: "Publish or deploy updates" },
  { kind: "send", label: "Send message or email as you" },
  { kind: "create", label: "Open public PR or issue" },
  { kind: "schedule", label: "Schedule recurring jobs" },
  { kind: "browse_submit", label: "Submit web forms" },
  { kind: "file_export", label: "Export files outside workspace" },
] as const;

const slugify = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, "-");
const EMPTY_PROVIDER: AgentProvider = { keySet: false, usable: false, inUse: false };
const ROW_BOX =
  "flex items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-2.5 py-1.5";
const SUBHEAD = "mb-2 text-caption font-semibold text-[var(--eh-text)]";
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

/** Settings pane: Your team roster, unified profile & limits editor, permissions, and approvers. */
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

  const [savingPersona, setSavingPersona] = useState(false);
  const [savingSupervision, setSavingSupervision] = useState(false);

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
  const orgTree = useMemo(() => buildOrgTree(agents), [agents]);
  const selectedNode = selected ? findOrgNode(orgTree, selected.id) : null;
  const managerCandidates = selectedNode?.managerCandidates ?? agents.filter((a) => a.id !== selected?.id);

  const mutateAgent = async (
    agent: Agent,
    failTitle: string,
    optimistic: Partial<Agent> | null,
    call: (c: NonNullable<ReturnType<ReturnType<typeof store.getState>["getClient"]>>) => Promise<Agent>,
    okTitle?: string,
    setBusy?: (busy: boolean) => void,
  ) => {
    const prevAgents = agents;
    setBusy?.(true);
    if (optimistic) setAgents((prev) => prev.map((a) => (a.id === agent.id ? { ...a, ...optimistic } : a)));
    const activeClient = store.getState().getClient();
    if (!activeClient || isPreview) {
      setBusy?.(false);
      if (okTitle) pushToast({ title: okTitle, tone: "success" });
      return;
    }
    try {
      const updated = await call(activeClient);
      setAgents((prev) => prev.map((a) => (a.id === agent.id ? updated : a)));
      if (okTitle) pushToast({ title: okTitle, tone: "success" });
    } catch (err) {
      if (optimistic) setAgents(prevAgents);
      pushToast({ title: failTitle, description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setBusy?.(false);
    }
  };

  const handleSavePersona = (agent: Agent, clean: string | null) =>
    mutateAgent(
      agent,
      "Could not save changes",
      { persona: clean },
      async (c) => (await c.updateAgent(agent.id, { persona: clean })).agent,
      `Saved changes for ${agent.name}`,
      setSavingPersona,
    );

  const handleUpdateSupervision = (
    agent: Agent,
    change: Parameters<NonNullable<ReturnType<ReturnType<typeof store.getState>["getClient"]>>["updateAgentSupervision"]>[1],
  ) => {
    const activeClient = store.getState().getClient();
    if (activeClient && !isPreview && typeof activeClient.updateAgentSupervision !== "function") return Promise.resolve();
    return mutateAgent(
      agent,
      "Could not update teammate",
      change,
      async (c) => (await c.updateAgentSupervision(agent.id, change)).agent,
      `Updated ${agent.name}`,
      setSavingSupervision,
    );
  };

  const handleSupervisionAction = (agent: Agent, action: "takeover" | "resolve") => {
    const activeClient = store.getState().getClient();
    if (activeClient && !isPreview && typeof activeClient.agentSupervisionAction !== "function") return Promise.resolve();
    return mutateAgent(
      agent,
      "Could not update teammate",
      null,
      async (c) => (await c.agentSupervisionAction(agent.id, { action })).agent.agent,
      `Updated ${agent.name}`,
      setSavingSupervision,
    );
  };

  const openNewAgent = () => {
    setCreateError(null);
    setNewHomeSpace(spaceFilter || "1");
    setNewPrincipalKind("internal_specialist");
    setNewPolicyId("");
    setNewAgentOpen(true);
  };

  const toggleEnabled = (agent: Agent, enabled: boolean) =>
    mutateAgent(agent, "Could not update agent", { enabled }, async (c) => (await c.updateAgent(agent.id, { enabled })).agent);

  const handleDeleteAgent = async (agent: Agent) => {
    const prevAgents = agents;
    const remaining = agents.filter((a) => a.id !== agent.id);
    setAgents(remaining);
    if (selectedId === agent.id) setSelectedId(remaining[0]?.id ?? "");
    const active = store.getState().getClient();
    const msg = `Deleted ${agent.name}`;
    if (!active || isPreview) {
      pushToast({ title: msg, tone: "info" });
      return;
    }
    try {
      const next = await active.deleteAgent(agent.id);
      setAgents(next.agents);
      if (!next.agents.some((a) => a.id === selectedId)) setSelectedId(next.agents[0]?.id ?? "");
      pushToast({ title: msg, tone: "info" });
    } catch (err) {
      setAgents(prevAgents);
      setSelectedId(agent.id);
      pushToast({ title: "Could not delete teammate", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    }
  };

  const setPolicyApprover = async (kind: string, approver: string) => {
    if (!selected) return;
    const prevMap = policiesByAgent;
    const nextPolicies: Policy[] = [...currentPolicies.filter((p) => p.kind !== kind), { kind, approver, approvers: [approver] }];
    setPoliciesByAgent((prev) => ({ ...prev, [selected.id]: nextPolicies }));
    const active = !isPreview ? store.getState().getClient() : null;
    if (!active) return;
    try {
      const res = await active.replaceAgentPolicies(selected.id, { policies: nextPolicies });
      setPoliciesByAgent((prev) => ({ ...prev, [selected.id]: res.policies }));
    } catch (err) {
      setPoliciesByAgent(prevMap);
      pushToast({ title: "Could not save policy", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    }
  };

  const handlePrincipalKindChange = (agent: Agent, principalKind: AgentPrincipalKind) => {
    if ((agent.homeSpace ?? 1) === 1 && principalKind === "external_principal") {
      pushToast({
        title: "Blocked in Personal Space",
        description: "External contacts cannot belong to your Personal Space.",
        tone: "danger",
      });
      return Promise.resolve();
    }
    return mutateAgent(
      agent,
      "Could not update teammate type",
      { principalKind },
      async (c) => (await c.updateAgent(agent.id, { principalKind })).agent,
    );
  };

  const blockedExternalPersonal = Number(newHomeSpace) === 1 && newPrincipalKind === "external_principal";

  const doneCreate = (agent: Agent) => {
    setAgents((prev) => [...prev, agent]);
    setSelectedId(agent.id);
    setNewAgentOpen(false);
    setNewName("");
    setNewPersona("");
    setNewPolicyId("");
  };

  const handleCreateAgent = async () => {
    const name = newName.trim();
    if (!name || blockedExternalPersonal) return;
    setCreateError(null);
    const id = slugify(name);
    const homeSpace = Number(newHomeSpace) || 1;
    const persona = newPersona.trim() || null;
    const activeClient = !isPreview ? store.getState().getClient() : null;
    if (!activeClient) {
      doneCreate({
        id,
        name,
        principal: `agent:${id}`,
        room: 1,
        homeSpace,
        principalKind: newPrincipalKind,
        enabled: true,
        pendingApprovals: 0,
        persona,
      });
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
        persona,
        enabled: true,
      });
      doneCreate(res.agent);
    } catch (err) {
      const code = apiErrorCode(err);
      setCreateError(
        code === "external_principal_personal_space_forbidden"
          ? "External contacts cannot belong to your Personal Space. Pick a Shared or External Space."
          : code === "space_compute_denied"
            ? "The selected compute policy is not granted to that Space."
            : err instanceof Error
              ? err.message
              : "Could not add teammate",
      );
    }
  };

  const liveClient = () => (isPreview ? null : store.getState().getClient());

  const handleAddApprover = async () => {
    const name = newApproverName.trim();
    if (!name) return;
    const payload: Approver = { id: slugify(name), name, webhookUrl: newApproverWebhook.trim() || null, link: true };
    const c = liveClient();
    const created = c ? await c.createApprover(payload) : payload;
    setApprovers((prev) => [...prev, created]);
    setNewApproverName("");
    setNewApproverWebhook("");
  };

  const handleRemoveApprover = async (id: string) => {
    const c = liveClient();
    setApprovers(c ? await c.deleteApprover(id) : (prev) => prev.filter((a) => a.id !== id));
  };

  const handleAddRequester = async () => {
    const label = newReqLabel.trim();
    if (!label) return;
    const next: TrustedRequester[] = [...requesters, { requester: label, agent: selected?.id ?? null, channel_kind: "app" }];
    const c = liveClient();
    setRequesters(c ? (await c.replaceTrustedRequesters({ requesters: next })).requesters : next);
    setNewReqLabel("");
  };

  const approverOptions = [
    { value: "owner", label: "Ask me" },
    { value: "none", label: "Allow automatically" },
    ...approvers.map((a) => ({ value: a.id, label: `Ask ${a.name}` })),
  ];

  const selectedStatus = selected ? friendlyStatus(selected) : null;

  return (
    <div className="flex flex-col gap-5" data-testid="settings-pane-agents">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-page-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Your team</h2>
          <p className="text-caption text-[var(--eh-text-muted)]">Teammates who work for you. Direct teammates appear on Home.</p>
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
            variant="secondary"
            data-testid="settings-agents-import"
            iconLeft={<Icon name="upload" className="h-3.5 w-3.5" />}
            onClick={() => store.getState().openTeammateImport()}
          >
            Import
          </Button>
          <Button
            size="sm"
            variant="secondary"
            data-testid="settings-agents-add"
            iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
            onClick={openNewAgent}
          >
            Add teammate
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

      {/* The roster: one card per teammate; clicking one opens its unified settings below. */}
      <TeammateRoster
        agents={agents}
        selectedId={selected?.id ?? null}
        onSelect={setSelectedId}
        onNew={openNewAgent}
        spaceLabel={(ag) => spaceLabelOf(ag.homeSpace ?? 1, spaces)}
        onOpenChat={(roomId) => store.getState().selectRoom(roomId)}
      />
      {agents.length === 0 && <p className="text-caption text-[var(--eh-text-muted)]">No teammates in this Space yet.</p>}

      {selected && selectedStatus && (
        <Card data-testid="settings-agent-profile-card">
          <CardBody className="flex flex-col gap-4 py-4">
            <TeammateProfileHeader
              agent={selected}
              avatar={
                <span className="grid h-12 w-12 shrink-0 place-items-center rounded-[var(--eh-radius-md)] bg-[var(--eh-inset-bg)]">
                  <TeammateAvatar
                    role={rosterRoleFor(selected)}
                    state={
                      !selected.enabled
                        ? "resting"
                        : selectedStatus.tone === "warn" || selectedStatus.tone === "danger"
                          ? "waiting"
                          : "idle"
                    }
                    size={40}
                    decorative
                  />
                </span>
              }
              subtitle={friendlyProfileSubtitle(selected, agents, spaceLabelOf(selected.homeSpace ?? 1, spaces))}
              actions={
                <>
                  <Button size="sm" variant="secondary" onClick={() => store.getState().selectRoom(selected.room)}>
                    Chat
                  </Button>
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
                </>
              }
              onToggleEnabled={(checked) => {
                toggleEnabled(selected, checked).catch(() => undefined);
              }}
            />

            <div className={`${COL2} ${DIV_TOP}`} data-testid="settings-agent-what-they-do">
              <WhatTheyDoSection
                key={selected.id}
                isMain={selected.id === "main"}
                savedValue={selected.persona ?? ""}
                saving={savingPersona}
                inputTestId="settings-agent-persona"
                saveTestId="settings-agent-persona-save"
                onSave={(clean) => handleSavePersona(selected, clean)}
              />
            </div>

            <div className={`${COL3} ${DIV_TOP}`} data-testid="settings-agent-team-limits">
              <TeamLimitsSection
                key={selected.id}
                agent={selected}
                managerCandidates={managerCandidates}
                busy={savingSupervision}
                mode="settings"
                onPatch={(change) => {
                  handleUpdateSupervision(selected, change).catch(() => undefined);
                }}
                onAction={(action) => {
                  handleSupervisionAction(selected, action).catch(() => undefined);
                }}
              />
            </div>

            {/* 4. Needs your OK (permissions) */}
            <div className={DIV_TOP}>
              <div className={`flex items-center gap-1.5 ${SUBHEAD}`}>
                <Icon name="shield-check" className="h-3.5 w-3.5 text-[var(--eh-success)]" />
                <span>Always asks you</span>
              </div>
              <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-2">
                {CORE_LOCKED_POLICIES.map((core) => (
                  <div key={core.kind} className={`${ROW_BOX} bg-[var(--eh-surface-raised)] text-caption`}>
                    <span className="truncate text-[var(--eh-text)]">{core.label}</span>
                    <Badge tone="success">{core.status}</Badge>
                  </div>
                ))}
              </div>
            </div>

            <div className={DIV_TOP}>
              <div className={SUBHEAD}>Other actions</div>
              <div className={COL2}>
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

            {/* 5. Progressive Disclosure: AI & Speed (Advanced) */}
            <Suspense fallback={null}>
              <LazyAgentBrainEditor
                agent={selected}
                spaceName={spaceLabelOf(selected.homeSpace ?? 1, spaces)}
                onSaved={(brain) => {
                  setAgents((prev) => prev.map((a) => (a.id === selected.id ? { ...a, brain } : a)));
                }}
                advancedExtras={
                  <AdvancedRoutingFields
                    agent={selected}
                    busy={savingSupervision}
                    idTestId="agent-brain-agent-id"
                    onPatch={(change) => {
                      handleUpdateSupervision(selected, change).catch(() => undefined);
                    }}
                    extra={
                      selected.id !== "main" ? (
                        <Select
                          label="Teammate type"
                          value={selected.principalKind ?? "internal_specialist"}
                          onChange={(val) => {
                            handlePrincipalKindChange(selected, val).catch(() => undefined);
                          }}
                          options={[
                            { value: "internal_specialist", label: "Team member" },
                            {
                              value: "external_principal",
                              label: "External contact",
                              disabled: (selected.homeSpace ?? 1) === 1,
                            },
                          ]}
                        />
                      ) : undefined
                    }
                  />
                }
              />
            </Suspense>
          </CardBody>
        </Card>
      )}

      {/* Other approvers & Trusted senders */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <Card>
          <CardBody className="flex flex-col gap-3 py-3.5">
            <div className="flex items-center gap-2 text-list font-semibold text-[var(--eh-text)]">
              <Icon name="users" className="h-4 w-4 text-[var(--eh-info)]" />
              <span>Other approvers</span>
            </div>
            {approvers.map((app) => (
              <div key={app.id} className={ROW_BOX}>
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
            <div className={`${COL2} pt-1`}>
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
            <div className="text-list font-semibold text-[var(--eh-text)]">Trusted senders</div>
            {requesters.map((req, idx) => (
              <div key={`${req.requester}-${idx}`} className={ROW_BOX}>
                <div className="min-w-0">
                  <div className="truncate text-caption font-medium text-[var(--eh-text)]">{req.requester}</div>
                  <div className="text-micro text-[var(--eh-text-muted)]">Teammate: {req.agent ?? "Any"}</div>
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
                    pushToast({ title: "Updated trusted senders", tone: "info" });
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
        title="Add a teammate"
        description="Create a teammate with their own conversation and rules."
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
              Add teammate
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <Input label="Name" value={newName} onChange={(e) => setNewName(e.target.value)} placeholder="e.g. Support Helper" />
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
                label="Teammate type"
                value={newPrincipalKind}
                onChange={(val) => {
                  setNewPrincipalKind(val);
                  setCreateError(null);
                }}
                options={[
                  { value: "internal_specialist", label: "Team member" },
                  { value: "external_principal", label: "External contact" },
                ]}
              />
            </div>
          </div>
          {blockedExternalPersonal && (
            <p
              data-testid="external-personal-space-block"
              className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-warn-soft)] px-2.5 py-1.5 text-caption text-[var(--eh-warn)]"
            >
              External contacts cannot belong to your Personal Space. Pick a Shared or External Space.
            </p>
          )}
          {compute.policies.length > 0 && (
            <div data-testid="new-agent-policy">
              <Select
                label="Default AI policy (optional)"
                value={newPolicyId}
                onChange={setNewPolicyId}
                options={[{ value: "", label: "Automatic" }, ...compute.policies.map((p) => ({ value: p.id, label: p.label }))]}
              />
            </div>
          )}
          <Textarea
            label="What they do (optional)"
            value={newPersona}
            onChange={(e) => setNewPersona(e.target.value)}
            placeholder="Describe their role, tone, and what they should handle for you."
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
