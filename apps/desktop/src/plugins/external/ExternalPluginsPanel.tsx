import { useCallback, useEffect, useMemo, useState } from "react";
import type { ExternalPluginRecord, PluginDescriptor, PluginLiveEvent } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, CardDescription, CardHeader, CardTitle, EmptyState, Icon, Input } from "@/design-system/index.ts";
import { PluginSettingsCard } from "@/plugins/PluginSettingsKit.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

const EMPTY_EVENTS: readonly PluginLiveEvent[] = [];
const BANNER = "rounded-[var(--eh-radius-md)] border px-3 py-2 text-caption";
const WARN_BANNER = `${BANNER} border-[var(--eh-warn)]/40 bg-[var(--eh-warn-soft)] text-[var(--eh-warn-text)]`;
const errMsg = (err: unknown, fallback: string) => (err instanceof Error ? err.message : fallback);

const toDescriptor = (r: ExternalPluginRecord): PluginDescriptor => ({
  id: r.id,
  name: r.name,
  version: r.version,
  description: r.description,
  source: "external",
  enabled: r.enabled,
  defaultEnabled: false,
  capabilities: r.approvedCapabilities,
  hooks: r.hooks,
  migrations: [],
  uiSlots: r.uiSlots,
  routePrefix: (r.approvedCapabilities ?? []).includes("register_routes") ? `/api/plugins/external/${r.id}/proxy` : null,
  settingsSchema: r.settingsSchema ?? null,
  health: r.health,
});

