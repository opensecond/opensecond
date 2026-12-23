import { type ReactNode, useState } from "react";
import type { PluginDescriptor } from "@/api/types.ts";
import {
  Badge,
  type BadgeTone,
  Button,
  Card,
  CardBody,
  CardDescription,
  CardHeader,
  CardTitle,
  Icon,
  type IconName,
  Switch,
} from "@/design-system/index.ts";
import { pluginHealthTone } from "@/plugins/createPluginSummaryStore.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface PluginKpiSpec {
  label: string;
  value: string | number;
  truncate?: boolean;
}

export interface PluginToggleSpec {
  key: string;
  label: string;
  description: string;
  checked: boolean;
  onToggle: (checked: boolean) => Promise<void>;
}

export interface PluginBadgeSpec {
  key: string;
  label: string;
  tone?: BadgeTone;
}

export interface PluginSettingsCardProps {
  testId: string;
  icon: IconName;
  plugin: PluginDescriptor;
  loading: boolean;
  togglesDisabled: boolean;
  onRefresh: () => void;
  kpis: readonly PluginKpiSpec[];
  toggles: readonly PluginToggleSpec[];
  badges: readonly PluginBadgeSpec[];
  refreshLabel?: string;
  headerActions?: ReactNode;
  children?: ReactNode;
}

/** Shared compact card shell for plugin `settings.panel` slots using `--eh-*` tokens. */
export function PluginSettingsCard({
  testId,
  icon,
  plugin,
  loading,
  togglesDisabled,
  onRefresh,
  kpis,
  toggles,
  badges,
  refreshLabel = "Refresh",
  headerActions,
  children,
}: PluginSettingsCardProps) {
  const store = useWorkspaceStoreApi();
  const [updatingKey, setUpdatingKey] = useState<string | null>(null);

  const handleRefresh = () => {
    store
      .getState()
      .refreshPlugins()
      .catch(() => undefined);
    onRefresh();
  };

  return (
    <Card data-testid={testId}>
      <CardHeader className="items-center">
        <div className="flex min-w-0 flex-col gap-0.5">
          <div className="flex items-center gap-2">
            <Icon name={icon} className="h-4 w-4 text-[var(--eh-text)]" />
            <CardTitle>{plugin.name}</CardTitle>
            <Badge tone={pluginHealthTone(plugin.health.status)} dot>
              {plugin.health.status}
            </Badge>
            <Badge tone="neutral">v{plugin.version}</Badge>
          </div>
          <CardDescription>{plugin.description}</CardDescription>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {headerActions}
          <Button
            size="sm"
            variant="secondary"
            loading={loading}
            iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
            onClick={handleRefresh}
          >
            {refreshLabel}
          </Button>
        </div>
      </CardHeader>

      <CardBody className="flex flex-col gap-3 pt-1">
        {plugin.health.message && (
          <div className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] px-3 py-2 text-caption text-[var(--eh-text-muted)]">
            {plugin.health.message}
          </div>
        )}

        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
          {kpis.map((item) => (
            <div
              key={item.label}
              className="rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-inset-bg)] p-2.5"
            >
              <div className="text-micro text-[var(--eh-text-faint)]">{item.label}</div>
              <div
                className={
                  item.truncate
                    ? "mt-0.5 truncate text-list font-semibold text-[var(--eh-text)]"
                    : "mt-0.5 text-body font-semibold tabular-nums text-[var(--eh-text)]"
                }
              >
                {item.value}
              </div>
            </div>
          ))}
        </div>

        {toggles.length > 0 && (
          <div className="flex flex-col divide-y divide-[var(--eh-border-subtle)] rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] px-3">
            {toggles.map((item) => (
              <div key={item.key} className="flex items-center justify-between gap-3 py-2.5">
                <div className="min-w-0">
                  <div className="text-list font-medium text-[var(--eh-text)]">{item.label}</div>
                  <div className="text-caption text-[var(--eh-text-muted)]">{item.description}</div>
                </div>
                <Switch
                  checked={item.checked}
                  disabled={togglesDisabled || updatingKey === item.key}
                  aria-label={item.label}
                  onCheckedChange={(checked) => {
                    setUpdatingKey(item.key);
                    item
                      .onToggle(checked)
                      .finally(() => setUpdatingKey(null))
                      .catch(() => undefined);
                  }}
                />
              </div>
            ))}
          </div>
        )}

        {children}

        <div className="flex flex-wrap items-center gap-1.5">
          {(plugin.uiSlots ?? []).map((slot) => (
            <Badge key={slot.slotId} tone="neutral" variant="outline">
              {slot.slot}
            </Badge>
          ))}
          {badges.map((b) => (
            <Badge key={b.key} tone={b.tone ?? "neutral"}>
              {b.label}
            </Badge>
          ))}
        </div>
      </CardBody>
    </Card>
  );
}
