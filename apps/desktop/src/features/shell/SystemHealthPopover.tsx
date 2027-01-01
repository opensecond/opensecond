import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { OpenSecondState, EnvironmentsPage, Job, Machine, MachineWarning } from "@/api/types.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import { isTasksPluginEnabled, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { Button, Icon, Popover, Tooltip, cn } from "@/design-system/index.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export type HealthPlane = "machines" | "activity" | "connections";
export type HealthSeverity = "warn" | "danger";

export interface HealthIssue {
  id: string;
  plane: HealthPlane;
  severity: HealthSeverity;
  title: string;
  detail: string;
  target: DesktopRoute;
}

export interface CollectSystemHealthInput {
  state: OpenSecondState | null;
  machines?: readonly Machine[];
  environments?: EnvironmentsPage | null;
  jobs?: readonly Job[];
}

const PLANE_GROUPS: ReadonlyArray<{ key: HealthPlane; label: string }> = [
  { key: "machines", label: "Devices" },
  { key: "activity", label: "Activity" },
  { key: "connections", label: "Connections" },
];

function isArrayValue<T>(value: readonly T[] | null | undefined): value is readonly T[] {
  return Array.isArray(value);
}

function asArray<T>(value: readonly T[] | null | undefined): readonly T[] {
  return isArrayValue(value) ? value : [];
}

/** Aggregates items needing attention across Compute (Machines), Execution (Activity), and Capabilities (Connections). */
export function collectSystemHealthIssues(input: CollectSystemHealthInput): HealthIssue[] {
  const issues: HealthIssue[] = [];

  // 1. Machines plane
  const machines = asArray(input.machines);
  for (const m of machines) {
    const warnings: readonly MachineWarning[] = asArray(m.warnings);
    const needsAttention =
      m.state === "offline" ||
      m.state === "low" ||
      m.state === "warn" ||
      m.state === "stale" ||
      warnings.length > 0 ||
      m.placeable === false;
    if (!needsAttention) continue;

    const hasCritical = warnings.some((w) => w.level === "critical");
    const severity: HealthSeverity =
      m.state === "low" || hasCritical || (m.state === "offline" && m.placeable === false) ? "danger" : "warn";
    const detail = warnings[0]?.text || m.skipWhy || m.status || m.state;
    issues.push({
      id: `machine:${m.id}`,
      plane: "machines",
      severity,
      title: m.name || m.id,
      detail,
      target: { kind: "machines" },
    });
  }

  // 2. Activity plane (failed jobs, failed background tasks, failed workers)
  const seenActivityIds = new Set<string>();
  const jobs = asArray(input.jobs);
  for (const job of jobs) {
    if (job.state !== "failed") continue;
    seenActivityIds.add(job.id);
    issues.push({
      id: `job:${job.id}`,
      plane: "activity",
      severity: "danger",
      title: job.title ?? job.name ?? job.id,
      detail: job.last?.text ?? (job.exit ? `Failed (${job.exit})` : "Background job failed"),
      target: { kind: "job", jobId: job.id },
    });
  }

  const backgroundTasks = asArray(input.state?.tasks);
  for (const task of backgroundTasks) {
    if ((task.status !== "failed" && task.status !== "error") || seenActivityIds.has(task.id)) continue;
    seenActivityIds.add(task.id);
    issues.push({
      id: `task-bg:${task.id}`,
      plane: "activity",
      severity: "danger",
      title: task.description || task.id,
      detail: task.summary || `Status: ${task.status}`,
      target: { kind: "jobs" },
    });
  }

  const workingRows = asArray(input.state?.working);
  for (const work of workingRows) {
    if ((work.state !== "failed" && work.state !== "error") || seenActivityIds.has(work.id)) continue;
    seenActivityIds.add(work.id);
    issues.push({
      id: `working:${work.id}`,
      plane: "activity",
      severity: "danger",
      title: work.title || work.id,
      detail: work.line ?? work.progress ?? `State: ${work.state}`,
      target:
        work.task && isTasksPluginEnabled()
          ? { kind: "extension", routeId: TASKS_ROUTE_IDS.taskDetail, params: { taskId: String(work.task) } }
          : { kind: "jobs" },
    });
  }

  // 3. Connections plane (connection probes, awareness sources, model accounts, outdated Chrome profiles)
  const seenEnvIds = new Set<string>();
  const groups = asArray(input.environments?.groups);
  for (const group of groups) {
    const items = asArray(group.items);
    for (const item of items) {
      seenEnvIds.add(item.id);
      if (item.state !== "down" && item.state !== "warn") continue;
      issues.push({
        id: `env:${item.id}`,
        plane: "connections",
        severity: item.state === "down" ? "danger" : "warn",
        title: item.name || item.id,
        detail: item.error ?? item.lastError?.error ?? item.status ?? item.detail ?? item.state,
        target: { kind: "environment", environmentId: item.id },
      });
    }
  }

  const awareness = asArray(input.state?.awareness);
  for (const src of awareness) {
    if (seenEnvIds.has(src.id)) continue;
    if (src.state !== "down" && src.state !== "stale") continue;
    issues.push({
      id: `awareness:${src.id}`,
      plane: "connections",
      severity: src.state === "down" ? "danger" : "warn",
      title: src.name || src.id,
      detail: src.error ?? src.detail ?? src.state,
      target: { kind: "environment", environmentId: src.id },
    });
  }

  const usageAccounts = asArray(input.state?.usage);
  const accounts = usageAccounts.length > 0 ? usageAccounts : asArray(input.state?.accounts);
  for (const acct of accounts) {
    const signedOut = acct.loggedIn === false;
    const rateLimited = Boolean(acct.limitedUntil);
    const high5h = typeof acct.used5h === "number" && acct.used5h >= 90;
    const high7d = typeof acct.used7d === "number" && acct.used7d >= 90;
    if (!signedOut && !rateLimited && !high5h && !high7d) continue;

    const peak = Math.round(Math.max(acct.used5h ?? 0, acct.used7d ?? 0));
    const detail = signedOut ? "Signed out — reconnect account" : rateLimited ? "Rate limited" : `Quota at ${peak}%`;
    issues.push({
      id: `account:${acct.id}`,
      plane: "connections",
      severity: signedOut ? "danger" : "warn",
      title: acct.name || acct.id,
      detail,
      target: { kind: "settings", pane: "account" },
    });
  }

  const chromeProfiles = asArray(input.state?.chrome);
  for (const prof of chromeProfiles) {
    if (prof.outdated !== true) continue;
    issues.push({
      id: `chrome:${prof.id}`,
      plane: "connections",
      severity: "warn",
      title: prof.label || prof.name,
      detail: "Chrome extension update needed",
      target: { kind: "settings", pane: "chrome" },
    });
  }

  return issues;
}

