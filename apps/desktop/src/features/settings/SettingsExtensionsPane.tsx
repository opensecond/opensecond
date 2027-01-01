import { useCallback, useEffect, useMemo, useState } from "react";
import { EXTENSION_CATEGORIES, extensionCategoryFor, type ExtensionCategoryId } from "@opensecond/client-api/endpoints/plugins";
import type { PluginDescriptor } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, Icon, Input, Switch, useToast, type BadgeTone } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

type ExtensionsFilter = "all" | "enabled" | ExtensionCategoryId;

const ESSENTIAL_IDS = new Set(["onboarding", "memory", "compact", "theme"]);

function healthBadge(plugin: PluginDescriptor): { label: string; tone: BadgeTone } {
  if (!plugin.enabled) return { label: "Off", tone: "neutral" };
  switch (plugin.health.status) {
    case "healthy":
      return { label: "Active", tone: "success" };
    case "degraded":
      return { label: "Degraded", tone: "warn" };
    case "circuit_open":
      return { label: "Paused", tone: "warn" };
    case "failed":
      return { label: "Error", tone: "danger" };
    default:
      return { label: "Off", tone: "neutral" };
  }
}

/**
 * Settings -> Extensions pane: manage all built-in official extensions live without restarting
 * the server. Brand-new installs start clean with assistant essentials only; every other
 * vertical (Tasks, Calendar, Diary, Browser, Focus, Health, etc.) can be switched on or off here.
 */
