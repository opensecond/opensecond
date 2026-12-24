import { useCallback, useEffect, useMemo, useState } from "react";
import type { Environment, EnvironmentsPage } from "@/api/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  CardHeader,
  CardTitle,
  Dialog,
  EmptyState,
  ListRow,
  cn,
  useToast,
  Icon,
} from "@/design-system/index.ts";
import { PREVIEW_ENVIRONMENTS } from "@/features/phase4PreviewData.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface EnvironmentDetailPageProps {
  environmentId?: string;
}

/** Connection diagnostics and runtime health probe detail screen (backed by `/api/environments`). */
export function EnvironmentDetailPage({ environmentId }: EnvironmentDetailPageProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [page, setPage] = useState<EnvironmentsPage | null>(() => (connectionMode === "preview" ? PREVIEW_ENVIRONMENTS : null));
  const [selectedId, setSelectedId] = useState<string | null>(environmentId ?? null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [unlinkTarget, setUnlinkTarget] = useState<Environment | null>(null);
  const [outcomeNote, setOutcomeNote] = useState<string | null>(null);
  const [outcomeLink, setOutcomeLink] = useState<string | null>(null);

  useEffect(() => {
    if (environmentId) setSelectedId(environmentId);
  }, [environmentId]);

  const loadEnvironments = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || connectionMode === "preview") {
      setPage(connectionMode === "preview" ? PREVIEW_ENVIRONMENTS : null);
      return;
    }
    try {
      const next = await client.getEnvironments();
      setPage(next);
    } catch {
      // Keep stale page on background poll error
    }
  }, [connectionMode, store]);

  useEffect(() => {
    loadEnvironments().catch(() => undefined);
    if (connectionMode === "preview") return undefined;
    const id = setInterval(() => {
      loadEnvironments().catch(() => undefined);
    }, 10_000);
    return () => clearInterval(id);
  }, [loadEnvironments, connectionMode]);

  const allItems = useMemo(() => (page?.groups ?? []).flatMap((g) => g.items), [page?.groups]);
  const selected = useMemo(() => (selectedId ? allItems.find((i) => i.id === selectedId) : allItems[0]) ?? null, [allItems, selectedId]);

  const runEnvAction = async (env: Environment, actionId: string) => {
    setBusyAction(actionId);
    setOutcomeNote(null);
    setOutcomeLink(null);
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        setOutcomeNote(actionId === "check" ? "Checked just now: healthy." : `Completed "${actionId}" for ${env.name}.`);
        pushToast({ title: `${env.name}: ${actionId} finished`, tone: "success" });
        setUnlinkTarget(null);
        return;
      }
      const next = await client.checkEnvironment(env.id, actionId);
      setPage(next);
      setOutcomeNote(next.note ?? (actionId === "check" ? "Checked just now." : null));
      setOutcomeLink(next.link ?? null);
      setUnlinkTarget(null);
    } catch (err) {
      pushToast({
        title: "Connection diagnostic action failed",
        description: err instanceof Error ? err.message : "Error",
        tone: "danger",
      });
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <div data-testid="environment-detail-page" className="flex min-h-0 flex-1 overflow-hidden bg-[var(--eh-bg)]">
      {/* Left List */}
      <div className="flex w-[260px] shrink-0 flex-col gap-3 overflow-y-auto border-r border-[var(--eh-border)] bg-[var(--eh-bg)] p-3">
        <div className="flex flex-col gap-1.5 px-1">
          <button
            type="button"
            data-testid="diagnostics-back-connections"
            onClick={() => store.getState().navigate({ kind: "settings", pane: "connections" })}
            className="inline-flex w-fit items-center gap-1 text-caption font-medium text-[var(--eh-text)] hover:underline"
          >
            <Icon name="arrow-left" className="h-3 w-3" />
            <span>Connections</span>
          </button>
          <div className="flex items-center justify-between gap-2">
            <h1 className="text-body font-bold tracking-[-0.02em] text-[var(--eh-text)]">Connection Diagnostics</h1>
            {page && (
              <Badge tone={page.summary.down > 0 ? "danger" : page.summary.warn > 0 ? "warn" : "success"}>{page.summary.ok} ok</Badge>
            )}
          </div>
        </div>

        {(page?.groups ?? []).map((grp) => (
          <div key={grp.id} className="flex flex-col gap-1">
            <div className="px-1.5 text-micro font-semibold uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">{grp.title}</div>
            {grp.items.map((item) => (
              <ListRow
                key={item.id}
                compact
                selected={selected?.id === item.id}
                title={item.name}
                subtitle={item.status}
                leading={
                  <span
                    className={cn(
                      "h-2 w-2 rounded-full",
                      item.state === "ok"
                        ? "bg-[var(--eh-success)]"
                        : item.state === "warn"
                          ? "bg-[var(--eh-warn)]"
                          : item.state === "off"
                            ? "bg-[var(--eh-text-faint)]"
                            : "bg-[var(--eh-danger)]",
                    )}
                  />
                }
                onClick={() => {
                  setSelectedId(item.id);
                  setOutcomeNote(null);
                  setOutcomeLink(null);
                }}
              />
            ))}
          </div>
        ))}
      </div>

      {/* Right Detail */}
      <div className="flex-1 overflow-y-auto px-6 py-5">
        {!selected ? (
          <EmptyState
            icon={<Icon name="plug-zap" className="h-5 w-5 text-[var(--eh-text)]" />}
            title="Select a connection"
            description="Inspect connected apps, data sources, and runtime diagnostics."
          />
        ) : (
          <div className="mx-auto flex w-full max-w-column flex-col gap-4">
            <div className="flex flex-wrap items-start justify-between gap-3 border-b border-[var(--eh-border-subtle)] pb-4">
              <div>
                <div className="flex items-center gap-2">
                  <h2 className="text-section-title font-semibold text-[var(--eh-text)]">{selected.name}</h2>
                  {selected.legacy && <Badge tone="neutral">Legacy</Badge>}
                  <Badge
                    tone={
                      selected.state === "ok"
                        ? "success"
                        : selected.state === "warn"
                          ? "warn"
                          : selected.state === "off"
                            ? "neutral"
                            : "danger"
                    }
                    dot
                  >
                    {selected.status}
                  </Badge>
                </div>
                {selected.detail && <p className="mt-1 text-list text-[var(--eh-text-muted)]">{selected.detail}</p>}
              </div>

              <div className="flex flex-wrap items-center gap-2">
                {selected.actions
                  .filter((a) => a.id !== "health-sync")
                  .map((action) => (
                    <Button
                      key={action.id}
                      size="sm"
                      variant={action.id === "unlink" ? "danger" : "secondary"}
                      loading={busyAction === action.id}
                      iconLeft={
                        action.id === "check" ? <Icon name="refresh" className="h-3.5 w-3.5" /> : <Icon name="play" className="h-3 w-3" />
                      }
                      onClick={() => {
                        if (action.id === "unlink") setUnlinkTarget(selected);
                        else runEnvAction(selected, action.id).catch(() => undefined);
                      }}
                    >
                      {action.label}
                    </Button>
                  ))}
              </div>
            </div>

            {selected.hint && (
              <div className="flex items-start gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-warn-soft)] px-3.5 py-2.5 text-caption text-[var(--eh-warn-text)]">
                <Icon name="info" className="mt-0.5 h-4 w-4 shrink-0" />
                <span>{selected.hint}</span>
              </div>
            )}

            {outcomeNote && (
              <div className="flex items-center gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-success-soft)] px-3.5 py-2 text-caption text-[var(--eh-success-text)]">
                <Icon name="check" className="h-4 w-4 shrink-0" />
                <span>{outcomeNote}</span>
              </div>
            )}

            {outcomeLink && /^https?:\/\//i.test(outcomeLink) && (
              <div className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-3 py-2 text-caption">
                <span className="truncate font-mono text-[var(--eh-text)]">{outcomeLink}</span>
                <div className="flex shrink-0 gap-1.5">
                  <Button
                    size="sm"
                    variant="secondary"
                    iconLeft={<Icon name="copy" className="h-3 w-3" />}
                    onClick={() => {
                      navigator.clipboard?.writeText(outcomeLink).catch(() => undefined);
                      pushToast({ title: "Copied link", tone: "success" });
                    }}
                  >
                    Copy
                  </Button>
                  <Button
                    size="sm"
                    variant="primary"
                    iconLeft={<Icon name="external-link" className="h-3 w-3" />}
                    onClick={() => {
                      getDesktopBridge()
                        .shell.openExternal(outcomeLink)
                        .catch(() => undefined);
                    }}
                  >
                    Open
                  </Button>
                </div>
              </div>
            )}

            {selected.facts.length > 0 && (
              <Card>
                <CardHeader>
                  <CardTitle>Details</CardTitle>
                </CardHeader>
                <CardBody className="flex flex-col gap-2">
                  {selected.facts.map((fact) => (
                    <div key={fact.label} className="flex items-center justify-between gap-3 text-list">
                      <span className="text-[var(--eh-text-muted)]">{fact.label}</span>
                      <span className="font-mono text-[var(--eh-text)]">{fact.value}</span>
                    </div>
                  ))}
                </CardBody>
              </Card>
            )}

            {selected.lists.map((list) => (
              <Card key={list.title}>
                <CardHeader>
                  <CardTitle>{list.title}</CardTitle>
                </CardHeader>
                <CardBody className="flex flex-col gap-1.5">
                  {list.items.length === 0 ? (
                    <span className="text-caption text-[var(--eh-text-muted)]">{list.empty ?? "None"}</span>
                  ) : (
                    list.items.map((item) => (
                      <div key={item.name} className="flex items-center justify-between text-list">
                        <span className="text-[var(--eh-text)]">{item.name}</span>
                        {item.value && <span className="text-[var(--eh-text-muted)]">{item.value}</span>}
                      </div>
                    ))
                  )}
                </CardBody>
              </Card>
            ))}

            {(selected.error || selected.lastError) && (
              <Card className="border-[var(--eh-danger)]/35">
                <CardBody className="flex items-start gap-2 text-caption text-[var(--eh-danger-text)]">
                  <Icon name="triangle-alert" className="mt-0.5 h-4 w-4 shrink-0" />
                  <span>{selected.error ?? selected.lastError?.error}</span>
                </CardBody>
              </Card>
            )}
          </div>
        )}
      </div>

      <Dialog
        open={Boolean(unlinkTarget)}
        onOpenChange={(open) => {
          if (!open) setUnlinkTarget(null);
        }}
        size="sm"
        title={`Unlink ${unlinkTarget?.name ?? ""}?`}
        description="Unlink deletes only its active sign-in credentials; what your assistant already read stays in history."
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setUnlinkTarget(null)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="danger"
              loading={busyAction === "unlink"}
              onClick={() => {
                if (unlinkTarget) runEnvAction(unlinkTarget, "unlink").catch(() => undefined);
              }}
            >
              Unlink
            </Button>
          </>
        }
      >
        <p className="text-list text-[var(--eh-text-muted)]">You can re-connect at any time from Connections.</p>
      </Dialog>
    </div>
  );
}
