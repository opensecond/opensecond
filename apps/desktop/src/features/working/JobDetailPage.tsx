import { useEffect, useState } from "react";
import type { Job } from "@/api/types.ts";
import { Badge, Button, Card, CardBody, CardHeader, CardTitle, Dialog, EmptyState, useToast, Icon } from "@/design-system/index.ts";
import { PREVIEW_JOBS } from "@/features/phase4PreviewData.ts";
import { openThreadInPane } from "@/features/chat/sidebar/openThread.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface JobDetailPageProps {
  jobId: string;
}

/** Background job inspector (preserves ended jobs on screen with Stop/Clear confirmation). */
export function JobDetailPage({ jobId }: JobDetailPageProps) {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const isPreview = connectionMode === "preview";
  const [job, setJob] = useState<Job | null>(() => (isPreview ? (PREVIEW_JOBS.jobs.find((j) => j.id === jobId) ?? null) : null));
  const [gone, setGone] = useState(false);
  const [confirmAction, setConfirmAction] = useState<"stop" | "clear" | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || isPreview) {
      const found = isPreview ? (PREVIEW_JOBS.jobs.find((j) => j.id === jobId) ?? null) : null;
      setJob(found);
      return undefined;
    }

    const fetchOnce = () => {
      client
        .listJobs()
        .then((page) => {
          const found = page.jobs.find((j) => j.id === jobId);
          if (found) {
            setJob(found);
            setGone(false);
          } else {
            setGone(true);
          }
        })
        .catch(() => undefined);
    };
    fetchOnce();
    const timer = setInterval(fetchOnce, 10_000);
    return () => clearInterval(timer);
  }, [jobId, isPreview, store]);

  if (!job) {
    return (
      <div className="flex flex-1 items-center justify-center p-8">
        <EmptyState
          icon={<Icon name="terminal" className="h-5 w-5 text-[var(--eh-text)]" />}
          title="Not running anymore"
          description="This job ended or is no longer present."
          action={
            <Button size="sm" variant="secondary" onClick={() => store.getState().navigate({ kind: "jobs" })}>
              Back to Activity
            </Button>
          }
        />
      </div>
    );
  }

  const effectiveState = gone ? "ended" : job.state;
  const taskId = typeof job.task === "number" ? job.task : job.task?.id;
  const taskTitle = typeof job.task === "object" && job.task ? job.task.title : job.taskTitle;

  const performAction = async (action: "stop" | "clear") => {
    setBusy(true);
    try {
      const client = store.getState().getClient();
      if (!client || connectionMode === "preview") {
        if (action === "clear") {
          store.getState().navigate({ kind: "jobs" });
          return;
        }
        setJob((prev) => (prev ? { ...prev, state: "ended", ended: new Date().toISOString(), stop: false } : prev));
        setGone(true);
      } else {
        if (action === "stop") await client.stopJob({ id: job.id, machine: job.machine, action: "stop" });
        else await client.clearJob(job.id);
        await client.listJobs(undefined, { fresh: true });
        if (action === "clear") {
          store.getState().navigate({ kind: "jobs" });
          return;
        }
        setGone(true);
      }
      pushToast({ title: action === "stop" ? "Job stopped" : "Job cleared", tone: "success" });
      setConfirmAction(null);
    } catch (err) {
      pushToast({ title: "Action failed", description: err instanceof Error ? err.message : "Error", tone: "danger" });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div data-testid="job-detail-page" className="flex flex-1 flex-col overflow-y-auto bg-[var(--eh-bg)] px-6 py-5">
      <div className="mx-auto flex w-full max-w-column flex-col gap-5">
        <div className="flex flex-wrap items-start justify-between gap-3 border-b border-[var(--eh-border-subtle)] pb-4">
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-section-title font-bold tracking-[-0.02em] text-[var(--eh-text)]">{job.title ?? job.name ?? job.id}</h1>
              <Badge tone={effectiveState === "failed" ? "danger" : effectiveState === "running" ? "info" : "neutral"}>
                {gone ? "Ended" : effectiveState}
              </Badge>
            </div>
            <div className="mt-1 flex flex-wrap items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
              <span>{job.what ?? job.kind ?? "Job"}</span>
              <span>·</span>
              <button
                type="button"
                onClick={() => store.getState().navigate({ kind: "machines" })}
                className="inline-flex items-center gap-1 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-2 py-0.5 text-caption font-medium text-[var(--eh-text-muted)] transition-colors hover:border-[var(--eh-text)]/40 hover:text-[var(--eh-text)]"
              >
                <Icon name="server" className="h-3 w-3 shrink-0" aria-hidden="true" />
                <span>{job.place ?? job.machine ?? "Hut"}</span>
              </button>
              {job.exit && <span>· {job.exit}</span>}
            </div>
          </div>

          {!gone && (job.stop || job.clear) && (
            <div className="flex items-center gap-2">
              {job.stop && (
                <Button
                  size="sm"
                  variant="danger"
                  iconLeft={<Icon name="square" className="h-3 w-3" />}
                  onClick={() => setConfirmAction("stop")}
                >
                  Stop
                </Button>
              )}
              {job.clear && (
                <Button size="sm" variant="secondary" onClick={() => setConfirmAction("clear")}>
                  Clear
                </Button>
              )}
            </div>
          )}
        </div>

        {taskId && (
          <Card>
            <CardBody className="flex items-center justify-between py-3">
              <span className="text-list font-medium text-[var(--eh-text)]">
                Linked Task E-{taskId}
                {taskTitle ? ` · ${taskTitle}` : ""}
              </span>
              <Button size="sm" variant="secondary" onClick={() => openThreadInPane(store, { kind: "task", taskId })}>
                Open Task
              </Button>
            </CardBody>
          </Card>
        )}

        <Card>
          <CardHeader>
            <CardTitle>Runtime &amp; Location</CardTitle>
          </CardHeader>
          <CardBody className="grid grid-cols-1 gap-3 text-list sm:grid-cols-2">
            <div>
              <div className="text-micro uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Unit / Name</div>
              <div className="font-mono text-[var(--eh-text)]">{job.name ?? job.id}</div>
            </div>
            <div>
              <div className="text-micro uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Started</div>
              <div className="text-[var(--eh-text)]">{job.since ? new Date(job.since).toLocaleString() : "—"}</div>
            </div>
            <div>
              <div className="text-micro uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">CPU / Memory</div>
              <div className="tabular-nums text-[var(--eh-text)]">
                {job.cpu !== null && job.cpu !== undefined ? `${Math.round(job.cpu)}%` : "—"}
                {job.memory ? ` · ${(job.memory / (1024 * 1024 * 1024)).toFixed(2)} GB` : ""}
              </div>
            </div>
            <div>
              <div className="text-micro uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Ports</div>
              <div className="font-mono text-[var(--eh-text)]">{job.ports.length > 0 ? job.ports.join(", ") : "None"}</div>
            </div>
            {job.cwd && (
              <div className="sm:col-span-2">
                <div className="text-micro uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Folder</div>
                <div className="font-mono text-caption text-[var(--eh-text-muted)]">{job.cwd}</div>
              </div>
            )}
            {job.command && (
              <div className="sm:col-span-2">
                <div className="text-micro uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Command</div>
                <pre className="mt-1 overflow-x-auto rounded-[var(--eh-radius-md)] bg-[var(--eh-inset-bg)] p-2.5 font-mono text-caption text-[var(--eh-text)]">
                  {job.command}
                </pre>
              </div>
            )}
          </CardBody>
        </Card>

        {(job.last || job.file) && (
          <Card>
            <CardHeader>
              <CardTitle>Last activity</CardTitle>
            </CardHeader>
            <CardBody className="flex flex-col gap-2 text-list">
              {job.last && (
                <div>
                  <div className="text-micro uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">
                    {job.last.from === "log" ? "Its log" : "It said"}
                  </div>
                  <div className="mt-0.5 text-[var(--eh-text)]">{job.last.text}</div>
                </div>
              )}
              {job.file && (
                <div>
                  <div className="text-micro uppercase tracking-[0.04em] text-[var(--eh-text-faint)]">Last file change</div>
                  <div className="mt-0.5 font-mono text-caption text-[var(--eh-text-muted)]">{job.file.text}</div>
                </div>
              )}
            </CardBody>
          </Card>
        )}
      </div>

      <Dialog
        open={Boolean(confirmAction)}
        onOpenChange={(open) => {
          if (!open) setConfirmAction(null);
        }}
        size="sm"
        title={confirmAction === "stop" ? `Stop ${job.name ?? job.id}?` : `Clear ${job.name ?? job.id}?`}
        description={
          confirmAction === "stop"
            ? "This job ends immediately on its hut and cannot be undone."
            : "This failed job stays stopped and is removed from the list."
        }
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setConfirmAction(null)}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant={confirmAction === "stop" ? "danger" : "primary"}
              loading={busy}
              onClick={() => {
                if (confirmAction) performAction(confirmAction).catch(() => undefined);
              }}
            >
              {confirmAction === "stop" ? "Stop it" : "Clear"}
            </Button>
          </>
        }
      >
        <p className="text-caption font-mono text-[var(--eh-text-muted)]">{job.command ?? job.id}</p>
      </Dialog>
    </div>
  );
}
