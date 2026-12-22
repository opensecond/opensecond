import { useCallback, useEffect, useMemo, useState } from "react";
import type { Job, JobsPage, RunnerSession } from "@/api/types.ts";
import {
  Badge,
  Button,
  Card,
  CardBody,
  Dialog,
  EmptyState,
  Icon,
  Input,
  SegmentedControl,
  Tab,
  TabList,
  TabPanel,
  Tabs,
  cn,
  useToast,
} from "@/design-system/index.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { PREVIEW_SESSIONS } from "@/features/phase3Data.ts";
import { PREVIEW_JOBS } from "@/features/phase4PreviewData.ts";
import { ScheduledPage } from "@/features/scheduled/ScheduledPage.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export type ActivityTab = "running" | "sessions" | "services" | "scheduled";

export interface WorkingPageProps {
  initialTab?: ActivityTab;
  /** Drawn inside Settings: no page padding or scroll of its own, and the pane header carries the title. */
  embedded?: boolean;
}

function formatDurationSeconds(sec: number): string {
  const s = Math.max(0, Math.floor(sec));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  const remM = m % 60;
  if (h < 24) return remM > 0 ? `${h}h ${remM}m` : `${h}h`;
  const d = Math.floor(h / 24);
  const remH = h % 24;
  return remH > 0 ? `${d}d ${remH}h` : `${d}d`;
}

function formatSinceSpan(iso: string | null | undefined, endIso?: string | null): string | null {
  if (!iso) return null;
  const start = new Date(iso).getTime();
  const end = endIso ? new Date(endIso).getTime() : Date.now();
  if (!Number.isFinite(start) || !Number.isFinite(end)) return null;
  return formatDurationSeconds((end - start) / 1000);
}

function jobTaskRef(job: Job): { id: number; title: string } | null {
  if (job.task && typeof job.task === "object") {
    return { id: job.task.id, title: job.task.title };
  }
  if (typeof job.task === "number") {
    return { id: job.task, title: job.taskTitle ?? `Task #${job.task}` };
  }
  return null;
}

function sessionBadgeTone(status: string): "info" | "accent" | "warn" | "success" | "neutral" {
  const s = status.toLowerCase();
  if (s === "running" || s === "working") return "info";
  if (s === "waiting" || s === "asking") return "accent";
  if (s === "failed" || s === "error") return "warn";
  if (s === "done" || s === "completed") return "success";
  return "neutral";
}

function JobIcon({ kind, state }: { kind?: string; state: string }) {
  if (state === "failed") return <Icon name="circle-x" className="h-4 w-4 shrink-0 text-[var(--eh-danger)]" />;
  const live = state === "running" || state === "starting";
  const color = live ? "text-[var(--eh-info)]" : "text-[var(--eh-text-muted)]";
  switch (kind) {
    case "worker":
      return <Icon name="circle-user" className={cn("h-4 w-4 shrink-0", color)} />;
    case "session":
      return <Icon name="square-terminal" className={cn("h-4 w-4 shrink-0", color)} />;
    case "server":
      return <Icon name="network" className={cn("h-4 w-4 shrink-0", color)} />;
    case "service":
      return <Icon name="settings-sliders" className={cn("h-4 w-4 shrink-0", color)} />;
    case "launchd":
      return <Icon name="frame" className={cn("h-4 w-4 shrink-0", color)} />;
    default:
      return <Icon name="settings" className={cn("h-4 w-4 shrink-0", color)} />;
  }
}