/** Calm footer System Health pill and popover grouped across Machines, Activity, and Connections. */
export function SystemHealthPopover() {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const getClient = useWorkspace((s) => s.getClient);

  const [machines, setMachines] = useState<readonly Machine[]>([]);
  const [environments, setEnvironments] = useState<EnvironmentsPage | null>(null);
  const [jobs, setJobs] = useState<readonly Job[]>([]);
  const [checking, setChecking] = useState(false);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const refreshHealth = useCallback(async () => {
    const client = getClient();
    if (!client || connectionMode !== "live") return;
    setChecking(true);
    try {
      const [envRes, machRes, jobsRes] = await Promise.allSettled([
        client.getEnvironments(),
        client.listMachines(undefined, { history: false }),
        client.listJobs(),
      ]);
      if (!mountedRef.current) return;
      if (envRes.status === "fulfilled" && envRes.value && Array.isArray(envRes.value.groups)) {
        setEnvironments(envRes.value);
      }
      if (machRes.status === "fulfilled" && machRes.value && Array.isArray(machRes.value.machines)) {
        setMachines(machRes.value.machines);
      }
      if (jobsRes.status === "fulfilled" && jobsRes.value && Array.isArray(jobsRes.value.jobs)) {
        setJobs(jobsRes.value.jobs);
      }
    } finally {
      if (mountedRef.current) setChecking(false);
    }
  }, [connectionMode, getClient]);

  useEffect(() => {
    if (connectionMode !== "live") return undefined;
    refreshHealth().catch(() => undefined);
    const id = setInterval(() => {
      refreshHealth().catch(() => undefined);
    }, 60_000);
    return () => clearInterval(id);
  }, [connectionMode, refreshHealth]);

  const issues = useMemo(() => collectSystemHealthIssues({ state, machines, environments, jobs }), [environments, jobs, machines, state]);
  const hasDanger = issues.some((i) => i.severity === "danger");
  const isLive = connectionMode === "live";
  const issuePillLabel = issues.length === 1 ? "1 issue" : `${issues.length} issues`;

  return (
    <Popover
      side="top"
      align="end"
      className="w-[320px] p-0"
      trigger={({ toggle, ...aria }) => {
        if (issues.length === 0) {
          return (
            <Tooltip content="All systems healthy">
              <button
                type="button"
                data-testid="system-health-trigger"
                aria-label="System Health: All systems healthy"
                onClick={toggle}
                className="flex h-6 w-6 items-center justify-center rounded-[var(--eh-radius-sm)] transition-colors duration-150 hover:bg-[var(--eh-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-text)]"
                {...aria}
              >
                <span
                  className={cn(
                    "h-2 w-2 rounded-full transition-colors",
                    isLive ? "bg-[var(--eh-success)]/85" : "bg-[var(--eh-text-faint)]/45",
                  )}
                />
              </button>
            </Tooltip>
          );
        }

        return (
          <button
            type="button"
            data-testid="system-health-trigger"
            aria-label={`System Health: ${issuePillLabel}`}
            onClick={toggle}
            className="inline-flex h-[22px] shrink-0 items-center gap-[5px] rounded-full border border-[var(--eh-border)] px-2 text-micro font-medium whitespace-nowrap text-[var(--eh-text-muted)] hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-[var(--eh-text)]"
            {...aria}
          >
            <span
              aria-hidden="true"
              className={cn("h-1.5 w-1.5 rounded-full", hasDanger ? "bg-[var(--eh-danger)]" : "bg-[var(--eh-text)]")}
            />
            <span>{issuePillLabel}</span>
          </button>
        );
      }}
    >
      {(close) => (
        <div data-testid="system-health-popover" className="flex flex-col">
          <div className="flex items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-3 py-2.5">
            <div className="flex items-center gap-2">
              <span
                aria-hidden="true"
                className={cn(
                  "h-2 w-2 rounded-full",
                  issues.length === 0 ? "bg-[var(--eh-success)]" : hasDanger ? "bg-[var(--eh-danger)]" : "bg-[var(--eh-warn)]",
                )}
              />
              <span className="text-caption font-semibold text-[var(--eh-text)]">System Health</span>
            </div>
            <Button
              size="sm"
              variant="ghost"
              data-testid="system-health-check-now"
              loading={checking}
              iconLeft={<Icon name="refresh" className="h-3 w-3" />}
              onClick={() => {
                refreshHealth().catch(() => undefined);
              }}
              className="h-6 px-2 text-micro"
            >
              Check now
            </Button>
          </div>

          {issues.length === 0 ? (
            <div className="flex flex-col gap-3 px-3 py-3">
              <div className="text-caption text-[var(--eh-text-muted)]">
                All systems healthy — no device, activity, or connection issues detected.
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <Button
                  size="sm"
                  variant="secondary"
                  className="h-6 px-2 text-micro"
                  onClick={() => {
                    store.getState().navigate({ kind: "machines" });
                    close();
                  }}
                >
                  Devices
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  className="h-6 px-2 text-micro"
                  onClick={() => {
                    store.getState().navigate({ kind: "jobs" });
                    close();
                  }}
                >
                  Activity
                </Button>
                <Button
                  size="sm"
                  variant="secondary"
                  className="h-6 px-2 text-micro"
                  onClick={() => {
                    store.getState().navigate({ kind: "settings", pane: "connections" });
                    close();
                  }}
                >
                  Connections
                </Button>
              </div>
            </div>
          ) : (
            <div className="flex max-h-[320px] flex-col gap-2 overflow-y-auto p-2">
              {PLANE_GROUPS.map((plane) => {
                const groupIssues = issues.filter((i) => i.plane === plane.key);
                if (groupIssues.length === 0) return null;
                return (
                  <div key={plane.key} data-testid={`health-group-${plane.key}`} className="flex flex-col gap-1">
                    <div className="px-1.5 text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">
                      {plane.label}
                    </div>
                    {groupIssues.map((issue) => (
                      <button
                        key={issue.id}
                        type="button"
                        data-testid={`health-issue-${issue.id}`}
                        onClick={() => {
                          store.getState().navigate(issue.target);
                          close();
                        }}
                        className="flex w-full items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-2 py-1.5 text-left transition-colors hover:bg-[var(--eh-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-text)]"
                      >
                        <div className="flex min-w-0 flex-1 items-start gap-2">
                          <span
                            aria-hidden="true"
                            className={cn(
                              "mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full",
                              issue.severity === "danger" ? "bg-[var(--eh-danger)]" : "bg-[var(--eh-warn)]",
                            )}
                          />
                          <div className="min-w-0 flex-1">
                            <div className="truncate text-caption font-medium text-[var(--eh-text)]">{issue.title}</div>
                            <div className="truncate text-micro text-[var(--eh-text-muted)]">{issue.detail}</div>
                          </div>
                        </div>
                        <Icon name="chevron-right" className="h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                      </button>
                    ))}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}
    </Popover>
  );
}
