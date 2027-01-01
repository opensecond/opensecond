import { useEffect, useRef, useState } from "react";
import { Icon, cn, type TeammateRole } from "@/design-system/index.ts";
import { HoldToConfirmButton } from "@/design-system/primitives/HoldToConfirmButton.tsx";
import { NeedsYouHeader } from "@/design-system/primitives/NeedsYouHeader.tsx";
import { isTypingTarget } from "./agentSurfaces.ts";

const CARD_SHELL =
  "eh-rise-in mx-auto w-full max-w-column rounded-[var(--eh-radius-composer)] border border-[var(--eh-border-heavy)] bg-[var(--eh-composer-bg)] eh-plane-2";

const KBD = "font-sans text-caption font-medium opacity-60";

/**
 * Should a window-level Enter/Esc belong to this card? Yes inside the card; never while the user
 * types in another field, presses another control, or a menu/dialog already handled the key.
 */
function ownsShortcut(e: KeyboardEvent, card: HTMLElement | null): boolean {
  if (e.defaultPrevented || e.isComposing || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return false;
  const target = e.target;
  if (card && target instanceof Node && card.contains(target)) return true;
  if (isTypingTarget(target)) return false;
  if (target instanceof HTMLElement && target.closest("button, a[href], [role='menuitem'], [role='dialog'], [role='option']")) return false;
  return true;
}

export interface NeedsYouCardProps {
  headline: string;
  context?: string | null;
  agentName?: string;
  agentRole?: TeammateRole;
  askedAt?: string | null;
  /** Money, credentials and secrets: Approve opens the full review instead, and Enter does nothing. */
  needsFullReview?: boolean;
  /** Irreversible Tier 3 confirmation: swaps Approve for a 1.2s sun hold button. */
  isTier3?: boolean;
  busy?: boolean;
  onApprove: () => void;
  onReject: () => void;
  onReview?: () => void;
}

/** The inline "Needs you" approval card above the composer: Reject (Esc) / Approve (Enter). */
export function NeedsYouCard({
  headline,
  context,
  agentName,
  agentRole = "lead",
  askedAt,
  needsFullReview = false,
  isTier3 = false,
  busy = false,
  onApprove,
  onReject,
  onReview,
}: NeedsYouCardProps) {
  const cardRef = useRef<HTMLDivElement | null>(null);
  const handlers = useRef({ onApprove, onReject, needsFullReview: needsFullReview || isTier3, busy });
  handlers.current = { onApprove, onReject, needsFullReview: needsFullReview || isTier3, busy };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Enter" && e.key !== "Escape") return;
      if (handlers.current.busy || !ownsShortcut(e, cardRef.current)) return;
      if (e.key === "Escape") {
        e.preventDefault();
        handlers.current.onReject();
      } else if (!handlers.current.needsFullReview) {
        e.preventDefault();
        handlers.current.onApprove();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  return (
    <div ref={cardRef} data-testid="needs-you-card" role="group" aria-label="Needs you" className={cn(CARD_SHELL, "px-[18px] py-[14px]")}>
      {agentName || askedAt ? (
        <NeedsYouHeader agentName={agentName ?? "Ember"} role={agentRole} context={context} askedAt={askedAt} className="mb-1.5" />
      ) : (
        <div className="flex items-center gap-1.5 text-micro font-semibold tracking-[0.05em] text-[var(--eh-text-faint)] uppercase">
          <span aria-hidden="true" className="h-[6px] w-[6px] rounded-full bg-[var(--eh-sun)]" />
          Needs you
        </div>
      )}
      <div className="mt-1.5 text-chat font-medium text-[var(--eh-text)]">{headline}</div>
      {!(agentName || askedAt) && context && <div className="mt-0.5 line-clamp-2 text-body text-[var(--eh-text-muted)]">{context}</div>}
      <div className="mt-3 flex flex-wrap items-center gap-2">
        <span className="mr-auto text-caption text-[var(--eh-text-faint)]">or reply to change anything</span>
        <button
          type="button"
          data-testid="needs-you-reject"
          disabled={busy}
          onClick={onReject}
          className="eh-plane-1 inline-flex h-[var(--eh-control-h-md)] items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border-heavy)] bg-[var(--eh-control-fill)] px-3.5 text-list font-semibold text-[var(--eh-text)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)] disabled:opacity-50"
        >
          Reject <kbd className={KBD}>Esc</kbd>
        </button>
        {isTier3 ? (
          <HoldToConfirmButton tone="sun" label="Hold to approve" loading={busy} onConfirm={onApprove} />
        ) : needsFullReview ? (
          <button
            type="button"
            data-testid="needs-you-review"
            disabled={busy}
            onClick={onReview}
            className="inline-flex h-[var(--eh-control-h-md)] items-center gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-sun)] px-3.5 text-list font-semibold text-[var(--eh-sun-ink)] transition-colors duration-150 hover:bg-[var(--eh-sun-hover)] disabled:opacity-50"
          >
            Review
            <Icon name="arrow-right" className="h-3.5 w-3.5" />
          </button>
        ) : (
          <button
            type="button"
            data-testid="needs-you-approve"
            disabled={busy}
            onClick={onApprove}
            className="inline-flex h-[var(--eh-control-h-md)] items-center gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-sun)] px-3.5 text-list font-semibold text-[var(--eh-sun-ink)] transition-colors duration-150 hover:bg-[var(--eh-sun-hover)] disabled:opacity-50"
          >
            Approve <kbd className={KBD}>↵</kbd>
          </button>
        )}
      </div>
    </div>
  );
}

/** What a card collapses to once answered: one quiet row. */
export function ResolvedRow({ outcome, label }: { outcome: "approved" | "rejected" | "answered"; label: string }) {
  return (
    <div
      data-testid="hitl-resolved"
      data-outcome={outcome}
      className="mx-auto flex w-full max-w-column items-center gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-surface-raised)] px-3 py-2 text-micro font-semibold tracking-[0.05em] text-[var(--eh-text-muted)] uppercase"
    >
      <Icon
        name={outcome === "rejected" ? "x-circle" : "check-circle"}
        className={cn("h-[18px] w-[18px]", outcome === "rejected" ? "text-[var(--eh-text-faint)]" : "text-[var(--eh-success)]")}
      />
      <span className="min-w-0 truncate">{label}</span>
    </div>
  );
}

export interface QuestionCardProps {
  question: string;
  options: readonly string[];
  /** "1 of 2" when several questions wait. */
  position?: { index: number; total: number } | null;
  busy?: boolean;
  onAnswer: (option: string) => void;
  onDescribe: () => void;
  onSkip: () => void;
}

const OPTION_ROW =
  "group flex min-h-[42px] w-[calc(100%+16px)] -mx-2 items-center gap-[14px] rounded-[var(--eh-radius-md)] py-[6px] pr-[17px] pl-2 text-left text-chat text-[var(--eh-text)] transition-colors duration-150 hover:bg-[var(--eh-control-fill)]";

/** The question card above the composer: numbered 46px options and a "Describe something else" escape. */
export function QuestionCard({ question, options, position, busy = false, onAnswer, onDescribe, onSkip }: QuestionCardProps) {
  const [selected, setSelected] = useState<number | null>(null);
  const cardRef = useRef<HTMLDivElement | null>(null);
  const escapeIndex = options.length;
  const state = useRef({ selected, options, busy, onAnswer, onDescribe });
  state.current = { selected, options, busy, onAnswer, onDescribe };

  useEffect(() => setSelected(null), [question]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const s = state.current;
      if (s.busy || !ownsShortcut(e, cardRef.current)) return;
      const digit = /^[1-9]$/.test(e.key) ? Number(e.key) - 1 : null;
      if (digit !== null && digit <= s.options.length) {
        e.preventDefault();
        setSelected(digit);
      } else if (e.key === "Enter" && s.selected !== null) {
        e.preventDefault();
        if (s.selected === s.options.length) s.onDescribe();
        else s.onAnswer(s.options[s.selected]!);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const pick = (index: number) => {
    setSelected(index);
    if (index === escapeIndex) onDescribe();
  };

  const rows = [...options, "Describe something else"];

  return (
    <div
      ref={cardRef}
      data-testid="question-card"
      role="group"
      aria-label={question}
      className={cn(CARD_SHELL, "px-[18px] pt-[14px] pb-[10px]")}
    >
      <div className="mb-1.5 flex items-center gap-2 text-chat font-medium text-[var(--eh-text)]">
        <span className="min-w-0">{question}</span>
        {position && position.total > 1 && (
          <span className="shrink-0 text-list font-normal text-[var(--eh-text-faint)]">
            {position.index} of {position.total}
          </span>
        )}
        <button
          type="button"
          aria-label="Dismiss question"
          onClick={onSkip}
          className="ml-auto inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-[var(--eh-text-faint)] transition-colors hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)]"
        >
          <Icon name="x" className="h-4 w-4" />
        </button>
      </div>
      <div role="radiogroup" aria-label={question} className="flex flex-col">
        {rows.map((label, i) => {
          const on = selected === i;
          return (
            <button
              key={`${i}-${label}`}
              type="button"
              role="radio"
              aria-checked={on}
              data-testid={i === escapeIndex ? "question-describe" : `question-option-${i + 1}`}
              disabled={busy}
              onClick={() => pick(i)}
              className={OPTION_ROW}
            >
              <span
                className={cn(
                  "grid h-[28px] w-[28px] shrink-0 place-items-center rounded-full text-list font-medium transition-colors duration-150",
                  on
                    ? "bg-[var(--eh-cta)] text-[var(--eh-cta-fg)]"
                    : "border border-[var(--eh-border-heavy)] group-hover:border-[var(--eh-text)]",
                )}
              >
                {i + 1}
              </span>
              <span className={cn("min-w-0 flex-1", i === escapeIndex && "text-[var(--eh-text-muted)]")}>{label}</span>
              <Icon
                name="arrow-right"
                className="h-4 w-4 text-[var(--eh-text-faint)] opacity-0 transition-opacity group-hover:opacity-100"
              />
            </button>
          );
        })}
      </div>
      <div className="mt-2 flex justify-end gap-2">
        <button
          type="button"
          onClick={onSkip}
          className="inline-flex h-[var(--eh-control-h-md)] items-center rounded-[var(--eh-radius-md)] px-3.5 text-list font-medium text-[var(--eh-text-muted)] transition-colors hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)]"
        >
          Skip
        </button>
        <button
          type="button"
          data-testid="question-submit"
          disabled={busy || selected === null || selected === escapeIndex}
          onClick={() => {
            if (selected !== null && selected < options.length) onAnswer(options[selected]!);
          }}
          className="inline-flex h-[var(--eh-control-h-md)] items-center gap-2 rounded-[var(--eh-radius-md)] bg-[var(--eh-cta)] px-3.5 text-list font-semibold text-[var(--eh-cta-fg)] transition-colors hover:bg-[var(--eh-cta-hover)] disabled:cursor-not-allowed disabled:opacity-40"
        >
          Send <kbd className={KBD}>↵</kbd>
        </button>
      </div>
    </div>
  );
}