/** Execution plane (Activity): live sessions, workers, background services, and schedules across machines. */
export function WorkingPage({ initialTab, embedded = false }: WorkingPageProps = {}) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const [activeTab, setActiveTab] = useState<ActivityTab>(initialTab ?? "running");
  const [page, setPage] = useState<JobsPage | null>(() => (connectionMode === "preview" ? PREVIEW_JOBS : null));
  const [problem, setProblem] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [kindFilter, setKindFilter] = useState<"all" | "worker" | "session" | "unit">("all");
  const [confirmJob, setConfirmJob] = useState<{ job: Job; action: "stop" | "clear" } | null>(null);
  const [acting, setActing] = useState(false);

  useEffect(() => {
    if (initialTab) setActiveTab(initialTab);
  }, [initialTab]);

  const loadJobs = useCallback(
    async (fresh = false) => {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        setPage((prev) => (connectionMode === "preview" ? (prev ?? PREVIEW_JOBS) : prev));
        setProblem(null);
        return;
      }
      try {
        const res = await client.listJobs(undefined, { fresh });
        setPage(res);
        setProblem(null);
      } catch (err) {
        setProblem(err instanceof Error ? err.message : "Couldn't read background jobs");
      }
    },
    [connectionMode, store],
  );

  useEffect(() => {
    loadJobs().catch(() => undefined);
    if (connectionMode === "preview") return undefined;
    const id = setInterval(() => {
      loadJobs().catch(() => undefined);
    }, 10_000);
    return () => clearInterval(id);
  }, [loadJobs, connectionMode]);

  const { workJobs, serviceJobs, allWorkCount, allServiceCount, failedCount, runningCount } = useMemo(() => {
    const q = query.trim().toLowerCase();
    const allJobs = page?.jobs ?? [];
    const isQuiet = (j: Job) => j.kind === "service" || j.kind === "server";

    const matchesSearch = (job: Job) => {
      if (!q) return true;
      return `${job.title ?? ""} ${job.name ?? ""} ${job.command ?? ""} ${job.place ?? job.machine ?? ""}`.toLowerCase().includes(q);
    };

    const rawWork = allJobs.filter((job) => {
      if (job.state !== "failed" && isQuiet(job)) return false;
      if (kindFilter === "worker" && job.kind !== "worker") return false;
      if (kindFilter === "session" && job.kind !== "session") return false;
      if (kindFilter === "unit" && job.kind !== "launchd" && job.kind !== "service" && job.kind !== "server") return false;
      return matchesSearch(job);
    });

    const work = [...rawWork].sort((a, b) => Number(b.state === "failed") - Number(a.state === "failed"));
    const services = allJobs.filter((j) => j.state !== "failed" && isQuiet(j) && matchesSearch(j));
    const allWork = allJobs.filter((j) => j.state === "failed" || !isQuiet(j));
    const allServices = allJobs.filter((j) => j.state !== "failed" && isQuiet(j));
    const failed = allWork.filter((j) => j.state === "failed").length;
    const running = allJobs.filter((j) => j.state === "running" || j.state === "starting").length;

    return {
      workJobs: work,
      serviceJobs: services,
      allWorkCount: allWork.length,
      allServiceCount: allServices.length,
      failedCount: failed,
      runningCount: running,
    };
  }, [page?.jobs, query, kindFilter]);

  const activeWorkers = useMemo(
    () => (state?.working ?? []).filter((w) => w.state === "working" || w.state === "running"),
    [state?.working],
  );

  const runnerSessions = useMemo<readonly RunnerSession[]>(() => {
    if (Array.isArray(state?.sessions)) return state.sessions;
    return connectionMode === "preview" ? PREVIEW_SESSIONS : [];
  }, [state?.sessions, connectionMode]);

  const filteredSessions = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return runnerSessions;
    return runnerSessions.filter((s) =>
      `${s.title} ${s.place} ${s.machine} ${s.project} ${s.doing ?? ""} ${s.statusLine ?? ""}`.toLowerCase().includes(q),
    );
  }, [runnerSessions, query]);

  const extraSessionJobs = useMemo(() => {
    const known = new Set(runnerSessions.map((s) => s.id));
    const q = query.trim().toLowerCase();
    return (page?.jobs ?? []).filter((j) => {
      if (j.kind !== "session") return false;
      const sid = j.id.replace(/^session:/, "");
      if (known.has(sid)) return false;
      if (!q) return true;
      return `${j.title ?? ""} ${j.name ?? ""} ${j.place ?? j.machine ?? ""}`.toLowerCase().includes(q);
    });
  }, [page?.jobs, query, runnerSessions]);

  const executeJobAction = async (job: Job, action: "stop" | "clear") => {
    setActing(true);
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        setPage((prev) =>
          prev
            ? {
                ...prev,
                jobs:
                  action === "clear"
                    ? prev.jobs.filter((j) => j.id !== job.id)
                    : prev.jobs.map((j) => (j.id === job.id ? { ...j, state: "ended", ended: new Date().toISOString(), stop: false } : j)),
              }
            : prev,
        );
        pushToast({ title: action === "stop" ? `Stopped ${job.name ?? job.id}` : `Cleared ${job.name ?? job.id}`, tone: "info" });
      } else {
        if (action === "stop") await client.stopJob({ id: job.id, machine: job.machine, action: "stop" });
        else await client.clearJob(job.id);
        await loadJobs(true);
        pushToast({ title: action === "stop" ? "Job stopped" : "Job cleared", tone: "success" });
      }
      setConfirmJob(null);
    } catch (err) {
      pushToast({ title: "Action failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setActing(false);
    }
  };

  const renderJobRow = (job: Job) => {
    const failed = job.state === "failed";
    const live = job.state === "running" || job.state === "starting";
    const taskRef = jobTaskRef(job);
    const span = formatSinceSpan(job.since, failed || !live ? job.ended : null);
    const activity = job.last ?? job.file;

    return (
      <div
        key={job.id}
        data-testid={`job-row-${job.id}`}
        className={cn(
          "flex items-start justify-between gap-3 rounded-[10px] border px-3.5 py-2.5 transition-colors",
          failed
            ? "border-[var(--eh-danger)]/35 bg-[var(--eh-danger-soft)]"
            : "border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] hover:bg-[var(--eh-hover)]",
        )}
      >
        <div className="flex min-w-0 flex-1 items-start gap-2.5 text-left">
          <span className="mt-0.5">
            <JobIcon kind={job.kind} state={job.state} />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={() => store.getState().navigate({ kind: "job", jobId: job.id })}
                className="truncate text-left text-list font-semibold text-[var(--eh-text)] hover:text-[var(--eh-text)] hover:underline focus-visible:outline-2 focus-visible:outline-[var(--eh-text)]"
              >
                {job.title ?? job.name ?? job.id}
              </button>
              {job.what && <Badge tone={failed ? "danger" : live ? "info" : "neutral"}>{job.what}</Badge>}
              {taskRef && (
                <button
                  type="button"
                  data-testid={`job-task-link-${job.id}`}
                  onClick={() => openThreadInPane(store, { kind: "task", taskId: taskRef.id })}
                  className="inline-flex items-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2 py-0.5 text-micro font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-text)]/40 hover:text-[var(--eh-text)]"
                >
                  E-{taskRef.id} · {taskRef.title}
                </button>
              )}
            </div>
            {activity && (
              <div className="mt-0.5 truncate text-caption text-[var(--eh-text-muted)]">
                {activity.from === "file" ? "File: " : ""}
                {activity.text}
              </div>
            )}
            <div className="mt-1 flex flex-wrap items-center gap-2 text-caption tabular-nums text-[var(--eh-text-faint)]">
              <span className={cn(failed && "font-semibold text-[var(--eh-danger-text)]")}>
                {failed
                  ? `Failed${job.exit ? ` · ${job.exit}` : ""}`
                  : live
                    ? `Running ${span ?? ""}`
                    : `Ended${span ? ` · ran ${span}` : ""}`}
              </span>
              {job.cpu !== null && job.cpu !== undefined && <span>· CPU {Math.round(job.cpu)}%</span>}
              {job.memory ? <span>· {(job.memory / (1024 * 1024 * 1024)).toFixed(2)} GB</span> : null}
              <button
                type="button"
                data-testid={`job-machine-link-${job.id}`}
                onClick={() => store.getState().navigate({ kind: "machines" })}
                className="inline-flex items-center gap-1 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2 py-0.5 text-micro font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-text)]/40 hover:text-[var(--eh-text)]"
              >
                <Icon name="server" className="h-3 w-3 shrink-0" aria-hidden="true" />
                <span>{job.place ?? job.machine ?? "Hut"}</span>
              </button>
              {job.ports.length > 0 && <span>· ports {job.ports.join(", ")}</span>}
            </div>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <Button
            size="sm"
            variant="ghost"
            aria-label={`Open ${job.title ?? job.id}`}
            iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
            onClick={() => store.getState().navigate({ kind: "job", jobId: job.id })}
          >
            Open
          </Button>
          {job.stop && (
            <Button
              size="sm"
              variant="danger"
              iconLeft={<Icon name="square" className="h-3 w-3" />}
              onClick={() => setConfirmJob({ job, action: "stop" })}
            >
              Stop
            </Button>
          )}
          {job.clear && (
            <Button size="sm" variant="secondary" onClick={() => setConfirmJob({ job, action: "clear" })}>
              Clear
            </Button>
          )}
        </div>
      </div>
    );
  };

  const sessionTabCount = runnerSessions.length + extraSessionJobs.length;

  return (
    <div data-testid="working-page" className={cn("flex flex-col", embedded ? "" : "flex-1 overflow-y-auto bg-[var(--eh-bg)] px-6 py-5")}>
      <div className={cn("flex w-full flex-col gap-5", !embedded && "mx-auto max-w-[960px]")}>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            {!embedded && <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">Activity</h1>}
            <p className="text-caption text-[var(--eh-text-muted)]">
              Live sessions, workers, background processes, and schedules across your machines · {runningCount} running
              {failedCount > 0 ? ` · ${failedCount} failed` : ""}
              {connectionMode !== "preview" ? " · live, every 10 s" : " · preview"}
            </p>
          </div>
          {activeTab !== "scheduled" && (
            <Button
              size="sm"
              variant="secondary"
              iconLeft={<Icon name="refresh" className="h-3.5 w-3.5" />}
              onClick={() => {
                loadJobs(true).catch(() => undefined);
              }}
            >
              Refresh
            </Button>
          )}
        </div>

        <Tabs value={activeTab} onValueChange={(v) => setActiveTab(v as ActivityTab)}>
          <TabList aria-label="Activity views">
            <Tab
              value="running"
              badge={
                allWorkCount + activeWorkers.length > 0 ? (
                  <Badge tone={failedCount > 0 ? "danger" : "neutral"}>{allWorkCount + activeWorkers.length}</Badge>
                ) : undefined
              }
            >
              Running
            </Tab>
            <Tab value="sessions" badge={sessionTabCount > 0 ? <Badge tone="neutral">{sessionTabCount}</Badge> : undefined}>
              Device runs
            </Tab>
            <Tab value="services" badge={allServiceCount > 0 ? <Badge tone="neutral">{allServiceCount}</Badge> : undefined}>
              Services
            </Tab>
            <Tab value="scheduled">Scheduled</Tab>
          </TabList>

          <TabPanel value="running" className="flex flex-col gap-4">
            {/* Active Task Workers */}
            {activeWorkers.length > 0 && (
              <Card>
                <CardBody className="flex flex-col gap-2 py-3">
                  <div className="text-micro font-semibold uppercase tracking-[0.05em] text-[var(--eh-text-faint)]">
                    Active Task Workers ({activeWorkers.length})
                  </div>
                  {activeWorkers.map((w) => (
                    <div
                      key={w.id}
                      className="flex items-center justify-between gap-2 rounded-[var(--eh-radius-row)] px-2 py-1.5 hover:bg-[var(--eh-hover)]"
                    >
                      <div className="min-w-0">
                        <div className="truncate text-list font-medium text-[var(--eh-text)]">{w.title}</div>
                        <div className="mt-0.5 flex flex-wrap items-center gap-2 text-caption text-[var(--eh-text-muted)]">
                          <span className="truncate">{w.line ?? w.progress ?? w.state}</span>
                          {w.machine && (
                            <button
                              type="button"
                              onClick={() => store.getState().navigate({ kind: "machines" })}
                              className="inline-flex items-center gap-1 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2 py-0.5 text-micro font-medium text-[var(--eh-text-muted)] hover:border-[var(--eh-text)]/40 hover:text-[var(--eh-text)]"
                            >
                              <Icon name="server" className="h-3 w-3 shrink-0" aria-hidden="true" />
                              <span>{w.machine}</span>
                            </button>
                          )}
                        </div>
                      </div>
                      {w.task && (
                        <Button size="sm" variant="ghost" onClick={() => openThreadInPane(store, { kind: "task", taskId: w.task! })}>
                          Open Task
                        </Button>
                      )}
                    </div>
                  ))}
                </CardBody>
              </Card>
            )}

            {/* Filter Bar */}
            <div className="flex flex-wrap items-center justify-between gap-3">
              <SegmentedControl
                aria-label="Filter job kind"
                size="sm"
                value={kindFilter}
                onChange={setKindFilter}
                options={[
                  { value: "all", label: "All" },
                  { value: "worker", label: "Workers" },
                  { value: "session", label: "Sessions" },
                  { value: "unit", label: "Systemd / Units" },
                ]}
              />
              <div className="w-[240px]">
                <Input
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  onClear={() => setQuery("")}
                  placeholder="Filter jobs, commands, machines…"
                  inputSize="sm"
                  leading={<Icon name="search" className="h-3.5 w-3.5" />}
                />
              </div>
            </div>

            {workJobs.length === 0 && activeWorkers.length === 0 ? (
              <EmptyState
                icon={<Icon name="activity" className="h-5 w-5 text-[var(--eh-text)]" />}
                title="No active workers or jobs running"
                description={problem ?? "Active workers, coding sessions, and systemd units will appear here."}
              />
            ) : (
              <div className="flex flex-col gap-2.5">{workJobs.map(renderJobRow)}</div>
            )}
          </TabPanel>

          <TabPanel value="sessions" className="flex flex-col gap-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="w-[260px]">
                <Input
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  onClear={() => setQuery("")}
                  placeholder="Filter runs, projects, machines…"
                  inputSize="sm"
                  leading={<Icon name="search" className="h-3.5 w-3.5" />}
                />
              </div>
              <Button
                size="sm"
                variant="secondary"
                iconLeft={<Icon name="laptop" className="h-3.5 w-3.5" />}
                onClick={() => store.getState().openTaskLauncher({ mode: "run" })}
              >
                Run Task on Device
              </Button>
            </div>

            {filteredSessions.length === 0 && extraSessionJobs.length === 0 ? (
              <EmptyState
                icon={<Icon name="terminal" className="h-5 w-5 text-[var(--eh-text)]" />}
                title="No runs on your devices"
                description="Runs on your devices start from a task."
                action={
                  <Button size="sm" variant="primary" onClick={() => store.getState().navigate({ kind: "tasks" })}>
                    Go to Tasks
                  </Button>
                }
              />
            ) : (
              <div className="flex flex-col gap-2.5">
                {filteredSessions.map((sess) => (
                  <div
                    key={sess.id}
                    data-testid={`activity-session-row-${sess.id}`}
                    className="flex items-start justify-between gap-3 rounded-[10px] border border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-3.5 py-2.5 transition-colors hover:bg-[var(--eh-hover)]"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <button
                          type="button"
                          onClick={() => openThreadInPane(store, { kind: "session", sessionId: sess.id })}
                          className="truncate text-left text-list font-semibold text-[var(--eh-text)] hover:text-[var(--eh-text)] hover:underline"
                        >
                          {sess.title}
                        </button>
                        <Badge tone={sessionBadgeTone(sess.status)} dot={sess.status.toLowerCase() === "running"}>
                          {sess.status}
                        </Badge>
                        {sess.model && <Badge tone="neutral">{sess.model}</Badge>}
                        {sess.tasks.map((taskId) => (
                          <button
                            key={taskId}
                            type="button"
                            data-testid={`activity-session-task-${sess.id}-${taskId}`}
                            onClick={() => openThreadInPane(store, { kind: "task", taskId })}
                            className="inline-flex items-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] px-2 py-0.5 text-micro font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-text)]/40 hover:text-[var(--eh-text)]"
                          >
                            Task #{taskId}
                          </button>
                        ))}
                      </div>
                      {(sess.ask || sess.doing || sess.statusLine || sess.last) && (
                        <div className="mt-0.5 truncate text-caption text-[var(--eh-text-muted)]">
                          {sess.ask ?? sess.doing ?? sess.statusLine ?? sess.last}
                        </div>
                      )}
                      <div className="mt-1 flex flex-wrap items-center gap-2 text-caption text-[var(--eh-text-faint)]">
                        <button
                          type="button"
                          data-testid={`activity-session-machine-${sess.id}`}
                          onClick={() => store.getState().navigate({ kind: "machines" })}
                          className="inline-flex items-center gap-1 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2 py-0.5 text-micro font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-text)]/40 hover:text-[var(--eh-text)]"
                        >
                          <Icon name="server" className="h-3 w-3 shrink-0" aria-hidden="true" />
                          <span>{sess.place || sess.machine}</span>
                        </button>
                        {sess.project && <span>· {sess.project}</span>}
                        {sess.branch && <span className="font-mono">· {sess.branch}</span>}
                      </div>
                    </div>
                    <Button
                      size="sm"
                      variant="ghost"
                      iconLeft={<Icon name="external-link" className="h-3.5 w-3.5" />}
                      onClick={() => store.getState().navigate({ kind: "session", sessionId: sess.id })}
                    >
                      Open
                    </Button>
                  </div>
                ))}
                {extraSessionJobs.map(renderJobRow)}
              </div>
            )}
          </TabPanel>

          <TabPanel value="services" className="flex flex-col gap-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="text-caption text-[var(--eh-text-muted)]">Always-on servers, feeds, and listeners across your machines.</div>
              <div className="w-[240px]">
                <Input
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  onClear={() => setQuery("")}
                  placeholder="Filter services…"
                  inputSize="sm"
                  leading={<Icon name="search" className="h-3.5 w-3.5" />}
                />
              </div>
            </div>

            {serviceJobs.length === 0 ? (
              <EmptyState
                icon={<Icon name="network" className="h-5 w-5 text-[var(--eh-text)]" />}
                title="No background services reported"
                description="Always-on servers, feeds, and listeners will appear here."
              />
            ) : (
              <div className="flex flex-col gap-2.5">{serviceJobs.map(renderJobRow)}</div>
            )}
          </TabPanel>

          <TabPanel value="scheduled">
            <ScheduledPage embedded />
          </TabPanel>
        </Tabs>

        {problem && activeTab !== "scheduled" && (
          <div className="rounded-[var(--eh-radius-md)] bg-[var(--eh-danger-soft)] px-3 py-2 text-caption text-[var(--eh-danger-text)]">
            {problem}
          </div>
        )}
      </div>

      <Dialog
        open={Boolean(confirmJob)}
        onOpenChange={(open) => {
          if (!open) setConfirmJob(null);
        }}
        size="sm"
        title={
          confirmJob?.action === "stop"
            ? `Stop ${confirmJob.job.name ?? confirmJob.job.id}?`
            : `Clear ${confirmJob?.job.name ?? confirmJob?.job.id ?? ""}?`
        }
        description={
          confirmJob?.action === "stop"
            ? "This process ends immediately on its machine and cannot be undone."
            : "This failed job stays stopped and is only removed from the active list."
        }
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setConfirmJob(null)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant={confirmJob?.action === "stop" ? "danger" : "primary"}
              loading={acting}
              onClick={() => {
                if (confirmJob) executeJobAction(confirmJob.job, confirmJob.action).catch(() => undefined);
              }}
            >
              {confirmJob?.action === "stop" ? "Stop it" : "Clear"}
            </Button>
          </>
        }
      >
        <p className="text-caption font-mono text-[var(--eh-text-muted)]">{confirmJob?.job.command ?? confirmJob?.job.id}</p>
      </Dialog>
    </div>
  );
}
