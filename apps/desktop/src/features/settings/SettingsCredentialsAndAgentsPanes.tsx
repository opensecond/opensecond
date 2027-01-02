import { useEffect, useState } from "react";
import type { AgentProvider, ProviderKind } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, Icon, Input, Select, useToast } from "@/design-system/index.ts";
import { ClaudeSubscriptionCard } from "@/features/onboarding/ClaudeSubscriptionCard.tsx";
import { PROVIDER_CATALOG, buildProviderRequest, getProviderMeta } from "@/features/onboarding/providerCatalog.ts";
import { PREVIEW_PROVIDER } from "@/features/phase4PreviewData.ts";
import { useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const PREVIEW_VERIFIED_MODELS = ["claude-opus-4-5", "claude-sonnet-4-5", "gemini-4-neon"];
const EMPTY_PROVIDER: AgentProvider = { keySet: false, usable: false, inUse: false };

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

/** Settings pane: Space-native teammates reusing `@opensecond/ext-agents/desktop`'s TeammateWorkspace. */
export function SettingsAgentsPane({ initialAgentId }: { initialAgentId?: string }) {
  const store = useWorkspaceStoreApi();
  const agentsRuntime = useAgentsRuntime();
  return (
    <div className="flex flex-col gap-4" data-testid="settings-pane-agents">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-page-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Teammates</h2>
          <p className="text-caption text-[var(--eh-text-muted)]">Grouped by Space. Talk to your main assistant to add or adjust anyone.</p>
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
        </div>
      </div>
      {agentsRuntime ? (
        <agentsRuntime.TeammateWorkspace initialAgentId={initialAgentId} showSpacePills />
      ) : (
        <p className="py-4 text-caption text-[var(--eh-text-muted)]">
          Enable Bots &amp; Teammates in Settings &gt; Extensions to manage teammates.
        </p>
      )}
    </div>
  );
}
