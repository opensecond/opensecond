import { useCallback, useEffect, useMemo, useState } from "react";
import type { Job, JobsPage, ScheduledPage } from "@/api/types.ts";
import { CastTile, Icon, TEAMMATE_CAST, useToast, type TeammateRole } from "@/design-system/index.ts";
import { WarmButton, WarmDot, WarmLabel, WarmProgress, WarmSelect, WarmSettingRow, WarmSwitch } from "@/design-system/warm/Warm.tsx";
import { useNow } from "@/features/chat/GreetingStrip.tsx";
import { PREVIEW_JOBS, PREVIEW_SCHEDULED } from "@/features/phase4PreviewData.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { useShellCounts } from "@/features/shell/useShellCounts.ts";
import { greetingFor, waitingThings } from "@/features/shell/waiting.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import type { W6Activity, W6FinishedJob, W6RunningJob, W6ScheduledJob } from "./w6Model.ts";

export type ActivityPill = "running" | "scheduled" | "history";

const COUNT = ["No", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten"] as const;
const countWord = (n: number, lower = false) => {
  const w = COUNT[n] ?? String(n);
  return lower ? w.toLowerCase() : w;
};

/** "Two jobs are running, four are on a schedule." */
export function activitySummary(running: number, scheduled: number): string {
  const first = running === 1 ? "One job is running" : `${countWord(running)} jobs are running`;
  const second = scheduled === 1 ? "one is on a schedule" : `${countWord(scheduled, true)} are on a schedule`;
  return `${first}, ${second}.`;
}

const LIVE = new Set(["running", "starting", "working"]);
const DONE = new Set(["done", "exited", "finished", "completed", "stopped"]);

function minutesSince(iso: string | null | undefined, end?: string | null): string | null {
  if (!iso) return null;
  const start = new Date(iso).getTime();
  const stop = end ? new Date(end).getTime() : Date.now();
  if (!Number.isFinite(start) || !Number.isFinite(stop)) return null;
  const m = Math.max(1, Math.round((stop - start) / 60_000));
  return m < 60 ? `${m} min` : `${Math.round(m / 60)} h`;
}

const timeOf = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
const sameDay = (iso: string, now: Date) => new Date(iso).toDateString() === now.toDateString();
const roleOf = (who: string | null | undefined): TeammateRole => (who ? castRoleFor({ id: who, name: who }) : "lead");
const titleOf = (job: Job) => job.title || job.name || job.what || job.command || "Background job";

function nextLabel(iso: string | null | undefined, now: Date): string {
  if (!iso) return "—";
  const at = new Date(iso);
  if (!Number.isFinite(at.getTime())) return "—";
  if (sameDay(iso, now)) return timeOf(iso);
  const tomorrow = new Date(now);
  tomorrow.setDate(now.getDate() + 1);
  if (at.toDateString() === tomorrow.toDateString()) return "Tomorrow";
  return at.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" });
}

/** What runs, what ran today and what is on a schedule, from the same job and schedule lists the Activity page reads. */
export function activityFromServer(
  jobs: JobsPage | null,
  scheduled: ScheduledPage | null,
  now: Date,
  ownerName?: string | null,
): W6Activity {
  const all = jobs?.jobs ?? [];
  const running: W6RunningJob[] = all
    .filter((j) => LIVE.has(j.state))
    .map((j) => ({
      id: j.id,
      role: roleOf(j.linked),
      title: titleOf(j),
      detail: [j.place, minutesSince(j.since)].filter(Boolean).join(" · "),
      canStop: Boolean(j.stop),
    }));
  const finished: W6FinishedJob[] = all
    .filter((j) => DONE.has(j.state) && j.ended && sameDay(j.ended, now))
    .map((j) => ({
      id: j.id,
      role: roleOf(j.linked),
      title: titleOf(j),
      detail: [j.place, minutesSince(j.since, j.ended)].filter(Boolean).join(" · "),
      at: timeOf(j.ended!),
    }));
  const items: W6ScheduledJob[] = (scheduled?.items ?? []).map((s) => ({
    id: s.id,
    role: "lead",
    title: s.title,
    detail: s.repeat ?? s.note ?? s.kind,
    next: nextLabel(s.nextAt ?? s.checkin, now),
  }));
  const name = ownerName?.trim();
  return {
    greeting: `${greetingFor(now)}${name ? `, ${name}` : ""}.`,
    summary: activitySummary(running.length, items.length),
    running,
    finished,
    scheduled: items,
  };
}

/** The live Activity: the job and schedule lists, refreshed while the page is open. */
export function useLiveActivity(): { model: W6Activity; stop: (id: string) => void } {
  const store = useWorkspaceStoreApi();
  const { pushToast } = useToast();
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const now = useNow();
  const [jobs, setJobs] = useState<JobsPage | null>(() => (preview ? PREVIEW_JOBS : null));
  const [sched, setSched] = useState<ScheduledPage | null>(() => (preview ? PREVIEW_SCHEDULED : null));

  const load = useCallback(async () => {
    const client = store.getState().getClient();
    if (!client || preview) return;
    const [j, s] = await Promise.allSettled([client.listJobs(), client.listScheduled()]);
    if (j.status === "fulfilled") setJobs(j.value);
    if (s.status === "fulfilled") setSched(s.value);
  }, [preview, store]);

  useEffect(() => {
    load().catch(() => undefined);
    if (preview) return undefined;
    const id = setInterval(() => {
      load().catch(() => undefined);
    }, 10_000);
    return () => clearInterval(id);
  }, [load, preview]);

  const stop = useCallback(
    (id: string) => {
      const client = store.getState().getClient();
      const job = jobs?.jobs.find((j) => j.id === id);
      if (!client || preview || !job) {
        pushToast({ title: "Stopped (preview)", tone: "info" });
        return;
      }
      client
        .stopJob({ id: job.id })
        .then(() => load())
        .catch((err: unknown) => pushToast({ title: err instanceof Error ? err.message : "Couldn't stop that job", tone: "danger" }));
    },
    [jobs, load, preview, pushToast, store],
  );

  const model = useMemo(() => activityFromServer(jobs, sched, now), [jobs, now, sched]);
  return { model, stop };
}

function JobFace({ role }: { role: TeammateRole }) {
  return <CastTile role={role} size={36} radius={11} />;
}

/** W6.1 Activity & scheduled: the Lead's greeting, what runs now, what ran today and what is on a schedule. */
export function W6ActivityView({
  model,
  onStop,
  onToggleScheduled,
  initialPill = "running",
}: {
  model: W6Activity;
  /** Which list opens first (the Scheduled link opens on its schedule). */
  initialPill?: ActivityPill;
  onStop: (id: string) => void;
  /** Pausing a schedule; left out where the server cannot pause it from here. */
  onToggleScheduled?: (id: string, on: boolean) => void;
}) {
  const store = useWorkspaceStoreApi();
  const { needsCount } = useShellCounts();
  const [pill, setPill] = useState<ActivityPill>(initialPill);
  const [who, setWho] = useState<string>("all");

  const roles = useMemo(() => {
    const seen = new Set<TeammateRole>();
    for (const r of [...model.running, ...model.finished, ...model.scheduled]) seen.add(r.role);
    return [...seen];
  }, [model]);
  const keep = <T extends { role: TeammateRole }>(rows: readonly T[]) => (who === "all" ? rows : rows.filter((r) => r.role === who));
  const running = keep(model.running);
  const finished = keep(model.finished);
  const scheduled = keep(model.scheduled);

  const runningList = (
    <div data-testid="w6-running">
      <WarmLabel className="mt-3 mb-0.5">Running now</WarmLabel>
      {running.length === 0 && <p className="wk-meta wk-mt py-3">Nothing is running right now.</p>}
      {running.map((r) => (
        <div key={r.id} className="wk-rw" data-testid={`w6-running-${r.id}`}>
          <JobFace role={r.role} />
          <div className="wk-rw-t">
            <b>{r.title}</b>
            <p>{r.detail}</p>
            {r.progress && (
              <div className="mt-[7px] flex items-center gap-2.5">
                <div className="flex-1">
                  <WarmProgress value={r.progress.value} label={`${r.title}: ${r.progress.label}`} thin />
                </div>
                <span className="wk-xs wk-mt whitespace-nowrap">{r.progress.label}</span>
              </div>
            )}
          </div>
          {r.canStop && (
            <WarmButton
              size="sm"
              icon={<Icon name="square" className="h-3 w-3" />}
              onClick={() => onStop(r.id)}
              aria-label={`Stop ${r.title}`}
            >
              Stop
            </WarmButton>
          )}
        </div>
      ))}
    </div>
  );

  const finishedList = (
    <div data-testid="w6-finished">
      <WarmLabel className="mt-[18px] mb-0.5">Finished today</WarmLabel>
      {finished.length === 0 && <p className="wk-meta wk-mt py-3">Nothing has finished yet today.</p>}
      {finished.map((r) => (
        <WarmSettingRow
          key={r.id}
          lead={<JobFace role={r.role} />}
          title={r.title}
          detail={r.detail}
          control={
            <span className="w6-time">
              <Icon name="check" aria-hidden="true" className="h-3.5 w-3.5" />
              {r.at}
            </span>
          }
        />
      ))}
    </div>
  );

  const scheduledList = (
    <div data-testid="w6-scheduled">
      <WarmLabel as="h3" className="mt-3 mb-0.5 flex justify-between">
        <span>Scheduled</span>
        <span>Next run</span>
      </WarmLabel>
      {scheduled.length === 0 && <p className="wk-meta wk-mt py-3">Nothing is on a schedule.</p>}
      {scheduled.map((r) => (
        <WarmSettingRow
          key={r.id}
          lead={<JobFace role={r.role} />}
          title={r.title}
          detail={r.detail}
          control={
            <>
              <span className="wk-meta wk-mt whitespace-nowrap text-right">{r.next}</span>
              {r.on !== undefined && onToggleScheduled && (
                <WarmSwitch checked={r.on} onChange={(on) => onToggleScheduled(r.id, on)} label={`${r.title} runs`} />
              )}
            </>
          }
        />
      ))}
      <div className="w6-hint">
        <Icon name="clock" aria-hidden="true" className="h-4 w-4 shrink-0" />
        <span>Ask any teammate in chat, like “check the fare every hour”, and it shows up here.</span>
      </div>
    </div>
  );

  return (
    <div data-testid="w6-activity">
      <div className="w6-greet">
        <CastTile role="lead" size={46} radius={23} />
        <div className="min-w-0 flex-1">
          <h2>
            {model.greeting} <span className="eh-serif-accent">{model.summary}</span>
          </h2>
          <p>Everything below runs in the background. Nothing that sends, pays or deletes runs without your yes.</p>
        </div>
        {needsCount > 0 && (
          <button
            type="button"
            className="w6-waiting"
            data-testid="w6-activity-waiting"
            onClick={() => {
              if (!navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.needsYou)) {
                store.getState().navigate({ kind: "approvals" });
              }
            }}
          >
            <WarmDot tone="sun" />
            {waitingThings(needsCount)}
            <Icon name="arrow-right" aria-hidden="true" className="h-3.5 w-3.5" />
          </button>
        )}
      </div>

      <div className="mt-[18px] mb-1 flex items-center gap-2">
        <div role="radiogroup" aria-label="Show" className="flex gap-2">
          {(
            [
              ["running", "Running", model.running.length],
              ["scheduled", "Scheduled", model.scheduled.filter((r) => r.on !== false).length],
              ["history", "History", undefined],
            ] as const
          ).map(([id, label, count]) => (
            <button
              key={id}
              type="button"
              role="radio"
              aria-checked={pill === id}
              data-testid={`w6-activity-pill-${id}`}
              className="wk-chip"
              onClick={() => setPill(id)}
            >
              {label}
              {count !== undefined && <span className="wk-ft font-medium">{count}</span>}
            </button>
          ))}
        </div>
        <span className="wk-fl" />
        <WarmSelect
          label="Teammate"
          value={who}
          onChange={setWho}
          options={[{ value: "all", label: "All teammates" }, ...roles.map((r) => ({ value: r, label: TEAMMATE_CAST[r].label }))]}
        />
      </div>

      {pill === "running" && (
        <div className="w6-act">
          <div>
            {runningList}
            {finishedList}
          </div>
          {scheduledList}
        </div>
      )}
      {pill === "scheduled" && <div className="max-w-[640px]">{scheduledList}</div>}
      {pill === "history" && <div className="max-w-[640px]">{finishedList}</div>}
    </div>
  );
}
