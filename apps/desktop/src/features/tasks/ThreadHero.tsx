import { useEffect, useState, type ReactNode } from "react";
import type { TaskMoment, UltraRun } from "@/api/types.ts";
import { Icon, LivingEmberMark, Markdown, ringFraction, type RingState } from "@/design-system/index.ts";
import { formatRelativeTime } from "@/features/phase3Data.ts";
import { formatRunningFor } from "@/features/shell/LiveAgentPill.tsx";
import { calloutOf, type ThreadStatus } from "./threadState.ts";

const MUTED = "text-caption text-[var(--eh-text-muted)]";

/** A hairline fold: one row with a chevron, its label, a count and a quiet summary; its content shown on demand. */
export function Disclosure(props: {
  label: ReactNode;
  count?: number | string;
  summary?: ReactNode;
  /** A quiet note at the row's end (what the fold keeps). */
  aside?: ReactNode;
  defaultOpen?: boolean;
  testId?: string;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(props.defaultOpen ?? false);
  return (
    <section data-testid={props.testId} data-open={open} className="border-t border-[var(--eh-border-subtle)]">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="group/fold flex w-full min-w-0 items-center gap-2.5 py-3.5 text-left leading-4"
      >
        <Icon
          name="chevron-right"
          aria-hidden="true"
          className={`h-3.5 w-3.5 shrink-0 text-[var(--eh-text-faint)] transition-transform ${open ? "rotate-90" : ""}`}
        />
        <span className="shrink-0 text-list text-[var(--eh-text)]">{props.label}</span>
        {props.count ? <span className="shrink-0 text-caption tabular-nums text-[var(--eh-text-faint)]">{props.count}</span> : null}
        {props.summary ? <span className="ml-1 min-w-0 truncate text-caption text-[var(--eh-text-faint)]">{props.summary}</span> : null}
      </button>
      {open && <div className="pb-3.5 pl-6 text-list leading-[1.55] text-[var(--eh-text-muted)]">{props.children}</div>}
    </section>
  );
}

/** A crisp monochrome ring with its percent inside: the hero's one measure of how far the plan has come. */
export function PercentRing({ done, total, state, size = 44 }: { done: number; total: number; state: RingState; size?: number }) {
  const stroke = 2.5;
  const r = (size - stroke) / 2;
  const c = 2 * Math.PI * r;
  const fraction = ringFraction(done, total, state);
  const percent = total > 0 ? Math.round((Math.min(done, total) / total) * 100) : state === "done" ? 100 : 0;
  return (
    <span
      role="img"
      aria-label={total > 0 ? `${Math.min(done, total)} of ${total} steps` : "In progress"}
      data-ring-state={state}
      className="relative inline-flex shrink-0 items-center justify-center"
      style={{ width: size, height: size }}
    >
      <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} aria-hidden="true" className="absolute inset-0">
        <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="var(--eh-soft-2)" strokeWidth={stroke} />
        <circle
          cx={size / 2}
          cy={size / 2}
          r={r}
          fill="none"
          stroke="var(--eh-text)"
          strokeWidth={stroke}
          strokeLinecap="round"
          strokeDasharray={c}
          strokeDashoffset={c * (1 - fraction)}
          transform={`rotate(-90 ${size / 2} ${size / 2})`}
          style={{ transition: "stroke-dashoffset 400ms ease" }}
        />
      </svg>
      <span aria-hidden="true" className="relative text-micro font-semibold tabular-nums text-[var(--eh-text)]">
        {percent}%
      </span>
    </span>
  );
}

export const stepOf = (s: ThreadStatus) => Math.min(s.planDone + 1, s.planTotal);

