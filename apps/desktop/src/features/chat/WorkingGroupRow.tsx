import { useEffect, useMemo, useState } from "react";
import { Icon, cn } from "@/design-system/index.ts";
import type { TurnOutcome } from "@/state/liveStore.ts";
import { helperIdentity, helperStatusWord, phaseWord } from "./agent/agentSurfaces.ts";
import { AgentEmblem } from "./agent/AgentEmblem.tsx";
import { LiveGroupIcon } from "./agent/LiveGroupIcon.tsx";
import { HelperChip } from "./agent/ThreadMarks.tsx";
import {
  LONG_TURN_MS,
  TOOL_HINT_DELAY_MS,
  TYPING_DEBOUNCE_MS,
  liveDetails,
  stackFaces,
  toolHintFor,
  typingCaption,
  type WorkingTurn,
} from "./agent/workingGroup.ts";
import { formatElapsedSince } from "./pacer.ts";

/** Three quiet WhatsApp-style typing dots (1200ms wave, 140ms stagger; static stepped opacities under reduced motion). */
export function TypingDots() {
  return (
    <span aria-hidden="true" data-testid="working-group-dots" className="inline-flex shrink-0 items-center gap-[4px]">
      <span className="eh-typing-dot h-[6px] w-[6px] rounded-full bg-[var(--eh-text-muted)]" />
      <span className="eh-typing-dot h-[6px] w-[6px] rounded-full bg-[var(--eh-text-muted)]" />
      <span className="eh-typing-dot h-[6px] w-[6px] rounded-full bg-[var(--eh-text-muted)]" />
    </span>
  );
}