export function SettingsExtensionsPane() {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const plugins = useWorkspace((s) => s.plugins);
  const pluginsLoaded = useWorkspace((s) => s.pluginsLoaded);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<ExtensionsFilter>("all");
  const [refreshing, setRefreshing] = useState(false);
  const [busyIds, setBusyIds] = useState<ReadonlySet<string>>(() => new Set());

  const builtinPlugins = useMemo(() => plugins.filter((plugin) => (plugin.source ?? "builtin") === "builtin"), [plugins]);

  const refresh = useCallback(async () => {
    setRefreshing(true);
    try {
      await store.getState().refreshPlugins();
    } catch (err) {
      pushToast({
        title: "Could not refresh extensions",
        description: err instanceof Error ? err.message : String(err),
        tone: "danger",
      });
    } finally {
      setRefreshing(false);
    }
  }, [pushToast, store]);

  useEffect(() => {
    if (!pluginsLoaded && connectionMode !== "preview") {
      refresh().catch(() => undefined);
    }
  }, [connectionMode, pluginsLoaded, refresh]);

  const handleToggle = useCallback(
    async (plugin: PluginDescriptor, nextEnabled: boolean) => {
      setBusyIds((prev) => new Set(prev).add(plugin.id));
      try {
        await store.getState().setBuiltinPluginEnabled(plugin.id, nextEnabled);
        pushToast({
          title: nextEnabled ? `${plugin.name} enabled` : `${plugin.name} turned off`,
          description: nextEnabled
            ? "Routes, tools, and UI are active immediately."
            : "Hidden immediately. Your stored data stays intact if you turn it back on later.",
          tone: "success",
        });
      } catch (err) {
        pushToast({
          title: `Could not update ${plugin.name}`,
          description: err instanceof Error ? err.message : String(err),
          tone: "danger",
        });
      } finally {
        setBusyIds((prev) => {
          const next = new Set(prev);
          next.delete(plugin.id);
          return next;
        });
      }
    },
    [pushToast, store],
  );

  const enabledCount = useMemo(() => builtinPlugins.filter((p) => p.enabled).length, [builtinPlugins]);

  const filteredPlugins = useMemo(() => {
    const q = query.trim().toLowerCase();
    return builtinPlugins.filter((plugin) => {
      if (filter === "enabled" && !plugin.enabled) return false;
      if (filter !== "all" && filter !== "enabled" && extensionCategoryFor(plugin.id) !== filter) return false;
      if (!q) return true;
      return plugin.name.toLowerCase().includes(q) || plugin.id.toLowerCase().includes(q) || plugin.description.toLowerCase().includes(q);
    });
  }, [builtinPlugins, filter, query]);

  const grouped = useMemo(() => {
    const byCategory = new Map<ExtensionCategoryId, PluginDescriptor[]>();
    for (const plugin of filteredPlugins) {
      const cat = extensionCategoryFor(plugin.id);
      const list = byCategory.get(cat) ?? [];
      list.push(plugin);
      byCategory.set(cat, list);
    }
    return EXTENSION_CATEGORIES.map((meta) => ({
      meta,
      items: (byCategory.get(meta.id) ?? []).sort((a, b) => Number(b.enabled) - Number(a.enabled) || a.name.localeCompare(b.name)),
    })).filter((group) => group.items.length > 0);
  }, [filteredPlugins]);

  return (
    <div data-testid="settings-extensions-pane" className="flex flex-col gap-6">
      <Card>
        <CardBody className="flex flex-col gap-4">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-section font-semibold text-[var(--eh-text)]">Extensions</h2>
                <Badge tone="neutral" data-testid="extensions-enabled-count">
                  {enabledCount} of {builtinPlugins.length} enabled
                </Badge>
              </div>
              <p className="mt-1 text-meta text-[var(--eh-text-muted)]">
                Turn official extensions on or off live without restarting. Fresh installs start minimal with assistant essentials only —
                turning an extension off hides its pages and tools while keeping its data safe.
              </p>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <Button
                variant="secondary"
                size="sm"
                iconLeft={<Icon name="plug" className="h-3.5 w-3.5" />}
                onClick={() => store.getState().navigate({ kind: "settings", pane: "connections" })}
              >
                External & MCP
              </Button>
              <Button
                variant="secondary"
                size="sm"
                iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
                onClick={() => {
                  refresh().catch(() => undefined);
                }}
                disabled={refreshing}
              >
                {refreshing ? "Refreshing…" : "Refresh"}
              </Button>
            </div>
          </div>

          <div className="flex flex-col gap-3">
            <Input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Search extensions (Tasks, Calendar, Diary, Browser, Focus…)"
              aria-label="Search extensions"
              data-testid="extensions-search-input"
            />
            <div className="flex flex-wrap items-center gap-1.5" role="tablist" aria-label="Filter extensions by category">
              {(
                [
                  { id: "all", label: `All (${builtinPlugins.length})` },
                  { id: "enabled", label: `Enabled (${enabledCount})` },
                  ...EXTENSION_CATEGORIES.map((c) => ({ id: c.id, label: c.label })),
                ] as Array<{ id: ExtensionsFilter; label: string }>
              ).map((tab) => {
                const active = filter === tab.id;
                return (
                  <button
                    key={tab.id}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    data-testid={`extensions-filter-${tab.id}`}
                    onClick={() => setFilter(tab.id)}
                    className={
                      active
                        ? "rounded-full border border-[var(--eh-border-heavy)] bg-[var(--eh-pressed)] px-3 py-1 text-caption font-semibold text-[var(--eh-text)] shadow-[0_1px_2px_rgba(0,0,0,0.05)] transition-colors"
                        : "rounded-full border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-3 py-1 text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text)]"
                    }
                  >
                    {tab.label}
                  </button>
                );
              })}
            </div>
          </div>
        </CardBody>
      </Card>

      {!pluginsLoaded && builtinPlugins.length === 0 ? (
        <Card>
          <CardBody className="py-8 text-center text-meta text-[var(--eh-text-muted)]">Loading extensions…</CardBody>
        </Card>
      ) : grouped.length === 0 ? (
        <Card>
          <CardBody className="flex flex-col items-center gap-2 py-8 text-center">
            <p className="text-row font-medium text-[var(--eh-text)]">No extensions match that filter</p>
            <p className="text-meta text-[var(--eh-text-muted)]">Try clearing your search or switching back to All.</p>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                setQuery("");
                setFilter("all");
              }}
            >
              Reset filter
            </Button>
          </CardBody>
        </Card>
      ) : (
        grouped.map(({ meta, items }) => (
          <section key={meta.id} data-testid={`extensions-group-${meta.id}`} className="flex flex-col gap-2.5">
            <div className="px-1">
              <h3 className="text-row font-semibold text-[var(--eh-text)]">{meta.label}</h3>
              <p className="text-caption text-[var(--eh-text-muted)]">{meta.description}</p>
            </div>
            <Card>
              <div className="divide-y divide-[var(--eh-border)]">
                {items.map((plugin) => {
                  const status = healthBadge(plugin);
                  const busy = busyIds.has(plugin.id);
                  const essential = ESSENTIAL_IDS.has(plugin.id);
                  return (
                    <div
                      key={plugin.id}
                      data-testid={`extension-row-${plugin.id}`}
                      className="flex items-start justify-between gap-4 px-4 py-3.5"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-row font-medium text-[var(--eh-text)]">{plugin.name}</span>
                          <Badge tone={status.tone}>{status.label}</Badge>
                          {essential && <Badge tone="info">Essential</Badge>}
                          <span className="font-mono text-caption text-[var(--eh-text-muted)]">{plugin.id}</span>
                        </div>
                        <p className="mt-1 text-meta text-[var(--eh-text-muted)]">{plugin.description}</p>
                        {plugin.health.lastError && plugin.enabled && (
                          <p className="mt-1 text-caption text-[var(--eh-danger)]">{plugin.health.lastError}</p>
                        )}
                      </div>
                      <div className="flex shrink-0 items-center pt-0.5">
                        <Switch
                          checked={plugin.enabled}
                          disabled={busy}
                          aria-label={`Toggle ${plugin.name}`}
                          onCheckedChange={(next) => {
                            handleToggle(plugin, next).catch(() => undefined);
                          }}
                        />
                      </div>
                    </div>
                  );
                })}
              </div>
            </Card>
          </section>
        ))
      )}
    </div>
  );
}