/** Running: the ring, what the assistant is on right now, how far along, for how long and how much is left. */
export function LiveActivityCard(props: {
  status: ThreadStatus;
  stepTitle: string | null;
  since: string | null;
  emberName: string;
  eta?: string | null;
  actions?: ReactNode;
}) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(id);
  }, []);
  const { status } = props;
  const elapsed = formatRunningFor(props.since, now);
  const pct = status.planTotal ? Math.round((status.planDone / status.planTotal) * 100) : 0;
  return (
    <section data-testid="task-live-activity" className="flex flex-col gap-3">
      <div className="flex items-center gap-2 text-caption font-semibold text-[var(--eh-text)]">
        <span aria-hidden="true" className="h-[7px] w-[7px] rounded-full bg-[var(--eh-success)]" />
        Working{status.planTotal ? ` · step ${stepOf(status)} of ${status.planTotal}` : ""}
      </div>
      <h2 className="text-body-lg leading-[1.4] font-semibold tracking-[-0.01em] text-[var(--eh-text)]">
        {props.stepTitle ?? "Working on it"}
      </h2>
      {props.eta && (
        <p className="text-list leading-[1.55] text-[var(--eh-text-muted)]">About {props.eta.replace(/^about\s+/i, "")} left.</p>
      )}
      {status.planTotal > 0 && (
        <div
          role="progressbar"
          aria-label={`${status.planDone} of ${status.planTotal} steps`}
          aria-valuenow={pct}
          className="h-1 overflow-hidden rounded-full bg-[var(--eh-border)]"
        >
          <i className="block h-full bg-[var(--eh-text)]" style={{ width: `${pct}%` }} />
        </div>
      )}
      {props.actions && <div className="flex flex-wrap justify-end gap-2">{props.actions}</div>}
      {elapsed && (
        <div className="text-caption text-[var(--eh-text-faint)]">
          {elapsed === "now" ? "Just started" : `Started ${elapsed.replace(/^(\d+)m$/, "$1 min")} ago`}
        </div>
      )}
    </section>
  );
}

const compactNumber = new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 });
const tokensLabel = (n: number) => compactNumber.format(n).toLowerCase();