/** One working Agent in the open drawer: its emblem, `Name · phase`, thinking, activity and helpers. */
function WorkingAgentDetail({ live, agent }: WorkingTurn) {
  const details = liveDetails(live);
  const subagents = live.subagents ?? [];
  return (
    <div data-testid={`working-agent-${agent.id}`} className="flex min-w-0 flex-col gap-1.5">
      <div className="flex min-w-0 items-center gap-2">
        <AgentEmblem id={agent.id} name={agent.name} size={18} />
        <span className="max-w-[16rem] truncate text-body font-medium text-[var(--eh-text-muted)]">{agent.name}</span>
        <span aria-hidden="true" className="text-body text-[var(--eh-text-faint)]">
          ·
        </span>
        <span data-testid={`working-agent-phase-${agent.id}`} className="min-w-0 truncate text-body text-[var(--eh-text-muted)]">
          {phaseWord(live)}
        </span>
      </div>
      {(details.hasDetails || subagents.length > 0) && (
        <div className="flex min-w-0 flex-col gap-1.5 pl-[26px] text-body text-[var(--eh-text-faint)]">
          {details.thinking && <p className="line-clamp-3 whitespace-pre-wrap">{details.thinking}</p>}
          {details.groups.length > 0
            ? details.groups.map((g) => (
                <div key={g.id} className="flex min-w-0 items-center gap-2">
                  <LiveGroupIcon kind={g.kind} />
                  <span className="truncate">{g.summary}</span>
                  {g.count > 1 && <span className="shrink-0 text-caption tabular-nums">{g.count}</span>}
                </div>
              ))
            : details.steps.map((step) => (
                <div key={step.id} className={cn("truncate", step.status !== "done" && "text-[var(--eh-text-muted)]")}>
                  {step.label}
                </div>
              ))}
          {subagents.length > 0 && (
            <div className="flex flex-wrap items-center gap-x-4 gap-y-2 pt-0.5">
              {subagents.map((sub) => {
                const id = helperIdentity(sub.id);
                return <HelperChip key={sub.id} name={sub.role} hue={id.hue} glyph={id.glyph} status={helperStatusWord(sub)} />;
              })}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function earliestStartMs(turns: readonly WorkingTurn[]): number | null {
  let min = Infinity;
  for (const t of turns) {
    if (!t.live.startedAt) continue;
    const parsed = Date.parse(t.live.startedAt);
    if (Number.isFinite(parsed) && parsed < min) min = parsed;
  }
  return Number.isFinite(min) ? min : null;
}

/**
 * WhatsApp-group style typing bubble for every active Agent turn (Phase 1 client-buffered):
 * - 150ms debounce from `startedAt` prevents flicker on instant ack replies.
 * - Single avatar (26px) or overlapping 24px Eclipse-Cut stack (multi-agent).
 * - Plain muted tool hint after >3s (no shimmer wipe).
 * - Tabular-nums elapsed timestamp + "Working in background — safe to leave" after >20s.
 * - Compact expandable steps/plan disclosure.
 */
export function WorkingGroupRow({ turns }: { turns: readonly WorkingTurn[] }) {
  const [open, setOpen] = useState(false);
  const startMs = useMemo(() => earliestStartMs(turns), [turns]);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const initialElapsed = startMs === null ? TYPING_DEBOUNCE_MS : Math.max(0, nowMs - startMs);
  const [visible, setVisible] = useState(() => initialElapsed >= TYPING_DEBOUNCE_MS);

  useEffect(() => {
    if (turns.length === 0) return undefined;
    if (startMs === null) {
      setVisible(true);
      return undefined;
    }
    const elapsed = Math.max(0, Date.now() - startMs);
    if (elapsed >= TYPING_DEBOUNCE_MS) {
      setVisible(true);
      return undefined;
    }
    setVisible(false);
    const timer = setTimeout(() => {
      setNowMs(Date.now());
      setVisible(true);
    }, TYPING_DEBOUNCE_MS - elapsed);
    return () => clearTimeout(timer);
  }, [startMs, turns.length]);

  const isLong = startMs !== null && nowMs >= startMs + LONG_TURN_MS;
  useEffect(() => {
    if (turns.length === 0 || startMs === null) return undefined;
    const elapsed = Math.max(0, Date.now() - startMs);
    const timers: ReturnType<typeof setTimeout>[] = [];
    if (elapsed < TOOL_HINT_DELAY_MS) {
      timers.push(setTimeout(() => setNowMs(Date.now()), TOOL_HINT_DELAY_MS - elapsed + 20));
    }
    if (elapsed < LONG_TURN_MS) {
      timers.push(setTimeout(() => setNowMs(Date.now()), LONG_TURN_MS - elapsed + 20));
    }
    const interval = isLong ? setInterval(() => setNowMs(Date.now()), 1000) : null;
    return () => {
      timers.forEach(clearTimeout);
      if (interval) clearInterval(interval);
    };
  }, [startMs, turns.length, isLong]);

  if (turns.length === 0 || !visible) return null;

  const agents = turns.map((t) => t.agent);
  const { shown, more } = stackFaces(agents);
  const caption = typingCaption(agents.map((a) => a.name));
  const elapsedMs = startMs === null ? 0 : Math.max(0, nowMs - startMs);
  const showToolHint = elapsedMs >= TOOL_HINT_DELAY_MS;
  const showLongCue = elapsedMs >= LONG_TURN_MS;
  const firstHint = showToolHint ? (turns.map((t) => toolHintFor(t.live)).find((h): h is string => Boolean(h)) ?? null) : null;
  const elapsedLabel = showLongCue && startMs !== null ? formatElapsedSince(new Date(startMs).toISOString(), nowMs) : null;

  const steps = turns.reduce((n, t) => n + liveDetails(t.live).count, 0);
  const planDone = turns.reduce((n, t) => n + (t.live.plan?.filter((p) => p.status === "done").length ?? 0), 0);
  const planTotal = turns.reduce((n, t) => n + (t.live.plan?.length ?? 0), 0);
  const hasDrawerContent = turns.some(
    (t) => liveDetails(t.live).hasDetails || (t.live.subagents?.length ?? 0) > 0 || (t.live.plan?.length ?? 0) > 0,
  );
  const isSingle = turns.length === 1;

  return (
    <div
      data-testid="working-group"
      data-count={turns.length}
      className="eh-msg-send flex max-w-full flex-col items-start gap-2 self-start"
    >
      <span role="status" aria-live="polite" className="sr-only">
        {caption}
      </span>
      <div className="flex max-w-full items-end gap-2">
        <span data-testid="working-group-faces" className="flex shrink-0 -space-x-1 pb-0.5 pl-0.5">
          {shown.map((a) => (
            <AgentEmblem key={a.id} id={a.id} name={a.name} size={isSingle ? 26 : 24} cutout />
          ))}
          {more > 0 && (
            <span
              data-testid="working-group-more"
              className="relative inline-flex h-[24px] w-[24px] shrink-0 items-center justify-center rounded-full bg-[var(--eh-control-fill)] text-micro leading-none font-semibold text-[var(--eh-text-muted)] tabular-nums ring-2 ring-[var(--eh-bg)]"
            >
              +{more}
            </span>
          )}
        </span>

        <div className="flex min-w-0 flex-col items-start gap-1">
          <div className="inline-flex min-h-[36px] max-w-full flex-col justify-center gap-0.5 rounded-[18px] rounded-bl-[6px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2">
            <div className="flex items-center gap-2.5">
              <TypingDots />
              {hasDrawerContent && (
                <button
                  type="button"
                  data-testid="working-group-pill"
                  aria-expanded={open}
                  aria-label={`${open ? "Hide" : "Show"} steps for ${caption}`}
                  onClick={() => setOpen((v) => !v)}
                  className="inline-flex items-center gap-1 rounded-full px-1.5 py-0.5 text-caption text-[var(--eh-text-faint)] transition-colors hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)]"
                >
                  <span data-testid="working-group-steps" className="tabular-nums">
                    {planTotal > 0 ? `View ${planDone}/${planTotal} steps` : `${steps} ${steps === 1 ? "step" : "steps"}`}
                  </span>
                  <Icon
                    name="chevron-down"
                    aria-hidden="true"
                    className={cn("h-3 w-3 shrink-0 transition-transform duration-[180ms]", open && "rotate-180")}
                  />
                </button>
              )}
            </div>
            {firstHint && (
              <div
                data-testid="working-group-hint"
                className="truncate text-caption text-[var(--eh-text-muted)] transition-opacity duration-[140ms]"
              >
                {firstHint}
              </div>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-1.5 px-1 text-caption text-[var(--eh-text-faint)]">
            <span data-testid="working-group-label">{caption}</span>
            {elapsedLabel && (
              <span data-testid="working-group-long-cue" className="tabular-nums">
                · {elapsedLabel} · Working in background — safe to leave
              </span>
            )}
          </div>
        </div>
      </div>

      {open && hasDrawerContent && (
        <div
          data-testid="working-group-drawer"
          className="ml-[13px] flex min-w-0 flex-col gap-3 border-l border-[var(--eh-border)] py-0.5 pl-[18px]"
        >
          {turns.map((t) => (
            <WorkingAgentDetail key={t.agent.id} live={t.live} agent={t.agent} />
          ))}
        </div>
      )}
    </div>
  );
}

/** In-place outcome caption for Stopped (optional partial draft >40 chars) and Error/Timeout with Retry. */
export function TurnOutcomeRow({ outcome, onRetry, onDismiss }: { outcome: TurnOutcome; onRetry?: () => void; onDismiss?: () => void }) {
  const [showDraft, setShowDraft] = useState(false);

  if (outcome.kind === "stopped") {
    const hasDraft = outcome.partialText.trim().length > 40;
    return (
      <div data-testid="turn-outcome-stopped" className="eh-msg-send my-1 flex flex-col items-center gap-1.5 text-center">
        <div className="inline-flex items-center gap-2 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-1 text-caption text-[var(--eh-text-muted)]">
          <Icon name="square" weight="fill" className="h-2.5 w-2.5 text-[var(--eh-text-faint)]" aria-hidden="true" />
          <span>Stopped by you</span>
        </div>
        {hasDraft && (
          <button
            type="button"
            data-testid="toggle-partial-draft"
            onClick={() => setShowDraft((v) => !v)}
            className="text-caption text-[var(--eh-text-faint)] underline-offset-2 hover:text-[var(--eh-text-muted)] hover:underline"
          >
            {showDraft ? "Hide partial draft" : "Show partial draft"}
          </button>
        )}
        {showDraft && hasDraft && (
          <pre
            data-testid="partial-draft-content"
            className="max-w-full whitespace-pre-wrap rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2.5 text-left font-sans text-caption text-[var(--eh-text-muted)]"
          >
            {outcome.partialText}
          </pre>
        )}
      </div>
    );
  }

  const who = outcome.agentName?.trim() || "Assistant";
  return (
    <div
      data-testid="turn-outcome-failed"
      className="eh-msg-send mt-2 flex items-center justify-between gap-3 self-start rounded-[16px] border border-[var(--eh-danger)]/35 bg-[var(--eh-danger-soft)] px-3.5 py-2.5 text-caption text-[var(--eh-text)]"
    >
      <div className="flex min-w-0 items-center gap-2.5">
        <AgentEmblem id={outcome.agentId ?? "main"} name={who} size={22} />
        <div className="min-w-0">
          <div className="font-semibold text-[var(--eh-text)]">{who} couldn&apos;t finish</div>
          <div className="text-[var(--eh-danger-text)]">{outcome.detail ?? "request timed out"}</div>
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-1">
        {onRetry && (
          <button
            type="button"
            data-testid="turn-outcome-retry"
            onClick={onRetry}
            className="inline-flex h-7 items-center gap-1 rounded-full border border-[var(--eh-border)] bg-[var(--eh-card-bg)] px-3 text-caption font-semibold text-[var(--eh-text)] transition-colors hover:border-[var(--eh-border-heavy)]"
          >
            Retry
          </button>
        )}
        {onDismiss && (
          <button
            type="button"
            aria-label="Dismiss"
            onClick={onDismiss}
            className="inline-flex h-7 w-7 items-center justify-center rounded-full text-[var(--eh-text-faint)] hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)]"
          >
            <Icon name="x" className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        )}
      </div>
    </div>
  );
}
