import { useEffect, useMemo, useRef, useState } from "react";
import { Icon, LivingEmberMark, cn, useTheme } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { MAIN_AGENT_ID } from "@/features/shell/sidebarRooms.ts";
import { useAgentsRuntime, type ThinkingPhase } from "@/plugins/agents/agentsRouteIds.ts";
import { isTurnTyping, type TurnOutcome } from "@/state/liveStore.ts";
import { AgentEmblem } from "./agent/AgentEmblem.tsx";
import { TYPING_DEBOUNCE_MS, stackFaces, typingCaption, type WorkingTurn } from "./agent/workingGroup.ts";
import { ThinkingSheet } from "./ThinkingSheet.tsx";

export const SETTLE_HAPPY_MS = 480;
export const SETTLE_FADE_MS = 200;
export const SETTLE_TOTAL_MS = 680;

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
 * Inline waiting row: when the optional `agents` extension is enabled, delegates to the official
 * `LivingHairBot` rig; when `agents` is off (Minimal Core default), renders a calm neutral thinking indicator.
 */
export function WorkingGroupRow({
  turns,
  handedOffId = null,
  defaultPeekOpen = false,
}: {
  turns: readonly WorkingTurn[];
  handedOffId?: number | null;
  defaultPeekOpen?: boolean;
}) {
  const { reducedMotion } = useTheme();
  const agentsRuntime = useAgentsRuntime();
  const [peekOpen, setPeekOpen] = useState(defaultPeekOpen);
  const [cachedTurns, setCachedTurns] = useState<readonly WorkingTurn[]>(turns);
  const [settling, setSettling] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const prevHandedRef = useRef<number | null>(handedOffId);
  const prevLenRef = useRef(turns.length);

  const startMs = useMemo(() => earliestStartMs(turns), [turns]);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [visible, setVisible] = useState(() => startMs === null || Math.max(0, nowMs - startMs) >= TYPING_DEBOUNCE_MS);

  useEffect(() => {
    if (turns.length > 0) {
      setCachedTurns(turns);
      setSettling(false);
      setLeaving(false);
    }
  }, [turns]);

  useEffect(() => {
    const handoffChanged = handedOffId !== null && handedOffId !== prevHandedRef.current;
    const becameEmpty = prevLenRef.current > 0 && turns.length === 0;
    prevHandedRef.current = handedOffId;
    prevLenRef.current = turns.length;
    if (!(handoffChanged && turns.length === 0) && !becameEmpty) return undefined;
    setPeekOpen(false);
    if (reducedMotion || cachedTurns.length === 0) {
      setSettling(false);
      setLeaving(false);
      setCachedTurns([]);
      return undefined;
    }
    setSettling(true);
    setLeaving(false);
    const fadeTimer = setTimeout(() => setLeaving(true), SETTLE_HAPPY_MS);
    const doneTimer = setTimeout(() => {
      setSettling(false);
      setLeaving(false);
      setCachedTurns([]);
    }, SETTLE_TOTAL_MS);
    return () => {
      clearTimeout(fadeTimer);
      clearTimeout(doneTimer);
    };
  }, [cachedTurns.length, handedOffId, reducedMotion, turns.length]);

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

  const displayTurns = turns.length > 0 ? turns : settling ? cachedTurns : [];
  if (displayTurns.length === 0 || (!visible && !settling)) return null;

  const agents = displayTurns.map((t) => t.agent);
  const { shown, more } = stackFaces(displayTurns);
  const botSize = shown.length >= 3 ? 38 : shown.length === 2 ? 42 : 46;
  const orbSize = botSize;
  const caption = typingCaption(agents.map((a) => a.name));
  const LivingHairBot = agentsRuntime?.LivingHairBot;

  const togglePeek = () => {
    if (settling) return;
    setPeekOpen((was) => !was);
  };

  return (
    <div
      data-testid="working-group"
      data-count={displayTurns.length}
      className={cn(
        "flex max-w-full items-center self-start overflow-visible py-2 transition-all duration-200 ease-out",
        leaving && "pointer-events-none translate-y-1 scale-95 opacity-0",
      )}
    >
      <span role="status" aria-live="polite" className="sr-only">
        {caption}
      </span>
      <div className="inline-flex min-h-11 items-center gap-2.5 overflow-visible">
        <button
          type="button"
          data-testid="waiting-char-trigger"
          aria-label="Peek at thinking steps"
          onClick={togglePeek}
          className={cn(
            "inline-flex min-h-11 items-center justify-center overflow-visible rounded-full focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-[var(--eh-focus-ring)]",
            shown.length >= 3 ? "gap-2" : "gap-2.5",
          )}
        >
          {shown.map((t, i) => {
            const a = t.agent;
            const botPhase: ThinkingPhase = settling ? "done" : isTurnTyping(t.live, t.typingState) ? "typing" : "thinking";
            if (LivingHairBot) {
              return (
                <LivingHairBot
                  key={a.id}
                  role={castRoleFor(a.id === MAIN_AGENT_ID ? { id: a.id, name: a.name, principal: "owner" } : a)}
                  name={a.name}
                  size={botSize}
                  orbSize={orbSize}
                  index={i}
                  phase={botPhase}
                  reducedMotion={reducedMotion}
                  showAura={false}
                  data-testid={`waiting-bot-${a.id}`}
                />
              );
            }
            return (
              <span
                key={a.id}
                data-testid={`waiting-bot-${a.id}`}
                data-phase={botPhase}
                className="inline-flex items-center gap-2 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3 py-1.5 text-caption font-medium text-[var(--eh-text-muted)]"
              >
                <LivingEmberMark size={16} state={botPhase === "done" ? "idle" : "working"} />
                <span>{botPhase === "typing" ? "Writing…" : botPhase === "done" ? "Done" : "Thinking…"}</span>
              </span>
            );
          })}
          {more > 0 && (
            <span
              data-testid="waiting-overflow-badge"
              className="inline-flex h-6 min-w-6 items-center justify-center rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-1.5 text-kbd font-semibold text-[var(--eh-text-muted)] tabular-nums"
            >
              +{more}
            </span>
          )}
        </button>
      </div>
      <ThinkingSheet open={peekOpen && !settling} onClose={() => setPeekOpen(false)} turns={displayTurns} />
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
            className="max-w-full rounded-[12px] border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] px-3.5 py-2.5 text-left font-sans text-caption whitespace-pre-wrap text-[var(--eh-text-muted)]"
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