/** An Ultra Parallel run, inside the hero: one 2px budget bar, then its agents as flat rows that open their transcripts. */
export function ParallelRun({ run, onOpenAgent }: { run: UltraRun; onOpenAgent: (viewer: string) => void }) {
  const share = Math.min(100, Math.round((run.spent / Math.max(1, run.budget)) * 100));
  return (
    <section data-testid="task-ultra-run" className="flex flex-col gap-1">
      <div className="flex items-center gap-2.5 text-caption text-[var(--eh-text-muted)]">
        <span className="font-medium text-[var(--eh-text)]">Parallel</span>
        <span
          role="progressbar"
          aria-label="Parallel run budget"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={share}
          className="h-[2px] flex-1 overflow-hidden rounded-full bg-[var(--eh-soft-2)]"
        >
          <span className="block h-full rounded-full bg-[var(--eh-text-muted)]" style={{ width: `${share}%` }} />
        </span>
        <span className="tabular-nums" title={`${run.spent.toLocaleString()} of ${run.budget.toLocaleString()} tokens`}>
          {tokensLabel(run.spent)}/{tokensLabel(run.budget)}
        </span>
        <span className="tabular-nums text-[var(--eh-text-faint)]" title={`${run.running} running`}>
          {run.done}/{run.total}
        </span>
      </div>
      {run.agents.length > 0 && (
        <ul className="-mx-2 flex flex-col">
          {run.agents.map((ag) => {
            const live = ag.state === "running";
            return (
              <li key={ag.id}>
                <button
                  type="button"
                  data-testid={`task-ultra-agent-${ag.id}`}
                  disabled={!ag.viewer}
                  onClick={() => ag.viewer && onOpenAgent(ag.viewer)}
                  className="flex w-full min-w-0 items-center gap-2 rounded-[var(--eh-radius-row)] px-2 py-1.5 text-left text-caption transition-colors duration-150 hover:bg-[var(--eh-hover)]"
                >
                  {live ? (
                    <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 animate-pulse rounded-full bg-[var(--eh-text)]" />
                  ) : ag.state === "done" ? (
                    <Icon name="check" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
                  ) : (
                    <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--eh-text-faint)]" />
                  )}
                  <span className="shrink-0 font-medium text-[var(--eh-text)]">{ag.name ?? "Agent"}</span>
                  <span className="min-w-0 flex-1 truncate text-[var(--eh-text-faint)]">{ag.last ?? ag.state ?? "idle"}</span>
                  {ag.viewer && <Icon name="chevron-right" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />}
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

/** The words that sum up the work: the assistant's latest word, with any "[confirm] …" lines drawn as callouts. */
export function OutputSummary(props: {
  status: ThreadStatus;
  emberName: string;
  text: string | null;
  at: string | null;
  /** While running: what it is doing this moment, shown as a live line with a shimmer of what is coming. */
  live?: string | null;
  onOpenExternal: (url: string) => void;
}) {
  const { state } = props.status;
  const verb =
    state === "waiting"
      ? "recommends"
      : state === "done"
        ? "finished"
        : state === "running"
          ? "is working on it"
          : state === "failed"
            ? "stopped"
            : "ready for review";
  // Lines asking for a check ("[confirm] …") become callouts; the rest stays markdown, in order.
  const blocks: Array<{ callout?: string; lines: string[] }> = [{ lines: [] }];
  for (const line of (props.text ?? "").split("\n")) {
    const callout = calloutOf(line);
    if (callout) blocks.push({ callout: callout.text, lines: [] }, { lines: [] });
    else blocks[blocks.length - 1]!.lines.push(line);
  }
  return (
    <section data-testid="task-result" data-state={state} className="flex flex-col gap-2">
      <div className="flex items-center gap-2.5 text-list">
        <LivingEmberMark size={20} state={state === "running" ? "working" : "idle"} />
        <span className="font-semibold text-[var(--eh-text)]">{props.emberName}</span>
        <span className="text-[var(--eh-text-faint)]">
          {verb}
          {props.at && state !== "running" ? ` · ${clockOrRelative(props.at)}` : ""}
        </span>
      </div>
      <div className="flex max-w-[720px] flex-col gap-2 pl-[30px] text-body leading-[1.65] text-[var(--eh-text)]">
        {!props.text && state !== "running" && <p className={MUTED}>Nothing has been written back yet.</p>}
        {blocks.map((b, i) =>
          b.callout !== undefined ? (
            <div
              key={i}
              data-testid="task-result-callout"
              className="flex gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-2 text-caption text-[var(--eh-text)]"
            >
              <Icon name="alert-circle" className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span>
                <b>Confirm: </b>
                {b.callout}
              </span>
            </div>
          ) : b.lines.join("").trim() ? (
            <Markdown key={i} source={b.lines.join("\n")} onOpenLink={props.onOpenExternal} />
          ) : null,
        )}
        {state === "running" && props.live && (
          <>
            <p data-testid="task-live-line" className="mt-2 flex items-center gap-2 text-list text-[var(--eh-text-muted)]">
              <span aria-hidden="true" className="h-[7px] w-[7px] shrink-0 animate-pulse rounded-full bg-[var(--eh-success)]" />
              {props.live}
            </p>
            <div aria-hidden="true" className="mt-1.5 flex max-w-[620px] flex-col gap-2">
              {["92%", "78%", "55%"].map((w) => (
                <span key={w} className="h-2.5 rounded-[6px] bg-[var(--eh-surface-raised)]" style={{ width: w }} />
              ))}
            </div>
          </>
        )}
      </div>
    </section>
  );
}

/** The machine's bookkeeping, kept out of the dialogue. */
export function ExecutionTrace({ moments }: { moments: readonly TaskMoment[] }) {
  return (
    <ol data-testid="task-execution-trace" className="flex flex-col">
      {moments.length === 0 && <li className={MUTED}>No trace yet.</li>}
      {moments.map((m, i) => (
        <li key={i} className="flex gap-3 py-[3px] text-caption leading-[1.5] text-[var(--eh-text-muted)]">
          <time dateTime={m.at} title={formatRelativeTime(m.at)} className="w-[38px] shrink-0 text-[var(--eh-text-faint)] tabular-nums">
            {new Date(m.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })}
          </time>
          <span className="min-w-0 flex-1">{m.text}</span>
        </li>
      ))}
    </ol>
  );
}

/** Today's and yesterday's results read as a clock time ("today 09:12"), older ones as a relative time. */
function clockOrRelative(iso: string): string {
  const d = new Date(iso);
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(iso).setHours(0, 0, 0, 0)) / 86_400_000);
  if (Number.isNaN(d.getTime()) || days > 1 || days < 0) return formatRelativeTime(iso);
  return `${days === 0 ? "today" : "yesterday"} ${d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })}`;
}