/** Lazy-loaded Connections plane panel for external loopback plugins and MCP hosts (`ADR 0042` Phase 3). */
export default function ExternalPluginsPanel() {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const pluginsLoaded = useWorkspace((s) => s.pluginsLoaded);
  const pluginEvents = useWorkspace((s) => s.pluginEvents ?? EMPTY_EVENTS);

  const [records, setRecords] = useState<ExternalPluginRecord[]>([]);
  const [loadingList, setLoadingList] = useState(false);
  const [endpointUrl, setEndpointUrl] = useState("");
  const [mcpEndpointUrl, setMcpEndpointUrl] = useState("");
  const [formAction, setFormAction] = useState<"preview" | "install" | null>(null);
  const [preview, setPreview] = useState<ExternalPluginRecord | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const latestEventAt = useMemo(
    () => [...pluginEvents].reverse().find((e) => e.topic === "external_plugin_changed")?.emittedAt,
    [pluginEvents],
  );

  const loadList = useCallback(async () => {
    if (!client) return;
    setLoadingList(true);
    try {
      const page = await client.getExternalPlugins();
      setRecords(Array.isArray(page.plugins) ? page.plugins : []);
    } catch (err) {
      setError(errMsg(err, "Failed to load external plugins."));
    } finally {
      setLoadingList(false);
    }
  }, [client]);

  useEffect(() => {
    void pluginsLoaded;
    if (client) loadList().catch(() => undefined);
  }, [pluginsLoaded, client, latestEventAt, loadList]);

  const upsert = useCallback((next: ExternalPluginRecord) => {
    setRecords((prev) => (prev.some((r) => r.id === next.id) ? prev.map((r) => (r.id === next.id ? next : r)) : [...prev, next]));
  }, []);

  const submitUrl = useCallback(
    async (probeOnly: boolean) => {
      if (!client || !endpointUrl.trim()) return;
      setFormAction(probeOnly ? "preview" : "install");
      setError(null);
      setNotice(null);
      try {
        const res = await client.installExternalPlugin({
          endpointUrl: endpointUrl.trim(),
          mcpEndpointUrl: mcpEndpointUrl.trim() || undefined,
          probeOnly,
        });
        if (probeOnly) {
          setPreview(res.plugin);
        } else {
          upsert(res.plugin);
          setPreview(null);
          setEndpointUrl("");
          setMcpEndpointUrl("");
          setNotice(`Installed '${res.plugin.name}' in fail-closed state. Approve capabilities before enabling.`);
          await store.getState().refreshPlugins();
        }
      } catch (err) {
        if (probeOnly) setPreview(null);
        setError(errMsg(err, probeOnly ? "Probe preview failed." : "Installation failed."));
      } finally {
        setFormAction(null);
      }
    },
    [client, endpointUrl, mcpEndpointUrl, store, upsert],
  );

  const runPluginAction = useCallback(
    async (id: string, fallbackErr: string, fn: () => Promise<void>) => {
      if (!client) return;
      setBusyId(id);
      setError(null);
      setNotice(null);
      try {
        await fn();
        await store.getState().refreshPlugins();
      } catch (err) {
        setError(errMsg(err, fallbackErr));
      } finally {
        setBusyId(null);
      }
    },
    [client, store],
  );

  return (
    <div data-testid="external-plugins-panel" className="flex flex-col gap-3">
      <Card>
        <CardHeader className="items-center">
          <div className="flex min-w-0 flex-col gap-0.5">
            <div className="flex items-center gap-2">
              <Icon name="plug" className="h-4 w-4 text-[var(--eh-text)]" />
              <CardTitle>External Plugins ({records.length})</CardTitle>
              <Badge tone="neutral">Loopback Only</Badge>
            </div>
            <CardDescription>Attach out-of-process loopback plugins and MCP hosts with fail-closed capability approval.</CardDescription>
          </div>
          <Button
            size="sm"
            variant="ghost"
            loading={loadingList}
            iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
            onClick={() => {
              loadList().catch(() => undefined);
            }}
          >
            Refresh
          </Button>
        </CardHeader>

        <CardBody className="flex flex-col gap-3 pt-1">
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            <Input
              data-testid="external-plugin-url-input"
              label="Loopback plugin URL"
              monospace
              value={endpointUrl}
              onChange={(e) => setEndpointUrl(e.target.value)}
              placeholder="http://127.0.0.1:43120"
            />
            <Input
              data-testid="external-plugin-mcp-input"
              label="Optional MCP JSON-RPC URL"
              monospace
              value={mcpEndpointUrl}
              onChange={(e) => setMcpEndpointUrl(e.target.value)}
              placeholder="http://127.0.0.1:43120/mcp"
            />
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="secondary"
              data-testid="external-plugin-probe-preview-btn"
              loading={formAction === "preview"}
              disabled={!client || !endpointUrl.trim() || formAction === "install"}
              iconLeft={<Icon name="shield" className="h-3.5 w-3.5" />}
              onClick={() => {
                submitUrl(true).catch(() => undefined);
              }}
            >
              Probe preview
            </Button>
            <Button
              size="sm"
              variant="primary"
              data-testid="external-plugin-install-btn"
              loading={formAction === "install"}
              disabled={!client || !endpointUrl.trim() || formAction === "preview"}
              iconLeft={<Icon name="plus" className="h-3.5 w-3.5" />}
              onClick={() => {
                submitUrl(false).catch(() => undefined);
              }}
            >
              Install
            </Button>
          </div>

          {error && (
            <div
              data-testid="external-plugin-error"
              className={`${BANNER} border-[var(--eh-danger)]/35 bg-[var(--eh-danger-soft)] text-[var(--eh-danger-text)]`}
            >
              {error}
            </div>
          )}

          {notice && (
            <div
              data-testid="external-plugin-notice"
              className={`${BANNER} border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] text-[var(--eh-text-muted)]`}
            >
              {notice}
            </div>
          )}

          {preview && (
            <div
              data-testid="external-plugin-preview"
              className="flex flex-col gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-text)]/35 bg-[var(--eh-inset-bg)] p-3"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <div className="text-list font-semibold text-[var(--eh-text)]">
                    {preview.name} <span className="font-mono text-caption text-[var(--eh-text-muted)]">({preview.id})</span>
                  </div>
                  <div className="text-caption text-[var(--eh-text-muted)]">{preview.description}</div>
                </div>
                <Badge tone="warn">Preview · Fail-Closed</Badge>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                {(preview.declaredCapabilities ?? []).length > 0 ? (
                  (preview.declaredCapabilities ?? []).map((cap) => (
                    <Badge key={cap} tone="accent">
                      {cap}
                    </Badge>
                  ))
                ) : (
                  <Badge tone="neutral">No capabilities requested</Badge>
                )}
              </div>
              <div className="text-caption text-[var(--eh-text-muted)]">
                Hooks: {(preview.hooks ?? []).join(", ") || "none"} · MCP tools:{" "}
                {(preview.tools ?? []).map((t) => t.name).join(", ") || "none"} · UI slots: {(preview.uiSlots ?? []).length}
              </div>
            </div>
          )}
        </CardBody>
      </Card>

      {!loadingList && records.length === 0 && !preview && (
        <Card data-testid="external-plugins-empty">
          <CardBody className="py-5">
            <EmptyState
              icon={<Icon name="plug" className="h-5 w-5 text-[var(--eh-text)]" />}
              title="No external plugins attached yet"
              description="Enter a local loopback plugin endpoint above and run Probe preview to inspect its permissions before installing."
              action={
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => {
                    if (!endpointUrl.trim()) setEndpointUrl("http://127.0.0.1:43120");
                    loadList().catch(() => undefined);
                  }}
                >
                  Refresh plugin list
                </Button>
              }
            />
          </CardBody>
        </Card>
      )}

      {records.map((r) => {
        const approved = r.approvedCapabilities ?? [];
        const declared = r.declaredCapabilities ?? [];
        return (
          <PluginSettingsCard
            key={r.id}
            testId={`external-plugin-card-${r.id}`}
            icon="plug"
            plugin={toDescriptor(r)}
            loading={busyId === r.id}
            togglesDisabled={!client || !r.capabilitiesApproved || busyId === r.id}
            refreshLabel="Check now"
            onRefresh={() => {
              runPluginAction(r.id, "Health probe failed.", async () => {
                const res = await client!.probeExternalPlugin(r.id);
                upsert(res.plugin);
                setNotice(
                  res.capabilitiesChanged
                    ? `Manifest changed for '${res.plugin.name}': new capabilities require re-approval.`
                    : `${res.reachable ? "Probe succeeded" : "Endpoint unreachable"} for '${res.plugin.name}' (${res.latencyMs} ms).`,
                );
              }).catch(() => undefined);
            }}
            kpis={[
              { label: "Approval", value: r.capabilitiesApproved ? "Approved" : "Pending" },
              { label: "Capabilities", value: `${approved.length}/${declared.length}` },
              { label: "Hooks", value: (r.hooks ?? []).length },
              { label: "MCP Tools", value: (r.tools ?? []).length },
            ]}
            toggles={[
              {
                key: "enabled",
                label: "Enable external plugin",
                description: r.capabilitiesApproved
                  ? "Allow loopback hooks, MCP tools, and declarative UI slots."
                  : "Approve declared capabilities before enabling this plugin.",
                checked: r.enabled,
                onToggle: async (enabled) => {
                  if (!client) return;
                  setError(null);
                  upsert(await client.updateExternalPlugin(r.id, { enabled }));
                  await store.getState().refreshPlugins();
                },
              },
            ]}
            badges={[
              { key: "source", label: "External", tone: "info" },
              r.capabilitiesApproved
                ? { key: "approved", label: "Capabilities Approved", tone: "success" }
                : { key: "pending", label: "Approval Required", tone: "warn" },
            ]}
            headerActions={
              <Button
                size="sm"
                variant="ghost"
                data-testid={`external-plugin-uninstall-${r.id}`}
                disabled={busyId === r.id}
                iconLeft={<Icon name="trash" className="h-3.5 w-3.5" />}
                onClick={() => {
                  runPluginAction(r.id, "Failed to uninstall external plugin.", async () => {
                    await client!.deleteExternalPlugin(r.id);
                    setRecords((prev) => prev.filter((item) => item.id !== r.id));
                    setNotice(`Uninstalled external plugin '${r.name}'.`);
                  }).catch(() => undefined);
                }}
              >
                Uninstall
              </Button>
            }
          >
            <div className="flex flex-wrap items-center gap-2 text-caption text-[var(--eh-text-muted)]">
              <span className="font-mono">{r.endpointUrl}</span>
              {r.mcpEndpointUrl && <span className="font-mono">MCP: {r.mcpEndpointUrl}</span>}
            </div>

            {(r.health.status === "circuit_open" || r.health.lastError) && (
              <div data-testid={`external-plugin-circuit-${r.id}`} className={WARN_BANNER}>
                {r.health.status === "circuit_open"
                  ? "Circuit breaker open after repeated hook failures or 150 ms turn-hook timeouts. Use Check now after the loopback endpoint recovers."
                  : r.health.lastError}
              </div>
            )}

            <div className="flex flex-wrap items-center gap-1.5">
              {declared.map((cap) => {
                const ok = approved.includes(cap);
                return (
                  <Badge key={cap} tone={ok ? "success" : "warn"} variant={ok ? "soft" : "outline"}>
                    {cap}
                  </Badge>
                );
              })}
            </div>

            {!r.capabilitiesApproved && (
              <div
                data-testid={`external-plugin-approval-${r.id}`}
                className={`flex flex-wrap items-center justify-between gap-2 ${WARN_BANNER}`}
              >
                <span>Fail-closed: review requested capabilities before enabling.</span>
                <Button
                  size="sm"
                  variant="primary"
                  data-testid={`external-plugin-approve-${r.id}`}
                  loading={busyId === r.id}
                  iconLeft={<Icon name="check" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    runPluginAction(r.id, "Failed to approve capabilities.", async () => {
                      const updated = await client!.approveExternalPlugin(r.id, { capabilities: declared, enable: false });
                      upsert(updated);
                      setNotice(
                        `Approved ${(updated.approvedCapabilities ?? []).length} capability(ies) for '${updated.name}'. You can now enable it.`,
                      );
                    }).catch(() => undefined);
                  }}
                >
                  Approve Capabilities
                </Button>
              </div>
            )}
          </PluginSettingsCard>
        );
      })}
    </div>
  );
}
